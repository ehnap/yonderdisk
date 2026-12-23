//! RPC session after `diskmap-client` connects. WinFsp threads wait on a std
//! channel; the Tokio runtime performs the RPC. This never calls `Handle::block_on`.
//!
//! The byte stream is TCP or one QUIC stream. Framing does not change.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use diskmap_protocol::{
    decode_request_frame, decode_response_frame, encode_request_frame, encode_response_frame,
    token_eq, HelloAck, Request, ResponseBody, StatusCode, VolumeDesc, CAP_WRITE, MAX_CHUNK,
    MIN_CHUNK, OPCODE_HELLO, PROTOCOL_VERSION,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::runtime::Handle;
use tokio::sync::{oneshot, Mutex, Notify};
use tokio::time::timeout;

use crate::quic::SessionGuard;

type ByteRead = Box<dyn AsyncRead + Unpin + Send>;
type ByteWrite = Box<dyn AsyncWrite + Unpin + Send>;

#[derive(Debug)]
pub enum RpcError {
    Status(StatusCode),
    Disconnected,
    Timeout,
    Proto(String),
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Status(status) => write!(f, "{status}"),
            Self::Disconnected => write!(f, "peer disconnected"),
            Self::Timeout => write!(f, "timed out"),
            Self::Proto(msg) => write!(f, "{msg}"),
        }
    }
}

struct Inner {
    writer: Mutex<ByteWrite>,
    _session: Option<SessionGuard>,
    pending: Mutex<HashMap<u32, oneshot::Sender<Result<ResponseBody, RpcError>>>>,
    next: AtomicU32,
    timeout: Duration,
    chunk: AtomicU32,
    max_file: AtomicU64,
    remote_read_only: AtomicBool,
    dead: AtomicBool,
    notify: Notify,
    handle: Handle,
}

#[derive(Clone)]
pub struct RpcClient {
    inner: Arc<Inner>,
}

impl RpcClient {
    /// Read the client's `hello`, check the token, then serve file RPCs.
    /// A rejected hello closes only this connection. The caller can accept again.
    /// `session` keeps a QUIC connection open; TCP passes `None`.
    pub async fn handshake(
        read: ByteRead,
        write: ByteWrite,
        session: Option<SessionGuard>,
        peer: Option<SocketAddr>,
        token: &str,
        rpc_timeout: Duration,
    ) -> Result<Self, String> {
        // Dropping this on an error keeps a QUIC connection up long enough for
        // the rejection frame to be read. Closing immediately can discard it.
        let mut socket = HelloSocket::new(read, write, session);
        let frame = read_frame(socket.read())
            .await
            .map_err(|err| format!("client closed before hello: {err}"))?;
        let (id, req) = decode_request_frame(&frame).map_err(|err| {
            format!("malformed hello from {peer:?}: {err}. The drives were not mounted.")
        })?;
        let Request::Hello {
            version,
            token: presented,
            flags,
            chunk_size,
            max_file_bytes,
            max_session_bytes,
        } = req
        else {
            let _ = write_response(
                socket.write(),
                id,
                0,
                StatusCode::BadVersion,
                &ResponseBody::Empty,
            )
            .await;
            return Err(
                "first message was not hello. The drives were not mounted. Still listening.".into(),
            );
        };
        if version != PROTOCOL_VERSION || !token_eq(&presented, token) {
            let status = if version != PROTOCOL_VERSION {
                StatusCode::BadVersion
            } else {
                StatusCode::BadToken
            };
            let _ = write_response(
                socket.write(),
                id,
                OPCODE_HELLO,
                status,
                &ResponseBody::Empty,
            )
            .await;
            return Err(match status {
                StatusCode::BadToken => {
                    "共享密钥错误 / shared token was rejected. The drives were not mounted. Still listening."
                        .into()
                }
                _ => "protocol version mismatch. The drives were not mounted. Still listening."
                    .into(),
            });
        }
        if !(MIN_CHUNK..=MAX_CHUNK).contains(&chunk_size)
            || max_file_bytes == 0
            || max_session_bytes == 0
        {
            let _ = write_response(
                socket.write(),
                id,
                OPCODE_HELLO,
                StatusCode::Unsupported,
                &ResponseBody::Empty,
            )
            .await;
            return Err(
                "client advertised invalid transfer limits. The drives were not mounted. Still listening."
                    .into(),
            );
        }
        let ack = HelloAck {
            version: PROTOCOL_VERSION,
            flags,
            chunk_size,
            max_file_bytes,
            max_session_bytes,
        };
        write_response(
            socket.write(),
            id,
            OPCODE_HELLO,
            StatusCode::Ok,
            &ResponseBody::Hello(ack),
        )
        .await
        .map_err(|err| format!("failed to accept hello: {err}"))?;

        let (read, write, session) = socket.into_parts();
        let inner = Arc::new(Inner {
            writer: Mutex::new(write),
            _session: session,
            pending: Mutex::new(HashMap::new()),
            next: AtomicU32::new(1),
            timeout: rpc_timeout,
            chunk: AtomicU32::new(chunk_size),
            max_file: AtomicU64::new(max_file_bytes),
            remote_read_only: AtomicBool::new(flags & CAP_WRITE == 0),
            dead: AtomicBool::new(false),
            notify: Notify::new(),
            handle: Handle::current(),
        });
        let reader = Arc::clone(&inner);
        tokio::spawn(async move { reader_loop(read, reader).await });
        tracing::info!(
            ?peer,
            chunk = chunk_size,
            read_only = flags & CAP_WRITE == 0,
            max_file = max_file_bytes,
            "hello ok"
        );
        Ok(Self { inner })
    }

