use axum::body::{Body, to_bytes};
use axum::http::Request;
use serde_json::{Value, json};
use tower::ServiceExt;

use nullradix_app::backups::{LastRestore, RestoreOutcome};
use nullradix_domain::Timestamp;

use crate::tests::{
    TestApi, as_person, bearer, in_run, in_session, open_session, send, test_api_beside,
    test_api_on_disk as test_api,
};

fn with_json(request: axum::http::request::Builder, body: &Value) -> Request<Body> {
    request
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

async fn call(
    api: &TestApi,
    request: axum::http::request::Builder,
    body: Option<Value>,
) -> (u16, Value) {
    let request = bearer(request, &api.token);
    let request = match body {
        Some(body) => with_json(request, &body),
        None => request.body(Body::empty()).unwrap(),
    };
    let (status, _, json) = send(&api.router, request).await;
    (status.as_u16(), json)
}

async fn as_cookie(
    api: &TestApi,
    cookie: &str,
    request: axum::http::request::Builder,
    body: &Value,
) -> (u16, Value) {
    let (status, _, json) = send(&api.router, with_json(as_person(request, cookie), body)).await;
    (status.as_u16(), json)
}

async fn confirmed(api: &TestApi) -> String {
    let cookie = open_session(api).await;
    let code = api.auth.create_step_up_code().unwrap();
    let (status, _) = as_cookie(
        api,
        &cookie,
        Request::post("/api/v1/auth/step-up"),
        &json!({ "code": code.expose() }),
    )
    .await;
    assert_eq!(status, 200);
    cookie
}

async fn made(api: &TestApi) -> String {
    let (status, json) = call(api, Request::post("/api/v1/backups"), None).await;
    assert_eq!(status, 201, "{json}");
    json["name"].as_str().unwrap().to_owned()
}

fn problem(status: u16, json: &Value) -> (u16, &str) {
    (status, json["code"].as_str().unwrap_or_default())
}

#[tokio::test]
async fn a_backup_now_is_listed_and_downloads_as_a_database() {
    let api = test_api().await;
    let (status, empty) = call(&api, Request::get("/api/v1/backups"), None).await;
    assert_eq!(status, 200);
    assert_eq!(empty["items"], json!([]));
    assert_eq!(empty["settings"]["keep"], 7);
    assert_eq!(empty["settings"]["keepSafety"], 7);
    assert_eq!(empty["settings"]["intervalHours"], 24);
    assert_eq!(empty["settings"]["version"], Value::Null);
    assert_eq!(empty["restoring"], false);
    let project = json!({ "name": "Kept in the copy", "key": "KEPT" });
    assert_eq!(
        call(&api, Request::post("/api/v1/projects"), Some(project))
            .await
            .0,
        201
    );
    let request = bearer(Request::post("/api/v1/backups"), &api.token)
        .body(Body::empty())
        .unwrap();
    let response = api.router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), 201);
    let location = response.headers()["location"].to_str().unwrap().to_owned();
    let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    let created: Value = serde_json::from_slice(&body).unwrap();
    let name = created["name"].as_str().unwrap();
    assert_eq!(created["reason"], "manual");
    assert_eq!(location, format!("/api/v1/backups/{name}/file"));
    let (_, listed) = call(&api, Request::get("/api/v1/backups"), None).await;
    assert_eq!(listed["items"][0]["name"], name);
    assert!(listed["items"][0]["size"].as_u64().unwrap() > 0);
    let request = bearer(Request::get(&location), &api.token)
        .body(Body::empty())
        .unwrap();
    let response = api.router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.headers()["content-type"],
        "application/vnd.sqlite3"
    );
    let disposition = response.headers()["content-disposition"].to_str().unwrap();
    assert!(disposition.contains(name));
    let bytes = to_bytes(response.into_body(), 64 * 1024 * 1024)
        .await
        .unwrap();
    assert!(bytes.starts_with(b"SQLite format 3\0"));
    let needle = b"Kept in the copy";
    assert!(bytes.windows(needle.len()).any(|window| window == needle));
    let (status, json) = call(
        &api,
        Request::get("/api/v1/backups/nullradix.db/file"),
        None,
    )
    .await;
    assert_eq!(problem(status, &json), (404, "backup-not-found"));
    api.store.close().await;
}

