//! A viewer watches the NZB library and nothing else (SPEC §8.1.2).

use crate::common;

use axum::http::{Method, StatusCode};
use common::*;
use predatarr::http::viewer;
use serde_json::json;

async fn with_viewer(env: &[(&str, &str)]) -> (TestApp, String, String) {
    let app = app_with_user(env).await;
    let admin = app.login().await;
    let r = app
        .send(
            post("/api/v1/users", json!({ "username": "kid", "password": PASSWORD, "role": "viewer" })).cookie(&admin),
        )
        .await;
    assert_eq!((r.status, &r.body["role"]), (StatusCode::CREATED, &json!("viewer")), "{}", r.raw);
    let kid = app.login_as("kid", PASSWORD).await;
    (app, admin, kid)
}

#[tokio::test]
async fn every_endpoint_but_the_listed_ones_is_closed() {
    let (app, _, kid) = with_viewer(&[]).await;
    let doc = serde_json::to_value(predatarr::http::openapi()).unwrap();
    // Open without a sign-in, so no role applies.
    let public = |op: &serde_json::Value| op["security"] == json!([{}]) || op["security"] == json!([]);
    let (mut closed, mut open) = (0, 0);
    for (path, item) in doc["paths"].as_object().unwrap() {
        for (method, op) in item.as_object().unwrap() {
            if public(op) || path == "/api/v1/auth/logout" {
                continue;
            }
            let m: Method = method.to_uppercase().parse().unwrap();
            let url = path
                .replace("{id}", "1")
                .replace("{key}", "k")
                .replace("{n}", "1")
                .replace("{c}", "1")
                .replace("{r}", "1")
                .replace("{k}", "1")
                .replace("{file}", "1.m4s")
                .replace("{name}", "x")
                .replace("{sid}", "1")
                .replace("{series}", "1")
                .replace("{indexer_id}", "1")
                .replace("{cover}", "poster");
            let r = app.send(req(m.clone(), &url).body("{}".into()).cookie(&kid)).await;
            let refused = r.body["error"]["code"] == "viewer_role";
            assert_eq!(refused, !viewer::may(&m, path), "{m} {path}: {} {}", r.status, r.raw);
            if refused {
                assert_eq!(r.status, StatusCode::FORBIDDEN);
                closed += 1;
            } else {
                assert!(r.status.as_u16() < 500, "{m} {path}: {}", r.raw);
                open += 1;
            }
        }
    }
    assert!(closed > 150 && open > 25, "{closed} closed, {open} open");
    for path in
        ["/api/v1/openapi.json", "/api/v1/reference", "/api/v1/nope", "/api/v1/nzb-library/../items", "/api/v1//items"]
    {
        let r = app.send(get(path).cookie(&kid)).await;
        assert!(matches!(r.status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND), "{path}: {}", r.status);
    }
}

#[tokio::test]
async fn a_viewer_sees_the_library_and_their_own_account() {
    let (app, admin, kid) = with_viewer(&[("PREDATARR_BASE_PATH", "/")]).await;
    let me = app.send(get("/api/v1/auth/me").cookie(&kid)).await.body;
    assert_eq!((&me["name"], &me["role"]), (&json!("kid"), &json!("viewer")));
    assert_eq!(app.send(get("/api/v1/auth/me").cookie(&admin)).await.body["role"], "admin");
    assert_eq!(app.send(get("/api/v1/nzb-library").cookie(&kid)).await.status, StatusCode::OK);
    let change = json!({ "current_password": PASSWORD, "new_password": "another long password" });
    let r = app.send(post("/api/v1/auth/password", change).cookie(&kid)).await;
    assert!(r.status.is_success(), "{}", r.raw);
}

#[tokio::test]
async fn roles_change_at_once_and_an_admin_always_remains() {
    let (app, admin, kid) = with_viewer(&[]).await;
    let users = app.send(get("/api/v1/users").cookie(&admin)).await.body;
    let id =
        |name: &str| users.as_array().unwrap().iter().find(|u| u["username"] == name).unwrap()["id"].as_i64().unwrap();
    let role = |who: i64, role: &str| patch(&format!("/api/v1/users/{who}"), json!({ "role": role }));

    let r = app.send(role(id("admin"), "viewer").cookie(&admin)).await;
    assert_eq!((r.status, &r.body["error"]["code"]), (StatusCode::CONFLICT, &json!("cannot_demote_self")));
    assert_eq!(app.send(role(id("kid"), "owner").cookie(&admin)).await.status, StatusCode::BAD_REQUEST);

    // Promoted: the old session ends, the next one may do everything.
    assert_eq!(app.send(role(id("kid"), "admin").cookie(&admin)).await.status, StatusCode::NO_CONTENT);
    assert_eq!(app.send(get("/api/v1/auth/me").cookie(&kid)).await.status, StatusCode::UNAUTHORIZED);
    let kid = app.login_as("kid", PASSWORD).await;
    assert_eq!(app.send(get("/api/v1/instances").cookie(&kid)).await.status, StatusCode::OK);

    // They demote the other admin, and are then the last one.
    assert_eq!(app.send(role(id("admin"), "viewer").cookie(&kid)).await.status, StatusCode::NO_CONTENT);
    use predatarr::db::auth::{Deleted, RoleSet, delete_user, set_role};
    assert_eq!(set_role(&app.state.db, id("kid"), "viewer").await.unwrap(), RoleSet::LastAdmin);
    assert_eq!(delete_user(&app.state.db, id("kid")).await.unwrap(), Deleted::Last);
    assert_eq!(delete_user(&app.state.db, id("admin")).await.unwrap(), Deleted::Done, "a viewer can go");
}