    pub fn chunk_size(&self) -> u32 {
        self.inner.chunk.load(Ordering::Relaxed)
    }

    pub fn max_file_bytes(&self) -> u64 {
        self.inner.max_file.load(Ordering::Relaxed)
    }

    pub fn remote_read_only(&self) -> bool {
        self.inner.remote_read_only.load(Ordering::Relaxed)
    }

    pub async fn list_volumes(&self) -> Result<Vec<VolumeDesc>, RpcError> {
        match self.call(Request::ListVolumes).await? {
            ResponseBody::Volumes(volumes) => Ok(volumes),
            _ => Err(RpcError::Proto("list_volumes response was empty".into())),
        }
    }

    pub async fn until_dead(&self) {
        loop {
            if self.inner.dead.load(Ordering::SeqCst) {
                return;
            }
            self.inner.notify.notified().await;
        }
    }

    pub async fn call(&self, req: Request) -> Result<ResponseBody, RpcError> {
        if self.inner.dead.load(Ordering::SeqCst) {
            return Err(RpcError::Disconnected);
        }
        match &req {
            Request::Read {
                path, offset, len, ..
            } => {
                tracing::debug!(%path, offset, len, "rpc read");
            }
            Request::Write {
                path, offset, data, ..
            } => {
                tracing::debug!(%path, offset, len = data.len(), "rpc write");
            }
            Request::Hello { .. } => tracing::debug!("rpc hello"),
            other => tracing::debug!(op = other.name(), "rpc"),
        }
        let id = self.inner.next.fetch_add(1, Ordering::Relaxed);
        let frame =
            encode_request_frame(id, &req).map_err(|err| RpcError::Proto(err.to_string()))?;
        let (tx, rx) = oneshot::channel();
        self.inner.pending.lock().await.insert(id, tx);
        {
            let mut writer = self.inner.writer.lock().await;
            if let Err(err) = writer.write_all(&frame).await {
                self.inner.pending.lock().await.remove(&id);
                self.mark_dead().await;
                return Err(RpcError::Proto(format!("write failed: {err}")));
            }
            if let Err(err) = writer.flush().await {
                self.inner.pending.lock().await.remove(&id);
                self.mark_dead().await;
                return Err(RpcError::Proto(format!("flush failed: {err}")));
            }
        }
        match timeout(self.inner.timeout, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => {
                self.mark_dead().await;
                Err(RpcError::Disconnected)
            }
            Err(_) => {
                self.inner.pending.lock().await.remove(&id);
                Err(RpcError::Timeout)
            }
        }
    }

