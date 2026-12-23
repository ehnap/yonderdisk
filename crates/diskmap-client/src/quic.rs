//! Outbound QUIC session. One bidirectional stream carries the existing frames.
//!
//! The server certificate is ephemeral. Pass its SHA-256 to pin it; otherwise
//! the shared token is the only check.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use quinn::{IdleTimeout, TransportConfig, VarInt};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::DigitallySignedStruct;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncWrite};

const ALPN: &[u8] = b"diskmap";
const SERVER_NAME: &str = "diskmap";
const WINDOW: u64 = 32 * 1024 * 1024;

pub struct QuicLink {
    pub read: Box<dyn AsyncRead + Unpin + Send>,
    pub write: Box<dyn AsyncWrite + Unpin + Send>,
    pub keep: QuicKeep,
    pub fingerprint: [u8; 32],
}

pub struct QuicKeep {
    endpoint: Option<quinn::Endpoint>,
    connection: Option<quinn::Connection>,
}

impl Drop for QuicKeep {
    fn drop(&mut self) {
        if let Some(connection) = self.connection.take() {
            connection.close(VarInt::from_u32(0), b"closed");
        }
        self.endpoint.take();
    }
}

pub async fn connect(addr: SocketAddr, cert_hash: Option<[u8; 32]>) -> Result<QuicLink, String> {
    let verifier = Arc::new(FingerprintVerifier::new(cert_hash));
    let provider = ring_provider();
    let mut crypto = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|err| format!("QUIC TLS versions were rejected: {err}"))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::clone(&verifier) as Arc<dyn ServerCertVerifier>)
        .with_no_client_auth();
    crypto.alpn_protocols = vec![ALPN.to_vec()];
    let client_crypto = quinn::crypto::rustls::QuicClientConfig::try_from(crypto)
        .map_err(|err| format!("QUIC TLS config was rejected: {err}"))?;
    let mut client = quinn::ClientConfig::new(Arc::new(client_crypto));
    client.transport_config(transport_config());

    let bind = match addr {
        SocketAddr::V4(_) => SocketAddr::from(([0, 0, 0, 0], 0)),
        SocketAddr::V6(_) => SocketAddr::from(([0u8; 16], 0)),
    };
    let mut endpoint = quinn::Endpoint::client(bind)
        .map_err(|err| format!("failed to bind a local UDP socket: {err}"))?;
    endpoint.set_default_client_config(client);
    let connecting = endpoint
        .connect(addr, SERVER_NAME)
        .map_err(|err| connect_error(addr, &err))?;
    let connection = connecting.await.map_err(|err| connect_error(addr, &err))?;
    let (send, recv) = connection
        .open_bi()
        .await
        .map_err(|err| format!("QUIC stream to {addr} failed: {}", error_text(&err)))?;
    let fingerprint = verifier
        .seen()
        .ok_or_else(|| format!("QUIC peer {addr} did not present a certificate"))?;
    Ok(QuicLink {
        read: Box::new(recv),
        write: Box::new(send),
        keep: QuicKeep {
            endpoint: Some(endpoint),
            connection: Some(connection),
        },
        fingerprint,
    })
}

pub fn parse_cert_hash(text: &str) -> Result<[u8; 32], String> {
    let text = text.trim();
    if text.len() != 64 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(
            "--cert-hash must be the 64 hex characters printed as QUIC certificate SHA-256.".into(),
        );
    }
    let mut out = [0u8; 32];
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).map_err(|_| {
            "--cert-hash must be the 64 hex characters printed as QUIC certificate SHA-256."
                .to_string()
        })?;
    }
    Ok(out)
}

pub fn format_fingerprint(bytes: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

#[allow(deprecated)] // ring has no post-quantum key exchange; 彼盘当前用于局域网。
fn ring_provider() -> Arc<CryptoProvider> {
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

fn connect_error(addr: SocketAddr, err: &impl std::error::Error) -> String {
    let detail = error_text(err);
    if detail.to_ascii_lowercase().contains("fingerprint") {
        format!(
            "failed to connect to {addr} over QUIC: {detail}\n\
             --cert-hash does not match the SHA-256 printed by diskmap-server."
        )
    } else {
        format!(
            "failed to connect to {addr} over QUIC: {detail}\n\
             Check that diskmap-server is running and inbound UDP {} is allowed on that machine.",
            addr.port()
        )
    }
}

fn error_text(err: &impl std::error::Error) -> String {
    let mut text = err.to_string();
    let mut source = err.source();
    while let Some(inner) = source {
        text.push_str(": ");
        text.push_str(&inner.to_string());
        source = inner.source();
    }
    text
}

#[derive(Debug)]
struct FingerprintVerifier {
    provider: Arc<CryptoProvider>,
    expected: Option<[u8; 32]>,
    seen: Mutex<Option<[u8; 32]>>,
}

impl FingerprintVerifier {
    fn new(expected: Option<[u8; 32]>) -> Self {
        Self {
            provider: ring_provider(),
            expected,
            seen: Mutex::new(None),
        }
    }

    fn seen(&self) -> Option<[u8; 32]> {
        *self.seen.lock().expect("certificate hash lock")
    }
}

impl ServerCertVerifier for FingerprintVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let digest = Sha256::digest(end_entity.as_ref());
        let mut hash = [0u8; 32];
        hash.copy_from_slice(&digest);
        *self.seen.lock().expect("certificate hash lock") = Some(hash);
        if let Some(expected) = self.expected {
            if hash != expected {
                return Err(rustls::Error::General(format!(
                    "QUIC certificate fingerprint mismatch (peer {}, expected {})",
                    format_fingerprint(&hash),
                    format_fingerprint(&expected)
                )));
            }
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cert_hash_is_64_hex_characters() {
        let text = "ab".repeat(32);
        let parsed = parse_cert_hash(&text).unwrap();
        assert_eq!(parsed[0], 0xab);
        assert_eq!(format_fingerprint(&parsed), text);
        assert!(parse_cert_hash("abcd").is_err());
        assert!(parse_cert_hash(&"zz".repeat(32)).is_err());
    }
}
