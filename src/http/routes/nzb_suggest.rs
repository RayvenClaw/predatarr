//! Suggested names, folders and posters for saved NZBs (docs/specs/nzb-library.md, Suggestions).
//! The preview changes nothing; the apply call recomputes the proposal for the ids the user chose,
//! so a client never supplies the names it ends up applying. Release and folder names are in the
//! answers (they are the user's own data) and nowhere else: the audit log holds counts.

use std::collections::{HashMap, HashSet};

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use utoipa::ToSchema;

use crate::db::auth::audit;
use crate::db::nzb_library::{self as db, EntryRow, FolderError, StoredImage, UNSORTED};
use crate::http::auth::Principal;
use crate::http::{ApiError, ApiJson, AppState, ErrorBody};
use crate::suggest::{self, Kind, MovieFolders};

use super::nzb_library::IMAGE_MAX_BYTES;
use super::valid_id;

/// Entries one request may name: the library's own limit.
const MAX_IDS: usize = db::MAX_ENTRIES as usize;
const NAME_MAX: usize = 255;

#[derive(Deserialize, ToSchema, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MovieRule {
    /// Movies stay where they are (the default).
    None,
    /// One folder per release year, `Movies 2019`.
    Year,
}

impl From<MovieRule> for MovieFolders {
    fn from(r: MovieRule) -> Self {
        match r {
            MovieRule::None => MovieFolders::None,
            MovieRule::Year => MovieFolders::Year,
        }
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NzbSuggestRequest {
    /// The entries to look at; leave out for every entry (up to 5000).
    pub ids: Option<Vec<i64>>,
    /// What to do with movies. Series always get one folder each.
    pub movie_folders: Option<MovieRule>,
}

#[derive(Serialize, ToSchema)]
pub struct NzbSuggestion {
    pub id: i64,
    /// The name now.
    pub name: String,
    /// The clean name, only when it differs from the name now.
    pub suggested_name: Option<String>,
    /// `movie`, `series`, or `unknown` (nothing is proposed for those).
    pub kind: String,
    /// The folder to move it to, only for an entry still in Unsorted.
    pub folder_name: Option<String>,
    /// That folder's id when it exists already; `null` means it is created on apply.
    pub folder_id: Option<i64>,
    /// The Library title whose cover would become the poster (the entry has none yet).
    pub poster_title_id: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct NzbSuggestPreview {
    pub items: Vec<NzbSuggestion>,
    /// Entries read as a movie or a series, whatever would change.
    pub recognised: usize,
    /// Folders that would be created.
    pub new_folders: usize,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NzbSuggestApply {
    /// The entries the user chose from the preview.
    pub ids: Vec<i64>,
    pub movie_folders: Option<MovieRule>,
    pub rename: bool,
    pub folders: bool,
    pub posters: bool,
}

#[derive(Serialize, ToSchema, Default)]
pub struct NzbSuggestResult {
    pub renamed: usize,
    pub moved: usize,
    pub folders_created: usize,
    pub posters: usize,
    /// Changes that could not be made (a full library of folders, a cover that is not there).
    pub skipped: usize,
}

/// The folder for a name: the shallowest folder whose name has the same letters and digits.
struct Folders {
    by_key: HashMap<String, i64>,
}

impl Folders {
    fn new(rows: &[db::FolderRow]) -> Self {
        let parent: HashMap<i64, Option<i64>> = rows.iter().map(|f| (f.id, f.parent_id)).collect();
        let depth = |mut id: i64| {
            let mut d = 0usize;
            while let Some(Some(p)) = parent.get(&id) {
                d += 1;
                id = *p;
                if d > db::MAX_DEPTH + 1 {
                    break;
                }
            }
            d
        };
        let mut best: HashMap<String, (usize, i64)> = HashMap::new();
        for f in rows {
            let k = suggest::key(&f.name);
            if k.is_empty() {
                continue;
            }
            let cand = (depth(f.id), f.id);
            best.entry(k).and_modify(|b| *b = (*b).min(cand)).or_insert(cand);
        }
        Self { by_key: best.into_iter().map(|(k, (_, id))| (k, id)).collect() }
    }
}

struct Planned {
    entry: EntryRow,
    read: Option<suggest::Read>,
    name: Option<String>,
    folder: Option<String>,
    poster: Option<i64>,
}

fn clean(name: String) -> Option<String> {
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    let name = name.trim();
    (!name.is_empty() && name.chars().count() <= NAME_MAX).then(|| name.to_owned())
}

/// The cover to take: a Library title of the right kind with the same name (and year for a movie).
fn cover_for(read: &suggest::Read, titles: &HashMap<String, Vec<&db::TitleRef>>) -> Option<i64> {
    let list = titles.get(&suggest::key(&read.title))?;
    list.iter()
        .find(|t| match read.kind {
            Kind::Series => t.kind == "series",
            Kind::Movie => {
                t.kind == "movie" && (t.year.is_none() || read.year.is_none() || t.year == read.year.map(i64::from))
            }
            Kind::Unknown => false,
        })
        .map(|t| t.id)
}

async fn plan(st: &AppState, ids: Option<&[i64]>, movies: MovieFolders) -> Result<Vec<Planned>, ApiError> {
    let mut entries = db::list(&st.db).await?;
    if let Some(ids) = ids {
        let want: HashSet<i64> = ids.iter().copied().collect();
        entries.retain(|e| want.contains(&e.id));
    }
    let wants_posters = entries.iter().any(|e| e.poster_version.is_none());
    let title_rows = if wants_posters { db::titles_with_poster(&st.db).await? } else { Vec::new() };
    let mut titles: HashMap<String, Vec<&db::TitleRef>> = HashMap::new();
    for t in &title_rows {
        titles.entry(suggest::key(&t.title)).or_default().push(t);
    }
    Ok(entries
        .into_iter()
        .map(|entry| {
            let read = suggest::read(&entry.name);
            let name = read.as_ref().and_then(suggest::Read::display_name).and_then(clean).filter(|n| *n != entry.name);
            // Only what still sits in Unsorted is filed: a folder the user chose is theirs.
            let folder = read.as_ref().filter(|_| entry.folder_id == UNSORTED).and_then(|r| r.folder_name(movies));
            let poster = read.as_ref().filter(|_| entry.poster_version.is_none()).and_then(|r| cover_for(r, &titles));
            Planned { entry, read, name, folder, poster }
        })
        .collect())
}

fn checked_ids(ids: &[i64]) -> Result<(), ApiError> {
    if ids.len() > MAX_IDS {
        return Err(ApiError::invalid("Too many entries."));
    }
    ids.iter().try_for_each(|id| valid_id(*id).map(|_| ()))
}

/// What the suggestions would change, for the whole library or the entries named. Nothing is changed.
#[utoipa::path(
    post, path = "/api/v1/nzb-library/suggest", tag = "nzb-library", request_body = NzbSuggestRequest,
    responses((status = 200, body = NzbSuggestPreview), (status = 400, body = ErrorBody)),
)]
pub async fn suggest_nzb_names(
    State(st): State<AppState>,
    _: Principal,
    ApiJson(req): ApiJson<NzbSuggestRequest>,
) -> Result<Json<NzbSuggestPreview>, ApiError> {
    if let Some(ids) = &req.ids {
        checked_ids(ids)?;
    }
    let movies: MovieFolders = req.movie_folders.unwrap_or(MovieRule::None).into();
    let planned = plan(&st, req.ids.as_deref(), movies).await?;
    let folders = Folders::new(&db::folders(&st.db).await?);
    let recognised = planned.iter().filter(|p| p.read.as_ref().is_some_and(|r| r.kind != Kind::Unknown)).count();
    let mut new: HashSet<String> = HashSet::new();
    let mut items = Vec::new();
    for p in planned {
        let folder_id = p.folder.as_ref().and_then(|f| folders.by_key.get(&suggest::key(f)).copied());
        if let (Some(f), None) = (&p.folder, folder_id) {
            new.insert(suggest::key(f));
        }
        if p.name.is_none() && p.folder.is_none() && p.poster.is_none() {
            continue;
        }
        let kind = match p.read.as_ref().map(|r| r.kind) {
            Some(Kind::Movie) => "movie",
            Some(Kind::Series) => "series",
            _ => "unknown",
        };
        items.push(NzbSuggestion {
            id: p.entry.id,
            name: p.entry.name,
            suggested_name: p.name,
            kind: kind.to_owned(),
            folder_name: p.folder,
            folder_id,
            poster_title_id: p.poster,
        });
    }
    Ok(Json(NzbSuggestPreview { items, recognised, new_folders: new.len() }))
}

/// Applies the suggestions the user ticked, recomputed on the server. Folders are created as needed,
/// one per name.
#[utoipa::path(
    post, path = "/api/v1/nzb-library/suggest/apply", tag = "nzb-library", request_body = NzbSuggestApply,
    responses((status = 200, body = NzbSuggestResult), (status = 400, body = ErrorBody)),
)]
pub async fn apply_nzb_suggestions(
    State(st): State<AppState>,
    p: Principal,
    ApiJson(req): ApiJson<NzbSuggestApply>,
) -> Result<Json<NzbSuggestResult>, ApiError> {
    checked_ids(&req.ids)?;
    if req.ids.is_empty() {
        return Err(ApiError::invalid("Choose at least one entry."));
    }
    let movies: MovieFolders = req.movie_folders.unwrap_or(MovieRule::None).into();
    let planned = plan(&st, Some(&req.ids), movies).await?;
    let mut folders = Folders::new(&db::folders(&st.db).await?);
    let mut out = NzbSuggestResult::default();
    let now = crate::now();
    for item in planned {
        let id = item.entry.id;
        if let (true, Some(name)) = (req.rename, &item.name) {
            if db::rename(&st.db, id, name).await? {
                out.renamed += 1;
            } else {
                out.skipped += 1;
            }
        }
        if let (true, Some(folder)) = (req.folders, &item.folder) {
            let key = suggest::key(folder);
            let target = match folders.by_key.get(&key) {
                Some(id) => Some(*id),
                None => match db::create_folder(&st.db, None, folder, now).await {
                    Ok(new) => {
                        folders.by_key.insert(key, new);
                        out.folders_created += 1;
                        Some(new)
                    }
                    Err(FolderError::Db(e)) => return Err(e.into()),
                    Err(_) => None,
                },
            };
            match target {
                Some(t) if db::move_entry(&st.db, id, t).await.is_ok() => out.moved += 1,
                _ => out.skipped += 1,
            }
        }
        if let (true, Some(title)) = (req.posters, item.poster) {
            match cover_image(&st, title).await {
                Some(image) if db::set_poster(&st.db, id, &image).await? => out.posters += 1,
                _ => out.skipped += 1,
            }
        }
    }
    audit(
        &st.db,
        now,
        &p.actor(),
        "nzb_library.suggest_apply",
        None,
        json!({ "renamed": out.renamed, "moved": out.moved, "folders_created": out.folders_created, "posters": out.posters }),
    )
    .await?;
    Ok(Json(out))
}

/// A Library title's cached poster, as a stored poster. It is already an image the *arr served and
/// predatarr checked by its first bytes; only its size is held to the poster limit here.
async fn cover_image(st: &AppState, title_id: i64) -> Option<StoredImage> {
    let image = st.images.get(title_id, "poster").await.ok()?;
    if image.bytes.len() > IMAGE_MAX_BYTES {
        return None;
    }
    let image_version = crate::hex::encode(&Sha256::digest(&image.bytes)[..16]);
    Some(StoredImage { image_type: image.content_type.to_owned(), image_version, image: image.bytes })
}
