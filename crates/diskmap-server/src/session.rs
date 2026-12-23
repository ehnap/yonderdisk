//! 显示磁盘：监听、接受一次连接并挂载。命令行把过程打到标准输出，
//! 彼盘窗口改听 [`ServerEvent`]。

use std::future::pending;
use std::net::SocketAddr;
use std::time::Duration;

use diskmap_protocol::{VolumeDesc, VolumeKind};
use tokio::net::TcpListener;
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::watch;
use tokio::time::interval;
use winfsp::winfsp_init;

use crate::fs::{DiskFs, VolSnap};
use crate::mount::{allocate_letters, is_elevated, mount_plans, unmount_now, MountPlan};
use crate::quic::QuicListener;
use crate::rpc::RpcClient;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListenMode {
    Tcp,
    Quic,
    Both,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MountMode {
    Tree,
    PerVolume,
}

#[derive(Clone, Debug)]
pub struct ServerOptions {
    pub bind: SocketAddr,
    pub listen: ListenMode,
    pub token: String,
    pub letter: Option<char>,
    pub mode: MountMode,
    pub read_only: bool,
    pub rpc_timeout: Duration,
    /// Print the CLI transcript. The window leaves this off.
    pub echo: bool,
}

#[derive(Clone, Debug)]
pub struct MountedVolume {
    pub remote_letter: char,
    pub label: String,
    pub fs_type: String,
    pub kind: String,
    pub read_only: bool,
}

#[derive(Clone, Debug)]
pub enum StopReason {
    /// Ctrl+C, the window's stop button, or the console closing.
    Shutdown,
    PeerDisconnected,
}

#[derive(Clone, Debug)]
pub enum ServerEvent {
    Listening {
        bound: SocketAddr,
        fingerprint: Option<String>,
        tcp: bool,
        udp: bool,
    },
    /// One connection was refused. The listener stays up.
    Rejected(String),
    Mounted {
        letters: Vec<char>,
        volumes: Vec<MountedVolume>,
        read_only: bool,
        peer: String,
        transport: String,
    },
    Stopped {
        reason: StopReason,
        leftover: Vec<char>,
    },
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct WinfspProbe {
    pub installed: bool,
    pub version: Option<String>,
}

pub fn probe_winfsp() -> WinfspProbe {
    match winfsp_init() {
        Ok(_init) => WinfspProbe {
            installed: true,
            version: installed_version(),
        },
        Err(_) => WinfspProbe {
            installed: false,
            version: None,
        },
    }
}

pub fn validate_token(token: &str) -> Result<(), String> {
    if token.is_empty() || token.len() > 256 || token.chars().any(|c| c == '\0') {
        return Err(
            "--token is required (1..=256 bytes, no NUL) and has no default. Refusing to start."
                .into(),
        );
    }
    Ok(())
}

pub async fn serve(
    options: ServerOptions,
    mut shutdown: watch::Receiver<bool>,
    events: UnboundedSender<ServerEvent>,
) -> Result<(), String> {
    if let Err(err) = validate_token(&options.token) {
        let _ = events.send(ServerEvent::Failed(err.clone()));
        return Err(err);
    }
    if options.rpc_timeout.is_zero() {
        let err = "--rpc-timeout-secs must be at least 1".to_string();
        let _ = events.send(ServerEvent::Failed(err.clone()));
        return Err(err);
    }
    let listen = options.listen;
    let (listener, quic, bound) = match bind_listeners(options.bind, listen).await {
        Ok(bound) => bound,
        Err(err) => {
            let _ = events.send(ServerEvent::Failed(err.clone()));
            return Err(err);
        }
    };
    let fingerprint = quic.as_ref().map(|quic| quic.fingerprint_hex());
    if let Some(fingerprint) = &fingerprint {
        say(&options, format!("QUIC certificate SHA-256: {fingerprint}"));
    }
    say(&options, format!("diskmap-server listening on {bound}"));
    print_wait_hint(&options, bound, listen);
    let _ = events.send(ServerEvent::Listening {
        bound,
        fingerprint,
        tcp: !matches!(listen, ListenMode::Quic),
        udp: !matches!(listen, ListenMode::Tcp),
    });

    let timeout = options.rpc_timeout;
    let token = options.token.clone();
    let (rpc, peer, transport) = loop {
        tokio::select! {
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    say(&options, "stopped before a client connected.");
                    let _ = events.send(ServerEvent::Stopped {
                        reason: StopReason::Shutdown,
                        leftover: Vec::new(),
                    });
                    return Ok(());
                }
            }
            accepted = async {
                match &listener {
                    Some(listener) => listener.accept().await,
                    None => pending().await,
                }
            } => {
                let (socket, peer) = match accepted {
                    Ok(accepted) => accepted,
                    Err(err) => {
                        let message = format!("accept failed: {err}");
                        let _ = events.send(ServerEvent::Failed(message.clone()));
                        return Err(message);
                    }
                };
                tracing::info!(%peer, transport = "tcp", "client connected");
                let _ = socket.set_nodelay(true);
                let (read, write) = socket.into_split();
                match RpcClient::handshake(
                    Box::new(read),
                    Box::new(write),
                    None,
                    Some(peer),
                    &token,
                    timeout,
                )
                .await
                {
                    Ok(rpc) => break (rpc, peer, "TCP"),
                    Err(err) => reject(&options, &events, &err),
                }
            }
            incoming = async {
                match &quic {
                    Some(quic) => quic.accept().await,
                    None => pending().await,
                }
            } => {
                let Some(incoming) = incoming else {
                    let message = "QUIC endpoint closed before a client connected.".to_string();
                    let _ = events.send(ServerEvent::Failed(message.clone()));
                    return Err(message);
                };
                let Some(quic) = quic.as_ref() else {
                    let message = "QUIC endpoint closed before a client connected.".to_string();
                    let _ = events.send(ServerEvent::Failed(message.clone()));
                    return Err(message);
                };
                let peer = incoming.remote_address();
                tracing::info!(%peer, transport = "quic", "client connecting");
                match quic.open_stream(incoming).await {
                    Ok(accepted) => {
                        match RpcClient::handshake(
                            accepted.read,
                            accepted.write,
                            Some(accepted.session),
                            Some(accepted.peer),
                            &token,
                            timeout,
                        )
                        .await
                        {
                            Ok(rpc) => break (rpc, accepted.peer, "QUIC"),
                            Err(err) => reject(&options, &events, &err),
                        }
                    }
                    Err(err) => reject(&options, &events, &err),
                }
            }
        }
    };

    let volumes = match rpc.list_volumes().await {
        Ok(volumes) => volumes,
        Err(err) => {
            let message = format!("{err}\nThe drives were not mounted.");
            let _ = events.send(ServerEvent::Failed(message.clone()));
            return Err(message);
        }
    };
    let volumes = usable_volumes(volumes);
    if volumes.is_empty() {
        let message =
            "diskmap-client reported no usable fixed or removable volumes. Nothing was mounted."
                .to_string();
        let _ = events.send(ServerEvent::Failed(message.clone()));
        return Err(message);
    }
    // Token and volume list succeeded. Only now touch WinFsp, so a bad
    // token never mounts and a missing WinFsp install fails before mount.
    if let Err(err) = load_winfsp() {
        let _ = events.send(ServerEvent::Failed(err.clone()));
        return Err(err);
    }
    if !is_elevated() {
        say_err(
            &options,
            "Warning: this process is not elevated. WinFsp.Disk usually requires an Administrator prompt.",
        );
    }
    let read_only = options.read_only || rpc.remote_read_only();
    let plans = match build_plans(&options, &rpc, &volumes, read_only) {
        Ok(plans) => plans,
        Err(err) => {
            let _ = events.send(ServerEvent::Failed(err.clone()));
            return Err(err);
        }
    };
    let letters = match mount_plans(plans) {
        Ok(letters) => letters,
        Err(err) => {
            let _ = events.send(ServerEvent::Failed(err.clone()));
            return Err(err);
        }
    };
    print_mounted(&options, &letters, &volumes, read_only);
    let _ = events.send(ServerEvent::Mounted {
        letters: letters.clone(),
        volumes: volumes
            .iter()
            .map(|volume| MountedVolume {
                remote_letter: volume.letter.to_ascii_uppercase(),
                label: volume.label.clone(),
                fs_type: volume.fs_type.clone(),
                kind: kind_name(volume.kind).to_string(),
                read_only: read_only || volume.read_only,
            })
            .collect(),
        read_only,
        peer: peer.to_string(),
        transport: transport.to_string(),
    });

    let ping = rpc.clone();
    tokio::spawn(async move {
        let mut tick = interval(Duration::from_secs(5));
        loop {
            tick.tick().await;
            if ping.call(diskmap_protocol::Request::Ping).await.is_err() {
                break;
            }
        }
    });

    let reason = if *shutdown.borrow() {
        StopReason::Shutdown
    } else {
        tokio::select! {
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    StopReason::Shutdown
                } else {
                    StopReason::Shutdown
                }
            }
            () = rpc.until_dead() => StopReason::PeerDisconnected,
        }
    };
    let printed = match reason {
        StopReason::Shutdown => "console close or Ctrl+C",
        StopReason::PeerDisconnected => "peer disconnected",
    };
    say(&options, format!("{printed}; unmounting."));
    tracing::info!(printed, "stopping");
    let leftover = unmount_now();
    let _ = events.send(ServerEvent::Stopped { reason, leftover });
    Ok(())
}

