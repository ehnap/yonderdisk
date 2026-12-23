//! 彼盘窗口里的一次监听，或一次向外连接。两边都走同一套提供磁盘和显示磁盘逻辑。

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use diskmap_client::{connect_and_serve_notifying, parse_cert_hash, Limits, Store, Transport};
use diskmap_protocol::{VolumeKind, DEFAULT_MAX_FILE, DEFAULT_MAX_SESSION, DEFAULT_PORT};
use diskmap_server::{
    install_shutdown, is_elevated, probe_winfsp, serve, unmount_now, ListenMode, MountMode,
    ServerEvent, ServerOptions,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};
use tokio::sync::{mpsc, watch};

use crate::host::{self, local_clock};
use crate::notices::{self, NoticeKind};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogEntry {
    pub id: u64,
    pub at: String,
    pub source: String,
    pub message: String,
    pub failure: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MountedRow {
    pub remote_letter: String,
    pub label: String,
    pub fs_type: String,
    pub kind: String,
    pub read_only: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayView {
    pub phase: String,
    pub port: u16,
    pub tcp: bool,
    pub udp: bool,
    pub fingerprint: Option<String>,
    pub peer: Option<String>,
    pub transport: Option<String>,
    pub letters: Vec<String>,
    pub volumes: Vec<MountedRow>,
    pub mode: String,
    pub read_only: bool,
    pub notice: Option<String>,
    pub notice_kind: Option<String>,
}

impl Default for DisplayView {
    fn default() -> Self {
        Self {
            phase: "idle".into(),
            port: DEFAULT_PORT,
            tcp: true,
            udp: true,
            fingerprint: None,
            peer: None,
            transport: None,
            letters: Vec::new(),
            volumes: Vec::new(),
            mode: "per-volume".into(),
            read_only: false,
            notice: None,
            notice_kind: None,
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProvideView {
    pub phase: String,
    pub peer: Option<String>,
    pub transport: Option<String>,
    pub read_only: bool,
    pub notice: Option<String>,
}

impl Default for ProvideView {
    fn default() -> Self {
        Self {
            phase: "idle".into(),
            peer: None,
            transport: None,
            read_only: false,
            notice: None,
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeInfo {
    pub letter: String,
    pub label: String,
    pub fs_type: String,
    pub kind: String,
    pub read_only: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddressBook {
    pub public_addrs: Vec<String>,
    pub lan_addrs: Vec<String>,
    pub router: String,
    pub router_addr: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RouterUpdate {
    pub addr: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListenRequest {
    pub port: u16,
    pub token: String,
    pub listen: String,
    pub mount_mode: String,
    pub letter: String,
    pub read_only: bool,
    pub rpc_timeout_secs: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectRequest {
    pub host: String,
    pub token: String,
    pub transport: String,
    pub cert_hash: String,
    pub read_only: bool,
    pub chunk_kib: u32,
    pub max_file_gib: u64,
    pub max_session_gib: u64,
}

struct Job {
    shutdown: watch::Sender<bool>,
    finished: watch::Receiver<bool>,
}

struct RouterSlot {
    started: bool,
    done: bool,
    addr: Option<String>,
}

pub struct Inner {
    logs: Mutex<Vec<LogEntry>>,
    next_log: AtomicU64,
    pub verbose: AtomicBool,
    handle: Mutex<Option<AppHandle>>,
    display_job: Mutex<Option<Job>>,
    provide_job: Mutex<Option<Job>>,
    pub display: Mutex<DisplayView>,
    pub provide: Mutex<ProvideView>,
    router: Mutex<RouterSlot>,
    pub winfsp_blocked: AtomicBool,
}

impl Inner {
    pub fn new() -> Self {
        Self {
            logs: Mutex::new(Vec::new()),
            next_log: AtomicU64::new(1),
            verbose: AtomicBool::new(false),
            handle: Mutex::new(None),
            display_job: Mutex::new(None),
            provide_job: Mutex::new(None),
            display: Mutex::new(DisplayView::default()),
            provide: Mutex::new(ProvideView::default()),
            router: Mutex::new(RouterSlot {
                started: false,
                done: false,
                addr: None,
            }),
            winfsp_blocked: AtomicBool::new(false),
        }
    }

    pub fn set_handle(&self, handle: AppHandle) {
        *lock(&self.handle) = Some(handle);
    }

    pub fn push_log(&self, source: &str, message: impl Into<String>, failure: bool) {
        let entry = LogEntry {
            id: self.next_log.fetch_add(1, Ordering::Relaxed),
            at: local_clock(),
            source: source.to_string(),
            message: message.into(),
            failure,
        };
        {
            let mut logs = lock(&self.logs);
            logs.push(entry.clone());
            if logs.len() > 400 {
                let extra = logs.len() - 400;
                logs.drain(0..extra);
            }
        }
        self.emit("log", &entry);
    }

    pub fn log_history(&self) -> Vec<LogEntry> {
        lock(&self.logs).clone()
    }

    pub fn clear_logs(&self) {
        lock(&self.logs).clear();
    }

    fn emit<T: Serialize + Clone>(&self, event: &str, payload: &T) {
        if let Some(handle) = lock(&self.handle).clone() {
            let _ = handle.emit(event, payload);
        }
    }

    fn publish_display(&self) {
        let view = lock(&self.display).clone();
        self.emit("display", &view);
    }

    fn publish_provide(&self) {
        let view = lock(&self.provide).clone();
        self.emit("provide", &view);
    }
}

pub fn volumes() -> Vec<VolumeInfo> {
    diskmap_client::enumerate_volumes()
        .into_iter()
        .map(|volume| VolumeInfo {
            letter: format!("{}:", volume.letter.to_ascii_uppercase()),
            label: volume.label,
            fs_type: volume.fs_type,
            kind: kind_zh(volume.kind).to_string(),
            read_only: volume.read_only,
        })
        .collect()
}

pub fn addresses(inner: Arc<Inner>, port: u16) -> AddressBook {
    let port = if port == 0 { DEFAULT_PORT } else { port };
    let lists = crate::addr::local_addresses(port);
    if !lists.public.is_empty() {
        return AddressBook {
            public_addrs: lists.public,
            lan_addrs: lists.lan,
            router: "hidden".into(),
            router_addr: None,
        };
    }
    let (router, router_addr, spawn_lookup) = {
        let mut slot = lock(&inner.router);
        if !slot.started {
            slot.started = true;
            ("pending".into(), None, true)
        } else if !slot.done {
            ("pending".into(), None, false)
        } else {
            match slot.addr.clone() {
                Some(addr) => ("ready".into(), Some(addr), false),
                None => ("empty".into(), None, false),
            }
        }
    };
    if spawn_lookup {
        tauri::async_runtime::spawn(async move {
            let found = tokio::task::spawn_blocking(host::lookup_router_ip)
                .await
                .ok()
                .flatten();
            {
                let mut slot = lock(&inner.router);
                slot.done = true;
                slot.addr = found.clone();
            }
            inner.emit("router", &RouterUpdate { addr: found });
        });
    }
    AddressBook {
        public_addrs: lists.public,
        lan_addrs: lists.lan,
        router,
        router_addr,
    }
}

pub async fn start_listen(inner: Arc<Inner>, request: ListenRequest) -> Result<(), String> {
    if lock(&inner.display_job).is_some() {
        return Err("已经在监听。".into());
    }
    if lock(&inner.provide_job).is_some() {
        return Err("先断开提供磁盘这一侧。".into());
    }
    if request.port == 0 {
        return Err("端口需要在 1–65535。".into());
    }
    if let Some(err) = token_error(&request.token) {
        return Err(err);
    }
    if request.rpc_timeout_secs == 0 {
        return Err("单次操作超时至少 1 秒。".into());
    }
    let probe = probe_winfsp();
    if !probe.installed || inner.winfsp_blocked.load(Ordering::Relaxed) {
        return Err("这台电脑还没有 WinFsp".into());
    }
    if !is_elevated() {
        return Err("需要管理员才能挂成本地盘".into());
    }
    let listen = listen_mode(&request.listen)?;
    let mode = mount_mode(&request.mount_mode)?;
    let letter = drive_letter(&request.letter)?;
    let options = ServerOptions {
        bind: SocketAddr::from(([0, 0, 0, 0], request.port)),
        listen,
        token: request.token,
        letter,
        mode,
        read_only: request.read_only,
        rpc_timeout: Duration::from_secs(request.rpc_timeout_secs),
        echo: false,
    };
    {
        let mut view = lock(&inner.display);
        view.phase = "idle".to_string();
        view.port = request.port;
        view.mode = request.mount_mode;
        view.read_only = request.read_only;
        view.notice = None;
        view.notice_kind = None;
        view.peer = None;
        view.transport = None;
        view.letters.clear();
        view.volumes.clear();
        view.fingerprint = None;
        view.tcp = !matches!(listen, ListenMode::Quic);
        view.udp = !matches!(listen, ListenMode::Tcp);
    }

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    install_shutdown(shutdown_tx.clone());
    let (events_tx, mut events_rx) = mpsc::unbounded_channel();
    let (finished_tx, finished_rx) = watch::channel(false);
    *lock(&inner.display_job) = Some(Job {
        shutdown: shutdown_tx.clone(),
        finished: finished_rx.clone(),
    });

    let task_inner = Arc::clone(&inner);
    tauri::async_runtime::spawn(async move {
        let result = serve(options, shutdown_rx, events_tx).await;
        if let Err(err) = &result {
            tracing::debug!(error = %err, "listen ended");
        }
        let _ = finished_tx.send(true);
        // Drop the job if the forwarder already applied Stopped/Failed.
        let _ = task_inner;
    });

    let first = tokio::time::timeout(Duration::from_secs(8), events_rx.recv()).await;
    match first {
        Ok(Some(event)) => {
            let failed = matches!(event, ServerEvent::Failed(_));
            let stopped = matches!(event, ServerEvent::Stopped { .. });
            apply_server(&inner, event);
            if failed || stopped {
                let _ = shutdown_tx.send(true);
                wait_finished(finished_rx).await;
                *lock(&inner.display_job) = None;
                if failed {
                    let notice = lock(&inner.display).notice.clone();
                    return Err(notice.unwrap_or_else(|| "监听没有开始。".into()));
                }
                return Ok(());
            }
            let forward = Arc::clone(&inner);
            tauri::async_runtime::spawn(async move {
                while let Some(event) = events_rx.recv().await {
                    apply_server(&forward, event);
                }
                *lock(&forward.display_job) = None;
            });
            inner.push_log("监听", format!("开始监听 {}", request.port), false);
            Ok(())
        }
        _ => {
            let _ = shutdown_tx.send(true);
            wait_finished(finished_rx).await;
            *lock(&inner.display_job) = None;
            Err("监听没有开始。".into())
        }
    }
}

pub async fn stop_listen(inner: &Inner) {
    let job = lock(&inner.display_job).take();
    if let Some(job) = job {
        let _ = job.shutdown.send(true);
        wait_finished(job.finished).await;
    }
    unmount_now();
}

pub async fn connect_peer(inner: Arc<Inner>, request: ConnectRequest) -> Result<(), String> {
    if lock(&inner.provide_job).is_some() {
        return Err("已经连着。".into());
    }
    if lock(&inner.display_job).is_some() {
        return Err("先停止监听。".into());
    }
    if volumes().is_empty() {
        return Err("没有可共享的固定盘或 U 盘".into());
    }
    if let Some(err) = token_error(&request.token) {
        return Err(err);
    }
    let addr: SocketAddr = request
        .host
        .trim()
        .parse()
        .map_err(|_| "请填写对方地址，例如 192.168.1.20:18765".to_string())?;
    let transport = match request.transport.as_str() {
        "tcp" => {
            if !request.cert_hash.trim().is_empty() {
                return Err("证书指纹只在 QUIC 时使用。".into());
            }
            Transport::Tcp
        }
        "quic" => {
            let hash = request.cert_hash.trim();
            let cert_hash = if hash.is_empty() {
                None
            } else {
                Some(
                    parse_cert_hash(hash)
                        .map_err(|_| "证书指纹是 64 位十六进制，也可以留空。".to_string())?,
                )
            };
            Transport::Quic { cert_hash }
        }
        _ => return Err("传输只能是 TCP 或 QUIC。".into()),
    };
    let chunk = request.chunk_kib.saturating_mul(1024);
    let max_file = request.max_file_gib.saturating_mul(1024 * 1024 * 1024);
    let max_session = request.max_session_gib.saturating_mul(1024 * 1024 * 1024);
    let limits = Limits::new(
        request.read_only,
        chunk,
        if max_file == 0 {
            DEFAULT_MAX_FILE
        } else {
            max_file
        },
        if max_session == 0 {
            DEFAULT_MAX_SESSION
        } else {
            max_session
        },
    )
    .map_err(|_| "单次读写块要在 64KiB 到 4MiB 之间。".to_string())?;

    {
        let mut view = lock(&inner.provide);
        view.notice = None;
        view.read_only = request.read_only;
        view.transport = Some(if matches!(transport, Transport::Quic { .. }) {
            "QUIC".into()
        } else {
            "TCP".into()
        });
        view.peer = Some(addr.to_string());
    }

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (finished_tx, finished_rx) = watch::channel(false);
    *lock(&inner.provide_job) = Some(Job {
        shutdown: shutdown_tx,
        finished: finished_rx,
    });

    let transport_name = if matches!(transport, Transport::Quic { .. }) {
        "QUIC"
    } else {
        "TCP"
    };
    inner.push_log("连接", format!("正在连接 {addr}"), false);
    let task_inner = Arc::clone(&inner);
    tauri::async_runtime::spawn(async move {
        let store = Arc::new(Store::system(limits));
        let refreshing = Arc::clone(&store);
        let refresh = tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(5)).await;
                refreshing.refresh();
            }
        });
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        let mut work = std::pin::pin!(connect_and_serve_notifying(
            addr,
            transport,
            request.token,
            store,
            shutdown_rx,
            Some(ready_tx),
        ));
        let early = tokio::select! {
            biased;
            result = &mut work => Some(result),
            _ = ready_rx => None,
        };
        if early.is_none() {
            {
                let mut view = lock(&task_inner.provide);
                view.phase = "connected".to_string();
                view.peer = Some(addr.to_string());
                view.transport = Some(transport_name.into());
                view.notice = None;
            }
            task_inner.publish_provide();
            task_inner.push_log("共享", format!("已连接 {addr}"), false);
        }
        let result = match early {
            Some(result) => result,
            None => work.await,
        };
        refresh.abort();
        match result {
            Ok(()) => {
                let was_connected = {
                    let mut view = lock(&task_inner.provide);
                    let was_connected = view.phase == "connected";
                    view.phase = "idle".to_string();
                    view.notice = None;
                    was_connected
                };
                task_inner.publish_provide();
                task_inner.push_log(
                    "连接",
                    if was_connected {
                        "已断开"
                    } else {
                        "已取消"
                    },
                    false,
                );
            }
            Err(err) => {
                let kind = notices::classify(&err);
                let text = notices::provide_text(kind, &err);
                {
                    let mut view = lock(&task_inner.provide);
                    view.phase = "idle".to_string();
                    view.notice = Some(text.clone());
                }
                task_inner.publish_provide();
                task_inner.push_log("连接", text, true);
            }
        }
        let _ = finished_tx.send(true);
        *lock(&task_inner.provide_job) = None;
    });
    Ok(())
}

pub async fn stop_provide(inner: &Inner) {
    let job = lock(&inner.provide_job).take();
    if let Some(job) = job {
        let _ = job.shutdown.send(true);
        wait_finished(job.finished).await;
    }
}

pub fn signal_jobs(inner: &Inner) {
    if let Some(job) = lock(&inner.display_job).as_ref() {
        let _ = job.shutdown.send(true);
    }
    if let Some(job) = lock(&inner.provide_job).as_ref() {
        let _ = job.shutdown.send(true);
    }
}

fn apply_server(inner: &Inner, event: ServerEvent) {
    match event {
        ServerEvent::Listening {
            bound,
            fingerprint,
            tcp,
            udp,
        } => {
            let mut view = lock(&inner.display);
            view.phase = "listening".to_string();
            view.port = bound.port();
            view.tcp = tcp;
            view.udp = udp;
            view.fingerprint = fingerprint;
            view.notice = None;
            view.notice_kind = None;
            view.peer = None;
            view.letters.clear();
            view.volumes.clear();
            drop(view);
            inner.publish_display();
        }
        ServerEvent::Rejected(message) => {
            let kind = notices::classify(&message);
            let text = notices::display_text(kind, &message);
            {
                let mut view = lock(&inner.display);
                view.notice = Some(text.clone());
                view.notice_kind = Some(kind.as_str().into());
            }
            inner.publish_display();
            let source = if kind == NoticeKind::Udp {
                "监听"
            } else {
                "连接"
            };
            inner.push_log(source, text, true);
        }
        ServerEvent::Mounted {
            letters,
            volumes,
            read_only,
            peer,
            transport,
        } => {
            let mut view = lock(&inner.display);
            view.phase = "mounted".to_string();
            view.read_only = read_only;
            view.peer = Some(peer.clone());
            view.transport = Some(transport);
            view.letters = letters.iter().map(|letter| format!("{letter}:")).collect();
            view.volumes = volumes
                .into_iter()
                .map(|volume| MountedRow {
                    remote_letter: volume.remote_letter.to_ascii_uppercase().to_string(),
                    label: volume.label,
                    fs_type: volume.fs_type,
                    kind: kind_zh_str(&volume.kind).to_string(),
                    read_only: volume.read_only,
                })
                .collect();
            view.notice = None;
            view.notice_kind = None;
            let shown = view.letters.join("、");
            drop(view);
            inner.publish_display();
            inner.push_log("挂载", format!("已挂载 {shown}"), false);
            inner.push_log("连接", format!("对方 {peer}"), false);
        }
        ServerEvent::Stopped { reason, leftover } => {
            let (notice, kind) = if !leftover.is_empty() {
                (
                    Some(notices::display_text(NoticeKind::Leftover, "")),
                    Some(NoticeKind::Leftover.as_str().to_string()),
                )
            } else if matches!(reason, diskmap_server::StopReason::PeerDisconnected) {
                (
                    Some(notices::display_text(NoticeKind::Peer, "")),
                    Some(NoticeKind::Peer.as_str().to_string()),
                )
            } else {
                (None, None)
            };
            {
                let mut view = lock(&inner.display);
                view.phase = "idle".to_string();
                view.peer = None;
                view.transport = None;
                view.letters.clear();
                view.volumes.clear();
                view.fingerprint = None;
                view.notice = notice.clone();
                view.notice_kind = kind;
            }
            inner.publish_display();
            if let Some(notice) = notice {
                let source = if leftover.is_empty() {
                    "连接"
                } else {
                    "挂载"
                };
                inner.push_log(source, notice, true);
            } else {
                inner.push_log("监听", "已停止", false);
            }
        }
        ServerEvent::Failed(message) => {
            let kind = notices::classify(&message);
            if kind == NoticeKind::Winfsp {
                inner.winfsp_blocked.store(true, Ordering::Relaxed);
            }
            let text = notices::display_text(kind, &message);
            {
                let mut view = lock(&inner.display);
                view.phase = "idle".to_string();
                view.peer = None;
                view.transport = None;
                view.letters.clear();
                view.volumes.clear();
                view.fingerprint = None;
                view.notice = Some(text.clone());
                view.notice_kind = Some(kind.as_str().into());
            }
            inner.publish_display();
            let source = match kind {
                NoticeKind::Letter | NoticeKind::Winfsp | NoticeKind::Leftover => "挂载",
                NoticeKind::Token | NoticeKind::Fingerprint | NoticeKind::Peer => "连接",
                _ => "监听",
            };
            inner.push_log(source, text, true);
        }
    }
}

async fn wait_finished(mut finished: watch::Receiver<bool>) {
    if *finished.borrow() {
        return;
    }
    let _ = tokio::time::timeout(Duration::from_secs(20), finished.wait_for(|done| *done)).await;
}

pub fn token_error(token: &str) -> Option<String> {
    if token.is_empty() || token.len() > 256 || token.chars().any(|ch| ch == '\0') {
        Some("共享密钥需要 1–256 字节，不能包含空字符。".into())
    } else {
        None
    }
}

fn listen_mode(text: &str) -> Result<ListenMode, String> {
    match text {
        "tcp" => Ok(ListenMode::Tcp),
        "quic" => Ok(ListenMode::Quic),
        "both" => Ok(ListenMode::Both),
        _ => Err("协议只能是 TCP 和 QUIC、仅 TCP，或仅 QUIC。".into()),
    }
}

fn mount_mode(text: &str) -> Result<MountMode, String> {
    match text {
        "tree" => Ok(MountMode::Tree),
        "per-volume" => Ok(MountMode::PerVolume),
        _ => Err("挂载方式不正确。".into()),
    }
}

fn drive_letter(text: &str) -> Result<Option<char>, String> {
    let text = text.trim();
    if text.is_empty() || text == "自动" {
        return Ok(None);
    }
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(letter), None) if letter.is_ascii_alphabetic() => {
            Ok(Some(letter.to_ascii_uppercase()))
        }
        _ => Err("盘符要是 A–Z，或自动。".into()),
    }
}

fn kind_zh(kind: VolumeKind) -> &'static str {
    match kind {
        VolumeKind::Fixed => "固定",
        VolumeKind::Removable => "可移动",
        VolumeKind::Cdrom => "光驱",
        VolumeKind::Ram => "内存盘",
        VolumeKind::Unknown => "其他",
    }
}

fn kind_zh_str(kind: &str) -> &'static str {
    match kind {
        "fixed" => "固定",
        "removable" => "可移动",
        "cdrom" => "光驱",
        "ramdisk" => "内存盘",
        _ => "其他",
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|err| err.into_inner())
}
