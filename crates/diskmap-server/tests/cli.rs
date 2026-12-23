//! Process-level checks that do not mount a drive.
//!
//! A wrong token must be rejected without mounting. When WinFsp is not
//! installed, a correct token must make the server exit with a clear error
//! instead of panicking or leaving a drive letter behind.

use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use diskmap_client::{connect_and_serve, Limits, Store, Transport, Volume};
use diskmap_protocol::VolumeKind;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command as TokioCommand;
use tokio::sync::{oneshot, watch};

fn winfsp_present() -> bool {
    let keys = [r"HKLM\SOFTWARE\WOW6432Node\WinFsp", r"HKLM\SOFTWARE\WinFsp"];
    let quiet = || {
        let mut command = Command::new("cmd");
        command
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        command
    };
    if keys.iter().any(|key| {
        quiet()
            .args(["/C", "reg", "query", key])
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }) {
        return true;
    }
    quiet()
        .args(["/C", "where", "winfsp-x64.dll"])
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

struct TempVolume {
    root: PathBuf,
}

impl TempVolume {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("diskmap-cli-{nonce}"));
        fs::create_dir_all(root.join("docs")).unwrap();
        fs::write(root.join("docs").join("hello.txt"), b"hello from A").unwrap();
        Self { root }
    }
}

impl Drop for TempVolume {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct ServerProc {
    child: tokio::process::Child,
    output: Arc<std::sync::Mutex<String>>,
}

impl ServerProc {
    async fn spawn(token: &str) -> (Self, SocketAddr) {
        Self::spawn_args(token, &[]).await
    }

    async fn spawn_args(token: &str, extra: &[&str]) -> (Self, SocketAddr) {
        let bin = env!("CARGO_BIN_EXE_diskmap-server");
        let mut args = vec!["--bind", "127.0.0.1:0", "--token", token, "--letter", "Z"];
        args.extend_from_slice(extra);
        let mut child = TokioCommand::new(bin)
            .args(args)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let output = Arc::new(std::sync::Mutex::new(String::new()));
        let (addr_tx, addr_rx) = oneshot::channel();
        let logged = Arc::clone(&output);
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            let mut addr_tx = Some(addr_tx);
            while let Ok(Some(line)) = lines.next_line().await {
                if let Some(addr) = line.strip_prefix("diskmap-server listening on ") {
                    if let Some(tx) = addr_tx.take() {
                        let _ = tx.send(addr.trim().to_string());
                    }
                }
                logged.lock().unwrap().push_str(&line);
                logged.lock().unwrap().push('\n');
            }
        });
        let logged = Arc::clone(&output);
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                logged.lock().unwrap().push_str(&line);
                logged.lock().unwrap().push('\n');
            }
        });
        let addr = tokio::time::timeout(Duration::from_secs(10), addr_rx)
            .await
            .expect("server did not print a listen address")
            .unwrap()
            .parse()
            .unwrap();
        (Self { child, output }, addr)
    }

    fn text(&self) -> String {
        self.output.lock().unwrap().clone()
    }
}

fn test_store(root: PathBuf) -> Arc<Store> {
    Arc::new(Store::with_volumes(
        Limits::relaxed_for_tests(),
        vec![Volume {
            id: "s00aa".into(),
            letter: 'T',
            label: "Temp".into(),
            fs_type: "NTFS".into(),
            total_bytes: 1 << 20,
            free_bytes: 1 << 19,
            kind: VolumeKind::Fixed,
            root,
            read_only: false,
        }],
    ))
}

#[tokio::test]
async fn wrong_token_does_not_mount() {
    let temp = TempVolume::new();
    let (mut server, addr) = ServerProc::spawn("correct-token").await;
    let (_tx, rx) = watch::channel(false);
    let err = connect_and_serve(
        addr,
        Transport::Tcp,
        "wrong-token".into(),
        test_store(temp.root.clone()),
        rx,
    )
    .await
    .unwrap_err();
    assert!(err.contains("token") || err.contains("密钥"), "{err}");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        server.child.try_wait().unwrap().is_none(),
        "a bad token must leave the server listening"
    );
    let text = server.text();
    assert!(
        !text.to_lowercase().contains("mounted a disks"),
        "wrong token must not mount:\n{text}"
    );
    let _ = server.child.kill().await;
}

