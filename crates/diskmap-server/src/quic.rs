//! QUIC listener. One bidirectional stream carries the same frames as TCP.
//!
//! Loss, reorder, retransmission, and the receive window belong to quinn.
//! The stream receive window is 32 MiB so one 16 MiB frame fits.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use quinn::{IdleTimeout, TransportConfig, VarInt};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::cert::EphemeralCert;

pub const ALPN: &[u8] = b"diskmap";
const WINDOW: u64 = 32 * 1024 * 1024;

pub struct QuicListener {
    endpoint: quinn::Endpoint,
    fingerprint: [u8; 32],
}

pub struct Accepted {
    pub read: Box<dyn AsyncRead + Unpin + Send>,
    pub write: Box<dyn AsyncWrite + Unpin + Send>,
    pub session: SessionGuard,
    pub peer: SocketAddr,
}

/// Keeps the Quinn endpoint and connection alive for the mounted session.
pub struct SessionGuard {
    endpoint: Option<quinn::Endpoint>,
    connection: Option<quinn::Connection>,
}

impl SessionGuard {
    fn new(endpoint: quinn::Endpoint, connection: quinn::Connection) -> Self {
        Self {
            endpoint: Some(endpoint),
            connection: Some(connection),
        }
    }

    /// Resolves when the peer closes the connection.
    pub async fn closed(&self) {
        if let Some(connection) = &self.connection {
            connection.closed().await;
        }
    }
}

impl Drop for SessionGuard {
    fn drop(&mut self) {
        if let Some(connection) = self.connection.take() {
            connection.close(VarInt::from_u32(0), b"closed");
        }
        self.endpoint.take();
    }
}

impl QuicListener {
    pub fn bind(addr: SocketAddr) -> Result<Self, String> {
        let cert = EphemeralCert::generate()?;
        let provider = ring_provider();
        let mut crypto = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|err| format!("QUIC TLS versions were rejected: {err}"))?
            .with_no_client_auth()
            .with_single_cert(cert.chain, cert.key)
            .map_err(|err| format!("QUIC certificate was rejected: {err}"))?;
        crypto.alpn_protocols = vec![ALPN.to_vec()];
        let server_crypto = quinn::crypto::rustls::QuicServerConfig::try_from(crypto)
            .map_err(|err| format!("QUIC TLS config was rejected: {err}"))?;
        let mut server = quinn::ServerConfig::with_crypto(Arc::new(server_crypto));
        server.transport_config(transport_config());
        let endpoint = quinn::Endpoint::server(server, addr)
            .map_err(|err| format!("failed to bind QUIC on {addr}: {err}"))?;
        Ok(Self {
            endpoint,
            fingerprint: cert.fingerprint,
        })
    }

    pub fn local_addr(&self) -> Result<SocketAddr, String> {
        self.endpoint
            .local_addr()
            .map_err(|err| format!("failed to read the QUIC listen address: {err}"))
    }

    #[cfg(test)]
    pub fn fingerprint(&self) -> [u8; 32] {
        self.fingerprint
    }

    pub fn fingerprint_hex(&self) -> String {
        crate::cert::format_fingerprint(&self.fingerprint)
    }

    pub async fn accept(&self) -> Option<quinn::Incoming> {
        self.endpoint.accept().await
    }

    pub async fn open_stream(&self, incoming: quinn::Incoming) -> Result<Accepted, String> {
        let peer = incoming.remote_address();
        let connection = incoming
            .await
            .map_err(|err| format!("QUIC handshake with {peer} failed: {err}"))?;
        let (send, recv) = tokio::time::timeout(Duration::from_secs(10), connection.accept_bi())
            .await
            .map_err(|_| format!("QUIC peer {peer} did not open a stream"))?
            .map_err(|err| format!("QUIC stream from {peer} failed: {err}"))?;
        Ok(Accepted {
            read: Box::new(recv),
            write: Box::new(send),
            session: SessionGuard::new(self.endpoint.clone(), connection),
            peer,
        })
    }
}

#[allow(deprecated)] // ring has no post-quantum key exchange; 彼盘当前用于局域网。
fn ring_provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn transport_config() -> Arc<TransportConfig> {
    let mut config = TransportConfig::default();
    let window = VarInt::from_u64(WINDOW).expect("window fits in a QUIC varint");
    config
        .receive_window(window)
        .stream_receive_window(window)
        .send_window(WINDOW)
        .max_idle_timeout(Some(
            IdleTimeout::try_from(Duration::from_secs(60)).expect("idle timeout fits"),
        ))
        .keep_alive_interval(Some(Duration::from_secs(20)));
    Arc::new(config)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Arc;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use diskmap_client::{connect_and_serve, Limits, Store, Transport, Volume};
    use diskmap_protocol::{Request, ResponseBody, VolumeKind};
    use tokio::sync::watch;

    use super::*;
    use crate::rpc::RpcClient;

    fn store(root: std::path::PathBuf) -> Arc<Store> {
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

    fn temp_root() -> std::path::PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("diskmap-quic-{nonce}"));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("hi.txt"), b"pong").unwrap();
        root
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn quic_stream_serves_a_read() {
        let listener = QuicListener::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let addr = listener.local_addr().unwrap();
        let hash = listener.fingerprint();
        let root = temp_root();
        let client_root = root.clone();
        let server = tokio::spawn(async move {
            let incoming = tokio::time::timeout(Duration::from_secs(10), listener.accept())
                .await
                .expect("timed out waiting for QUIC")
                .expect("QUIC endpoint closed");
            let accepted = listener.open_stream(incoming).await.unwrap();
            let rpc = RpcClient::handshake(
                accepted.read,
                accepted.write,
                Some(accepted.session),
                Some(accepted.peer),
                "correct-token",
                Duration::from_secs(5),
            )
            .await
            .unwrap();
            rpc.call(Request::Read {
                volume_id: "vol1".into(),
                path: "hi.txt".into(),
                offset: 0,
                len: 4,
            })
            .await
            .unwrap()
        });
        let (_tx, rx) = watch::channel(false);
        let client = tokio::spawn(async move {
            connect_and_serve(
                addr,
                Transport::Quic {
                    cert_hash: Some(hash),
                },
                "correct-token".into(),
                store(client_root),
                rx,
            )
            .await
        });
        let body = tokio::time::timeout(Duration::from_secs(15), server)
            .await
            .expect("QUIC read timed out")
            .unwrap();
        assert_eq!(body, ResponseBody::Data(b"pong".to_vec()));
        client.abort();
        let _ = fs::remove_dir_all(root);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn quic_rejects_a_different_certificate_hash() {
        let listener = QuicListener::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            if let Some(incoming) = listener.accept().await {
                let _ = listener.open_stream(incoming).await;
            }
        });
        let root = temp_root();
        let (_tx, rx) = watch::channel(false);
        let err = tokio::time::timeout(
            Duration::from_secs(15),
            connect_and_serve(
                addr,
                Transport::Quic {
                    cert_hash: Some([0x11; 32]),
                },
                "correct-token".into(),
                store(root.clone()),
                rx,
            ),
        )
        .await
        .expect("QUIC connect timed out")
        .unwrap_err();
        assert!(err.to_ascii_lowercase().contains("fingerprint"), "{err}");
        server.abort();
        let _ = fs::remove_dir_all(root);
    }
}
