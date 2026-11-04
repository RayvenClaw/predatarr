//! The NZB behind a stream, as it can be saved to the library, and its sealed form in the database
//! (docs/specs/nzb-library.md).

use std::io::{Read, Write};
use std::sync::Arc;

use futures_util::future::BoxFuture;
use zeroize::Zeroizing;

use crate::secrets::SecretKey;
use crate::usenet::nzb::{MAX_NZB_BYTES, Nzb, Password};
use crate::vfs::recall::{MAX_ENCODED, Recall};

/// An NZB as it arrived, next to what the library shows of it. It can hold a key (`<meta
/// type="password">`), so it has no `Debug` and the bytes are wiped when it is dropped.
pub struct NzbSource {
    pub bytes: Zeroizing<Vec<u8>>,
    pub digest: [u8; 32],
    /// The release title without a `{{key}}`.
    pub title: Option<String>,
    /// The key that came in the title; one in the NZB stays in `bytes`.
    pub title_password: Option<Password>,
    pub indexer: Option<String>,
    pub files: usize,
    pub posted_bytes: u64,
}

impl NzbSource {
    pub fn new(
        bytes: Vec<u8>,
        parsed: &Nzb,
        title: Option<String>,
        title_password: Option<Password>,
        indexer: Option<String>,
    ) -> Self {
        let bytes = Zeroizing::new(bytes);
        NzbSource {
            digest: crate::secrets::sha256(&bytes),
            bytes,
            title,
            title_password,
            indexer,
            files: parsed.files.len(),
            posted_bytes: parsed.files.iter().fold(0u64, |a, f| a.saturating_add(f.encoded_bytes())),
        }
    }
}

/// What a session's first step hands it. A bare [`Nzb`] cannot be saved.
pub struct Fetched {
    pub nzb: Nzb,
    pub source: Option<Arc<NzbSource>>,
    /// What an earlier start of this NZB learned.
    pub recall: Option<Recall>,
    /// Stores what this start learned, if the NZB is saved.
    pub keep: Option<Keep>,
    /// A password its owner typed for this start.
    pub unlocked: Option<Unlocked>,
}

/// A typed password on trial: it only counts once it has opened the release, so a wrong guess
/// never reaches the library.
pub struct Unlocked {
    pub password: Password,
    /// Writes it to the entry that holds this NZB, if one does.
    pub store: Option<StorePassword>,
}

/// Hands a password that worked to whoever stores it.
pub type StorePassword = Box<dyn FnOnce(Password) -> BoxFuture<'static, ()> + Send>;

/// Hands what a start learned to whoever stores it.
pub type Keep = Arc<dyn Fn(Arc<Recall>) -> BoxFuture<'static, ()> + Send + Sync>;

impl From<Nzb> for Fetched {
    fn from(nzb: Nzb) -> Self {
        Fetched { nzb, source: None, recall: None, keep: None, unlocked: None }
    }
}

pub fn aad(digest: &[u8], part: &str) -> Vec<u8> {
    format!("nzb_library:{}:{part}", crate::hex::encode(digest)).into_bytes()
}

/// `None` only if compressing into memory fails.
pub fn seal_body(key: &SecretKey, digest: &[u8; 32], nzb: &[u8]) -> Option<Vec<u8>> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::with_capacity(nzb.len() / 4), flate2::Compression::default());
    z.write_all(nzb).ok()?;
    let compressed = Zeroizing::new(z.finish().ok()?);
    Some(key.encrypt(&compressed, &aad(digest, "body")))
}

/// The NZB, or `None` for a blob that does not open (another key, damage) or inflates past the limit.
pub fn open_body(key: &SecretKey, digest: &[u8], sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let compressed = key.decrypt(sealed, &aad(digest, "body")).ok()?;
    let mut nzb = Zeroizing::new(Vec::with_capacity(compressed.len().saturating_mul(4)));
    flate2::read::ZlibDecoder::new(compressed.as_slice()).take(MAX_NZB_BYTES as u64 + 1).read_to_end(&mut nzb).ok()?;
    (nzb.len() <= MAX_NZB_BYTES).then_some(nzb)
}

