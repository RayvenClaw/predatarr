//! Pictures posted in the NZB of a release found with the manual search, or packed in its archives
//! (docs/specs/indexer-proxy.md §8.8): which files of an NZB are fetched, the work in memory, and the
//! sealed files on disk under `<data dir>/search-images/`. The routes and the download itself are in
//! `routes::search_images`. No name of a release or a picture is logged or stored.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tokio::sync::Semaphore;

use crate::http::picture;
use crate::secrets::SecretKey;
use crate::usenet::nzb::{Nzb, NzbFile};
use crate::vfs::contents::{Class, Contents};
use crate::vfs::detect::{self, Image};
use crate::vfs::release::{Packing, ReleaseError};

/// What the pictures take on disk together, at most.
pub const CACHE_CAP: i64 = 5 << 30;
/// Pictures kept per release.
pub const MAX_IMAGES: usize = 20;
/// The largest picture taken.
pub const MAX_IMAGE_BYTES: u64 = 16 << 20;
/// What one release's pictures take together, at most.
pub const MAX_SET_BYTES: u64 = 64 << 20;
/// Files without a name looked into per release (each costs an article).
pub const MAX_UNNAMED: usize = 8;
/// Releases worked on at once.
const AT_ONCE: usize = 2;
/// Failed releases remembered; older failures are forgotten (they can be asked for again anyway).
const MAX_FAILED: usize = 1_000;
/// yEnc adds about 2 %, and a posted file's articles carry headers: what an image's articles may
/// add up to before it counts as too large without fetching it.
const ENCODED_SLACK: u64 = 64 << 10;

/// Where the work on a release stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Work {
    Queued,
    /// `done` of `total` files looked at.
    Loading {
        done: u32,
        total: u32,
    },
    /// A generic code, never a name.
    Failed(&'static str),
}

/// A file of the NZB that may be a picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Candidate {
    /// Index into the NZB's files.
    pub index: usize,
    /// The subject names a picture; otherwise it names nothing and its first bytes decide.
    pub named: bool,
}

/// The files worth fetching: the named pictures in the NZB's order, then up to [`MAX_UNNAMED`] small
/// files whose subject names no extension at all (obfuscated posts). SVG is never taken.
pub fn candidates(nzb: &Nzb) -> Vec<Candidate> {
    let small = |f: &NzbFile| !f.segments.is_empty() && f.encoded_bytes() <= encoded_max();
    let mut named = Vec::new();
    let mut unnamed = Vec::new();
    for (index, f) in nzb.files.iter().enumerate() {
        if !small(f) {
            continue;
        }
        match f.name_from_subject() {
            Some(n) if detect::image_by_name(n) && !detect::svg_by_name(n) => {
                named.push(Candidate { index, named: true })
            }
            Some(n) if has_extension(n) => {}
            _ => unnamed.push(Candidate { index, named: false }),
        }
    }
    named.truncate(MAX_IMAGES);
    unnamed.truncate(MAX_UNNAMED);
    named.extend(unnamed);
    named
}

/// The encoded size above which a file cannot be a picture this takes.
fn encoded_max() -> u64 {
    MAX_IMAGE_BYTES.saturating_add(MAX_IMAGE_BYTES / 25).saturating_add(ENCODED_SLACK)
}

/// `name.ext` with a short extension of letters and digits (`.rar`, `.r01`, `.par2`, `.7z`).
fn has_extension(name: &str) -> bool {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    base.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty() && (1..=5).contains(&ext.len()) && ext.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

/// Whether the NZB holds something pictures may be packed in: an archive, a split file, or a file
/// whose subject names no extension (an obfuscated post, most often an archive). Only then is the
/// release opened like a stream, which costs an article per posted file.
pub fn may_pack_pictures(nzb: &Nzb) -> bool {
    nzb.files.iter().any(|f| match f.name_from_subject() {
        None => true,
        Some(n) => !has_extension(n) || archive_name(n),
    })
}

/// `.rar`, `.rNN`, `.7z`, `.zip` or a split piece `.NNN`.
fn archive_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    detect::rar_volume_rank(&lower).is_some()
        || detect::split_part(&lower).is_some()
        || lower.ends_with(".7z")
        || lower.ends_with(".zip")
}