#[tokio::test]
async fn behind_a_proxy_a_viewer_of_that_name_stays_one() {
    let env = [("PREDATARR_AUTH_MODE", "proxy"), ("PREDATARR_TRUSTED_PROXIES", "192.0.2.1/32")];
    let app = app(&env).await;
    app.add_user("kid", PASSWORD).await;
    sqlx::query("UPDATE \"user\" SET role = 'viewer'").execute(&app.state.db).await.unwrap();
    let as_user = |name: &'static str| get("/api/v1/instances").peer("192.0.2.1:443").header("remote-user", name);
    assert_eq!(app.send(as_user("dad")).await.status, StatusCode::OK);
    assert_eq!(app.send(as_user("Kid")).await.status, StatusCode::FORBIDDEN, "names compare without case");
}

/// Many identity proxies send an e-mail address as the user: without a user of that name to make a
/// viewer, such a person could only ever be an admin.
#[tokio::test]
async fn behind_a_proxy_a_person_known_by_address_can_be_a_viewer() {
    let env = [("PREDATARR_AUTH_MODE", "proxy"), ("PREDATARR_TRUSTED_PROXIES", "192.0.2.1/32")];
    let app = app(&env).await;
    let new = json!({ "username": "kid+tv@home.example", "password": PASSWORD, "role": "viewer" });
    let made = app
        .send(
            post("/api/v1/users", new)
                .peer("192.0.2.1:443")
                .header("remote-user", "dad@home.example")
                .header("host", "predatarr.test"),
        )
        .await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.raw);
    let as_user = |name: &'static str| get("/api/v1/instances").peer("192.0.2.1:443").header("remote-user", name);
    assert_eq!(app.send(as_user("dad@home.example")).await.status, StatusCode::OK);
    assert_eq!(app.send(as_user("kid+tv@home.example")).await.status, StatusCode::FORBIDDEN);
}

/// Behind a proxy a name without a user is an admin, so giving up a viewer's name must not raise it.
#[tokio::test]
async fn behind_a_proxy_a_viewer_who_is_deleted_or_renamed_does_not_become_an_admin() {
    use predatarr::db::auth::{Deleted, Renamed, delete_user, rename_user, set_role};
    let env = [("PREDATARR_AUTH_MODE", "proxy"), ("PREDATARR_TRUSTED_PROXIES", "192.0.2.1/32")];
    let app = app(&env).await;
    let db = &app.state.db;
    app.add_user("dad", PASSWORD).await;
    let id = async |name: &str| predatarr::db::auth::find_user(db, name).await.unwrap().unwrap().id;
    let seen = async |name: &str| {
        app.send(get("/api/v1/instances").peer("192.0.2.1:443").header("remote-user", name)).await.status
    };
    app.add_user("kid", PASSWORD).await;
    set_role(db, id("kid").await, "viewer").await.unwrap();
    assert_eq!(rename_user(db, id("kid").await, "teen").await.unwrap(), Renamed::Done);
    assert_eq!((seen("KID").await, seen("teen").await), (StatusCode::FORBIDDEN, StatusCode::FORBIDDEN), "renamed");
    assert_eq!(delete_user(db, id("teen").await).await.unwrap(), Deleted::Done);
    assert_eq!(seen("teen").await, StatusCode::FORBIDDEN, "deleted");
    assert_eq!(seen("stranger").await, StatusCode::OK, "a name never restricted is an admin, as before");
    // A user of that name decides again, and so does the last role they had.
    app.add_user("teen", PASSWORD).await;
    assert_eq!(seen("teen").await, StatusCode::OK);
    assert_eq!(delete_user(db, id("teen").await).await.unwrap(), Deleted::Done);
    assert_eq!(seen("teen").await, StatusCode::OK);
}