    /// Called from WinFsp dispatcher threads. The future runs on the Tokio
    /// runtime; this thread only waits.
    pub fn call_blocking(&self, req: Request) -> Result<ResponseBody, RpcError> {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let client = self.clone();
        self.inner.handle.spawn(async move {
            let result = client.call(req).await;
            let _ = tx.send(result);
        });
        match rx.recv_timeout(self.inner.timeout + Duration::from_secs(5)) {
            Ok(result) => result,
            Err(_) => Err(RpcError::Timeout),
        }
    }

    async fn mark_dead(&self) {
        if self.inner.dead.swap(true, Ordering::SeqCst) {
            return;
        }
        let waiters = std::mem::take(&mut *self.inner.pending.lock().await);
        for (_, tx) in waiters {
            let _ = tx.send(Err(RpcError::Disconnected));
        }
        self.inner.notify.notify_waiters();
    }
}

async fn reader_loop(mut read: ByteRead, inner: Arc<Inner>) {
    let client = RpcClient { inner };
    loop {
        match read_frame(&mut *read).await {
            Ok(frame) => match decode_response_frame(&frame) {
                Ok(response) => {
                    let sender = client.inner.pending.lock().await.remove(&response.id);
                    if let Some(sender) = sender {
                        let result = if response.status == StatusCode::Ok {
                            Ok(response.body)
                        } else {
                            Err(RpcError::Status(response.status))
                        };
                        let _ = sender.send(result);
                    }
                }
                Err(err) => {
                    tracing::error!(error = %err, "peer sent a malformed frame; disconnecting");
                    client.mark_dead().await;
                    break;
                }
            },
            Err(err) => {
                tracing::info!(error = %err, "connection closed by peer");
                client.mark_dead().await;
                break;
            }
        }
    }
}

/// Owns the socket until hello succeeds. On drop, a QUIC rejection stays
/// readable until the client goes away or two seconds pass.
struct HelloSocket {
    read: Option<ByteRead>,
    write: Option<ByteWrite>,
    session: Option<SessionGuard>,
}

impl HelloSocket {
    fn new(read: ByteRead, write: ByteWrite, session: Option<SessionGuard>) -> Self {
        Self {
            read: Some(read),
            write: Some(write),
            session,
        }
    }

    fn read(&mut self) -> &mut (dyn AsyncRead + Unpin + Send) {
        &mut **self.read.as_mut().expect("hello read half")
    }

    fn write(&mut self) -> &mut (dyn AsyncWrite + Unpin + Send) {
        &mut **self.write.as_mut().expect("hello write half")
    }

    fn into_parts(mut self) -> (ByteRead, ByteWrite, Option<SessionGuard>) {
        (
            self.read.take().expect("hello read half"),
            self.write.take().expect("hello write half"),
            self.session.take(),
        )
    }
}

impl Drop for HelloSocket {
    fn drop(&mut self) {
        let read = self.read.take();
        let write = self.write.take();
        let session = self.session.take();
        if read.is_none() && write.is_none() && session.is_none() {
            return;
        }
        tokio::spawn(async move {
            drop(write);
            drop(read);
            if let Some(session) = session {
                let _ = tokio::time::timeout(Duration::from_secs(2), session.closed()).await;
            }
        });
    }
}

async fn write_response(
    write: &mut (dyn AsyncWrite + Unpin + Send),
    id: u32,
    op: u16,
    status: StatusCode,
    body: &ResponseBody,
) -> std::io::Result<()> {
    let frame = encode_response_frame(id, op, status, body)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err.to_string()))?;
    write.write_all(&frame).await?;
    write.flush().await?;
    Ok(())
}

async fn read_frame(read: &mut (dyn AsyncRead + Unpin + Send)) -> std::io::Result<Vec<u8>> {
    let mut len_buf = [0u8; 4];
    read.read_exact(&mut len_buf).await?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if !(8..=diskmap_protocol::MAX_PAYLOAD).contains(&len) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "bad frame length",
        ));
    }
    let mut buf = vec![0u8; 4 + len];
    buf[..4].copy_from_slice(&len_buf);
    read.read_exact(&mut buf[4..]).await?;
    Ok(buf)
}
