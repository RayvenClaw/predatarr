//! The completeness check of a Usenet release before the *arr gets it (indexer-proxy spec §5.8): a
//! real chain of a mock Newznab indexer, a mock news server behind TLS, a provider, a linked
//! instance and its `/dl` links.

use crate::common;

use axum::http::{Method, StatusCode};
use common::indexer::{CAPS, UPSTREAM_KEY, xml};
use common::*;
use predatarr::usenet::mock::{Fault, MockServer as News, serve_tls};
use serde_json::json;
use wiremock::matchers::{method, path, path_regex, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const RSS: &str = "t=movie&cat=2000,2040&extended=1&offset=0&limit=100";
const PARTS: u32 = 40;

/// Posts a `PARTS`-part file on the news server; the NZB lists it.
fn post_file(news: &std::sync::Arc<News>, prefix: &str) -> String {
    let mut segs = String::new();
    for n in 1..=PARTS {
        let id = format!("{prefix}{n}@t");
        news.add_article(&id, vec![b'x'; 64]);
        segs += &format!(r#"<segment bytes="64" number="{n}">{id}</segment>"#);
    }
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"><file poster="p" date="1" subject="[1/1] - &quot;film.mkv&quot; yEnc (1/{PARTS})"><groups><group>alt.binaries.x</group></groups><segments>{segs}</segments></file></nzb>"#
    )
}

async fn newznab(nzbs: [String; 2]) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "caps"))
        .respond_with(xml(CAPS.to_owned()))
        .mount(&server)
        .await;
    let host = server.uri();
    let items: String = (0..2)
        .map(|i| {
            format!(
                r#"<item><title>Some.Movie.2020.1080p.WEB.x264-GRP{i}</title><guid>nzb-{i}</guid>
<link>{host}/nzb/{i}.nzb?apikey={UPSTREAM_KEY}</link><pubDate>Mon, 19 Oct 2026 10:00:00 +0000</pubDate><size>{size}</size><category>2040</category>
<enclosure url="{host}/nzb/{i}.nzb?apikey={UPSTREAM_KEY}" length="{size}" type="application/x-nzb"/></item>"#,
                size = 1_500_000_000u64 + i
            )
        })
        .collect();
    let feed = format!(r#"<?xml version="1.0"?><rss version="2.0"><channel><title>m</title>{items}</channel></rss>"#);
    Mock::given(method("GET"))
        .and(path("/api"))
        .and(query_param("t", "movie"))
        .respond_with(xml(feed))
        .mount(&server)
        .await;
    for (i, nzb) in nzbs.into_iter().enumerate() {
        Mock::given(method("GET"))
            .and(path_regex(format!(r"^/nzb/{i}\.nzb$")))
            .respond_with(
                ResponseTemplate::new(200).insert_header("content-type", "application/x-nzb").set_body_string(nzb),
            )
            .mount(&server)
            .await;
    }
    server
}

struct Rig {
    app: TestApp,
    cookie: String,
    instance: i64,
    indexer: i64,
    key: String,
    upstream: MockServer,
    _news: std::sync::Arc<News>,
    _arr: MockServer,
}

impl Rig {
    /// The two `/dl` paths the *arr would get, in feed order.
    async fn links(&self) -> Vec<String> {
        let r = self
            .app
            .send(get(&format!("/torznab/{}/{}/api?{RSS}&apikey={}", self.instance, self.indexer, self.key)))
            .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
        let mut out = Vec::new();
        let mut rest = r.raw.as_str();
        while let Some(i) = rest.find("<link>") {
            rest = &rest[i + 6..];
            let end = rest.find("</link>").unwrap();
            let url = &rest[..end];
            out.push(url[url.find("/torznab/").unwrap()..].to_owned());
            rest = &rest[end..];
        }
        out
    }

    async fn nzb_fetches(&self) -> usize {
        self.upstream.received_requests().await.unwrap().iter().filter(|r| r.url.path().starts_with("/nzb/")).count()
    }

    async fn check_counts(&self) -> serde_json::Value {
        let s = self.app.send(get("/api/v1/indexers/stats?days=1").cookie(&self.cookie)).await;
        assert_eq!(s.status, StatusCode::OK, "{}", s.raw);
        s.body["indexers"][0]["grab_check"].clone()
    }
}