/// `None` only if compressing into memory fails.
pub fn seal_start(key: &SecretKey, digest: &[u8; 32], record: &[u8]) -> Option<Vec<u8>> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::with_capacity(record.len() / 2), flate2::Compression::default());
    z.write_all(record).ok()?;
    Some(key.encrypt(&z.finish().ok()?, &aad(digest, "start")))
}

/// The record, or `None` for a blob that does not open or inflates past the limit.
pub fn open_start(key: &SecretKey, digest: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
    let compressed = key.decrypt(sealed, &aad(digest, "start")).ok()?;
    let mut record = Vec::with_capacity(compressed.len().saturating_mul(2));
    flate2::read::ZlibDecoder::new(compressed.as_slice()).take(MAX_ENCODED as u64 + 1).read_to_end(&mut record).ok()?;
    (record.len() <= MAX_ENCODED).then_some(record)
}

pub fn seal_password(key: &SecretKey, digest: &[u8; 32], password: &Password) -> Vec<u8> {
    key.encrypt(password.as_str().as_bytes(), &aad(digest, "password"))
}

pub fn open_password(key: &SecretKey, digest: &[u8], sealed: &[u8]) -> Option<Password> {
    let plain = key.decrypt(sealed, &aad(digest, "password")).ok()?;
    Password::new(std::str::from_utf8(&plain).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(n: u8) -> SecretKey {
        SecretKey::from_bytes([n; 32])
    }

    #[test]
    fn a_body_opens_only_with_its_key_and_its_digest() {
        let nzb = b"<nzb>the same words the same words the same words</nzb>".repeat(50);
        let digest = crate::secrets::sha256(&nzb);
        let sealed = seal_body(&key(1), &digest, &nzb).unwrap();
        assert!(sealed.len() < nzb.len(), "compressed");
        assert!(!sealed.windows(5).any(|w| w == b"<nzb>"));
        assert_eq!(open_body(&key(1), &digest, &sealed).unwrap().as_slice(), nzb.as_slice());
        assert!(open_body(&key(2), &digest, &sealed).is_none());
        assert!(open_body(&key(1), &[0; 32], &sealed).is_none(), "a blob cannot move to another entry");
    }

    #[test]
    fn a_body_that_inflates_past_the_limit_is_refused() {
        let huge = vec![0u8; MAX_NZB_BYTES + 1];
        let digest = [7; 32];
        let sealed = seal_body(&key(1), &digest, &huge).unwrap();
        assert!(open_body(&key(1), &digest, &sealed).is_none());
    }

    #[test]
    fn a_start_record_opens_only_with_its_key_and_its_digest() {
        let record = b"what the start learned ".repeat(40);
        let sealed = seal_start(&key(1), &[1; 32], &record).unwrap();
        assert!(sealed.len() < record.len(), "compressed");
        assert_eq!(open_start(&key(1), &[1; 32], &sealed).unwrap(), record);
        assert!(open_start(&key(2), &[1; 32], &sealed).is_none());
        assert!(open_start(&key(1), &[2; 32], &sealed).is_none(), "a blob cannot move to another entry");
        assert!(open_body(&key(1), &[1; 32], &sealed).is_none(), "nor turn into a body");
    }

    #[test]
    fn a_password_cannot_be_opened_as_a_body_or_by_another_entry() {
        let p = Password::new("s3cret").unwrap();
        let sealed = seal_password(&key(1), &[1; 32], &p);
        assert_eq!(open_password(&key(1), &[1; 32], &sealed).unwrap().as_str(), "s3cret");
        assert!(open_password(&key(1), &[2; 32], &sealed).is_none());
        assert!(open_body(&key(1), &[1; 32], &sealed).is_none());
    }
}
