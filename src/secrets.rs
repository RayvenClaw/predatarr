//! The instance key file, at-rest encryption and random tokens (SPEC §7.4, §8.2).

use std::fmt;
use std::fs;
use std::path::Path;

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

use crate::hex;

const NONCE_LEN: usize = 24;
/// A key file is 64 hex chars plus a line ending; anything much larger is wrong.
const MAX_KEY_FILE_LEN: u64 = 128;

/// A secret on the heap: zeroized on drop, reachable only through [`Secret::expose_secret`].
/// `Debug` prints a marker; there is no `Display`, `Serialize` or `Clone` to leak it through.
pub struct Secret<T: Zeroize + ?Sized>(Box<T>);

/// An API key or other secret string.
pub type SecretString = Secret<str>;

impl<T: Zeroize + ?Sized> Secret<T> {
    pub fn expose_secret(&self) -> &T {
        &self.0
    }
}

impl<T: Zeroize + ?Sized> Drop for Secret<T> {
    fn drop(&mut self) {
        (*self.0).zeroize();
    }
}

impl<T: Zeroize + ?Sized> fmt::Debug for Secret<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret([redacted])")
    }
}

impl From<&str> for SecretString {
    fn from(value: &str) -> Self {
        Self(value.into())
    }
}

impl From<String> for SecretString {
    /// Copies into an exact-size box and wipes the `String`, whose buffer may be larger.
    fn from(mut value: String) -> Self {
        let secret = Self::from(value.as_str());
        value.zeroize();
        secret
    }
}

/// The 32-byte key that encrypts *arr API keys at rest. Never printed.
pub struct SecretKey(Secret<[u8; 32]>, Option<Secret<[u8; 32]>>);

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
    /// Also open what the previous key sealed, while a new key is being introduced (SPEC §8.4).
    /// New values are always sealed under this key; `predatarr rekey` moves the old ones over.
    pub fn with_previous(mut self, previous: SecretKey) -> Self {
        self.1 = Some(previous.0);
        self
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(Secret(Box::new(bytes)), None)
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
        hex::decode_to_slice(hex_str, bytes.as_mut()).ok_or(KeyFileError::Malformed)?;
        Ok(Self::from_bytes(*bytes))
    }

    /// A keyed digest of `data` for `purpose`, in hex: stable across restarts, and without the key
    /// it says nothing about `data`, not even by guessing it.
    pub fn tag(&self, purpose: &str, data: &[u8]) -> String {
        let mut mac = Hmac::<Sha256>::new_from_slice(self.0.expose_secret()).expect("HMAC takes a key of any length");
        mac.update(purpose.as_bytes());
        mac.update(&[0]);
        mac.update(data);
        hex::encode(mac.finalize().into_bytes())
    }

    /// Encrypt `plaintext` with XChaCha20-Poly1305. `aad` binds the ciphertext
    /// to its use (e.g. `instance:3:api_key`) so it cannot be moved to another row.
    pub fn encrypt(&self, plaintext: &[u8], aad: &[u8]) -> Vec<u8> {
        let nonce: [u8; NONCE_LEN] = random_bytes();
        let ciphertext = self
            .cipher(&self.0)
            .encrypt(&XNonce::from(nonce), Payload { msg: plaintext, aad })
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
        let nonce: &XNonce = nonce.try_into().map_err(|_| DecryptError)?;
        let payload = Payload { msg: ciphertext, aad };
        let opened = self.cipher(&self.0).decrypt(nonce, payload);
        match (opened, &self.1) {
            (Ok(plain), _) => Ok(Zeroizing::new(plain)),
            (Err(_), Some(previous)) => self
                .cipher(previous)
                .decrypt(nonce, Payload { msg: ciphertext, aad })
                .map(Zeroizing::new)
                .map_err(|_| DecryptError),
            (Err(_), None) => Err(DecryptError),
        }
    }

    /// The cipher keyed by reference, so the key is not copied out of its zeroizing box.
    fn cipher(&self, key: &Secret<[u8; 32]>) -> XChaCha20Poly1305 {
        let key: &Key = key.expose_secret().as_slice().try_into().expect("a SecretKey holds 32 bytes");
        XChaCha20Poly1305::new(key)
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
    use crate::testutil::tempdir;

    #[test]
    fn a_tag_depends_on_key_purpose_and_data_alone() {
        let (a, b) = (SecretKey::from_bytes([1; 32]), SecretKey::from_bytes([2; 32]));
        let tag = a.tag("p", b"Film");
        assert_eq!((tag.len(), tag.clone()), (64, a.tag("p", b"Film")), "stable");
        assert_ne!(tag, b.tag("p", b"Film"), "a guess needs the key");
        assert_ne!(tag, a.tag("q", b"Film"));
        assert_ne!(tag, a.tag("p", b"Film2"));
        assert_ne!(a.tag("p", b"xy"), a.tag("px", b"y"), "purpose and data cannot run together");
    }

    #[test]
    fn round_trips_and_binds_aad() {
        let key = SecretKey::from_bytes([7; 32]);
        let blob = key.encrypt(b"arr-api-key", b"instance:1:api_key");
        assert_eq!(&**key.decrypt(&blob, b"instance:1:api_key").unwrap(), b"arr-api-key");
        assert!(key.decrypt(&blob, b"instance:2:api_key").is_err());
        assert!(SecretKey::from_bytes([8; 32]).decrypt(&blob, b"instance:1:api_key").is_err());
        assert!(key.decrypt(&blob[..10], b"").is_err());
    }

    /// A blob written by an earlier build still opens: stored API keys survive crate upgrades.
    #[test]
    fn decrypts_a_stored_blob() {
        let key = SecretKey::from_bytes([7; 32]);
        let mut blob = [0u8; 51];
        crate::hex::decode_to_slice(
            "c8d5bd579f4d24c8deb4590934ddc892151f87ecc5a6754a460d42a4dfc87ad50d670694d4062f5c84a9b0159cae55827ffa20",
            &mut blob,
        )
        .unwrap();
        assert_eq!(&**key.decrypt(&blob, b"instance:1:api_key").unwrap(), b"arr-api-key");
    }

    #[test]
    fn sha256_known_answer() {
        assert_eq!(
            crate::hex::encode(sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn nonces_differ() {
        let key = SecretKey::from_bytes([1; 32]);
        assert_ne!(key.encrypt(b"x", b""), key.encrypt(b"x", b""));
    }

    #[test]
    fn loads_generated_key_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("key");
        fs::write(&path, format!("{}\n", generate_key_hex())).unwrap();
        SecretKey::load(&path).unwrap();
    }

    #[test]
    fn rejects_bad_key_files() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("key");
        for body in ["", "abc", &"g".repeat(64), &"a".repeat(63), &"a".repeat(65), &"a".repeat(200)] {
            fs::write(&path, body).unwrap();
            assert!(SecretKey::load(&path).is_err(), "accepted {body:?}");
        }
        assert!(matches!(SecretKey::load(Path::new("/nonexistent/key")), Err(KeyFileError::Unreadable)));
    }

    #[test]
    fn debug_is_redacted() {
        let key = SecretKey::from_bytes([0xab; 32]);
        assert_eq!(format!("{key:?}"), "SecretKey([redacted])");
        let api_key = SecretString::from("hunter2-api-key".to_owned());
        assert_eq!(format!("{api_key:?}"), "Secret([redacted])");
        assert_eq!(format!("{:?}", Some(&api_key)), "Some(Secret([redacted]))");
        assert_eq!(api_key.expose_secret(), "hunter2-api-key");
        assert_eq!(SecretString::from("x").expose_secret(), "x");
    }
}
