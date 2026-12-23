//! Outbound session to `diskmap-server`. The client sends `hello` with the
//! token. Later calls run on the blocking pool so disk I/O does not stall the
//! socket task.
//!
//! `--transport tcp` is a TCP socket. `--transport quic` is one QUIC
//! bidirectional stream. Both carry the same frames.

use std::io;
use std::net::SocketAddr;
use std::sync::atomic::AtomicU64;
use std::sync::Arc;
use std::time::Duration;

use diskmap_protocol::{
    decode_request_frame, decode_response_frame, encode_request_frame, encode_response_frame,
    Request, ResponseBody, StatusCode, MAX_PAYLOAD, PROTOCOL_VERSION,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{watch, Mutex, Semaphore};
use tokio::task::JoinSet;

use crate::quic::{self, QuicKeep};
use crate::Store;

type ByteRead = Box<dyn AsyncRead + Unpin + Send>;
type ByteWrite = Box<dyn AsyncWrite + Unpin + Send>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    Tcp,
    Quic { cert_hash: Option<[u8; 32]> },
}

impl Transport {
    pub fn name(self) -> &'static str {
        match self {
            Self::Tcp => "tcp",
            Self::Quic { .. } => "quic",
        }
    }
}

struct Link {
    read: ByteRead,
    write: ByteWrite,
    keep: Option<QuicKeep>,
    fingerprint: Option<[u8; 32]>,
}

/// Connect to a listening `diskmap-server` and serve local disks until the
/// peer closes the connection or `shutdown` is set.
pub async fn connect_and_serve(
    addr: SocketAddr,
    transport: Transport,
    token: String,
    store: Arc<Store>,
    shutdown: watch::Receiver<bool>,
) -> Result<(), String> {
    connect_and_serve_notifying(addr, transport, token, store, shutdown, None).await
}

/// `ready` is signaled once `hello` succeeds and the disks are being served.
/// The returned future still runs until the peer hangs up or `shutdown` is set.
pub async fn connect_and_serve_notifying(
    addr: SocketAddr,
    transport: Transport,
    token: String,
    store: Arc<Store>,
    mut shutdown: watch::Receiver<bool>,
    ready: Option<tokio::sync::oneshot::Sender<()>>,
) -> Result<(), String> {
    let link = match transport {
        Transport::Tcp => open_tcp(addr).await?,
        Transport::Quic { cert_hash } => {
            let quic = quic::connect(addr, cert_hash).await?;
            let hex = quic::format_fingerprint(&quic.fingerprint);
            println!("QUIC peer certificate SHA-256: {hex}");
            if cert_hash.is_none() {
                println!(
                    "Certificate is not pinned. Pass --cert-hash {hex} to require this certificate."
                );
            }
            Link {
                read: quic.read,
                write: quic.write,
                keep: Some(quic.keep),
                fingerprint: Some(quic.fingerprint),
            }
        }
    };
    let mut read = link.read;
    let write = Arc::new(Mutex::new(link.write));
    let _keep = link.keep;
    let _fingerprint = link.fingerprint;
    let ack = store.hello_ack();
    let hello = Request::Hello {
        version: PROTOCOL_VERSION,
        token,
        flags: ack.flags,
        chunk_size: ack.chunk_size,
        max_file_bytes: ack.max_file_bytes,
        max_session_bytes: ack.max_session_bytes,
    };
    let frame = encode_request_frame(1, &hello).map_err(|err| err.to_string())?;
    {
        let mut guard = write.lock().await;
        guard
            .write_all(&frame)
            .await
            .map_err(|err| format!("failed to send hello: {err}"))?;
        guard
            .flush()
            .await
            .map_err(|err| format!("failed to send hello: {err}"))?;
    }
    let response = read_frame(&mut *read)
        .await
        .map_err(|err| format!("diskmap-server closed before hello completed: {err}"))?;
    let decoded = decode_response_frame(&response).map_err(|err| err.to_string())?;
    if decoded.status != StatusCode::Ok {
        return Err(match decoded.status {
            StatusCode::BadToken => "共享密钥错误 / diskmap-server rejected the token.".to_string(),
            StatusCode::BadVersion => "protocol version mismatch.".to_string(),
            other => format!("hello failed: {other}"),
        });
    }
    tracing::info!(%addr, transport = transport.name(), "hello ok");
    if let Some(ready) = ready {
        let _ = ready.send(());
    }

    let conn = store.alloc_conn();
    let _guard = ConnGuard {
        store: Arc::clone(&store),
        conn,
    };
    let traffic = Arc::new(AtomicU64::new(0));
    let stop = serve_requests(&mut *read, write, store, &mut shutdown, conn, traffic).await;
    match stop {
        Stop::Shutdown => Ok(()),
        Stop::Disconnected => Err("diskmap-server closed the connection.".into()),
    }
}