fn reject(options: &ServerOptions, events: &UnboundedSender<ServerEvent>, message: &str) {
    say_err(options, message);
    let _ = events.send(ServerEvent::Rejected(message.to_string()));
}

fn say(options: &ServerOptions, line: impl AsRef<str>) {
    if options.echo {
        println!("{}", line.as_ref());
    }
}

fn say_err(options: &ServerOptions, line: impl AsRef<str>) {
    if options.echo {
        eprintln!("{}", line.as_ref());
    }
}

fn kind_name(kind: VolumeKind) -> &'static str {
    match kind {
        VolumeKind::Fixed => "fixed",
        VolumeKind::Removable => "removable",
        VolumeKind::Cdrom => "cdrom",
        VolumeKind::Ram => "ramdisk",
        VolumeKind::Unknown => "unknown",
    }
}

fn build_plans(
    options: &ServerOptions,
    rpc: &RpcClient,
    volumes: &[VolumeDesc],
    read_only: bool,
) -> Result<Vec<MountPlan>, String> {
    let snaps: Vec<VolSnap> = volumes
        .iter()
        .map(|volume| VolSnap {
            id: volume.id.clone(),
            letter: volume.letter.to_ascii_uppercase(),
            total: volume.total_bytes,
            free: volume.free_bytes,
        })
        .collect();
    let chunk = rpc.chunk_size();
    match options.mode {
        MountMode::Tree => {
            let letter = allocate_letters(1, options.letter)?
                .into_iter()
                .next()
                .ok_or_else(|| "no free drive letter".to_string())?;
            let label = "YonderDisk".to_string();
            Ok(vec![MountPlan {
                letter,
                read_only,
                fs: DiskFs::new(
                    rpc.clone(),
                    true,
                    snaps,
                    read_only,
                    chunk,
                    rpc.max_file_bytes(),
                    label,
                ),
            }])
        }
        MountMode::PerVolume => {
            let letters = allocate_letters(volumes.len(), options.letter)?;
            let mut plans = Vec::new();
            for (volume, letter) in volumes.iter().zip(letters) {
                let label = format!("YonderDisk-{}", volume.letter.to_ascii_uppercase());
                let snap = VolSnap {
                    id: volume.id.clone(),
                    letter: volume.letter.to_ascii_uppercase(),
                    total: volume.total_bytes,
                    free: volume.free_bytes,
                };
                let volume_read_only = read_only || volume.read_only;
                plans.push(MountPlan {
                    letter,
                    read_only: volume_read_only,
                    fs: DiskFs::new(
                        rpc.clone(),
                        false,
                        vec![snap],
                        volume_read_only,
                        chunk,
                        rpc.max_file_bytes(),
                        label,
                    ),
                });
            }
            Ok(plans)
        }
    }
}

