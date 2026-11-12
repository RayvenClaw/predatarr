//! NZBs the manual search fetched, kept for good (docs/specs/indexer-proxy.md §8.8): Play, Download,
//! Send, Replace, Try another copy and Load images all ask [`manual_grab`], which answers from the
//! kept copy before it asks the indexer. A release is known by its link (`link_key`). The body is
//! sealed like the NZB Library's; no log line names the release.

use std::io::{Read, Write};
use std::time::Instant;

use zeroize::Zeroizing;

use super::torznab::{Grabbed, grab};
use crate::db::indexers::{IndexerRow, RequestAdd};
use crate::db::search_images as db;
use crate::http::AppState;
use crate::indexers::stats;
use crate::indexers::upstream::MAGNET_TYPE;
use crate::secrets::SecretKey;
use crate::usenet::nzb::{self, MAX_NZB_BYTES};

/// The content type a kept NZB is served with.
const NZB_TYPE: &str = "application/x-nzb";

/// The key of the release behind `url` on indexer `indexer_id`: the same link, the same key.
pub fn link_key(indexer_id: i64, url: &str) -> String {
    let mut h = <sha2::Sha256 as sha2::Digest>::new();
    sha2::Digest::update(&mut h, b"search-nzb");
    sha2::Digest::update(&mut h, indexer_id.to_be_bytes());
    sha2::Digest::update(&mut h, url.as_bytes());
    crate::hex::encode(sha2::Digest::finalize(h))
}

/// Whether `s` has the shape of a [`link_key`].
pub fn valid_key(s: &str) -> bool {
    crate::secrets::is_lower_hex(s, 64)
}

/// What a kept NZB's seal is bound to: its link key (`rekey` moves it).
pub fn aad(key: &str) -> Vec<u8> {
    format!("search_nzb:{key}:body").into_bytes()
}

/// `None` only if compressing into memory fails.
pub fn seal(secret: &SecretKey, key: &str, nzb: &[u8]) -> Option<Vec<u8>> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::with_capacity(nzb.len() / 4), flate2::Compression::default());
    z.write_all(nzb).ok()?;
    let compressed = Zeroizing::new(z.finish().ok()?);
    Some(secret.encrypt(&compressed, &aad(key)))
}

/// The NZB, or `None` for a blob that does not open (another key, damage) or inflates past the limit.
pub fn open(secret: &SecretKey, key: &str, sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let compressed = secret.decrypt(sealed, &aad(key)).ok()?;
    let mut out = Zeroizing::new(Vec::with_capacity(compressed.len().saturating_mul(4)));
    flate2::read::ZlibDecoder::new(compressed.as_slice()).take(MAX_NZB_BYTES as u64 + 1).read_to_end(&mut out).ok()?;
    (out.len() <= MAX_NZB_BYTES).then_some(out)
}

/// The kept NZB of `key`, if there is one that opens. One that does not is dropped.
pub async fn kept(st: &AppState, key: &str) -> Option<Vec<u8>> {
    let sealed = match db::nzb_get(&st.db, key).await {
        Ok(Some(s)) => s,
        Ok(None) => return None,
        Err(e) => {
            tracing::warn!(error = %e, "reading a kept NZB failed");
            return None;
        }
    };
    let (secret, owned) = (std::sync::Arc::clone(&st.key), key.to_owned());
    let opened = tokio::task::spawn_blocking(move || open(&secret, &owned, &sealed).map(|b| b.to_vec())).await.ok()?;
    if opened.is_none() {
        tracing::warn!("a kept NZB does not open; the indexer is asked again");
        let _ = db::nzb_forget(&st.db, key).await;
    }
    opened
}

/// Keeps `body` under `key` when it is an NZB. A failure only costs a later download.
async fn keep(st: &AppState, key: &str, indexer_id: i64, body: &[u8]) {
    let (secret, owned, bytes) = (std::sync::Arc::clone(&st.key), key.to_owned(), Zeroizing::new(body.to_vec()));
    let sealed = tokio::task::spawn_blocking(move || {
        nzb::parse(&bytes).ok()?;
        seal(&secret, &owned, &bytes)
    })
    .await
    .ok()
    .flatten();
    let Some(sealed) = sealed else { return };
    if let Err(e) = db::nzb_put(&st.db, key, indexer_id, body.len(), &sealed, crate::now()).await {
        tracing::warn!(error = %e, "keeping a fetched NZB failed");
    }
}

/// The release file behind `url` for a manual action on indexer `ix` (routed through its proxy
/// already). A Usenet release comes from its kept copy when there is one: no budget, no request row,
/// the indexer is not asked. Otherwise it is grabbed and logged as a manual grab, and an NZB is kept.
pub(crate) async fn manual_grab(
    st: &AppState,
    ix: &IndexerRow,
    url: &str,
    title: Option<&str>,
) -> Result<Grabbed, &'static str> {
    let usenet = ix.protocol == "usenet";
    let key = link_key(ix.id, url);
    if usenet && let Some(body) = kept(st, &key).await {
        return Ok(Grabbed { body, content_type: NZB_TYPE.to_owned(), origin: "kept" });
    }
    let started = Instant::now();
    let fetched = grab(st, ix, url, None).await;
    st.indexers.log_request(RequestAdd {
        at: crate::now(),
        instance_id: None,
        indexer_id: ix.id,
        kind: "grab",
        source: "manual",
        query: None,
        title: title.map(str::to_owned),
        origin: fetched.as_ref().map_or("error", |f| f.origin),
        error: fetched.as_ref().err().copied(),
        ms: stats::millis(started.elapsed()),
        releases: 0,
        filtered: 0,
        extras: 0,
    });
    if usenet
        && let Ok(file) = &fetched
        && file.content_type != MAGNET_TYPE
    {
        keep(st, &key, ix.id, &file.body).await;
    }
    fetched
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_has_one_key_and_another_link_or_indexer_another() {
        let a = link_key(1, "https://x/nzb/1");
        assert!(valid_key(&a));
        assert_eq!(a, link_key(1, "https://x/nzb/1"));
        assert_ne!(a, link_key(2, "https://x/nzb/1"));
        assert_ne!(a, link_key(1, "https://x/nzb/2"));
        assert!(!valid_key("ABC") && !valid_key(&"g".repeat(64)) && !valid_key(&a.to_uppercase()));
    }

    #[test]
    fn a_kept_nzb_opens_only_with_its_key_and_its_link() {
        let secret = SecretKey::from_bytes([3; 32]);
        let body = b"<nzb>the same words the same words</nzb>".repeat(40);
        let key = link_key(1, "https://x/a");
        let sealed = seal(&secret, &key, &body).unwrap();
        assert!(sealed.len() < body.len(), "compressed");
        assert!(!sealed.windows(5).any(|w| w == b"<nzb>"));
        assert_eq!(open(&secret, &key, &sealed).unwrap().as_slice(), body.as_slice());
        assert!(open(&SecretKey::from_bytes([4; 32]), &key, &sealed).is_none());
        assert!(open(&secret, &link_key(1, "https://x/b"), &sealed).is_none(), "it cannot move to another link");
        let library = crate::stream::source::seal_body(&secret, &[0; 32], &body).unwrap();
        assert!(open(&secret, &key, &library).is_none(), "nor be taken for a library body");
    }
}