#[tokio::test]
async fn agents_neither_back_up_nor_download_nor_change_settings_nor_restore() {
    let api = test_api().await;
    let name = made(&api).await;
    let settings = json!({ "enabled": true, "intervalHours": 12, "keep": 3, "keepSafety": 9 });
    for mark in [in_run, in_session] {
        let requests = [
            mark(bearer(Request::post("/api/v1/backups"), &api.token))
                .body(Body::empty())
                .unwrap(),
            mark(bearer(
                Request::get(format!("/api/v1/backups/{name}/file")),
                &api.token,
            ))
            .body(Body::empty())
            .unwrap(),
            with_json(
                mark(bearer(Request::put("/api/v1/settings/backups"), &api.token)),
                &settings,
            ),
            with_json(
                mark(bearer(Request::post("/api/v1/backups/restore"), &api.token)),
                &json!({ "file": name, "confirm": name }),
            ),
        ];
        for request in requests {
            let (status, _, json) = send(&api.router, request).await;
            assert_eq!(
                problem(status.as_u16(), &json),
                (403, "decision-needs-person")
            );
        }
    }
    assert!(!api.shutdown.is_cancelled());
    api.store.close().await;
}

#[tokio::test]
async fn settings_are_checked_versioned_and_a_new_folder_needs_a_confirmation() {
    let api = test_api().await;
    let put = || Request::put("/api/v1/settings/backups");
    let (status, json) = call(
        &api,
        put(),
        Some(json!({ "enabled": true, "intervalHours": 0, "keep": 7, "keepSafety": 7 })),
    )
    .await;
    assert_eq!(problem(status, &json), (422, "backup-settings-invalid"));
    assert_eq!(json["errors"][0]["field"], "intervalHours");
    let body = json!({ "enabled": true, "intervalHours": 6, "keep": 7, "keepSafety": 7 });
    let (status, saved) = call(&api, put(), Some(body.clone())).await;
    assert_eq!(status, 200);
    assert_eq!(saved["settings"]["version"], 1);
    assert!(saved["nextDue"].is_number());
    let (status, json) = call(&api, put(), Some(body)).await;
    assert_eq!(problem(status, &json), (409, "version-conflict"));

    let folder = api.backups_dir.path().join("elsewhere");
    let text = folder.to_string_lossy().into_owned();
    let moved = json!({ "enabled": true, "intervalHours": 6, "keep": 7, "keepSafety": 7, "folder": text, "version": 1 });
    let (status, json) = call(&api, put(), Some(moved.clone())).await;
    assert_eq!(problem(status, &json), (403, "command-change-needs-person"));
    assert_eq!(json["errors"][0]["field"], "folder");
    let plain = open_session(&api).await;
    let (status, json) = as_cookie(&api, &plain, put(), &moved).await;
    assert_eq!(problem(status, &json), (403, "step-up-required"));
    let cookie = confirmed(&api).await;
    let (status, json) = as_cookie(&api, &cookie, put(), &moved).await;
    assert_eq!(status, 200, "{json}");
    assert_eq!(json["folder"], text.as_str());
    // keeping the folder needs no confirmation
    let kept = json!({ "enabled": true, "intervalHours": 8, "keep": 7, "keepSafety": 7, "folder": text, "version": 2 });
    assert_eq!(call(&api, put(), Some(kept)).await.0, 200);
    let share = json!({ "enabled": true, "intervalHours": 8, "keep": 7, "keepSafety": 7, "folder": "//nas/backups", "version": 3 });
    let (status, json) = as_cookie(&api, &cookie, put(), &share).await;
    assert_eq!(problem(status, &json), (422, "network-path-refused"));
    assert_eq!(json["errors"][0]["field"], "folder");
    api.store.close().await;
}

#[tokio::test]
async fn a_restore_from_the_browser_needs_a_confirmed_session_and_the_typed_name() {
    let api = test_api().await;
    let name = made(&api).await;
    let restore = || Request::post("/api/v1/backups/restore");
    let body = json!({ "file": name, "confirm": name });
    let plain = open_session(&api).await;
    let (status, json) = as_cookie(&api, &plain, restore(), &body).await;
    assert_eq!(problem(status, &json), (403, "step-up-required"));
    assert_eq!(json["errors"][0]["field"], "confirm");
    let cookie = confirmed(&api).await;
    let typo = json!({ "file": name, "confirm": "yes" });
    let (status, json) = as_cookie(&api, &cookie, restore(), &typo).await;
    assert_eq!(problem(status, &json), (422, "backup-confirm-mismatch"));
    let path = api.backups_dir.path().join("backups").join(&name);
    let by_path = json!({ "file": path.to_string_lossy(), "confirm": name });
    let (status, json) = as_cookie(&api, &cookie, restore(), &by_path).await;
    assert_eq!(problem(status, &json), (422, "backup-name-invalid"));
    assert!(!api.shutdown.is_cancelled());
    let (status, json) = as_cookie(&api, &cookie, restore(), &body).await;
    assert_eq!(status, 202, "{json}");
    assert_eq!(json["source"], name.as_str());
    assert!(json["schema"].as_i64().unwrap() > 0);
    assert!(api.shutdown.is_cancelled());
    let (_, listed) = call(&api, Request::get("/api/v1/backups"), None).await;
    assert_eq!(listed["restoring"], true);
    let (status, json) = call(&api, restore(), Some(body)).await;
    assert_eq!(problem(status, &json), (409, "backup-restore-pending"));
    let request = api.backups.take_restore().await.unwrap().unwrap();
    assert!(request.staged.is_file());
    api.store.close().await;
}