enum Stop {
    Shutdown,
    Disconnected,
}

async fn open_tcp(addr: SocketAddr) -> Result<Link, String> {
    let socket = TcpStream::connect(addr).await.map_err(|err| {
        format!(
            "failed to connect to {addr}: {err}\n\
             Check that diskmap-server is running and inbound TCP {} is allowed on that machine.",
            addr.port()
        )
    })?;
    let _ = socket.set_nodelay(true);
    let (read, write) = socket.into_split();
    Ok(Link {
        read: Box::new(read),
        write: Box::new(write),
        keep: None,
        fingerprint: None,
    })
}

async fn serve_requests(
    read: &mut (dyn AsyncRead + Unpin + Send),
    write: Arc<Mutex<ByteWrite>>,
    store: Arc<Store>,
    shutdown: &mut watch::Receiver<bool>,
    conn: u64,
    traffic: Arc<AtomicU64>,
) -> Stop {
    let sem = Arc::new(Semaphore::new(32));
    let mut tasks = JoinSet::new();
    let stop = loop {
        tokio::select! {
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break Stop::Shutdown;
                }
            }
            frame = read_frame(read) => {
                let frame = match frame {
                    Ok(frame) => frame,
                    Err(err) => {
                        tracing::info!(error = %err, "connection closed");
                        break Stop::Disconnected;
                    }
                };
                let permit = tokio::select! {
                    changed = shutdown.changed() => {
                        if changed.is_err() || *shutdown.borrow() {
                            break Stop::Shutdown;
                        }
                        continue;
                    }
                    permit = Arc::clone(&sem).acquire_owned() => {
                        match permit {
                            Ok(permit) => permit,
                            Err(_) => break Stop::Disconnected,
                        }
                    }
                };
                let write = Arc::clone(&write);
                let store = Arc::clone(&store);
                let traffic = Arc::clone(&traffic);
                tasks.spawn(async move {
                    let _permit = permit;
                    dispatch_frame(store, conn, traffic, write, frame).await;
                });
            }
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(30), async {
        while tasks.join_next().await.is_some() {}
    })
    .await;
    stop
}

async fn dispatch_frame(
    store: Arc<Store>,
    conn: u64,
    traffic: Arc<AtomicU64>,
    write: Arc<Mutex<ByteWrite>>,
    frame: Vec<u8>,
) {
    let (id, req) = match decode_request_frame(&frame) {
        Ok(decoded) => decoded,
        Err(err) => {
            tracing::warn!(error = %err, "dropping malformed frame");
            return;
        }
    };
    let op = req.opcode();
    match &req {
        Request::Read {
            path, offset, len, ..
        } => {
            tracing::debug!(%path, offset, len, "read");
        }
        Request::Write {
            path, offset, data, ..
        } => {
            tracing::debug!(%path, offset, len = data.len(), "write");
        }
        Request::Hello { .. } => {
            let _ = send(&write, id, op, StatusCode::BadVersion, &ResponseBody::Empty).await;
            return;
        }
        other => tracing::debug!(op = other.name(), "op"),
    }
    let result = tokio::task::spawn_blocking(move || store.handle(conn, &traffic, req)).await;
    let result = match result {
        Ok(result) => result,
        Err(err) => {
            tracing::error!(error = %err, "request task failed");
            Err(StatusCode::Io)
        }
    };
    match result {
        Ok(body) => {
            let _ = send(&write, id, op, StatusCode::Ok, &body).await;
        }
        Err(status) => {
            let _ = send(&write, id, op, status, &ResponseBody::Empty).await;
        }
    }
}

async fn send(
    write: &Mutex<ByteWrite>,
    id: u32,
    op: u16,
    status: StatusCode,
    body: &ResponseBody,
) -> io::Result<()> {
    let frame = encode_response_frame(id, op, status, body)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err.to_string()))?;
    let mut guard = write.lock().await;
    guard.write_all(&frame).await?;
    guard.flush().await?;
    Ok(())
}

async fn read_frame(read: &mut (dyn AsyncRead + Unpin + Send)) -> io::Result<Vec<u8>> {
    let mut len_buf = [0u8; 4];
    read.read_exact(&mut len_buf).await?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if !(8..=MAX_PAYLOAD).contains(&len) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "bad frame length",
        ));
    }
    let mut buf = vec![0u8; 4 + len];
    buf[..4].copy_from_slice(&len_buf);
    read.read_exact(&mut buf[4..]).await?;
    Ok(buf)
}

