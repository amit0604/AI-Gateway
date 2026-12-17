//! Encryption of stored secrets (LDAP bind password, SSO client secret, AI
//! connection keys) with a key derived from AIP_SECRET_KEY.

use std::sync::OnceLock;

use aes_gcm::aead::{Aead, AeadCore, OsRng};
use aes_gcm::{Aes256Gcm, KeyInit};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use sha2::{Digest, Sha256};

static KEY: OnceLock<[u8; 32]> = OnceLock::new();
const PREFIX: &str = "enc:v1:";

pub fn init(secret: &str) {
    let mut h = Sha256::new();
    h.update(b"ai-portal/secrets/v1");
    h.update(secret.as_bytes());
    let _ = KEY.set(h.finalize().into());
}

fn cipher() -> Aes256Gcm {
    Aes256Gcm::new_from_slice(KEY.get().expect("crypto::init not called")).expect("key length")
}

pub fn seal(plain: &str) -> String {
    if plain.is_empty() || plain.starts_with(PREFIX) {
        return plain.to_string();
    }
    let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
    let ct = cipher().encrypt(&nonce, plain.as_bytes()).expect("encrypt");
    let mut buf = nonce.to_vec();
    buf.extend(ct);
    format!("{PREFIX}{}", STANDARD.encode(buf))
}

/// Decrypts a sealed value. Plain values (set before encryption) pass through.
/// A value sealed with another key comes back empty, with a warning.
pub fn open(stored: &str) -> String {
    let Some(b64) = stored.strip_prefix(PREFIX) else { return stored.to_string() };
    let Ok(buf) = STANDARD.decode(b64) else { return String::new() };
    if buf.len() < 13 {
        return String::new();
    }
    let (nonce, ct) = buf.split_at(12);
    match cipher().decrypt(nonce.into(), ct) {
        Ok(p) => String::from_utf8(p).unwrap_or_default(),
        Err(_) => {
            tracing::warn!("a stored secret cannot be decrypted: AIP_SECRET_KEY changed? Enter it again in Settings");
            String::new()
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn roundtrip() {
        super::init("test");
        let s = super::seal("hunter2");
        assert!(s.starts_with("enc:v1:"));
        assert_eq!(super::open(&s), "hunter2");
        assert_eq!(super::open("plain"), "plain");
    }
}
