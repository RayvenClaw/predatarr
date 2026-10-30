//! The NZB behind a stream, as it can be saved to the library, and its sealed form in the database
//! (docs/specs/nzb-library.md).

use std::io::{Read, Write};
use std::sync::Arc;

use zeroize::Zeroizing;

use crate::secrets::SecretKey;
use crate::usenet::nzb::{MAX_NZB_BYTES, Nzb, Password};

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
}

impl From<Nzb> for Fetched {
    fn from(nzb: Nzb) -> Self {
        Fetched { nzb, source: None }
    }
}

fn aad(digest: &[u8], part: &str) -> Vec<u8> {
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
    fn a_password_cannot_be_opened_as_a_body_or_by_another_entry() {
        let p = Password::new("s3cret").unwrap();
        let sealed = seal_password(&key(1), &[1; 32], &p);
        assert_eq!(open_password(&key(1), &[1; 32], &sealed).unwrap().as_str(), "s3cret");
        assert!(open_password(&key(1), &[2; 32], &sealed).is_none());
        assert!(open_body(&key(1), &[1; 32], &sealed).is_none());
    }
}
