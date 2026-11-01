//! TVmaze and Wikidata for real, through the same code a run uses. Ignored: it needs egress, and
//! the Wikidata query takes most of a minute. Run with `cargo test --test discover_catalogs_live
//! -- --ignored --nocapture`.

use predatarr::arr::HttpClient;
use predatarr::date::Date;
use predatarr::discover::model::Catalog;
use predatarr::discover::net::Endpoints;
use predatarr::discover::{tvmaze, wikidata, window};

fn range() -> (i64, i64) {
    window::window(Date::today(), 2, 14)
}

#[tokio::test]
#[ignore = "needs egress to api.tvmaze.com"]
async fn tvmaze_lists_season_premieres_with_tvdb_ids() {
    let http = HttpClient::new(None).unwrap();
    let (from, to) = range();
    let found = tvmaze::fetch(&http, &Endpoints::production(), from, to).await.unwrap();
    let with_id = found.candidates.iter().filter(|c| c.listed_tvdb.is_some()).count();
    println!("{} candidates, {with_id} with a TVDB id, {} skipped", found.candidates.len(), found.skipped);
    assert!(found.candidates.len() > 20);
    assert!(with_id > 10);
    assert!(found.candidates.iter().all(|c| c.catalog == Catalog::Series));
    assert!(found.candidates.iter().all(|c| !c.genres.iter().any(|g| g == "Anime")));
}

#[tokio::test]
#[ignore = "needs egress to query.wikidata.org"]
async fn wikidata_lists_upcoming_films_with_tmdb_ids() {
    let http = HttpClient::new(None).unwrap();
    let (from, to) = range();
    let found = wikidata::fetch(&http, &Endpoints::production(), from, to).await.unwrap();
    println!("{} candidates, {} skipped", found.candidates.len(), found.skipped);
    for c in found.candidates.iter().take(3) {
        println!("{} {:?} {:?} {:?}", c.title(), c.start, c.genres, c.language);
    }
    assert!(found.candidates.len() > 20);
    assert!(found.candidates.iter().all(|c| c.listed_tmdb.is_some() && c.catalog == Catalog::Movies));
}