async fn bind_listeners(
    addr: SocketAddr,
    listen: ListenMode,
) -> Result<(Option<TcpListener>, Option<QuicListener>, SocketAddr), String> {
    match listen {
        ListenMode::Tcp => {
            let listener = TcpListener::bind(addr)
                .await
                .map_err(|err| format!("failed to bind {addr}: {err}"))?;
            let bound = listener
                .local_addr()
                .map_err(|err| format!("failed to read the listen address: {err}"))?;
            Ok((Some(listener), None, bound))
        }
        ListenMode::Quic => {
            let quic = QuicListener::bind(addr)?;
            let bound = quic.local_addr()?;
            Ok((None, Some(quic), bound))
        }
        ListenMode::Both => {
            let listener = TcpListener::bind(addr)
                .await
                .map_err(|err| format!("failed to bind {addr}: {err}"))?;
            let bound = listener
                .local_addr()
                .map_err(|err| format!("failed to read the listen address: {err}"))?;
            let quic = QuicListener::bind(bound)?;
            Ok((Some(listener), Some(quic), bound))
        }
    }
}

fn print_wait_hint(options: &ServerOptions, bound: SocketAddr, listen: ListenMode) {
    if !options.echo {
        return;
    }
    if bound.ip().is_unspecified() {
        let ips = local_ipv4();
        if ips.is_empty() {
            println!("No non-loopback IPv4 address found. Check ipconfig, then point diskmap-client --host at this PC.");
        } else {
            println!("LAN addresses (use one with diskmap-client --host):");
            for ip in ips {
                println!("  {ip}:{port}", port = bound.port());
            }
        }
    }
    match listen {
        ListenMode::Tcp => println!(
            "Waiting for diskmap-client over TCP. Allow inbound TCP {}.",
            bound.port()
        ),
        ListenMode::Quic => println!(
            "Waiting for diskmap-client over QUIC (--transport quic). Allow inbound UDP {}.",
            bound.port()
        ),
        ListenMode::Both => println!(
            "Waiting for diskmap-client (TCP, or QUIC with --transport quic). Allow inbound TCP and UDP {}.",
            bound.port()
        ),
    }
}

