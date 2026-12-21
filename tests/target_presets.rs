//! Target presets: export and import (docs/specs/target-presets.md).

use crate::common;

use axum::http::StatusCode;
use common::{get, post};
use serde_json::{Value, json};

/// A target that uses every part of the schema.
fn full(name: &str) -> Value {
    json!({
        "name": name,
        "accept": [
            { "audio": { "all_of": ["deu", "$original"] }, "subtitles": { "any_of": ["eng"], "forced": "include" } },
            { "audio": { "any_of": ["deu"] } },
        ],
        "quality": { "min_resolution": 1080, "reject_low_sources": true },
        "undetermined_audio": "fail",
        "undetermined_subtitles": "fail",
        "upgrade_until": 1,
        "hunt": { "hunt_audio": true },
    })
}

fn preset(targets: &[Value]) -> Value {
    json!({ "format": "predatarr-target-preset", "version": 1, "targets": targets })
}

/// Every key anywhere in a JSON value.
fn keys(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            for (k, v) in m {
                out.push(k.clone());
                keys(v, out);
            }
        }
        Value::Array(a) => a.iter().for_each(|v| keys(v, out)),
        _ => {}
    }
}

#[tokio::test]
async fn a_preset_goes_out_without_ids_or_instances_and_comes_back_in() {
    let app = common::app_with_user(&[]).await;
    let cookie = app.login().await;
    let created = app.send(post("/api/v1/targets", full("German dub")).cookie(&cookie)).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.raw);
    let id = created.body["id"].as_i64().unwrap();
    // An instance that uses the target: the file must not tell of it.
    sqlx::query("INSERT INTO instance (kind, name, base_url, api_key_enc, allow_http, enabled, settings_json, created_at, updated_at) VALUES ('radarr', 'private-name', 'http://10.1.2.3:7878', x'00', 1, 1, '{}', 0, 0)")
        .execute(&app.state.db)
        .await
        .unwrap();

    let out = app.send(get(&format!("/api/v1/targets/export?ids={id}")).cookie(&cookie)).await;
    assert_eq!(out.status, StatusCode::OK, "{}", out.raw);
    assert_eq!(out.body["format"], "predatarr-target-preset");
    assert_eq!(out.body["version"], 1);
    let mut all = Vec::new();
    keys(&out.body, &mut all);
    for banned in ["id", "used_by", "updated_at", "instance_id", "base_url", "api_key", "token"] {
        assert!(!all.iter().any(|k| k == banned), "{banned} leaked into {}", out.raw);
    }
    assert!(!out.raw.contains("private-name") && !out.raw.contains("10.1.2.3"));
    assert_eq!(out.body["targets"][0]["name"], "German dub");

    // What went out comes back in as an equal target, under a free name: the name is taken.
    let back = app.send(post("/api/v1/targets/import", out.body.clone()).cookie(&cookie)).await;
    assert_eq!(back.status, StatusCode::OK, "{}", back.raw);
    assert_eq!(back.body["imported"], true);
    assert_eq!(back.body["targets"][0]["saved_as"], "German dub (2)");
    let new_id = back.body["targets"][0]["id"].as_i64().unwrap();
    let again = app.send(get(&format!("/api/v1/targets/{new_id}")).cookie(&cookie)).await;
    let (mut a, mut b) = (created.body["definition"].clone(), again.body["definition"].clone());
    a["name"] = Value::Null;
    b["name"] = Value::Null;
    assert_eq!(a, b, "the definition survives the round trip");
    assert_eq!(again.body["used_by"], json!([]), "an import assigns nothing");
    assert!(app.audit_actions().await.contains(&"target_imported".to_owned()));
}

