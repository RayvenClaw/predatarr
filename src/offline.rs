//! Offline copies of library entries (docs/specs/nzb-library.md): the decoded articles of an NZB as
//! sealed files under `<offline dir>/<entry>/<article>`, which the fetcher reads before it asks any
//! provider. Both names are keyed tags, so the directory names no release, file or message id.

use std::collections::{HashMap, HashSet};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use bytes::Bytes;

use crate::secrets::SecretKey;
use crate::usenet::fetch::{Article, LocalArticles};

/// Kept free on the disk of the copies: they may share it with the database.
const MIN_FREE: u64 = 2 << 30;
/// The longest yEnc name stored with an article.
const MAX_NAME: usize = 1024;

pub struct Store {
    root: PathBuf,
    key: Arc<SecretKey>,
    /// Article file name to the entry directories that have it.
    index: Mutex<HashMap<String, Vec<String>>>,
    /// [`MIN_FREE`], unless a test set another.
    min_free: AtomicU64,
}

fn aad(entry: &str, file: &str) -> Vec<u8> {
    format!("offline:{entry}/{file}").into_bytes()
}

fn encode(a: &Article) -> Vec<u8> {
    let mut end = a.name.len().min(MAX_NAME);
    while !a.name.is_char_boundary(end) {
        end -= 1;
    }
    let name = a.name.get(..end).unwrap_or_default();
    let mut out = Vec::with_capacity(a.data.len() + name.len() + 32);
    out.extend_from_slice(&a.part.to_le_bytes());
    out.extend_from_slice(&a.total.unwrap_or(0).to_le_bytes());
    out.extend_from_slice(&a.file_size.to_le_bytes());
    out.extend_from_slice(&a.begin.to_le_bytes());
    out.push(u8::from(a.crc_verified));
    out.extend_from_slice(&u16::try_from(name.len()).unwrap_or(0).to_le_bytes());
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(&a.data);
    out
}

fn decode(mut b: &[u8]) -> Option<Article> {
    fn take<const N: usize>(b: &mut &[u8]) -> Option<[u8; N]> {
        let (head, rest) = b.split_first_chunk::<N>()?;
        *b = rest;
        Some(*head)
    }
    let part = u32::from_le_bytes(take(&mut b)?);
    let total = u32::from_le_bytes(take(&mut b)?);
    let file_size = u64::from_le_bytes(take(&mut b)?);
    let begin = u64::from_le_bytes(take(&mut b)?);
    let [crc] = take(&mut b)?;
    let len = usize::from(u16::from_le_bytes(take(&mut b)?));
    let (name, data) = b.split_at_checked(len)?;
    Some(Article {
        name: String::from_utf8(name.to_vec()).ok()?,
        part,
        total: (total != 0).then_some(total),
        file_size,
        begin,
        data: Bytes::copy_from_slice(data),
        crc_verified: crc != 0,
    })
}

/// Bytes free for this process on the disk of `path`.
fn free_bytes(path: &Path) -> Option<u64> {
    let s = nix::sys::statvfs::statvfs(path).ok()?;
    #[allow(clippy::useless_conversion, reason = "the field types differ between targets")]
    Some(u64::from(s.blocks_available()).saturating_mul(u64::from(s.fragment_size())))
}

fn is_entry_name(name: &str) -> bool {
    crate::secrets::is_lower_hex(name, 32)
}

impl Store {
    pub fn new(root: PathBuf, key: Arc<SecretKey>) -> Arc<Self> {
        Arc::new(Store { root, key, index: Mutex::default(), min_free: AtomicU64::new(MIN_FREE) })
    }