#[tokio::test]
async fn a_terminal_restores_a_local_file_by_its_path() {
    let api = test_api().await;
    let name = made(&api).await;
    let restore = || Request::post("/api/v1/backups/restore");
    let path = api.backups_dir.path().join("backups").join(&name);
    let copy = api.backups_dir.path().join("old.db");
    std::fs::copy(&path, &copy).unwrap();
    let junk = api.backups_dir.path().join("junk.db");
    std::fs::write(&junk, b"no database").unwrap();
    let body = json!({ "file": junk.to_string_lossy(), "confirm": "junk.db" });
    let (status, json) = call(&api, restore(), Some(body)).await;
    assert_eq!(problem(status, &json), (422, "backup-damaged"));
    assert_eq!(json["errors"][0]["field"], "file");
    let missing = api.backups_dir.path().join("gone.db");
    let body = json!({ "file": missing.to_string_lossy(), "confirm": "gone.db" });
    let (status, json) = call(&api, restore(), Some(body)).await;
    assert_eq!(problem(status, &json), (404, "backup-not-found"));
    assert!(!api.shutdown.is_cancelled());
    let body = json!({ "file": copy.to_string_lossy(), "confirm": "old.db" });
    let (status, json) = call(&api, restore(), Some(body)).await;
    assert_eq!(status, 202, "{json}");
    assert_eq!(json["source"], "old.db");
    assert!(api.shutdown.is_cancelled());
    api.store.close().await;
}

#[tokio::test]
async fn fewer_backups_or_safety_copies_or_no_schedule_need_a_confirmed_person_but_more_do_not() {
    let api = test_api().await;
    let put = || Request::put("/api/v1/settings/backups");
    let more = json!({ "enabled": true, "intervalHours": 24, "keep": 9, "keepSafety": 9 });
    let (status, saved) = call(&api, put(), Some(more)).await;
    assert_eq!(status, 200, "{saved}");
    for (body, field) in [
        (
            json!({ "enabled": true, "intervalHours": 24, "keep": 3, "keepSafety": 9, "version": 1 }),
            "keep",
        ),
        (
            json!({ "enabled": true, "intervalHours": 24, "keep": 9, "keepSafety": 3, "version": 1 }),
            "keepSafety",
        ),
        (
            json!({ "enabled": false, "intervalHours": 24, "keep": 9, "keepSafety": 9, "version": 1 }),
            "enabled",
        ),
    ] {
        let (status, json) = call(&api, put(), Some(body.clone())).await;
        assert_eq!(problem(status, &json), (403, "command-change-needs-person"));
        assert_eq!(json["errors"][0]["field"], field);
        let plain = open_session(&api).await;
        let (status, json) = as_cookie(&api, &plain, put(), &body).await;
        assert_eq!(problem(status, &json), (403, "step-up-required"));
    }
    let cookie = confirmed(&api).await;
    let fewer =
        json!({ "enabled": false, "intervalHours": 24, "keep": 3, "keepSafety": 9, "version": 1 });
    let (status, json) = as_cookie(&api, &cookie, put(), &fewer).await;
    assert_eq!(status, 200, "{json}");
    api.store.close().await;
}

#[tokio::test]
async fn deleting_a_backup_needs_a_confirmed_person() {
    let api = test_api().await;
    let name = made(&api).await;
    let path = format!("/api/v1/backups/{name}");
    let (status, json) = call(&api, Request::delete(&path), None).await;
    assert_eq!(problem(status, &json), (403, "command-change-needs-person"));
    let plain = open_session(&api).await;
    let request = as_person(Request::delete(&path), &plain)
        .body(Body::empty())
        .unwrap();
    let (status, _, json) = send(&api.router, request).await;
    assert_eq!(problem(status.as_u16(), &json), (403, "step-up-required"));
    let cookie = confirmed(&api).await;
    let request = as_person(Request::delete(&path), &cookie)
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&api.router, request).await.0, 204);
    let (_, listed) = call(&api, Request::get("/api/v1/backups"), None).await;
    assert_eq!(listed["items"], json!([]));
    let request = as_person(Request::delete(&path), &cookie)
        .body(Body::empty())
        .unwrap();
    let (status, _, json) = send(&api.router, request).await;
    assert_eq!(problem(status.as_u16(), &json), (404, "backup-not-found"));
    api.store.close().await;
}

