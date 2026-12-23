//! Ephemeral certificate for the QUIC listener.
//!
//! A new key is generated every time the process starts. Nothing is written
//! to disk. The shared `--token` is still what authenticates the client.

use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use sha2::{Digest, Sha256};

pub struct EphemeralCert {
    pub fingerprint: [u8; 32],
    pub chain: Vec<CertificateDer<'static>>,
    pub key: PrivateKeyDer<'static>,
}

impl EphemeralCert {
    pub fn generate() -> Result<Self, String> {
        let key_pair = rcgen::KeyPair::generate()
            .map_err(|err| format!("failed to generate a QUIC key: {err}"))?;
        let mut params = rcgen::CertificateParams::new(vec!["diskmap".to_string()])
            .map_err(|err| format!("failed to build a QUIC certificate: {err}"))?;
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, "diskmap");
        let cert = params
            .self_signed(&key_pair)
            .map_err(|err| format!("failed to sign the QUIC certificate: {err}"))?;
        let der = cert.der().to_vec();
        let fingerprint = sha256(&der);
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_pair.serialize_der()));
        Ok(Self {
            fingerprint,
            chain: vec![CertificateDer::from(der)],
            key,
        })
    }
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

fn sha256(data: &[u8]) -> [u8; 32] {
    let digest = Sha256::digest(data);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_process_cert_is_a_fresh_sha256() {
        let first = EphemeralCert::generate().unwrap();
        let second = EphemeralCert::generate().unwrap();
        assert_ne!(first.fingerprint, second.fingerprint);
        let hex = format_fingerprint(&first.fingerprint);
        assert_eq!(hex.len(), 64);
        assert!(hex.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(!first.chain.is_empty());
    }
}
