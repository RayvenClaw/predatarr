//! The instance key file, at-rest encryption and random tokens (SPEC §7.4, §8.2).

use std::fmt;
use std::fs;
use std::path::Path;

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use secrecy::zeroize::Zeroizing;
use secrecy::{ExposeSecret, SecretBox};
use sha2::{Digest, Sha256};

const NONCE_LEN: usize = 24;
/// A key file is 64 hex chars plus a line ending; anything much larger is wrong.
const MAX_KEY_FILE_LEN: u64 = 128;

/// The 32-byte key that encrypts *arr API keys at rest. Never printed.
pub struct SecretKey(SecretBox<[u8; 32]>);

impl fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretKey([redacted])")
    }
}

#[derive(Debug, thiserror::Error)]
pub enum KeyFileError {
    #[error("the key file cannot be read")]
    Unreadable,
    #[error("the key file must contain exactly 64 hex characters (32 bytes); create one with `predatarr gen-key`")]
    Malformed,
}

#[derive(Debug, thiserror::Error)]
#[error("ciphertext is malformed or was encrypted under another key")]
pub struct DecryptError;

impl SecretKey {
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(SecretBox::new(Box::new(bytes)))
    }

    /// Load the key from `path`. Warns, but continues, if the file is world-readable.
    pub fn load(path: &Path) -> Result<Self, KeyFileError> {
        let meta = fs::metadata(path).map_err(|_| KeyFileError::Unreadable)?;
        if !meta.is_file() || meta.len() > MAX_KEY_FILE_LEN {
            return Err(KeyFileError::Malformed);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o004 != 0 {
                tracing::warn!(path = %path.display(), "the key file is world-readable; restrict it to the predatarr user");
            }
        }
        let raw = Zeroizing::new(fs::read_to_string(path).map_err(|_| KeyFileError::Unreadable)?);
        Self::from_hex(raw.trim())
    }

    pub fn from_hex(hex_str: &str) -> Result<Self, KeyFileError> {
        if hex_str.len() != 64 {
            return Err(KeyFileError::Malformed);
        }
        let mut bytes = Zeroizing::new([0u8; 32]);
        hex::decode_to_slice(hex_str, bytes.as_mut()).map_err(|_| KeyFileError::Malformed)?;
        Ok(Self::from_bytes(*bytes))
    }

    /// Encrypt `plaintext` with XChaCha20-Poly1305. `aad` binds the ciphertext
    /// to its use (e.g. `instance:3:api_key`) so it cannot be moved to another row.
    pub fn encrypt(&self, plaintext: &[u8], aad: &[u8]) -> Vec<u8> {
        let cipher = XChaCha20Poly1305::new(Key::from_slice(self.0.expose_secret()));
        let nonce: [u8; NONCE_LEN] = random_bytes();
        let ciphertext = cipher
            .encrypt(XNonce::from_slice(&nonce), Payload { msg: plaintext, aad })
            .expect("XChaCha20-Poly1305 encryption cannot fail for in-memory input");
        let mut out = Vec::with_capacity(NONCE_LEN + ciphertext.len());
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ciphertext);
        out
    }

    pub fn decrypt(&self, blob: &[u8], aad: &[u8]) -> Result<Zeroizing<Vec<u8>>, DecryptError> {
        if blob.len() < NONCE_LEN {
            return Err(DecryptError);
        }
        let (nonce, ciphertext) = blob.split_at(NONCE_LEN);
        let cipher = XChaCha20Poly1305::new(Key::from_slice(self.0.expose_secret()));
        cipher
            .decrypt(XNonce::from_slice(nonce), Payload { msg: ciphertext, aad })
            .map(Zeroizing::new)
            .map_err(|_| DecryptError)
    }
}

/// Fill an array from the OS RNG. Panics only if the OS has no RNG at all.
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).expect("the OS random number generator is unavailable");
    buf
}

/// A new key file body: 32 random bytes as 64 hex chars.
pub fn generate_key_hex() -> String {
    hex::encode(random_bytes::<32>())
}

/// A 32-byte random token as 64 lowercase hex chars (sessions, API key secrets).
pub fn random_token() -> String {
    hex::encode(random_bytes::<32>())
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

pub fn is_lower_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn round_trips_and_binds_aad() {
        let key = SecretKey::from_bytes([7; 32]);
        let blob = key.encrypt(b"arr-api-key", b"instance:1:api_key");
        assert_eq!(&**key.decrypt(&blob, b"instance:1:api_key").unwrap(), b"arr-api-key");
        assert!(key.decrypt(&blob, b"instance:2:api_key").is_err());
        assert!(SecretKey::from_bytes([8; 32]).decrypt(&blob, b"instance:1:api_key").is_err());
        assert!(key.decrypt(&blob[..10], b"").is_err());
    }

    #[test]
    fn nonces_differ() {
        let key = SecretKey::from_bytes([1; 32]);
        assert_ne!(key.encrypt(b"x", b""), key.encrypt(b"x", b""));
    }

    #[test]
    fn loads_generated_key_file() {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        writeln!(f, "{}", generate_key_hex()).unwrap();
        SecretKey::load(f.path()).unwrap();
    }

    #[test]
    fn rejects_bad_key_files() {
        for body in ["", "abc", &"g".repeat(64), &"a".repeat(63), &"a".repeat(65), &"a".repeat(200)] {
            let mut f = tempfile::NamedTempFile::new().unwrap();
            f.write_all(body.as_bytes()).unwrap();
            assert!(SecretKey::load(f.path()).is_err(), "accepted {body:?}");
        }
        assert!(matches!(SecretKey::load(Path::new("/nonexistent/key")), Err(KeyFileError::Unreadable)));
    }

    #[test]
    fn debug_is_redacted() {
        let key = SecretKey::from_bytes([0xab; 32]);
        assert_eq!(format!("{key:?}"), "SecretKey([redacted])");
    }
}