struct ConnGuard {
    store: Arc<Store>,
    conn: u64,
}

impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.store.drop_conn(self.conn);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use diskmap_protocol::{
        decode_request_frame, encode_request_frame, encode_response_frame, HelloAck, Request,
        ResponseBody, StatusCode, VolumeKind, OPCODE_HELLO, OPCODE_READ, PROTOCOL_VERSION,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::{Limits, Store, Volume};

    fn temp_store(root: std::path::PathBuf) -> Arc<Store> {
        Arc::new(Store::with_volumes(
            Limits::relaxed_for_tests(),
            vec![Volume {
                id: "vol1".into(),
                letter: 'T',
                label: "t".into(),
                fs_type: "NTFS".into(),
                total_bytes: 100,
                free_bytes: 50,
                kind: VolumeKind::Fixed,
                root,
                read_only: false,
            }],
        ))
    }

    #[tokio::test]
    async fn wrong_token_is_rejected_by_the_listener() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let frame = read_frame_test(&mut socket).await.unwrap();
            let (_id, req) = decode_request_frame(&frame).unwrap();
            let Request::Hello { token, .. } = req else {
                panic!("expected hello");
            };
            assert_eq!(token, "nope");
            let response =
                encode_response_frame(1, OPCODE_HELLO, StatusCode::BadToken, &ResponseBody::Empty)
                    .unwrap();
            socket.write_all(&response).await.unwrap();
        });

        let root = std::env::temp_dir().join(format!(
            "diskmap-net-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let (_tx, rx) = watch::channel(false);
        let err = connect_and_serve(
            addr,
            Transport::Tcp,
            "nope".into(),
            temp_store(root.clone()),
            rx,
        )
        .await
        .unwrap_err();
        assert!(err.contains("token") || err.contains("密钥"), "{err}");
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn connected_client_serves_a_read() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("diskmap-net-{nonce}"));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("hi.txt"), b"pong").unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let fake = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let hello = read_frame_test(&mut socket).await.unwrap();
            let (id, req) = decode_request_frame(&hello).unwrap();
            let Request::Hello { token, .. } = &req else {
                panic!("expected hello");
            };
            assert_eq!(token, "correct-token");
            let ack = encode_response_frame(
                id,
                OPCODE_HELLO,
                StatusCode::Ok,
                &ResponseBody::Hello(HelloAck {
                    version: PROTOCOL_VERSION,
                    flags: 0,
                    chunk_size: 1024 * 1024,
                    max_file_bytes: 8,
                    max_session_bytes: 8,
                }),
            )
            .unwrap();
            socket.write_all(&ack).await.unwrap();
            let read = encode_request_frame(
                9,
                &Request::Read {
                    volume_id: "vol1".into(),
                    path: "hi.txt".into(),
                    offset: 0,
                    len: 4,
                },
            )
            .unwrap();
            socket.write_all(&read).await.unwrap();
            let response = read_frame_test(&mut socket).await.unwrap();
            let decoded = diskmap_protocol::decode_response_frame(&response).unwrap();
            assert_eq!(decoded.status, StatusCode::Ok);
            assert_eq!(decoded.op, OPCODE_READ);
            assert_eq!(decoded.body, ResponseBody::Data(b"pong".to_vec()));
        });

        let (_tx, rx) = watch::channel(false);
        let client = tokio::spawn(async move {
            connect_and_serve(
                addr,
                Transport::Tcp,
                "correct-token".into(),
                temp_store(root.clone()),
                rx,
            )
            .await
        });
        fake.await.unwrap();
        client.abort();
        let _ = fs::remove_dir_all(std::env::temp_dir().join(format!("diskmap-net-{nonce}")));
    }

    async fn read_frame_test(socket: &mut tokio::net::TcpStream) -> io::Result<Vec<u8>> {
        let mut len_buf = [0u8; 4];
        socket.read_exact(&mut len_buf).await?;
        let len = u32::from_le_bytes(len_buf) as usize;
        let mut buf = vec![0u8; 4 + len];
        buf[..4].copy_from_slice(&len_buf);
        socket.read_exact(&mut buf[4..]).await?;
        Ok(buf)
    }

    #[test]
    fn opcode_constant_matches_hello() {
        assert_eq!(OPCODE_HELLO, 1);
    }
}