/// The entries of an opened release that are pictures packed in an archive or joined from split
/// pieces, in name order, at most [`MAX_IMAGES`]. Files posted as they are come from [`candidates`].
/// The class comes from the entry's first bytes; SVG is never taken.
pub fn packed_pictures(contents: &Contents) -> Vec<usize> {
    contents
        .entries
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            e.class == Class::Image
                && e.packed.packing != Packing::File
                && e.exact
                && (1..=MAX_IMAGE_BYTES).contains(&e.size)
                && !detect::svg_by_name(&e.name)
        })
        .map(|(id, _)| id)
        .take(MAX_IMAGES)
        .collect()
}

/// The code a release's archives that could not be opened fail with, when they were all it had.
pub fn archive_failure(e: &ReleaseError) -> &'static str {
    match e {
        ReleaseError::NeedsPassword => "needs_password",
        ReleaseError::WrongPassword => "wrong_password",
        ReleaseError::Unsupported(_) => "archive_unsupported",
        ReleaseError::Unavailable(_) => "providers_unavailable",
        ReleaseError::Incomplete(_) | ReleaseError::Corrupt(_) | ReleaseError::NoMedia(_) => "incomplete",
    }
}

/// The picture format of a file's first bytes, if this takes it: every raster format a browser
/// shows, never SVG.
pub fn picture_kind(head: &[u8]) -> Option<Image> {
    detect::sniff_image(head).filter(|k| *k != Image::Svg)
}

/// A file put together from its articles, refusing pieces that fall outside it.
pub struct Assembly {
    buf: Vec<u8>,
    covered: u64,
}

impl Assembly {
    /// `None` when the file is empty or larger than [`MAX_IMAGE_BYTES`].
    pub fn new(size: u64) -> Option<Self> {
        if size == 0 || size > MAX_IMAGE_BYTES {
            return None;
        }
        Some(Assembly { buf: vec![0; usize::try_from(size).ok()?], covered: 0 })
    }

    /// Places `data` at `begin`; `false` when it does not fit inside the file.
    pub fn place(&mut self, begin: u64, data: &[u8]) -> bool {
        let Ok(start) = usize::try_from(begin) else { return false };
        let Some(end) = start.checked_add(data.len()) else { return false };
        let Some(slot) = self.buf.get_mut(start..end) else { return false };
        slot.copy_from_slice(data);
        self.covered = self.covered.saturating_add(data.len() as u64);
        true
    }

    /// The file, when its articles cover all of it.
    pub fn finish(self) -> Option<Vec<u8>> {
        (self.covered >= self.buf.len() as u64).then_some(self.buf)
    }
}

/// The work in memory and the pictures on disk.
pub struct SearchImages {
    root: PathBuf,
    work: Mutex<HashMap<String, Work>>,
    gate: Arc<Semaphore>,
    /// One picture is re-encoded at a time: it takes a core and, for a large one, much memory.
    encoder: Semaphore,
}

fn file_aad(file: &str) -> Vec<u8> {
    format!("search_image:{file}").into_bytes()
}

/// A file name this writes: 32 lower hex digits.
fn valid_file(name: &str) -> bool {
    crate::secrets::is_lower_hex(name, 32)
}