fn local_ipv4() -> Vec<String> {
    let Ok(socket) = std::net::UdpSocket::bind("0.0.0.0:0") else {
        return Vec::new();
    };
    if socket.connect("192.0.2.1:9").is_err() {
        return Vec::new();
    }
    match socket.local_addr().ok().map(|addr| addr.ip()) {
        Some(std::net::IpAddr::V4(ip)) if !ip.is_loopback() && !ip.is_unspecified() => {
            vec![ip.to_string()]
        }
        _ => Vec::new(),
    }
}

fn print_mounted(
    options: &ServerOptions,
    letters: &[char],
    volumes: &[VolumeDesc],
    read_only: bool,
) {
    if !options.echo {
        return;
    }
    let access = if read_only { "read-only" } else { "read-write" };
    match options.mode {
        MountMode::Tree => {
            let letter = letters.first().copied().unwrap_or('?');
            println!("Mounted YonderDisk at {letter}: (WinFsp.Disk, local disk, {access})");
            for volume in volumes {
                let label = if volume.label.is_empty() {
                    "(no label)"
                } else {
                    volume.label.as_str()
                };
                println!(
                    "  {letter}:\\{}\\  {}  {}  {}",
                    volume.letter.to_ascii_uppercase(),
                    volume.fs_type,
                    volume.kind.as_str(),
                    label
                );
            }
        }
        MountMode::PerVolume => {
            println!("Mounted each remote volume as its own local disk (WinFsp.Disk, {access}):");
            for (volume, letter) in volumes.iter().zip(letters) {
                println!(
                    "  {letter}:  label=YonderDisk-{}  {}  {}",
                    volume.letter.to_ascii_uppercase(),
                    volume.fs_type,
                    if volume.label.is_empty() {
                        "(no label)"
                    } else {
                        volume.label.as_str()
                    }
                );
            }
        }
    }
    println!("This is a file-API disk, not a physical volume. Do not format it.");
    println!("Ctrl+C, or a dropped connection, unmounts every drive created here.");
}

