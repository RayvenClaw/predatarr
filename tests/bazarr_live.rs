//! The Bazarr client against a real Bazarr (1.6). Skipped unless pointed at one:
//!
//!   docker network create --internal probe-net
//!   docker run -d --name probe-bazarr --network probe-net … lscr.io/linuxserver/bazarr
//!   (a language profile 1 with German, and a movie with radarrId 7 missing German; see
//!    docs/specs/bazarr.md "Checking against a real Bazarr")
//!   docker run --rm --network probe-net -e PREDATARR_TEST_BAZARR_URL=http://probe-bazarr:6767 \
//!     -e PREDATARR_TEST_BAZARR_KEY=… <dev image> cargo test --test bazarr_live -- --ignored

use predatarr::arr::{HttpClient, validate_base_url};
use predatarr::bazarr::client::{BazarrClient, BazarrError, Want};
use predatarr::secrets::SecretString;

fn client(key_override: Option<&str>) -> Option<BazarrClient> {
    let url = std::env::var("PREDATARR_TEST_BAZARR_URL").ok()?;
    let key = std::env::var("PREDATARR_TEST_BAZARR_KEY").ok()?;
    let base = validate_base_url(&url, true).unwrap();
    let http = HttpClient::new(None).unwrap();
    Some(BazarrClient::new(&http, base, SecretString::from(key_override.map_or(key, str::to_owned))))
}

#[tokio::test]
#[ignore = "needs a real Bazarr; see the header"]
async fn the_client_speaks_to_a_real_bazarr() {
    let Some(c) = client(None) else { panic!("set PREDATARR_TEST_BAZARR_URL and PREDATARR_TEST_BAZARR_KEY") };
    let version = c.status().await.unwrap();
    assert!(version.starts_with("1."), "{version}");

    let movies = c.movies(&[7, 999]).await.unwrap();
    assert_eq!(movies.len(), 1, "only the movie Bazarr knows comes back");
    assert_eq!((movies[0].radarr_id, movies[0].profile_id), (7, Some(1)));
    let missing = &movies[0].missing_subtitles;
    assert_eq!(
        (missing[0].code2.as_str(), missing[0].code3.as_str(), missing[0].forced, missing[0].hi),
        ("de", "deu", false, false)
    );
    assert!(c.episodes(&[999]).await.unwrap().is_empty());

    let profiles = c.profiles().await.unwrap();
    let german = profiles.iter().find(|p| p.profile_id == 1).expect("profile 1");
    assert_eq!(german.items[0].language, "de");
    assert!(c.idle().await.unwrap().is_some(), "Bazarr 1.6 has a job queue");

    let want = Want { code2: "de".into(), forced: false, hi: false };
    c.download_movie(7, &want).await.unwrap();
    c.download_episode(1, 999, &want).await.unwrap();

    let bad = client(Some("not-the-key")).unwrap();
    assert!(matches!(bad.status().await, Err(BazarrError::Auth(401))));
}