#[tokio::test]
async fn stopping_the_daemon_drops_a_waiting_restore() {
    let api = test_api().await;
    let name = made(&api).await;
    let body = json!({ "file": name, "confirm": name });
    let restore = Request::post("/api/v1/backups/restore");
    assert_eq!(call(&api, restore, Some(body)).await.0, 202);
    assert_eq!(
        call(&api, Request::post("/api/v1/daemon/stop"), None)
            .await
            .0,
        202
    );
    assert_eq!(api.backups.take_restore().await.unwrap(), None);
    api.store.close().await;
}

const TOKEN: &str = "sk-ant-oat01-never-in-a-backup";

async fn with_a_token(api: &TestApi) {
    let (_, created) = call(
        api,
        Request::post("/api/v1/accounts"),
        Some(json!({ "name": "Max" })),
    )
    .await;
    let id = created["id"].as_str().unwrap();
    let cookie = confirmed(api).await;
    let (status, json) = as_cookie(
        api,
        &cookie,
        Request::put(format!("/api/v1/accounts/{id}/run-token")),
        &json!({ "token": TOKEN, "version": 1 }),
    )
    .await;
    assert_eq!(status, 200, "{json}");
}

fn restore_of(outcome: RestoreOutcome) -> LastRestore {
    LastRestore {
        at: Timestamp::from_millis(5),
        source: String::from("nullradix-20261204-101500-000-manual.db"),
        outcome,
        detail: String::from("restored"),
        safety: None,
    }
}

#[tokio::test]
async fn a_backup_holds_the_token_only_as_ciphertext() {
    let api = test_api().await;
    with_a_token(&api).await;
    let name = made(&api).await;
    let bytes = std::fs::read(api.backups_dir.path().join("backups").join(&name)).unwrap();
    assert!(bytes.starts_with(b"SQLite format 3\0"));
    let holds = |needle: &[u8]| bytes.windows(needle.len()).any(|window| window == needle);
    assert!(holds(b"Max"), "the copy holds the account");
    assert!(!holds(TOKEN.as_bytes()), "no plaintext token in the copy");
    assert!(!holds(b"sk-ant-oat01"), "no token prefix in the copy");
    api.store.close().await;
}

#[tokio::test]
async fn the_last_restore_says_whether_this_machine_holds_the_data_key() {
    let api = test_api().await;
    with_a_token(&api).await;
    let (_, before) = call(&api, Request::get("/api/v1/backups"), None).await;
    assert_eq!(before["lastRestore"], Value::Null);
    api.backups
        .record_restore(&restore_of(RestoreOutcome::Restored))
        .await
        .unwrap();

    let (_, same) = call(&api, Request::get("/api/v1/backups"), None).await;
    assert_eq!(same["lastRestore"]["vaultKeyPresent"], true);

    let copied = test_api_beside(&api).await;
    let (_, empty) = call(&copied, Request::get("/api/v1/backups"), None).await;
    assert_eq!(empty["lastRestore"]["outcome"], "restored");
    assert_eq!(empty["lastRestore"]["vaultKeyPresent"], false);
    copied.store.close().await;
    api.store.close().await;
}

#[tokio::test]
async fn a_restore_without_a_vault_has_no_key_to_miss_and_a_refused_one_says_nothing() {
    let api = test_api().await;
    api.backups
        .record_restore(&restore_of(RestoreOutcome::Restored))
        .await
        .unwrap();
    let (_, none) = call(&api, Request::get("/api/v1/backups"), None).await;
    assert_eq!(none["lastRestore"]["vaultKeyPresent"], true);

    api.backups
        .record_restore(&restore_of(RestoreOutcome::Refused))
        .await
        .unwrap();
    let (_, listed) = call(&api, Request::get("/api/v1/backups"), None).await;
    assert_eq!(listed["lastRestore"]["outcome"], "refused");
    assert_eq!(listed["lastRestore"]["vaultKeyPresent"], Value::Null);
    api.store.close().await;
}