/// Two releases: the first whole, three quarters of the second taken down.
async fn rig(with_provider: bool) -> Rig {
    let news = News::new();
    let whole = post_file(&news, "w-");
    let gone = post_file(&news, "g-");
    for n in 1..=PARTS {
        if n % 4 != 0 {
            news.fault(&format!("g-{n}@t"), Fault::Missing);
        }
    }
    let (port, ca) = serve_tls(&news).await;
    let upstream = newznab([whole, gone]).await;
    let app = app_with_user(&[]).await;
    let cookie = app.login().await;
    let arr = arr::radarr().await;
    let instance = arr::add_instance(&app.state, "radarr", &arr.uri()).await;
    let created = app
        .send(
            post(
                "/api/v1/indexers",
                json!({ "name": "nzb", "protocol": "usenet", "base_url": upstream.uri(), "allow_http": true, "api_key": UPSTREAM_KEY }),
            )
            .cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.raw);
    let indexer = created.body["id"].as_i64().unwrap();
    let linked = app
        .send(
            req(Method::PUT, &format!("/api/v1/instances/{instance}/indexers/{indexer}"))
                .body("{}".into())
                .cookie(&cookie),
        )
        .await;
    assert_eq!(linked.status, StatusCode::OK, "{}", linked.raw);
    let k = app.send(post(&format!("/api/v1/instances/{instance}/proxy-key/rotate"), json!({})).cookie(&cookie)).await;
    let key = k.body["proxy_key"].as_str().unwrap().to_owned();
    if with_provider {
        let p = app
            .send(
                post(
                    "/api/v1/usenet/providers",
                    json!({ "name": "local", "host": "localhost", "port": port, "username": "u", "password": "pw", "ca_pem": ca, "max_connections": 8 }),
                )
                .cookie(&cookie),
            )
            .await;
        assert_eq!(p.status, StatusCode::CREATED, "{}", p.raw);
    }
    Rig { app, cookie, instance, indexer, key, upstream, _news: news, _arr: arr }
}

#[tokio::test]
async fn an_incomplete_release_is_gone_for_the_arr_and_a_whole_one_goes_through() {
    let r = rig(true).await;
    let settings = r.app.send(get("/api/v1/usenet/settings").cookie(&r.cookie)).await;
    assert_eq!(settings.body["grab_check"], true, "on by default: {}", settings.raw);
    let links = r.links().await;
    assert_eq!(links.len(), 2);

    let whole = r.app.send(get(&links[0])).await;
    assert_eq!(whole.status, StatusCode::OK, "{}", whole.raw);
    assert!(whole.raw.contains("<nzb"));

    // 404: the *arr takes the release for gone and tries the next one (spec §5.4, §5.8).
    let gone = r.app.send(get(&links[1])).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND, "{}", gone.raw);
    let fetched = r.nzb_fetches().await;
    assert_eq!(fetched, 2);

    // The verdict is remembered: a second try costs no grab and no check.
    let again = r.app.send(get(&links[1])).await;
    assert_eq!(again.status, StatusCode::NOT_FOUND);
    assert_eq!(r.nzb_fetches().await, fetched, "no second fetch from the indexer");

    let c = r.check_counts().await;
    assert_eq!(
        (c["checked"].as_i64(), c["incomplete"].as_i64(), c["unchecked"].as_i64()),
        (Some(2), Some(2), Some(0)),
        "{c}"
    );

    // The request log names the code, never a key.
    let log = r.app.send(get("/api/v1/indexers/requests?kind=grab").cookie(&r.cookie)).await;
    assert!(log.raw.contains("release_incomplete"), "{}", log.raw);
    assert!(!log.raw.contains(UPSTREAM_KEY));
    // The per-day usage (and the AI API, which serves the same route) carries the counters.
    let u = r.app.send(get(&format!("/api/v1/indexers/{}/usage?days=1", r.indexer)).cookie(&r.cookie)).await;
    assert_eq!(u.body["days"][0]["grab_incomplete"], 2, "{}", u.raw);
}

#[tokio::test]
async fn switched_off_or_without_a_provider_nothing_is_checked() {
    let r = rig(true).await;
    let off = r
        .app
        .send(
            req(Method::PATCH, "/api/v1/usenet/settings")
                .body(json!({ "grab_check": false }).to_string())
                .cookie(&r.cookie),
        )
        .await;
    assert_eq!(off.status, StatusCode::OK, "{}", off.raw);
    assert_eq!(off.body["grab_check"], false);
    let links = r.links().await;
    assert_eq!(r.app.send(get(&links[1])).await.status, StatusCode::OK, "off: served as before");

    let bare = rig(false).await;
    let links = bare.links().await;
    assert_eq!(bare.app.send(get(&links[1])).await.status, StatusCode::OK, "no provider: served as before");
    let c = bare.check_counts().await;
    assert_eq!(c["checked"], 0, "{c}");
}
