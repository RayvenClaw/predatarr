//! Cover images of the library, fetched from the *arr once per version and kept on disk under
//! `<data dir>/library-images/<instance id>/` (docs/specs/library-browser.md §4).
//!
//! The *arr appends `lastWrite` to every cover's URL and changes it whenever the image changes, so
//! a stored file named by that version is current for as long as the title's row says so. Posters
//! are fetched ahead after a sync; other covers when a page first asks for them.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::stream::{self, StreamExt};
use tokio::sync::{Semaphore, broadcast};

use super::CoverRef;
use crate::arr::client::{ArrError, POSTER_CAP, Size};
use crate::arr::models::cover_api_path;
use crate::db::{library as lib, media as db};
use crate::hunt::sync::{SyncError, client_for};
use crate::hunt::{Deps, Event};

/// *arr image requests at once, over all instances: the grid asks for dozens at a time.
const FETCHES: usize = 6;
/// Posters fetched ahead at once per instance, beside the GUI's own requests.
const WARM_CONCURRENCY: usize = 3;
/// How long after a library change the posters are fetched ahead (and stale files removed).
const WARM_DELAY: Duration = Duration::from_secs(20);
/// The first pass after start, for libraries synced before the cache existed.
const FIRST_WARM: Duration = Duration::from_secs(30);