#[tokio::test]
async fn export_without_ids_holds_every_target_and_unknown_ids_are_refused() {
    let app = common::app_with_user(&[]).await;
    let cookie = app.login().await;
    for n in ["A", "B"] {
        assert_eq!(app.send(post("/api/v1/targets", full(n)).cookie(&cookie)).await.status, StatusCode::CREATED);
    }
    let all = app.send(get("/api/v1/targets/export").cookie(&cookie)).await;
    assert_eq!(all.body["targets"].as_array().unwrap().len(), 2);
    for bad in ["ids=9999", "ids=x", "ids=1,1", "ids="] {
        let r = app.send(get(&format!("/api/v1/targets/export?{bad}")).cookie(&cookie)).await;
        assert!(r.status == StatusCode::NOT_FOUND || r.status == StatusCode::BAD_REQUEST, "{bad}: {}", r.raw);
    }
    assert_eq!(app.send(get("/api/v1/targets/export")).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn one_bad_entry_refuses_the_whole_file_and_says_which() {
    let app = common::app_with_user(&[]).await;
    let cookie = app.login().await;
    let mut bad = full("Bad");
    bad["quality"]["min_resolution"] = json!(999);
    let r = app.send(post("/api/v1/targets/import", preset(&[full("Good"), bad])).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.raw);
    assert_eq!(r.body["imported"], false);
    assert!(r.body["targets"][0]["error"].is_null());
    assert!(r.body["targets"][1]["error"].as_str().unwrap().contains("min_resolution"));
    let list = app.send(get("/api/v1/targets").cookie(&cookie)).await;
    assert_eq!(list.body.as_array().unwrap().len(), 0, "nothing was created");
}

#[tokio::test]
async fn names_within_a_file_and_against_stored_ones_get_free_names() {
    let app = common::app_with_user(&[]).await;
    let cookie = app.login().await;
    assert_eq!(app.send(post("/api/v1/targets", full("Mine")).cookie(&cookie)).await.status, StatusCode::CREATED);
    let long = "x".repeat(64);
    let file = preset(&[full("mine"), full("Mine"), full("New"), full("new"), full(&long), full(&long)]);
    let r = app.send(post("/api/v1/targets/import", file).cookie(&cookie)).await;
    assert_eq!(r.body["imported"], true, "{}", r.raw);
    let saved: Vec<String> = r.body["targets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["saved_as"].as_str().unwrap_or(t["name"].as_str().unwrap()).to_owned())
        .collect();
    assert_eq!(&saved[..4], ["mine (2)", "Mine (3)", "New", "new (2)"]);
    assert_eq!(saved[4], long);
    assert!(saved[5].ends_with(" (2)") && saved[5].chars().count() <= 64, "{}", saved[5]);
}

#[tokio::test]
async fn files_that_are_not_presets_are_refused() {
    let app = common::app_with_user(&[]).await;
    let cookie = app.login().await;
    let wrong_version = json!({ "format": "predatarr-target-preset", "version": 2, "targets": [full("A")] });
    let wrong_format = json!({ "format": "other", "version": 1, "targets": [full("A")] });
    let extra = json!({ "format": "predatarr-target-preset", "version": 1, "targets": [full("A")], "instance": 1 });
    let mut with_id = full("A");
    with_id["id"] = json!(5);
    let too_many = preset(&(0..21).map(|n| full(&format!("T{n}"))).collect::<Vec<_>>());
    for body in [wrong_version, wrong_format, extra, preset(&[with_id]), preset(&[]), too_many] {
        let r = app.send(post("/api/v1/targets/import", body.clone()).cookie(&cookie)).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{body}: {}", r.raw);
    }
    let list = app.send(get("/api/v1/targets").cookie(&cookie)).await;
    assert_eq!(list.body.as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn the_cap_of_targets_holds_for_an_import() {
    let app = common::app_with_user(&[]).await;
    let cookie = app.login().await;
    for n in 0..195 {
        sqlx::query("INSERT INTO target (name, definition_json, updated_at) VALUES (?, '{}', 0)")
            .bind(format!("t{n}"))
            .execute(&app.state.db)
            .await
            .unwrap();
    }
    let six = preset(&(0..6).map(|n| full(&format!("Six {n}"))).collect::<Vec<_>>());
    let r = app.send(post("/api/v1/targets/import", six).cookie(&cookie)).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST, "{}", r.raw);
    let five = preset(&(0..5).map(|n| full(&format!("Five {n}"))).collect::<Vec<_>>());
    assert_eq!(app.send(post("/api/v1/targets/import", five).cookie(&cookie)).await.body["imported"], true);
}