impl SearchImages {
    pub fn new(data_dir: &Path) -> Arc<Self> {
        Arc::new(SearchImages {
            root: data_dir.join("search-images"),
            work: Mutex::default(),
            gate: Arc::new(Semaphore::new(AT_ONCE)),
            encoder: Semaphore::new(1),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Work>> {
        self.work.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// How the work on `key` stands; `None` when nothing runs or failed for it.
    pub fn work(&self, key: &str) -> Option<Work> {
        self.lock().get(key).copied()
    }

    /// Takes `key` for a new run: `false` when one is queued or running already. A failure is
    /// replaced.
    pub fn claim(&self, key: &str) -> bool {
        let mut work = self.lock();
        if matches!(work.get(key), Some(Work::Queued | Work::Loading { .. })) {
            return false;
        }
        work.insert(key.to_owned(), Work::Queued);
        true
    }

    pub fn set(&self, key: &str, state: Work) {
        let mut work = self.lock();
        if let Work::Failed(_) = state {
            let failed = work.values().filter(|w| matches!(w, Work::Failed(_))).count();
            if failed >= MAX_FAILED {
                work.retain(|_, w| !matches!(w, Work::Failed(_)));
            }
        }
        work.insert(key.to_owned(), state);
    }

    pub fn done(&self, key: &str) {
        self.lock().remove(key);
    }

    /// A turn to work; [`AT_ONCE`] releases at a time.
    pub async fn turn(&self) -> Option<tokio::sync::OwnedSemaphorePermit> {
        Arc::clone(&self.gate).acquire_owned().await.ok()
    }

    /// The picture as it is to be kept: smaller AVIF where [`picture::shrink`] makes one.
    pub async fn shrink(&self, bytes: Vec<u8>) -> Vec<u8> {
        let _turn = self.encoder.acquire().await;
        let bytes = Arc::new(bytes);
        let input = Arc::clone(&bytes);
        match crate::panics::blocking(move || picture::shrink(&input)).await.flatten() {
            Some(small) => small,
            None => Arc::unwrap_or_clone(bytes),
        }
    }

    /// Seals and writes a picture: its new file name and the bytes it takes on disk.
    pub fn write(&self, secret: &SecretKey, bytes: &[u8]) -> std::io::Result<(String, u64)> {
        let name = crate::hex::encode(crate::secrets::random_bytes::<16>());
        let size = self.write_as(secret, &name, bytes)?;
        Ok((name, size))
    }

    /// Seals `bytes` into the file `name`, replacing it in one step: the bytes it takes on disk.
    fn write_as(&self, secret: &SecretKey, name: &str, bytes: &[u8]) -> std::io::Result<u64> {
        std::fs::create_dir_all(&self.root)?;
        let sealed = secret.encrypt(bytes, &file_aad(name));
        let tmp = self.root.join(format!(".tmp-{name}"));
        let written = std::fs::write(&tmp, &sealed).and_then(|()| std::fs::rename(&tmp, self.root.join(name)));
        if written.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        written.map(|()| sealed.len() as u64)
    }

    /// Re-encodes the pictures stored before pictures were re-encoded, one at a time and each once;
    /// a stop halfway goes on at the next start. Returns how many got smaller.
    pub async fn recompress(&self, db: &sqlx::SqlitePool, secret: &Arc<SecretKey>) -> Result<usize, sqlx::Error> {
        let mut smaller = 0;
        loop {
            let batch = crate::db::search_images::unchecked(db, 32).await?;
            if batch.is_empty() {
                return Ok(smaller);
            }
            for (id, file) in batch {
                let new = match self.read(secret, &file) {
                    Some(bytes) => self.replace(secret, &file, bytes).await,
                    // Gone or not opening: showing it drops its release.
                    None => None,
                };
                smaller += usize::from(new.is_some_and(|n| n.2));
                let stored = new.map(|(mime, size, _)| (mime, size));
                if !crate::db::search_images::set_checked(db, id, stored).await? {
                    // The release was evicted meanwhile.
                    self.remove(std::slice::from_ref(&file));
                }
            }
        }
    }

    /// One stored picture through [`Self::shrink`]: what its file holds now (type, bytes on disk,
    /// whether it got smaller), `None` to leave its row as it is.
    async fn replace(&self, secret: &SecretKey, file: &str, bytes: Vec<u8>) -> Option<(&'static str, i64, bool)> {
        let before = bytes.len();
        let kept = self.shrink(bytes).await;
        let mime = picture_kind(&kept)?.mime();
        let smaller = kept.len() < before;
        let size = if smaller {
            self.write_as(secret, file, &kept)
                .inspect_err(|e| tracing::warn!(error = %e, "rewriting a release picture failed"))
                .ok()?
        } else {
            // Also what a stop between the rewrite and its row left behind.
            std::fs::metadata(self.root.join(file)).ok()?.len()
        };
        Some((mime, i64::try_from(size).unwrap_or(i64::MAX), smaller))
    }

    /// The picture in `file`; `None` when it is gone or does not open.
    pub fn read(&self, secret: &SecretKey, file: &str) -> Option<Vec<u8>> {
        if !valid_file(file) {
            return None;
        }
        let sealed = std::fs::read(self.root.join(file)).ok()?;
        secret.decrypt(&sealed, &file_aad(file)).ok().map(|p| p.to_vec())
    }

    pub fn remove(&self, files: &[String]) {
        for f in files.iter().filter(|f| valid_file(f)) {
            if let Err(e) = std::fs::remove_file(self.root.join(f))
                && e.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!(error = %e, "deleting a cached release picture failed");
            }
        }
    }

    /// Matches the disk with the database: files no row names go (leftovers of a crash, of a rekey,
    /// of a deleted indexer), and so do sets whose files are gone (a restored snapshot).
    pub async fn sweep(&self, db: &sqlx::SqlitePool) -> Result<(usize, usize), sqlx::Error> {
        let rows = crate::db::search_images::all_files(db).await?;
        let named: std::collections::HashSet<&str> = rows.iter().map(|(f, _)| f.as_str()).collect();
        let on_disk: Vec<String> = match std::fs::read_dir(&self.root) {
            Ok(entries) => entries.flatten().filter_map(|e| e.file_name().into_string().ok()).collect(),
            Err(_) => Vec::new(),
        };
        // Only what this writes: a picture or a temporary file.
        let ours = |n: &str| valid_file(n) || n.strip_prefix(".tmp-").is_some_and(valid_file);
        let stray: Vec<&String> = on_disk.iter().filter(|n| ours(n) && !named.contains(n.as_str())).collect();
        for n in &stray {
            let _ = std::fs::remove_file(self.root.join(n));
        }
        let present: std::collections::HashSet<&str> = on_disk.iter().map(String::as_str).collect();
        let mut lost: Vec<&str> =
            rows.iter().filter(|(f, _)| !present.contains(f.as_str())).map(|(_, k)| k.as_str()).collect();
        lost.sort_unstable();
        lost.dedup();
        for key in &lost {
            let files = crate::db::search_images::drop_set(db, key).await?;
            self.remove(&files);
        }
        Ok((stray.len(), lost.len()))
    }

    /// Sweeps once after start, then re-encodes what is not yet.
    pub fn start(self: &Arc<Self>, db: sqlx::SqlitePool, secret: Arc<SecretKey>) {
        let me = Arc::clone(self);
        tokio::spawn(async move {
            match me.sweep(&db).await {
                Ok((0, 0)) => {}
                Ok((files, sets)) => tracing::info!(files, sets, "release picture cache tidied"),
                Err(e) => tracing::warn!(error = %e, "tidying the release picture cache failed"),
            }
            match me.recompress(&db, &secret).await {
                Ok(0) => {}
                Ok(pictures) => tracing::info!(pictures, "stored release pictures re-encoded"),
                Err(e) => tracing::warn!(error = %e, "re-encoding stored release pictures failed"),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usenet::nzb::Segment;

    fn file(subject: &str, bytes: u64) -> NzbFile {
        NzbFile {
            subject: subject.into(),
            poster: "p".into(),
            groups: vec![],
            segments: vec![Segment { number: 1, bytes, id: format!("{subject}@t") }],
        }
    }

    #[test]
    fn named_pictures_and_a_few_unnamed_small_files_are_candidates() {
        let nzb = Nzb::new(vec![
            file(r#"[1/9] "Some.Release.part01.rar" yEnc (1/90)"#, 50_000_000),
            file(r#"[2/9] "Some.Release.par2" yEnc (1/1)"#, 10_000),
            file(r#"[3/9] "cover.JPG" yEnc (1/1)"#, 300_000),
            file(r#"[4/9] "screen.png" yEnc (1/1)"#, 2_000_000),
            file(r#"[5/9] "logo.svg" yEnc (1/1)"#, 1_000),
            file(r#"[6/9] "huge.png" yEnc (1/1)"#, 40_000_000),
            file(r#"[7/9] "Some.Release.nfo" yEnc (1/1)"#, 3_000),
            file(r#"a8f7d6e5c4b3a2f1 yEnc (1/1)"#, 400_000),
            file(r#"[9/9] "a8f7d6e5c4b3a2f1" yEnc (1/1)"#, 400_000),
        ]);
        assert_eq!(
            candidates(&nzb),
            [
                Candidate { index: 2, named: true },
                Candidate { index: 3, named: true },
                Candidate { index: 7, named: false },
                Candidate { index: 8, named: false },
            ]
        );
    }

    #[test]
    fn archives_split_files_and_obfuscated_posts_are_opened_loose_files_are_not() {
        let only = |subject: &str| Nzb::new(vec![file(subject, 1_000)]);
        for packed in [
            r#""Some.Release.part01.rar" yEnc (1/1)"#,
            r#""Some.Release.r00" yEnc (1/1)"#,
            r#""Some.Release.7z" yEnc (1/1)"#,
            r#""Some.Release.ZIP" yEnc (1/1)"#,
            r#""Some.Release.mkv.001" yEnc (1/1)"#,
            "a8f7d6e5c4b3a2f1 yEnc (1/1)",
        ] {
            assert!(may_pack_pictures(&only(packed)), "{packed}");
        }
        for loose in [r#""Some.Release.mkv" yEnc (1/1)"#, r#""cover.jpg" yEnc (1/1)"#, r#""x.par2" yEnc (1/1)"#] {
            assert!(!may_pack_pictures(&only(loose)), "{loose}");
        }
        assert_eq!(archive_failure(&ReleaseError::NeedsPassword), "needs_password");
        assert_eq!(archive_failure(&ReleaseError::Unsupported("solid archive".into())), "archive_unsupported");
    }

    #[test]
    fn the_counts_are_capped() {
        let mut files: Vec<NzbFile> = (0..30).map(|i| file(&format!(r#""p{i}.jpg" yEnc (1/1)"#), 1_000)).collect();
        files.extend((0..12).map(|i| file(&format!("x{i}yz yEnc (1/1)"), 1_000)));
        let picked = candidates(&Nzb::new(files));
        assert_eq!(picked.iter().filter(|c| c.named).count(), MAX_IMAGES);
        assert_eq!(picked.iter().filter(|c| !c.named).count(), MAX_UNNAMED);
    }

    #[test]
    fn a_file_is_whole_only_when_its_articles_cover_it_and_stay_inside() {
        assert!(Assembly::new(0).is_none());
        assert!(Assembly::new(MAX_IMAGE_BYTES + 1).is_none());
        let mut a = Assembly::new(10).unwrap();
        assert!(a.place(0, b"01234"));
        assert!(!a.place(6, b"6789x"), "past the end");
        assert!(!a.place(u64::MAX, b"x"));
        let half = Assembly::new(10).unwrap();
        assert!(half.finish().is_none());
        assert!(a.place(5, b"56789"));
        assert_eq!(a.finish().unwrap(), b"0123456789");
    }

    #[test]
    fn svg_and_unknown_bytes_are_no_picture_here() {
        assert_eq!(picture_kind(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0]), Some(Image::Png));
        assert_eq!(picture_kind(b"<svg xmlns='http://www.w3.org/2000/svg'></svg>"), None);
        assert_eq!(picture_kind(b"Rar!\x1a\x07\x00"), None);
    }

    #[test]
    fn a_failed_release_can_be_claimed_again_a_running_one_cannot() {
        let dir = crate::testutil::tempdir().unwrap();
        let s = SearchImages::new(dir.path());
        assert!(s.claim("k"));
        assert!(!s.claim("k"));
        s.set("k", Work::Loading { done: 1, total: 3 });
        assert!(!s.claim("k"));
        s.set("k", Work::Failed("nzb_unreachable"));
        assert!(s.claim("k"));
        s.done("k");
        assert_eq!(s.work("k"), None);
    }

    #[tokio::test]
    async fn pictures_stored_before_are_re_encoded_once() {
        let dir = crate::testutil::tempdir().unwrap();
        let s = SearchImages::new(dir.path());
        let secret = Arc::new(SecretKey::from_bytes([5; 32]));
        let db = crate::db::open_memory().await.unwrap();
        sqlx::query(
            "INSERT INTO indexer (id, name, protocol, base_url, api_key_enc, created_at, updated_at)
             VALUES (1, 'a', 'usenet', 'https://a', x'00', 0, 0)",
        )
        .execute(&db)
        .await
        .unwrap();
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_fn(200, 100, |x, y| image::Rgb([x as u8, y as u8, 7]))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let (file, size) = s.write(&secret, png.get_ref()).unwrap();
        let (other, other_size) = s.write(&secret, b"\xFF\xD8\xFFno JPEG").unwrap();
        sqlx::query("INSERT INTO search_image_set (link_key, indexer_id, created_at, bytes) VALUES ('k', 1, 0, ?)")
            .bind(i64::try_from(size + other_size).unwrap())
            .execute(&db)
            .await
            .unwrap();
        for (position, (mime, bytes, file)) in
            [("image/png", size, &file), ("image/jpeg", other_size, &other)].into_iter().enumerate()
        {
            sqlx::query("INSERT INTO search_image (link_key, position, mime, bytes, file) VALUES ('k', ?, ?, ?, ?)")
                .bind(i64::try_from(position).unwrap())
                .bind(mime)
                .bind(i64::try_from(bytes).unwrap())
                .bind(file)
                .execute(&db)
                .await
                .unwrap();
        }

        assert_eq!(s.recompress(&db, &secret).await.unwrap(), 1);
        let rows = crate::db::search_images::sets_of(&db, &["k".into()]).await.unwrap().remove("k").unwrap();
        let small = s.read(&secret, &file).unwrap();
        assert_eq!(picture_kind(&small), Some(Image::Avif), "under the same name");
        assert!(rows[0].bytes < i64::try_from(size).unwrap());
        assert_eq!((rows[0].mime.as_str(), rows[1].mime.as_str()), ("image/avif", "image/jpeg"));
        assert_eq!(s.read(&secret, &other).unwrap(), b"\xFF\xD8\xFFno JPEG", "what does not decode stays");
        let (total, _) = crate::db::search_images::usage(&db).await.unwrap();
        assert_eq!(total, rows[0].bytes + rows[1].bytes);
        assert!(crate::db::search_images::unchecked(&db, 10).await.unwrap().is_empty());
        assert_eq!(s.recompress(&db, &secret).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn pictures_are_sealed_on_disk_and_strays_are_swept() {
        let dir = crate::testutil::tempdir().unwrap();
        let s = SearchImages::new(dir.path());
        let secret = SecretKey::from_bytes([5; 32]);
        let (name, size) = s.write(&secret, b"\xFF\xD8\xFFpicture").unwrap();
        assert!(size > 10, "the sealed size, not the picture's");
        let on_disk = std::fs::read(dir.path().join("search-images").join(&name)).unwrap();
        assert!(!on_disk.windows(7).any(|w| w == b"picture"), "sealed");
        assert_eq!(s.read(&secret, &name).unwrap(), b"\xFF\xD8\xFFpicture");
        assert!(s.read(&SecretKey::from_bytes([6; 32]), &name).is_none());
        assert!(s.read(&secret, "../x").is_none());
        let db = crate::db::open_memory().await.unwrap();
        // No row names the file: the sweep deletes it, and leaves files it did not write alone.
        std::fs::write(dir.path().join("search-images").join("keep.txt"), b"x").unwrap();
        assert_eq!(s.sweep(&db).await.unwrap(), (1, 0));
        assert!(s.read(&secret, &name).is_none());
        assert!(dir.path().join("search-images").join("keep.txt").exists());
    }
}