#[derive(Debug, thiserror::Error)]
pub enum ImageError {
    #[error("no such image")]
    NotFound,
    #[error(transparent)]
    Arr(#[from] ArrError),
    #[error("the *arr's answer is not an image")]
    NotImage,
    #[error("no client for the instance: {0}")]
    Client(#[from] SyncError),
    #[error("database: {0}")]
    Db(#[from] sqlx::Error),
}

/// Recognize JPEG, PNG and WebP by their magic bytes; nothing else is served.
pub fn image_type(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0xFF, 0xD8, 0xFF, ..] => Some("image/jpeg"),
        [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, ..] => Some("image/png"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

/// The copy the *arr resizes a cover to that is still sharp where it is shown: `poster-500.jpg` for
/// `poster.jpg` in the grid and on the detail page. `fanart-360.jpg` for `fanart.jpg`, only ever the
/// detail page's faded backdrop, where the difference does not show and a full image costs up to
/// megabytes per title opened. Banners and logos have no size of use and are fetched whole.
fn resized(path: &str) -> Option<String> {
    let (dir, file) = path.rsplit_once('/')?;
    let (stem, ext) = file.rsplit_once('.')?;
    let size = match stem {
        "poster" => "poster-500",
        "fanart" => "fanart-360",
        _ => return None,
    };
    Some(format!("{dir}/{size}.{ext}"))
}

/// `m12-poster-638…`: kind, *arr id, cover type, version. Only characters [`crate::arr::models::cover`]
/// lets through end up in it.
fn file_name(kind: &str, arr_id: i64, cover: &CoverRef) -> String {
    let k = if kind == "movie" { 'm' } else { 's' };
    format!("{k}{arr_id}-{}-{}", cover.cover_type, cover.version)
}

/// An image as it is served.
pub struct Image {
    pub bytes: Vec<u8>,
    pub content_type: &'static str,
    pub version: String,
}

pub struct Images {
    deps: Deps,
    root: PathBuf,
    fetches: Semaphore,
    /// One fetch per file at a time: the grid and the warm pass ask for the same posters.
    inflight: Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>,
    /// Instances whose library changed since the last warm pass.
    dirty: Mutex<HashSet<i64>>,
}

impl Images {
    pub fn new(deps: Deps, data_dir: &Path) -> Arc<Self> {
        Arc::new(Self {
            deps,
            root: data_dir.join("library-images"),
            fetches: Semaphore::new(FETCHES),
            inflight: Mutex::default(),
            dirty: Mutex::default(),
        })
    }

    fn dir(&self, instance_id: i64) -> PathBuf {
        self.root.join(instance_id.to_string())
    }

    /// A cover of a library title (`library_title.id`), from the disk or else from the *arr.
    pub async fn get(&self, title_id: i64, cover_type: &str) -> Result<Image, ImageError> {
        let (instance_id, kind, arr_id, images) =
            db::images_of(&self.deps.db, title_id).await?.ok_or(ImageError::NotFound)?;
        let covers: Vec<CoverRef> = serde_json::from_str(&images).unwrap_or_default();
        let cover = covers.into_iter().find(|c| c.cover_type == cover_type).ok_or(ImageError::NotFound)?;
        let bytes = self.load(instance_id, &kind, arr_id, &cover).await?;
        let content_type = image_type(&bytes).ok_or(ImageError::NotImage)?;
        Ok(Image { bytes, content_type, version: cover.version })
    }

    async fn load(&self, instance_id: i64, kind: &str, arr_id: i64, cover: &CoverRef) -> Result<Vec<u8>, ImageError> {
        let dir = self.dir(instance_id);
        let path = dir.join(file_name(kind, arr_id, cover));
        if let Ok(bytes) = tokio::fs::read(&path).await {
            return Ok(bytes);
        }
        let lock = {
            let mut map = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
            map.entry(path.clone()).or_default().clone()
        };
        let guard = lock.lock().await;
        let result = match tokio::fs::read(&path).await {
            Ok(bytes) => Ok(bytes),
            Err(_) => self
                .fetch(instance_id, cover)
                .await
                .inspect(|bytes| self.store(&dir, &path, kind, arr_id, cover, bytes)),
        };
        drop(guard);
        let mut map = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
        if map.get(&path).is_some_and(|l| Arc::strong_count(l) == 1) {
            map.remove(&path);
        }
        result
    }

    async fn fetch(&self, instance_id: i64, cover: &CoverRef) -> Result<Vec<u8>, ImageError> {
        let inst = lib::get_instance(&self.deps.db, instance_id).await?.ok_or(ImageError::NotFound)?;
        let client = client_for(&self.deps, &inst)?;
        let path = cover_api_path(&cover.path).ok_or(ImageError::NotFound)?;
        let _permit = self.fetches.acquire().await.map_err(|_| ImageError::NotFound)?;
        // An *arr that has not resized the cover (yet) gets asked for the original.
        let small = match resized(&path) {
            Some(p) => client.get_bytes(&p, &[], Size::Normal, POSTER_CAP).await,
            None => Err(ArrError::Status(404)),
        };
        let bytes = match small {
            Err(ArrError::Status(404)) => client.get_bytes(&path, &[], Size::Normal, POSTER_CAP).await,
            other => other,
        }?;
        if image_type(&bytes).is_none() {
            return Err(ImageError::NotImage);
        }
        Ok(bytes)
    }

    /// Write the file whole (a temporary file renamed into place) and drop its older versions. A
    /// failed write only costs the next request a fetch.
    fn store(&self, dir: &Path, path: &Path, kind: &str, arr_id: i64, cover: &CoverRef, bytes: &[u8]) {
        let tmp = dir.join(format!(".tmp-{}", crate::hex::encode(crate::secrets::random_bytes::<8>())));
        let written = std::fs::create_dir_all(dir)
            .and_then(|()| std::fs::write(&tmp, bytes))
            .and_then(|()| std::fs::rename(&tmp, path));
        if let Err(e) = written {
            let _ = std::fs::remove_file(&tmp);
            tracing::warn!(error = %e, dir = %dir.display(), "storing a library image failed");
            return;
        }
        let k = if kind == "movie" { 'm' } else { 's' };
        let prefix = format!("{k}{arr_id}-{}-", cover.cover_type);
        let keep = path.file_name();
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten() {
                let name = e.file_name();
                if Some(name.as_os_str()) != keep && name.to_str().is_some_and(|n| n.starts_with(&prefix)) {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }

    /// Fetch the instance's missing posters and delete the files no title holds any more (old
    /// versions, removed titles). Stops at the first authentication failure.
    pub async fn warm(&self, instance_id: i64) -> Result<usize, ImageError> {
        let titles = db::instance_images(&self.deps.db, instance_id).await?;
        let dir = self.dir(instance_id);
        let mut current: HashSet<String> = HashSet::new();
        let mut missing: Vec<(String, i64, CoverRef)> = Vec::new();
        let on_disk: HashSet<String> = match std::fs::read_dir(&dir) {
            Ok(entries) => entries.flatten().filter_map(|e| e.file_name().into_string().ok()).collect(),
            Err(_) => HashSet::new(),
        };
        for (kind, arr_id, images) in titles {
            for cover in serde_json::from_str::<Vec<CoverRef>>(&images).unwrap_or_default() {
                let name = file_name(&kind, arr_id, &cover);
                if cover.cover_type == "poster" && !on_disk.contains(&name) {
                    missing.push((kind.clone(), arr_id, cover));
                }
                current.insert(name);
            }
        }
        for name in on_disk.iter().filter(|n| !current.contains(*n)) {
            let _ = std::fs::remove_file(dir.join(name));
        }
        let mut fetched = 0;
        let mut results = stream::iter(missing)
            .map(|(kind, arr_id, cover)| async move { self.load(instance_id, &kind, arr_id, &cover).await })
            .buffer_unordered(WARM_CONCURRENCY);
        while let Some(res) = results.next().await {
            match res {
                Ok(_) => fetched += 1,
                Err(ImageError::Arr(e @ ArrError::Auth(_))) => return Err(e.into()),
                Err(ImageError::Client(e)) => return Err(e.into()),
                Err(e) => tracing::debug!(instance = instance_id, error = %e, "fetching a poster ahead failed"),
            }
        }
        Ok(fetched)
    }

    /// Remove the folders of instances that were deleted.
    async fn sweep(&self) -> Result<(), sqlx::Error> {
        let ids: HashSet<String> =
            lib::list_instances(&self.deps.db).await?.into_iter().map(|i| i.id.to_string()).collect();
        if let Ok(entries) = std::fs::read_dir(&self.root) {
            for e in entries.flatten() {
                if e.file_name().to_str().is_some_and(|n| !ids.contains(n)) {
                    let _ = std::fs::remove_dir_all(e.path());
                }
            }
        }
        Ok(())
    }

    async fn pass(&self, ids: impl IntoIterator<Item = i64>) {
        if let Err(e) = self.sweep().await {
            tracing::warn!(error = %e, "listing instances for the image cache failed");
        }
        for id in ids {
            match self.warm(id).await {
                Ok(0) => {}
                Ok(n) => tracing::info!(instance = id, posters = n, "fetched library posters ahead"),
                Err(e) => tracing::warn!(instance = id, error = %e, "fetching library posters ahead failed"),
            }
        }
    }

    /// Fetch posters ahead once after start and after every library change (a sync, a webhook).
    pub fn start(self: &Arc<Self>, mut events: broadcast::Receiver<Event>) {
        let me = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(FIRST_WARM).await;
            match lib::list_instances(&me.deps.db).await {
                Ok(all) => me.pass(all.into_iter().map(|i| i.id)).await,
                Err(e) => tracing::warn!(error = %e, "listing instances for the image cache failed"),
            }
            loop {
                match events.recv().await {
                    Ok(Event::ItemsUpdated { instance_id }) => {
                        me.dirty.lock().unwrap_or_else(|e| e.into_inner()).insert(instance_id);
                    }
                    Ok(_) => continue,
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => return,
                }
                // Gather the burst a sync or a hunt cycle sends, then work through it.
                tokio::time::sleep(WARM_DELAY).await;
                while let Ok(ev) = events.try_recv() {
                    if let Event::ItemsUpdated { instance_id } = ev {
                        me.dirty.lock().unwrap_or_else(|e| e.into_inner()).insert(instance_id);
                    }
                }
                let ids: Vec<i64> = me.dirty.lock().unwrap_or_else(|e| e.into_inner()).drain().collect();
                me.pass(ids).await;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_sizes() {
        let c = CoverRef { cover_type: "poster".into(), path: "/MediaCover/7/poster.jpg".into(), version: "12".into() };
        assert_eq!(file_name("movie", 7, &c), "m7-poster-12");
        assert_eq!(file_name("series", 7, &c), "s7-poster-12");
        assert_eq!(resized("/MediaCover/7/poster.jpg").as_deref(), Some("/MediaCover/7/poster-500.jpg"));
        assert_eq!(resized("/MediaCover/7/fanart.jpg").as_deref(), Some("/MediaCover/7/fanart-360.jpg"));
        assert_eq!(resized("/MediaCover/7/banner.jpg"), None);
        assert_eq!(image_type(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(image_type(b"<html>"), None);
    }
}
