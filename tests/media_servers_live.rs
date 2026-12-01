//! Against a real Jellyfin in a throwaway container (ignored; see docs/specs/media-servers.md §7):
//! `MEDIA_LIVE_URL` = its address over http, `MEDIA_LIVE_KEY` = an API key, `MEDIA_LIVE_TMDB` = the
//! TMDB id of a movie in one of its libraries (a folder named `Title (Year) [tmdbid-N]`).

use predatarr::mediaserver::{Server, ServerConfig, ServerKind, Title};

fn env(k: &str) -> String {
    std::env::var(k).unwrap_or_else(|_| panic!("{k} is not set"))
}

#[tokio::test]
#[ignore]
async fn a_real_jellyfin_finds_the_title_by_its_id_and_refreshes_it() {
    let config = ServerConfig { url: env("MEDIA_LIVE_URL"), token: env("MEDIA_LIVE_KEY") };
    let http = predatarr::arr::HttpClient::new(None).unwrap();
    let server = Server { kind: ServerKind::Jellyfin, config: &config, http: &http };
    assert_eq!(server.check().await, Ok(()), "the key is accepted");
    let tmdb: i64 = env("MEDIA_LIVE_TMDB").parse().unwrap();
    let movie = |n| Title { series: false, tmdb: Some(n), tvdb: None, imdb: None };
    // One title it knows, one it does not: the second is "not found", never another title's refresh.
    assert_eq!(server.refresh(&[movie(tmdb), movie(1)]).await, Ok((1, 1)));
    let wrong = ServerConfig { token: "not-the-key".into(), ..config.clone() };
    let server = Server { kind: ServerKind::Jellyfin, config: &wrong, http: &http };
    assert_eq!(server.check().await, Err("auth_failed"));
}