fn usable_volumes(volumes: Vec<VolumeDesc>) -> Vec<VolumeDesc> {
    let mut kept = Vec::new();
    for volume in volumes {
        if !volume.letter.is_ascii_alphabetic() {
            tracing::warn!(letter = %volume.letter, "skipping volume with a non-letter label");
            continue;
        }
        if !valid_id(&volume.id) {
            tracing::warn!(id = %volume.id, "skipping volume with an invalid id");
            continue;
        }
        if kept
            .iter()
            .any(|existing: &VolumeDesc| existing.letter.eq_ignore_ascii_case(&volume.letter))
        {
            tracing::warn!(letter = %volume.letter, "skipping duplicate drive letter");
            continue;
        }
        kept.push(volume);
    }
    kept
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

fn load_winfsp() -> Result<winfsp::FspInit, String> {
    match winfsp_init() {
        Ok(init) => Ok(init),
        Err(err) => Err(format!(
            "WinFsp 未能加载 / WinFsp failed to load: {err:?}\n\
             Install WinFsp 2.1 from https://winfsp.dev/rel/ and retry.\n\
             Mounting a local disk (WinFsp.Disk) usually requires an Administrator prompt."
        )),
    }
}

fn installed_version() -> Option<String> {
    let path = winfsp_dll_path()?;
    file_version(&path).or_else(|| uninstall_version())
}

fn winfsp_dll_path() -> Option<std::path::PathBuf> {
    let mut directory = read_install_dir("SOFTWARE\\WOW6432Node\\WinFsp")
        .or_else(|| read_install_dir("SOFTWARE\\WinFsp"))?;
    directory.push("bin");
    directory.push("winfsp-x64.dll");
    Some(directory)
}

fn read_install_dir(subkey: &str) -> Option<std::path::PathBuf> {
    let text = reg_sz(
        windows::Win32::System::Registry::HKEY_LOCAL_MACHINE,
        subkey,
        "InstallDir",
    )?;
    Some(std::path::PathBuf::from(text))
}

fn uninstall_version() -> Option<String> {
    for key in [
        "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\WinFsp",
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\WinFsp",
    ] {
        if let Some(version) = reg_sz(
            windows::Win32::System::Registry::HKEY_LOCAL_MACHINE,
            key,
            "DisplayVersion",
        ) {
            return Some(short_version(&version));
        }
    }
    None
}

fn short_version(version: &str) -> String {
    let mut parts = version.split('.');
    match (parts.next(), parts.next()) {
        (Some(major), Some(minor)) if !major.is_empty() && !minor.is_empty() => {
            format!("{major}.{minor}")
        }
        _ => version.trim().to_string(),
    }
}

fn file_version(path: &std::path::Path) -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
    };

    let wide = wide_path(path);
    let mut handle = 0u32;
    let size = unsafe { GetFileVersionInfoSizeW(PCWSTR(wide.as_ptr()), Some(&mut handle)) };
    if size == 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    unsafe {
        GetFileVersionInfoW(PCWSTR(wide.as_ptr()), None, size, data.as_mut_ptr().cast()).ok()?;
    }
    for query in [
        "\\StringFileInfo\\040904B0\\FileVersion",
        "\\StringFileInfo\\000004B0\\FileVersion",
    ] {
        let query = wide_str(query);
        let mut ptr = std::ptr::null_mut();
        let mut len = 0u32;
        let ok = unsafe {
            VerQueryValueW(
                data.as_ptr().cast(),
                PCWSTR(query.as_ptr()),
                &mut ptr,
                &mut len,
            )
        };
        if !ok.as_bool() || ptr.is_null() || len == 0 {
            continue;
        }
        let slice = unsafe { std::slice::from_raw_parts(ptr as *const u16, len as usize) };
        let end = slice
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(slice.len());
        let text = String::from_utf16_lossy(&slice[..end]);
        let text = text.trim();
        if !text.is_empty() {
            return Some(short_version(text));
        }
    }
    None
}

fn reg_sz(
    root: windows::Win32::System::Registry::HKEY,
    subkey: &str,
    value: &str,
) -> Option<String> {
    use windows::Win32::System::Registry::{RegGetValueW, RRF_RT_REG_SZ};

    let subkey = wide_str(subkey);
    let value = wide_str(value);
    let mut buf = vec![0u16; 512];
    let mut size = (buf.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            root,
            pcwstr_from(&subkey),
            pcwstr_from(&value),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status.is_err() {
        return None;
    }
    let chars = (size as usize) / 2;
    let end = buf[..chars]
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(chars);
    let text = String::from_utf16_lossy(&buf[..end]);
    let text = text.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_string())
    }
}

fn wide_path(path: &std::path::Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

fn wide_str(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn pcwstr_from(wide: &[u16]) -> windows::core::PCWSTR {
    windows::core::PCWSTR(wide.as_ptr())
}