    /// Another floor than [`MIN_FREE`], for tests: what they see must not hang on the disk they run on.
    #[doc(hidden)]
    pub fn set_min_free(&self, bytes: u64) {
        self.min_free.store(bytes, Ordering::Relaxed);
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Vec<String>>> {
        self.index.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The directory name of the entry whose NZB has `digest`.
    pub fn entry_name(&self, digest: &[u8]) -> String {
        let mut tag = self.key.tag("offline-entry", digest);
        tag.truncate(32);
        tag
    }

    fn article_name(&self, id: &str) -> String {
        self.key.tag("offline-article", id.as_bytes())
    }

    /// Makes the directory of an entry, and the root above it.
    pub fn create(&self, entry: &str) -> std::io::Result<()> {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(self.root.join(entry))
    }

    /// Whether the disk can take `bytes` more and keep [`MIN_FREE`]. `true` when it cannot be told.
    pub fn has_room(&self, bytes: u64) -> bool {
        free_bytes(&self.root).is_none_or(|free| free >= bytes.saturating_add(self.min_free.load(Ordering::Relaxed)))
    }

    /// The bytes the article `id` takes in `entry`, if it is stored there.
    pub fn stored(&self, entry: &str, id: &str) -> Option<u64> {
        std::fs::metadata(self.root.join(entry).join(self.article_name(id))).ok().map(|m| m.len())
    }

    /// Seals an article into the entry's directory, whole or not at all: the bytes it takes.
    pub fn write(&self, entry: &str, id: &str, article: &Article) -> std::io::Result<u64> {
        let file = self.article_name(id);
        let sealed = self.key.encrypt(&encode(article), &aad(entry, &file));
        crate::secrets::write_whole(&self.root.join(entry), &file, &sealed)?;
        let mut index = self.lock();
        let entries = index.entry(file).or_default();
        if !entries.iter().any(|e| e == entry) {
            entries.push(entry.to_owned());
        }
        Ok(sealed.len() as u64)
    }

    /// Deletes an entry's copy.
    pub fn remove(&self, entry: &str) {
        if !is_entry_name(entry) {
            return;
        }
        self.lock().retain(|_, entries| {
            entries.retain(|e| e != entry);
            !entries.is_empty()
        });
        if let Err(e) = std::fs::remove_dir_all(self.root.join(entry))
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(error = %e, "deleting an offline copy failed");
        }
    }

    /// Reads what is on disk into the index, and returns the entry directories there are.
    pub fn scan(&self) -> HashSet<String> {
        let mut found = HashSet::new();
        let mut index: HashMap<String, Vec<String>> = HashMap::new();
        for dir in std::fs::read_dir(&self.root).into_iter().flatten().flatten() {
            let Ok(entry) = dir.file_name().into_string() else { continue };
            if !is_entry_name(&entry) {
                continue;
            }
            for file in std::fs::read_dir(dir.path()).into_iter().flatten().flatten() {
                match file.file_name().into_string() {
                    Ok(name) if crate::secrets::is_lower_hex(&name, 64) => {
                        index.entry(name).or_default().push(entry.clone())
                    }
                    // Left by a stop in the middle of a write.
                    Ok(name) if name.starts_with(".tmp-") => drop(std::fs::remove_file(file.path())),
                    _ => {}
                }
            }
            found.insert(entry);
        }
        *self.lock() = index;
        found
    }
}

impl LocalArticles for Store {
    fn has(&self, id: &str) -> bool {
        let index = self.lock();
        !index.is_empty() && index.contains_key(&self.article_name(id))
    }

    fn read(&self, id: &str) -> Option<Article> {
        let file = self.article_name(id);
        let entries = self.lock().get(&file)?.clone();
        entries.iter().find_map(|entry| {
            let sealed = std::fs::read(self.root.join(entry).join(&file)).ok()?;
            decode(&self.key.decrypt(&sealed, &aad(entry, &file)).ok()?)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn article() -> Article {
        Article {
            name: "Secret.Name.rar".into(),
            part: 2,
            total: Some(9),
            file_size: 100,
            begin: 40,
            data: Bytes::from_static(b"the plain bytes of a film"),
            crc_verified: true,
        }
    }

    #[test]
    fn articles_are_sealed_under_keyed_names_and_found_after_a_restart() {
        let dir = crate::testutil::tempdir().unwrap();
        let key = Arc::new(SecretKey::from_bytes([1; 32]));
        let store = Store::new(dir.path().join("offline"), Arc::clone(&key));
        let entry = store.entry_name(&[7; 32]);
        store.create(&entry).unwrap();
        assert!(!store.has("a@t"));
        let size = store.write(&entry, "a@t", &article()).unwrap();
        assert_eq!(store.stored(&entry, "a@t"), Some(size));

        let file = std::fs::read_dir(dir.path().join("offline").join(&entry)).unwrap().next().unwrap().unwrap();
        let on_disk = std::fs::read(file.path()).unwrap();
        for plain in [&b"plain bytes"[..], b"Secret.Name"] {
            assert!(!on_disk.windows(plain.len()).any(|w| w == plain), "sealed");
        }
        assert!(!file.file_name().to_string_lossy().contains("a@t"));

        let again = Store::new(dir.path().join("offline"), key);
        assert!(!again.has("a@t"), "not scanned yet");
        assert_eq!(again.scan(), HashSet::from([entry.clone()]));
        let got = again.read("a@t").unwrap();
        assert_eq!((got.name.as_str(), got.part, got.total, got.begin), ("Secret.Name.rar", 2, Some(9), 40));
        assert_eq!((got.file_size, &got.data[..], got.crc_verified), (100, &article().data[..], true));

        let other = Store::new(dir.path().join("offline"), Arc::new(SecretKey::from_bytes([2; 32])));
        other.scan();
        assert!(other.read("a@t").is_none(), "another key finds nothing");

        std::fs::write(file.path(), b"damaged").unwrap();
        assert!(again.read("a@t").is_none(), "a damaged file is asked of the providers instead");
        again.remove(&entry);
        assert!(!again.has("a@t") && !file.path().exists());
    }

    #[test]
    fn a_name_that_is_no_entry_is_never_deleted() {
        let dir = crate::testutil::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("offline/photos")).unwrap();
        let store = Store::new(dir.path().join("offline"), Arc::new(SecretKey::from_bytes([1; 32])));
        store.remove("photos");
        store.remove("..");
        assert!(store.scan().is_empty());
        assert!(dir.path().join("offline/photos").exists());
    }
}
