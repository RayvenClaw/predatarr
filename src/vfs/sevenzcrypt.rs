//! The 7z AES coder (method 06F10701, "7zAES"): its properties, the key derivation and the cache of
//! derived keys (docs/specs/streaming.md §18). The cipher is AES-256-CBC (`vfs::crypt::CbcRead`); the key is
//! SHA-256 over `2^NumCyclesPower` rounds of (salt, password in UTF-16LE, an 8-byte little-endian round
//! counter). The archive is untrusted: the round count is bounded, and nothing here panics on it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

use super::sevenz::SevenZipError;
use crate::usenet::nzb::Password;

/// The most rounds exponent accepted: 2^22 rounds take a few seconds, more would let a hostile archive
/// hold a CPU for minutes. (7-Zip itself writes 19.)
pub const MAX_POWER: u8 = 22;

/// What the coder's properties say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AesInfo {
    /// The key derivation does `2^power` rounds; 0x3F is the special "no hashing" form.
    pub power: u8,
    pub salt: Vec<u8>,
    pub iv: [u8; 16],
    /// The coder's output size: the data before the zero padding that fills the last block.
    pub size: u64,
}

impl AesInfo {
    /// Reads the coder properties (`size` is the coder's unpack size from the folder).
    pub fn parse(props: &[u8], size: u64) -> Result<Self, SevenZipError> {
        let bad = SevenZipError::Corrupt("AES properties");
        let b0 = *props.first().ok_or(bad.clone())?;
        let power = b0 & 0x3F;
        let (mut salt, mut iv) = (Vec::new(), [0u8; 16]);
        if b0 & 0xC0 != 0 {
            let b1 = *props.get(1).ok_or(bad.clone())?;
            let salt_len = usize::from(b0 >> 7 & 1).saturating_add(usize::from(b1 >> 4));
            let iv_len = usize::from(b0 >> 6 & 1).saturating_add(usize::from(b1 & 0x0F));
            let end = 2usize.saturating_add(salt_len).saturating_add(iv_len);
            if props.len() != end || iv_len > 16 {
                return Err(bad);
            }
            salt = props.get(2..2usize.saturating_add(salt_len)).ok_or(bad.clone())?.to_vec();
            let iv_bytes = props.get(2usize.saturating_add(salt_len)..end).ok_or(bad)?;
            iv.get_mut(..iv_len).ok_or(SevenZipError::Corrupt("AES properties"))?.copy_from_slice(iv_bytes);
        } else if props.len() != 1 {
            return Err(bad);
        }
        if power != 0x3F && power > MAX_POWER {
            return Err(SevenZipError::Unsupported("encrypted archive with a key derivation above 2^22 rounds"));
        }
        Ok(AesInfo { power, salt, iv, size })
    }
}

/// A derived AES-256 key, wiped when dropped.
pub struct AesKey(Zeroizing<[u8; 32]>);

impl AesKey {
    pub fn bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl std::fmt::Debug for AesKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AesKey(..)")
    }
}

/// The key for `password` (CPU heavy: 2^19 rounds for what 7-Zip writes; call it off the async threads).
pub fn derive_key(info: &AesInfo, password: &Password) -> Result<AesKey, SevenZipError> {
    if info.power != 0x3F && info.power > MAX_POWER {
        return Err(SevenZipError::Unsupported("encrypted archive with a key derivation above 2^22 rounds"));
    }
    let mut pw: Zeroizing<Vec<u8>> = Zeroizing::new(Vec::new());
    for unit in password.as_str().encode_utf16() {
        pw.extend_from_slice(&unit.to_le_bytes());
    }
    let mut key = Zeroizing::new([0u8; 32]);
    if info.power == 0x3F {
        // The plain form: salt then password, cut or padded with zeros to 32 bytes.
        let mut raw: Zeroizing<Vec<u8>> = Zeroizing::new(info.salt.clone());
        raw.extend_from_slice(&pw);
        let n = raw.len().min(32);
        key.get_mut(..n).ok_or(SevenZipError::Corrupt("key"))?.copy_from_slice(raw.get(..n).unwrap_or_default());
        return Ok(AesKey(key));
    }
    // One buffer per round: salt, password, counter; the counter bytes are rewritten in place.
    let mut buf: Zeroizing<Vec<u8>> =
        Zeroizing::new(Vec::with_capacity(info.salt.len().saturating_add(pw.len()).saturating_add(8)));
    buf.extend_from_slice(&info.salt);
    buf.extend_from_slice(&pw);
    let counter_at = buf.len();
    buf.extend_from_slice(&[0u8; 8]);
    let mut hash = Sha256::new();
    let rounds = 1u64 << info.power;
    for counter in 0..rounds {
        buf.get_mut(counter_at..).ok_or(SevenZipError::Corrupt("key"))?.copy_from_slice(&counter.to_le_bytes());
        hash.update(buf.as_slice());
    }
    let mut digest = hash.finalize();
    key.copy_from_slice(digest.as_slice());
    digest.as_mut_slice().zeroize();
    Ok(AesKey(key))
}

/// (password number, rounds, salt) of a derived key.
type KeyId = (usize, u8, Vec<u8>);

/// Keys derived so far, by (password number, rounds, salt): archives of 7-Zip share one key across every
/// folder, and each derivation costs a good fraction of a second.
#[derive(Default)]
pub struct Keys {
    map: Mutex<HashMap<KeyId, Arc<AesKey>>>,
}

impl Keys {
    /// The key of candidate number `n`, derived on a blocking thread the first time.
    pub async fn get(&self, n: usize, info: &AesInfo, password: &Password) -> Result<Arc<AesKey>, SevenZipError> {
        let id = (n, info.power, info.salt.clone());
        if let Some(k) = self.map.lock().unwrap_or_else(PoisonError::into_inner).get(&id) {
            return Ok(Arc::clone(k));
        }
        let (info, password) = (info.clone(), password.clone());
        let key = tokio::task::spawn_blocking(move || derive_key(&info, &password))
            .await
            .map_err(|_| SevenZipError::Corrupt("key derivation was cancelled"))??;
        let key = Arc::new(key);
        self.map.lock().unwrap_or_else(PoisonError::into_inner).insert(id, Arc::clone(&key));
        Ok(key)
    }
}

impl std::fmt::Debug for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Keys(..)")
    }
}