#[tokio::test]
async fn wrong_token_over_quic_does_not_mount() {
    let temp = TempVolume::new();
    let (mut server, addr) = ServerProc::spawn("correct-token").await;
    let text = server.text();
    assert!(
        text.contains("QUIC certificate SHA-256: "),
        "server should print the generated certificate:\n{text}"
    );
    let (_tx, rx) = watch::channel(false);
    let err = connect_and_serve(
        addr,
        Transport::Quic { cert_hash: None },
        "wrong-token".into(),
        test_store(temp.root.clone()),
        rx,
    )
    .await
    .unwrap_err();
    assert!(err.contains("token") || err.contains("密钥"), "{err}");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        server.child.try_wait().unwrap().is_none(),
        "a bad token must leave the server listening"
    );
    let text = server.text();
    assert!(
        !text.to_lowercase().contains("mounted a disks"),
        "wrong token must not mount:\n{text}"
    );
    let _ = server.child.kill().await;
}

async fn wait_for_output(server: &ServerProc, needle: &str) -> String {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        let text = server.text();
        if text.contains(needle) {
            return text;
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("output never contained {needle:?}:\n{text}");
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn tcp_only_does_not_bind_udp() {
    let (mut server, addr) = ServerProc::spawn_args("correct-token", &["--listen", "tcp"]).await;
    let udp = std::net::UdpSocket::bind(addr);
    assert!(
        udp.is_ok(),
        "tcp-only must leave the UDP port free: {udp:?}"
    );
    drop(udp);
    let text = wait_for_output(&server, "Allow inbound TCP ").await;
    assert!(
        !text.contains("QUIC certificate SHA-256:"),
        "tcp-only must not generate a certificate:\n{text}"
    );
    let _ = server.child.kill().await;
}

#[tokio::test]
async fn quic_only_does_not_bind_tcp() {
    let temp = TempVolume::new();
    let (mut server, addr) = ServerProc::spawn_args("correct-token", &["--listen", "quic"]).await;
    let text = wait_for_output(&server, "Allow inbound UDP ").await;
    assert!(
        text.contains("QUIC certificate SHA-256: "),
        "quic-only should print the generated certificate:\n{text}"
    );
    let (_tx, rx) = watch::channel(false);
    let err = connect_and_serve(
        addr,
        Transport::Quic { cert_hash: None },
        "wrong-token".into(),
        test_store(temp.root.clone()),
        rx,
    )
    .await
    .unwrap_err();
    assert!(
        err.contains("token") || err.contains("密钥"),
        "{err}\nserver alive={:?}\n{}",
        server.child.try_wait().unwrap(),
        server.text()
    );
    let tcp = std::net::TcpListener::bind(addr);
    assert!(
        tcp.is_ok(),
        "quic-only must leave the TCP port free: {tcp:?}"
    );
    drop(tcp);
    assert!(
        server.child.try_wait().unwrap().is_none(),
        "a bad token must leave the server listening"
    );
    let _ = server.child.kill().await;
}

#[tokio::test]
async fn missing_winfsp_is_a_clean_error() {
    if winfsp_present() {
        return;
    }
    let temp = TempVolume::new();
    let (mut server, addr) = ServerProc::spawn("correct-token").await;
    let (_tx, rx) = watch::channel(false);
    let client = tokio::spawn(async move {
        connect_and_serve(
            addr,
            Transport::Tcp,
            "correct-token".into(),
            test_store(temp.root.clone()),
            rx,
        )
        .await
    });
    let status = tokio::time::timeout(Duration::from_secs(20), server.child.wait())
        .await
        .expect("diskmap-server did not exit")
        .unwrap();
    client.abort();
    assert!(!status.success());
    let text = server.text();
    assert!(
        text.contains("WinFsp"),
        "expected a WinFsp install error, got:\n{text}"
    );
    assert!(
        !text.contains("Mounted YonderDisk"),
        "missing WinFsp must not report a mount:\n{text}"
    );
}
