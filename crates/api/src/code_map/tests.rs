use axum::body::{Body, to_bytes};
use axum::http::Request;
use nullradix_app::code_map::CodeIndexRepository;
use nullradix_domain::{IndexState, SymbolKind};
use serde_json::{Value, json};
use tower::ServiceExt as _;

use super::fixture::{self, Mapped, call, mapped, mapped_with, rust_file, sym};
use crate::tests::{TestApi, as_person, bearer, in_run, open_session, send};

/// A GET with the token; the answer may be larger than the helper of the other tests reads.
async fn get(api: &TestApi, path: &str) -> (u16, Value) {
    let request = bearer(Request::get(path), &api.token)
        .body(Body::empty())
        .unwrap();
    let response = api.router.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let body = to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

fn url(m: &Mapped, tail: &str) -> String {
    format!("/api/v1/projects/{}/code-map{tail}", m.project)
}

/// The names of what a list of objects holds under `key`.
fn names<'a>(items: &'a Value, key: &str) -> Vec<&'a str> {
    items
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item[key].as_str().unwrap())
        .collect()
}

/// `count` functions in one file, named so a search finds them all.
fn bulk(count: usize) -> Vec<nullradix_domain::IndexedFile> {
    fixture::bulk_files(count)
}

#[tokio::test]
async fn the_state_of_a_project_lists_the_map_of_each_repository() {
    let m = mapped().await;
    for project in [m.project.as_str(), "ARC", "arc"] {
        let (status, map) = get(&m, &format!("/api/v1/projects/{project}/code-map")).await;
        assert_eq!(status, 200, "{map}");
        assert_eq!(map["project"], "ARC");
        assert_eq!(map["omitted"], 0);
        let repositories = map["repositories"].as_array().unwrap();
        assert_eq!(repositories.len(), 1);
        assert_eq!(repositories[0]["repository"]["name"], "Arches");
        assert_eq!(
            repositories[0]["repository"]["id"],
            m.repository.as_uuid().to_string()
        );
        let state = &repositories[0]["map"];
        assert_eq!(state["state"], "idle");
        assert_eq!(state["commit"], fixture::COMMIT);
        assert_eq!(state["indexedAt"], fixture::now().as_millis());
        // the fixed clock of the fixture makes each change a millisecond later
        assert!(state["updatedAt"].as_i64().unwrap() > fixture::now().as_millis());
        assert_eq!(state["lastError"], Value::Null);
        assert_eq!(
            (
                state["files"].as_u64(),
                state["symbols"].as_u64(),
                state["edges"].as_u64()
            ),
            (Some(6), Some(13), Some(8))
        );
    }
}

#[tokio::test]
async fn a_map_being_built_or_failed_or_missing_says_so() {
    let m = mapped().await;
    m.put_state(IndexState::Failed).await;
    let (_, map) = get(&m, &url(&m, "")).await;
    let state = &map["repositories"][0]["map"];
    assert_eq!(state["state"], "failed");
    assert_eq!(state["lastError"], "the walk of the checkout failed");
    // what the map held stays, so the answers still come
    assert_eq!(state["symbols"], 13);
    let (status, found) = get(&m, &url(&m, "/symbols?q=helper")).await;
    assert_eq!(status, 200);
    assert_eq!(found["items"][0]["map"]["state"], "failed");
    assert_eq!(found["items"][0]["symbols"].as_array().unwrap().len(), 1);

    m.put_state(IndexState::Idle).await;
    m.put_state(IndexState::Indexing).await;
    let (_, found) = get(&m, &url(&m, "/symbols?q=helper")).await;
    assert_eq!(found["items"][0]["map"]["state"], "indexing");
    assert_eq!(found["items"][0]["symbols"].as_array().unwrap().len(), 1);

    // a repository the worker has not reached has no map and answers nothing
    let dir = tempfile::tempdir().unwrap();
    let (other, _, _) = fixture::bind(&m, "NEW", "Fresh", dir.path()).await;
    for tail in [
        "/symbols?q=helper",
        "/modules",
        "/outline?path=src",
        "/dependencies?symbol=helper",
    ] {
        let (status, found) = get(&m, &format!("/api/v1/projects/{other}/code-map{tail}")).await;
        assert_eq!(status, 200, "{tail}: {found}");
        assert_eq!(found["items"][0]["map"]["state"], "missing", "{tail}");
    }
    let (_, map) = get(&m, &format!("/api/v1/projects/{other}/code-map")).await;
    assert_eq!(map["repositories"][0]["map"]["state"], "missing");
    assert_eq!(map["repositories"][0]["map"]["files"], 0);
    assert_eq!(map["repositories"][0]["map"]["updatedAt"], Value::Null);
}

#[tokio::test]
async fn an_unknown_project_or_one_without_a_repository_is_refused() {
    let m = mapped().await;
    for tail in [
        "",
        "/modules",
        "/graph",
        "/symbols?q=x",
        "/outline?path=a",
        "/dependencies?symbol=a",
    ] {
        let (status, problem) = get(&m, &format!("/api/v1/projects/NOPE/code-map{tail}")).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (404, Some("project-not-found")),
            "{tail}"
        );
        let unknown = format!("/api/v1/projects/{}/code-map{tail}", uuid::Uuid::now_v7());
        let (status, problem) = get(&m, &unknown).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (404, Some("project-not-found")),
            "{tail}"
        );
    }
    let bare = m.projects.create("BARE", "Bare").await.unwrap();
    let (status, problem) = get(
        &m,
        &format!("/api/v1/projects/{}/code-map", bare.id().as_uuid()),
    )
    .await;
    assert_eq!(
        (status, problem["code"].as_str()),
        (404, Some("code-repository-missing"))
    );
}

#[tokio::test]
async fn modules_are_folders_with_their_files_and_what_they_depend_on() {
    let m = mapped().await;
    let (status, found) = get(&m, &url(&m, "/modules")).await;
    assert_eq!(status, 200, "{found}");
    let page = &found["items"][0];
    assert_eq!(page["repository"]["name"], "Arches");
    assert_eq!(page["more"], false);
    assert_eq!(page["next"], Value::Null);
    let modules = page["modules"].as_array().unwrap();
    let rows: Vec<(&str, u64, u64)> = modules
        .iter()
        .map(|module| {
            (
                module["folder"].as_str().unwrap(),
                module["files"].as_u64().unwrap(),
                module["symbols"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            ("src/api", 2, 4),
            ("src/app", 3, 7),
            ("src/app/store", 1, 2)
        ]
    );
    // exact calls only: the call found by name and the ones leaving the repository do not count
    assert_eq!(
        modules[0]["dependsOn"],
        json!([{ "folder": "src/app", "edges": 2 }])
    );
    assert_eq!(
        modules[1]["dependsOn"],
        json!([{ "folder": "src/app/store", "edges": 1 }])
    );
    assert_eq!(modules[2]["dependsOn"], json!([]));
}

#[tokio::test]
async fn modules_come_in_pages_with_a_server_flag_and_a_cursor() {
    let m = mapped().await;
    let (_, first) = get(&m, &url(&m, "/modules?limit=2")).await;
    let page = &first["items"][0];
    assert_eq!(names(&page["modules"], "folder"), ["src/api", "src/app"]);
    assert_eq!(page["more"], true);
    assert_eq!(page["next"], "src/app");
    let (_, rest) = get(&m, &url(&m, "/modules?limit=2&after=src/app")).await;
    let page = &rest["items"][0];
    assert_eq!(names(&page["modules"], "folder"), ["src/app/store"]);
    assert_eq!(page["more"], false);
    assert_eq!(page["next"], Value::Null);
    // exactly as many as the limit is not more
    let (_, exact) = get(&m, &url(&m, "/modules?limit=3")).await;
    assert_eq!(exact["items"][0]["more"], false);
}

#[tokio::test]
async fn the_limit_of_a_list_is_bounded_and_refused_beyond_its_range() {
    let m = mapped_with(bulk(260)).await;
    for tail in [
        "/modules?limit=0",
        "/modules?limit=201",
        "/symbols?q=bulk&limit=0",
        "/symbols?q=bulk&limit=201",
        "/outline?path=src&limit=201",
        "/dependencies?symbol=handle&limit=0",
        "/dependencies?symbol=handle&limit=201",
    ] {
        let (status, problem) = get(&m, &url(&m, tail)).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (422, Some("limit-invalid")),
            "{tail}"
        );
        assert_eq!(problem["errors"][0]["field"], "limit", "{tail}");
    }
    // the largest limit is taken and still a bound: 260 match, 200 come back
    let (status, found) = get(&m, &url(&m, "/symbols?q=bulk_item&limit=200")).await;
    assert_eq!(status, 200);
    assert_eq!(found["items"][0]["symbols"].as_array().unwrap().len(), 200);
    assert_eq!(found["items"][0]["more"], true);
    // left out, the limit is 50
    let (_, found) = get(&m, &url(&m, "/symbols?q=bulk_item")).await;
    assert_eq!(found["items"][0]["symbols"].as_array().unwrap().len(), 50);
    assert_eq!(found["items"][0]["more"], true);
}

#[tokio::test]
async fn symbols_are_found_by_name_with_the_exact_name_first() {
    let m = mapped().await;
    let (status, found) = get(&m, &url(&m, "/symbols?q=run")).await;
    assert_eq!(status, 200, "{found}");
    let symbols = found["items"][0]["symbols"].as_array().unwrap();
    assert_eq!(symbols.len(), 1);
    let run = &symbols[0];
    assert_eq!(run["name"], "run");
    assert_eq!(run["kind"], "method");
    assert_eq!(run["qualifiedName"], "app::app::service::Service::run");
    assert_eq!(
        (
            run["path"].as_str(),
            run["line"].as_u64(),
            run["endLine"].as_u64()
        ),
        (Some("src/app/service.rs"), Some(10), Some(30))
    );
    assert_eq!(run["signature"], "method run()");
    assert!(run["id"].as_i64().unwrap() > 0);

    let (_, several) = get(&m, &url(&m, "/symbols?q=serv")).await;
    assert_eq!(
        names(&several["items"][0]["symbols"], "name"),
        ["service", "Service", "run"]
    );
    let (_, only) = get(&m, &url(&m, "/symbols?q=serv&kind=struct,function")).await;
    assert_eq!(names(&only["items"][0]["symbols"], "name"), ["Service"]);
    let (_, none) = get(&m, &url(&m, "/symbols?q=absent")).await;
    assert_eq!(none["items"][0]["symbols"], json!([]));
    assert_eq!(none["items"][0]["more"], false);
}

#[tokio::test]
async fn a_bad_search_names_the_field_that_is_wrong() {
    let m = mapped().await;
    for (tail, code, field) in [
        ("/symbols?q=%20", "query-empty", "query"),
        ("/symbols?q=x&kind=field", "code-kind-invalid", "kind"),
        ("/dependencies?symbol=%20", "query-empty", "query"),
        ("/symbols?q=abc%00def", "query-control", "query"),
        ("/symbols?q=a%00", "query-control", "query"),
        ("/symbols?q=a%09b", "query-control", "query"),
        ("/dependencies?symbol=abc%00def", "query-control", "query"),
        (
            "/dependencies?symbol=run&direction=up",
            "code-direction-invalid",
            "direction",
        ),
        (
            "/dependencies?symbol=run&kinds=reads",
            "code-edge-kind-invalid",
            "kinds",
        ),
        ("/dependencies?symbol=run&depth=0", "depth-invalid", "depth"),
        ("/dependencies?symbol=run&depth=4", "depth-invalid", "depth"),
        ("/outline?path=%20", "path-empty", "path"),
        ("/outline?path=abc%00def", "path-control", "path"),
        ("/modules?after=a%00", "path-control", "after"),
        ("/modules?after=%20", "path-empty", "after"),
        ("/outline?path=src&after=a%00", "path-control", "after"),
    ] {
        let (status, problem) = get(&m, &url(&m, tail)).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (422, Some(code)),
            "{tail}"
        );
        assert_eq!(problem["errors"][0]["field"], field, "{tail}");
    }
    let long = "q".repeat(201);
    let (status, problem) = get(&m, &url(&m, &format!("/symbols?q={long}"))).await;
    assert_eq!(
        (status, problem["code"].as_str()),
        (422, Some("value-too-long"))
    );
    let long = "p".repeat(1001);
    let (status, problem) = get(&m, &url(&m, &format!("/outline?path={long}"))).await;
    assert_eq!(
        (status, problem["code"].as_str()),
        (422, Some("value-too-long"))
    );
}

#[tokio::test]
async fn the_outline_of_a_file_is_its_symbols_by_position() {
    let m = mapped().await;
    let (status, found) = get(&m, &url(&m, "/outline?path=src/app/service.rs")).await;
    assert_eq!(status, 200, "{found}");
    let outline = &found["items"][0]["outline"];
    assert_eq!(outline["kind"], "file");
    assert_eq!(outline["path"], "src/app/service.rs");
    let symbols = outline["symbols"].as_array().unwrap();
    assert_eq!(
        names(&outline["symbols"], "name"),
        ["service", "Service", "run"]
    );
    assert_eq!(symbols[0]["parent"], Value::Null);
    assert_eq!(symbols[1]["parent"], symbols[0]["id"]);
    assert_eq!(symbols[2]["parent"], symbols[1]["id"]);
    assert_eq!(
        (
            symbols[2]["startLine"].as_u64(),
            symbols[2]["endLine"].as_u64()
        ),
        (Some(10), Some(30))
    );
    assert_eq!(symbols[2]["signature"], "method run()");
    assert_eq!(outline["more"], false);
    // a path as a Windows editor writes it is the same file
    let (_, again) = get(&m, &url(&m, "/outline?path=.%5Csrc%5Capp%5Cservice.rs")).await;
    assert_eq!(again["items"][0]["outline"]["path"], "src/app/service.rs");
}

#[tokio::test]
async fn the_outline_of_a_big_file_stops_at_its_bound() {
    let m = mapped_with(bulk(520)).await;
    let (_, found) = get(&m, &url(&m, "/outline?path=src/bulk.rs")).await;
    let outline = &found["items"][0]["outline"];
    assert_eq!(outline["symbols"].as_array().unwrap().len(), 500);
    assert_eq!(outline["more"], true);
}

#[tokio::test]
async fn the_outline_of_a_folder_lists_its_entries_in_pages() {
    let m = mapped().await;
    let (_, found) = get(&m, &url(&m, "/outline?path=src/app")).await;
    let outline = &found["items"][0]["outline"];
    assert_eq!(outline["kind"], "folder");
    let entries = outline["entries"].as_array().unwrap();
    let rows: Vec<(&str, bool, u64)> = entries
        .iter()
        .map(|entry| {
            (
                entry["name"].as_str().unwrap(),
                entry["folder"].as_bool().unwrap(),
                entry["files"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            ("lookup.rs", false, 1),
            ("service.rs", false, 1),
            ("store", true, 1),
            ("util.rs", false, 1)
        ]
    );
    assert_eq!(entries[0]["language"], "rust");
    assert_eq!(entries[2]["language"], Value::Null);
    assert_eq!(outline["more"], false);

    let (_, first) = get(&m, &url(&m, "/outline?path=src/app/&limit=2")).await;
    let outline = &first["items"][0]["outline"];
    assert_eq!(
        names(&outline["entries"], "name"),
        ["lookup.rs", "service.rs"]
    );
    assert_eq!(
        (outline["more"].as_bool(), outline["next"].as_str()),
        (Some(true), Some("service.rs"))
    );
    let (_, rest) = get(
        &m,
        &url(&m, "/outline?path=src/app&limit=2&after=service.rs"),
    )
    .await;
    let outline = &rest["items"][0]["outline"];
    assert_eq!(names(&outline["entries"], "name"), ["store", "util.rs"]);
    assert_eq!(outline["more"], false);
    // the root is a folder of its own
    let (_, root) = get(&m, &url(&m, "/outline?path=.")).await;
    assert_eq!(
        names(&root["items"][0]["outline"]["entries"], "name"),
        ["src"]
    );
}

#[tokio::test]
async fn the_outline_of_a_symbol_named_by_its_qualified_name_is_what_lies_below_it() {
    let m = mapped().await;
    let (status, found) = get(&m, &url(&m, "/outline?path=app::app::service::Service")).await;
    assert_eq!(status, 200, "{found}");
    let outline = &found["items"][0]["outline"];
    assert_eq!(outline["kind"], "symbol");
    assert_eq!(
        outline["symbol"]["qualifiedName"],
        "app::app::service::Service"
    );
    assert_eq!(names(&outline["symbols"], "name"), ["run"]);
    let (_, module) = get(&m, &url(&m, "/outline?path=app::api::routes")).await;
    assert_eq!(
        names(&module["items"][0]["outline"]["symbols"], "name"),
        ["handle"]
    );
}

#[tokio::test]
async fn an_outline_of_nothing_the_map_holds_is_not_found() {
    let m = mapped().await;
    let (status, problem) = get(&m, &url(&m, "/outline?path=src/nothing.rs")).await;
    assert_eq!(
        (status, problem["code"].as_str()),
        (404, Some("code-path-unknown"))
    );
    // a name that is no qualified name is none either
    let (status, problem) = get(&m, &url(&m, "/outline?path=handle")).await;
    assert_eq!(
        (status, problem["code"].as_str()),
        (404, Some("code-path-unknown"))
    );
}

fn dependencies<'a>(result: &'a Value, key: &str) -> Vec<(&'a str, u64, &'a str)> {
    result[key]
        .as_array()
        .unwrap()
        .iter()
        .map(|dependency| {
            (
                dependency["from"]["qualifiedName"].as_str().unwrap(),
                dependency["line"].as_u64().unwrap(),
                dependency["end"].as_str().unwrap(),
            )
        })
        .collect()
}

#[tokio::test]
async fn callers_are_exact_and_the_name_only_ones_are_listed_apart() {
    let m = mapped().await;
    let (status, found) = get(
        &m,
        &url(
            &m,
            "/dependencies?symbol=app::app::service::Service::run&direction=in",
        ),
    )
    .await;
    assert_eq!(status, 200, "{found}");
    let result = &found["items"][0]["result"];
    assert_eq!(result["outcome"], "found");
    assert_eq!(result["symbol"]["name"], "run");
    let mut callers = dependencies(result, "dependencies");
    callers.sort_unstable();
    assert_eq!(
        callers,
        vec![
            ("app::api::auth::check", 6, "symbol"),
            ("app::api::routes::handle", 7, "symbol"),
        ]
    );
    for dependency in result["dependencies"].as_array().unwrap() {
        assert_eq!(dependency["resolution"], "exact");
        assert_eq!(
            dependency["to"]["qualifiedName"],
            "app::app::service::Service::run"
        );
        assert_eq!(dependency["kind"], "calls");
        assert_eq!(dependency["depth"], 1);
        assert_eq!(dependency["proven"], true);
    }
    // the call on a receiver of unknown type is no caller of it, and says so
    assert_eq!(
        dependencies(result, "nameOnly"),
        vec![("app::api::routes::handle", 9, "name-only")]
    );
    let name_only = &result["nameOnly"][0];
    assert_eq!(name_only["to"], Value::Null);
    assert_eq!(name_only["resolution"], Value::Null);
    assert_eq!(name_only["proven"], false);
    assert_eq!(name_only["from"]["path"], "src/api/routes.rs");
    assert_eq!(result["more"], false);
    assert_eq!(result["nameOnly"].as_array().unwrap().len(), 1);
    assert_eq!(result["nameOnlyMore"], false);
}

#[tokio::test]
async fn name_only_callers_are_offered_for_methods_and_for_calls_alone() {
    let m = mapped().await;
    // a function has no receiver to be unknown
    let (_, function) = get(
        &m,
        &url(
            &m,
            "/dependencies?symbol=app::app::store::db::get&direction=in",
        ),
    )
    .await;
    assert_eq!(function["items"][0]["result"]["nameOnly"], json!([]));
    // a list of kinds without calls leaves them out, and so does looking outward
    let (_, imports) = get(
        &m,
        &url(
            &m,
            "/dependencies?symbol=app::app::service::Service::run&direction=in&kinds=imports",
        ),
    )
    .await;
    assert_eq!(imports["items"][0]["result"]["nameOnly"], json!([]));
    let (_, out) = get(
        &m,
        &url(
            &m,
            "/dependencies?symbol=app::app::service::Service::run&direction=out",
        ),
    )
    .await;
    assert_eq!(out["items"][0]["result"]["nameOnly"], json!([]));
}

#[tokio::test]
async fn what_a_symbol_refers_to_marks_external_name_only_unmatched_and_by_name() {
    let m = mapped().await;
    let (_, found) = get(
        &m,
        &url(
            &m,
            "/dependencies?symbol=app::api::routes::handle&direction=out",
        ),
    )
    .await;
    let result = &found["items"][0]["result"];
    assert_eq!(
        dependencies(result, "dependencies"),
        vec![
            ("app::api::routes::handle", 7, "symbol"),
            ("app::api::routes::handle", 9, "name-only"),
            ("app::api::routes::handle", 11, "external"),
            ("app::api::routes::handle", 12, "unmatched"),
        ]
    );
    let all = result["dependencies"].as_array().unwrap();
    assert_eq!(all[0]["resolution"], "exact");
    assert_eq!(all[0]["to"]["path"], "src/app/service.rs");
    assert_eq!(all[1]["targetName"], "run");
    assert_eq!(all[2]["targetName"], "tokio::spawn");
    assert!(all[1..].iter().all(|dependency| dependency["to"].is_null()));
    // out never offers callers
    assert_eq!(result["nameOnly"], json!([]));

    let (_, by_name) = get(
        &m,
        &url(
            &m,
            "/dependencies?symbol=app::app::lookup::find&direction=out",
        ),
    )
    .await;
    let dependency = &by_name["items"][0]["result"]["dependencies"][0];
    assert_eq!(dependency["resolution"], "by-name");
    assert_eq!(dependency["end"], "symbol");
    assert_eq!(dependency["to"]["qualifiedName"], "app::app::util::helper");
    assert_eq!(dependency["proven"], false);
}

/// `guess` reaches `mid` by name only; `mid` calls `get` exactly.
fn guess_files() -> Vec<nullradix_domain::IndexedFile> {
    let module =
        |name: &str, qualified: &str| sym(SymbolKind::Module, name, qualified, None, (1, 9));
    let function =
        |name: &str, qualified: &str| sym(SymbolKind::Function, name, qualified, Some(0), (2, 8));
    vec![
        rust_file(
            "src/app/guess.rs",
            vec![
                module("guess", "app::g"),
                function("guess", "app::g::guess"),
            ],
            // the path names a module the repository lacks, so only the name matches
            vec![call(1, "mid", Some("app::g::mid"), 4)],
        ),
        rust_file(
            "src/app/mid.rs",
            vec![module("mid", "app::m"), function("mid", "app::m::mid")],
            vec![call(1, "get", Some("app::app::store::db::get"), 4)],
        ),
    ]
}

#[tokio::test]
async fn a_step_after_a_by_name_step_is_not_proven() {
    let m = mapped_with(guess_files()).await;
    let (status, out) = get(
        &m,
        &url(
            &m,
            "/dependencies?symbol=app::g::guess&direction=out&depth=2",
        ),
    )
    .await;
    assert_eq!(status, 200, "{out}");
    let steps: Vec<(u64, &str, &str, bool)> = out["items"][0]["result"]["dependencies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|dependency| {
            (
                dependency["depth"].as_u64().unwrap(),
                dependency["resolution"].as_str().unwrap(),
                dependency["targetName"].as_str().unwrap(),
                dependency["proven"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        steps,
        vec![(1, "by-name", "mid", false), (2, "exact", "get", false),]
    );
    // walking up from `get`, `mid` is an exact caller and `guess` reaches it by name only
    let (_, up) = get(
        &m,
        &url(
            &m,
            "/dependencies?symbol=app::app::store::db::get&direction=in&depth=2",
        ),
    )
    .await;
    let proven: Vec<(&str, bool)> = up["items"][0]["result"]["dependencies"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|dependency| {
            ["app::m::mid", "app::g::guess"]
                .contains(&dependency["from"]["qualifiedName"].as_str().unwrap())
        })
        .map(|dependency| {
            (
                dependency["from"]["qualifiedName"].as_str().unwrap(),
                dependency["proven"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        proven,
        vec![("app::m::mid", true), ("app::g::guess", false)]
    );
}

#[tokio::test]
async fn dependencies_follow_up_to_three_steps_and_ask_both_ways_by_default() {
    let m = mapped().await;
    let (_, one) = get(
        &m,
        &url(
            &m,
            "/dependencies?symbol=app::app::store::db::get&direction=in",
        ),
    )
    .await;
    assert_eq!(
        dependencies(&one["items"][0]["result"], "dependencies"),
        vec![("app::app::service::Service::run", 14, "symbol")]
    );
    let (_, two) = get(
        &m,
        &url(
            &m,
            "/dependencies?symbol=app::app::store::db::get&direction=in&depth=2",
        ),
    )
    .await;
    let steps: Vec<(u64, &str)> = two["items"][0]["result"]["dependencies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|dependency| {
            (
                dependency["depth"].as_u64().unwrap(),
                dependency["from"]["qualifiedName"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        steps,
        vec![
            (1, "app::app::service::Service::run"),
            (2, "app::api::routes::handle"),
            (2, "app::api::auth::check"),
        ]
    );
    let (_, both) = get(
        &m,
        &url(&m, "/dependencies?symbol=app::app::service::Service::run"),
    )
    .await;
    let result = &both["items"][0]["result"];
    assert_eq!(result["dependencies"].as_array().unwrap().len(), 4);
    let (_, kinds) = get(
        &m,
        &url(
            &m,
            "/dependencies?symbol=app::app::service::Service::run&kinds=imports,uses-type",
        ),
    )
    .await;
    assert_eq!(kinds["items"][0]["result"]["dependencies"], json!([]));
}

#[tokio::test]
async fn references_are_bounded_and_say_when_more_exist() {
    let callers: Vec<_> = (0..260)
        .map(|at| call(1, "run", Some("app::app::service::Service::run"), 2 + at))
        .collect();
    let many = rust_file(
        "src/api/many.rs",
        vec![
            sym(SymbolKind::Module, "many", "app::api::many", None, (1, 400)),
            sym(
                SymbolKind::Function,
                "go",
                "app::api::many::go",
                Some(0),
                (2, 300),
            ),
        ],
        callers,
    );
    let m = mapped_with(vec![many]).await;
    let ask = "/dependencies?symbol=app::app::service::Service::run&direction=in";
    let (_, found) = get(&m, &url(&m, &format!("{ask}&limit=200"))).await;
    let result = &found["items"][0]["result"];
    assert_eq!(result["dependencies"].as_array().unwrap().len(), 200);
    assert_eq!(result["more"], true);
    let (_, found) = get(&m, &url(&m, ask)).await;
    let result = &found["items"][0]["result"];
    assert_eq!(result["dependencies"].as_array().unwrap().len(), 50);
    assert_eq!(result["more"], true);
    // as many as the limit allows and no more is not more
    let (_, found) = get(&m, &url(&m, &format!("{ask}&limit=3&kinds=imports"))).await;
    assert_eq!(found["items"][0]["result"]["more"], false);
}

#[tokio::test]
async fn name_only_callers_are_bounded_too() {
    let many = rust_file(
        "src/api/many.rs",
        vec![
            sym(SymbolKind::Module, "many", "app::api::many", None, (1, 400)),
            sym(
                SymbolKind::Function,
                "go",
                "app::api::many::go",
                Some(0),
                (2, 300),
            ),
        ],
        (0..10).map(|at| call(1, "run", None, 2 + at)).collect(),
    );
    let m = mapped_with(vec![many]).await;
    let (_, found) = get(
        &m,
        &url(
            &m,
            "/dependencies?symbol=app::app::service::Service::run&direction=in&limit=4",
        ),
    )
    .await;
    let result = &found["items"][0]["result"];
    assert_eq!(result["nameOnly"].as_array().unwrap().len(), 4);
    assert_eq!(result["nameOnlyMore"], true);
}

#[tokio::test]
async fn a_name_that_fits_several_symbols_is_not_guessed() {
    let twin = rust_file(
        "src/app/other.rs",
        vec![
            sym(
                SymbolKind::Module,
                "other",
                "app::app::other",
                None,
                (1, 20),
            ),
            sym(
                SymbolKind::Function,
                "run",
                "app::app::other::run",
                Some(0),
                (3, 9),
            ),
        ],
        Vec::new(),
    );
    let m = mapped_with(vec![twin]).await;
    let (status, found) = get(&m, &url(&m, "/dependencies?symbol=run")).await;
    assert_eq!(status, 200, "{found}");
    let result = &found["items"][0]["result"];
    assert_eq!(result["outcome"], "ambiguous");
    assert_eq!(result["symbol"], Value::Null);
    assert_eq!(result["dependencies"], json!([]));
    let mut candidates = names(&result["candidates"], "qualifiedName");
    candidates.sort_unstable();
    assert_eq!(
        candidates,
        ["app::app::other::run", "app::app::service::Service::run"]
    );
    // the qualified name picks one, and so does the place of its definition
    let (_, picked) = get(&m, &url(&m, "/dependencies?symbol=app::app::other::run")).await;
    assert_eq!(picked["items"][0]["result"]["outcome"], "found");
    let (_, placed) = get(&m, &url(&m, "/dependencies?symbol=src/app/other.rs:3")).await;
    assert_eq!(
        placed["items"][0]["result"]["symbol"]["qualifiedName"],
        "app::app::other::run"
    );
}

#[tokio::test]
async fn an_id_picks_one_of_the_symbols_on_one_line() {
    let pair = rust_file(
        "src/app/pair.rs",
        vec![
            sym(SymbolKind::Module, "pair", "app::app::pair", None, (1, 20)),
            sym(
                SymbolKind::Function,
                "a",
                "app::app::pair::a",
                Some(0),
                (3, 3),
            ),
            sym(
                SymbolKind::Function,
                "b",
                "app::app::pair::b",
                Some(0),
                (3, 3),
            ),
        ],
        Vec::new(),
    );
    // the qualified name of `a` stands elsewhere too and picks nothing either
    let again = rust_file(
        "src/app/again.rs",
        vec![
            sym(
                SymbolKind::Module,
                "again",
                "app::app::again",
                None,
                (1, 20),
            ),
            sym(
                SymbolKind::Function,
                "a",
                "app::app::pair::a",
                Some(0),
                (5, 6),
            ),
        ],
        Vec::new(),
    );
    let m = mapped_with(vec![pair, again]).await;
    let (_, placed) = get(&m, &url(&m, "/dependencies?symbol=src/app/pair.rs:3")).await;
    let placed = &placed["items"][0]["result"];
    assert_eq!(placed["outcome"], "ambiguous");
    let id_of = |path: &str| {
        placed["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|candidate| candidate["qualifiedName"] == path)
            .unwrap()["id"]
            .as_i64()
            .unwrap()
    };
    let a = id_of("app::app::pair::a");
    let (_, named) = get(&m, &url(&m, "/dependencies?symbol=app::app::pair::a")).await;
    assert_eq!(named["items"][0]["result"]["outcome"], "ambiguous");

    let (status, picked) = get(
        &m,
        &url(
            &m,
            &format!("/dependencies?symbol=src/app/pair.rs:3&id={a}"),
        ),
    )
    .await;
    assert_eq!(status, 200, "{picked}");
    let symbol = &picked["items"][0]["result"]["symbol"];
    assert_eq!(
        (symbol["id"].as_i64(), symbol["qualifiedName"].as_str()),
        (Some(a), Some("app::app::pair::a"))
    );
    // an id that is none of the symbols named is no pick
    let (_, elsewhere) = get(&m, &url(&m, "/dependencies?symbol=app::app::pair::a")).await;
    let other = elsewhere["items"][0]["result"]["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|candidate| candidate["id"].as_i64().unwrap())
        .find(|id| *id != a)
        .unwrap();
    let (_, ignored) = get(
        &m,
        &url(
            &m,
            &format!("/dependencies?symbol=src/app/pair.rs:3&id={other}"),
        ),
    )
    .await;
    assert_eq!(ignored["items"][0]["result"]["outcome"], "ambiguous");
}

#[tokio::test]
async fn a_symbol_the_map_lacks_is_not_found() {
    let m = mapped().await;
    for symbol in ["nothing", "src/app/other.rs:3", "src/app/service.rs:11"] {
        let (status, problem) = get(&m, &url(&m, &format!("/dependencies?symbol={symbol}"))).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (404, Some("code-symbol-unknown")),
            "{symbol}"
        );
    }
}

#[tokio::test]
async fn reading_never_writes() {
    let m = mapped().await;
    let before = m.store.find(m.repository).await.unwrap().unwrap();
    let feed = m.changes.head().await.unwrap();
    for tail in [
        "",
        "/modules",
        "/graph",
        "/symbols?q=run",
        "/outline?path=src",
        "/outline?path=src/app/service.rs",
        "/dependencies?symbol=app::app::service::Service::run",
    ] {
        assert_eq!(get(&m, &url(&m, tail)).await.0, 200, "{tail}");
    }
    assert_eq!(m.store.find(m.repository).await.unwrap().unwrap(), before);
    assert_eq!(m.changes.head().await.unwrap(), feed);
    assert_eq!(m.index_requests.taken(), Vec::new());
}

async fn post_index(m: &Mapped, request: axum::http::request::Builder) -> (u16, Value) {
    let request = request.body(Body::empty()).unwrap();
    let (status, _, json) = send(&m.router, request).await;
    (status.as_u16(), json)
}

#[tokio::test]
async fn only_the_person_asks_for_an_indexing() {
    let m = mapped().await;
    let path = url(&m, "/index");
    let cookie = open_session(&m).await;
    let (status, queued) = post_index(&m, as_person(Request::post(path.as_str()), &cookie)).await;
    assert_eq!(status, 202, "{queued}");
    assert_eq!(queued["repositories"][0]["name"], "Arches");
    assert_eq!(m.index_requests.taken(), vec![m.repository]);
    // a token holder, a run and a session of an agent are refused and queue nothing
    let token = bearer(Request::post(path.as_str()), &m.token);
    let in_session = crate::tests::in_session(as_person(Request::post(path.as_str()), &cookie));
    let in_a_run = in_run(as_person(Request::post(path.as_str()), &cookie));
    for request in [token, in_session, in_a_run] {
        let (status, problem) = post_index(&m, request).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (403, Some("code-index-needs-person"))
        );
    }
    assert_eq!(m.index_requests.taken(), Vec::new());
    let bad = url(&m, "/index").replace(&m.project, "NOPE");
    let (status, problem) = post_index(&m, as_person(Request::post(bad.as_str()), &cookie)).await;
    assert_eq!(
        (status, problem["code"].as_str()),
        (404, Some("project-not-found"))
    );
}

async fn hook(m: &Mapped, event: &str, session: &str, cwd: &str) -> Value {
    let body = json!({
        "id": uuid::Uuid::now_v7().to_string(), "sessionId": session, "cwd": cwd, "occurredAt": 1
    });
    let request = bearer(Request::post(format!("/api/v1/hooks/{event}")), &m.token)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let (status, _, reply) = send(&m.router, request).await;
    assert_eq!(status.as_u16(), 200, "{reply}");
    reply
}

/// Starts a session in `cwd` and waits until the daemon placed it in its repository.
async fn placed_session(m: &Mapped, session: &str, cwd: &str) {
    hook(m, "session-start", session, cwd).await;
    m.sessions.settled().await;
}

/// What the reply says about the code map; the memory hints every session start gets stay out.
fn map_hint(reply: &Value) -> Option<String> {
    let text = reply["additionalContext"].as_str()?;
    text.lines()
        .map(|line| line.strip_prefix("NULLRADIX code map: ").unwrap_or(line))
        .find(|line| line.starts_with("The code of"))
        .map(str::to_owned)
}

#[tokio::test]
async fn a_session_starting_in_a_placed_repository_is_told_about_the_tools() {
    let m = mapped().await;
    // the first session of a folder is placed behind its start, and hears no map yet
    let first = hook(&m, "session-start", "s-1", &m.root).await;
    assert_eq!(map_hint(&first), None);
    assert_eq!(first["env"]["NULLRADIX_SESSION"], "s-1");
    m.sessions.settled().await;
    let reply = hook(&m, "session-start", "s-2", &m.root).await;
    let told = map_hint(&reply).unwrap();
    let told = told.as_str();
    assert!(
        told.contains("The code of Arches is mapped (6 files, 13 symbols)"),
        "{told}"
    );
    for tool in ["code_overview", "code_find", "code_outline", "code_deps"] {
        assert!(told.contains(tool), "{tool}: {told}");
    }
    assert_eq!(reply["env"]["NULLRADIX_SESSION"], "s-2");
    // the same session starting again, and a folder inside the repository, hear the same
    let again = hook(&m, "session-start", "s-2", &m.root).await;
    assert_eq!(map_hint(&again).as_deref(), Some(told));
    let inside = std::path::Path::new(&m.root).join("sub");
    std::fs::create_dir_all(&inside).unwrap();
    let inside = inside.to_string_lossy().replace('\\', "/");
    placed_session(&m, "s-3", &inside).await;
    let reply = hook(&m, "session-start", "s-4", &inside).await;
    assert_eq!(map_hint(&reply).as_deref(), Some(told));
    // no other event is told anything
    let prompt = hook(&m, "user-prompt", "s-2", &m.root).await;
    assert_eq!(prompt["additionalContext"], Value::Null);

    m.put_state(IndexState::Indexing).await;
    let building = hook(&m, "session-start", "s-5", &m.root).await;
    assert!(
        building["additionalContext"]
            .as_str()
            .unwrap()
            .contains("is being refreshed"),
        "{building}"
    );
    m.put_state(IndexState::Idle).await;
    m.put_state(IndexState::Failed).await;
    let failed = hook(&m, "session-start", "s-6", &m.root).await;
    assert_eq!(map_hint(&failed), None);
}

#[tokio::test]
async fn a_session_is_told_no_map_where_there_is_none_to_ask() {
    let m = mapped().await;
    // outside every repository
    let outside = tempfile::tempdir().unwrap();
    let outside = outside.path().to_string_lossy().replace('\\', "/");
    placed_session(&m, "o-1", &outside).await;
    assert_eq!(
        map_hint(&hook(&m, "session-start", "o-2", &outside).await),
        None
    );
    // a repository the worker has not reached
    let dir = tempfile::tempdir().unwrap();
    let (_, _, root) = fixture::bind(&m, "NEW", "Fresh", dir.path()).await;
    placed_session(&m, "f-1", &root).await;
    assert_eq!(
        map_hint(&hook(&m, "session-start", "f-2", &root).await),
        None
    );
}

/// Two repositories for the project of the fixture, the second with a map of its own.
async fn two_repositories() -> Mapped {
    let m = mapped().await;
    let dir = tempfile::tempdir().unwrap();
    let project = m
        .project
        .parse::<nullradix_domain::Id<nullradix_domain::Project>>()
        .unwrap();
    let (second, root) = fixture::bind_board(&m, project, "Second", dir.path()).await;
    fixture::build_map(
        &m,
        second,
        &root,
        &[
            rust_file(
                "lib/a.rs",
                vec![sym(SymbolKind::Module, "a", "lib::a", None, (1, 2))],
                Vec::new(),
            ),
            rust_file(
                "app/b.rs",
                vec![sym(SymbolKind::Module, "b", "lib::b", None, (1, 2))],
                Vec::new(),
            ),
        ],
    )
    .await;
    m
}

#[tokio::test]
async fn a_cursor_belongs_to_one_repository_of_the_project() {
    let m = two_repositories().await;
    // a cursor without its repository would skip one and list another again
    for tail in ["/modules?after=src", "/outline?path=.&after=src"] {
        let (status, problem) = get(&m, &url(&m, tail)).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (422, Some("code-after-needs-repository")),
            "{tail}"
        );
        assert_eq!(problem["errors"][0]["field"], "repository");
    }
    let (status, problem) = get(&m, &url(&m, "/modules?repository=Nope")).await;
    assert_eq!(
        (status, problem["code"].as_str()),
        (422, Some("code-repository-unknown"))
    );
    // every repository answers its own first page, and each cursor is taken with its repository
    let (_, first) = get(&m, &url(&m, "/modules?limit=1")).await;
    let items = first["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["repository"]["name"], "Arches");
    assert_eq!(
        (items[0]["more"].as_bool(), items[0]["next"].as_str()),
        (Some(true), Some("src/api"))
    );
    assert_eq!(items[1]["repository"]["name"], "Second");
    assert_eq!(
        (items[1]["more"].as_bool(), items[1]["next"].as_str()),
        (Some(true), Some("app"))
    );
    let (status, rest) = get(&m, &url(&m, "/modules?limit=5&repository=second&after=app")).await;
    assert_eq!(status, 200, "{rest}");
    assert_eq!(rest["items"].as_array().unwrap().len(), 1);
    assert_eq!(rest["items"][0]["repository"]["name"], "Second");
    assert_eq!(names(&rest["items"][0]["modules"], "folder"), ["lib"]);
    let id = m.repository.as_uuid().to_string();
    let (_, by_id) = get(
        &m,
        &url(&m, &format!("/modules?repository={id}&after=src/api")),
    )
    .await;
    assert_eq!(
        names(&by_id["items"][0]["modules"], "folder"),
        ["src/app", "src/app/store"]
    );
}

#[tokio::test]
async fn a_path_in_a_url_keeps_the_spaces_of_its_names() {
    let m = mapped().await;
    // a folder named with a space is not the folder without it
    let (status, problem) = get(&m, &url(&m, "/outline?path=src%20")).await;
    assert_eq!(
        (status, problem["code"].as_str()),
        (404, Some("code-path-unknown"))
    );
}

/// What a graph answer holds as `(from, to, references)`.
fn edges_of(list: &Value) -> Vec<(&str, &str, u64)> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|edge| {
            (
                edge["from"].as_str().unwrap(),
                edge["to"].as_str().unwrap(),
                edge["references"].as_u64().unwrap(),
            )
        })
        .collect()
}

#[tokio::test]
async fn the_graph_leads_from_the_folder_referred_to_to_the_one_referring() {
    let m = mapped().await;
    let (status, graph) = get(&m, &url(&m, "/graph")).await;
    assert_eq!(status, 200, "{graph}");
    assert_eq!(graph["repository"]["name"], "Arches");
    assert_eq!(graph["map"]["state"], "idle");
    let nodes: Vec<(&str, u64, u64)> = graph["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|node| {
            (
                node["folder"].as_str().unwrap(),
                node["files"].as_u64().unwrap(),
                node["symbols"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        nodes,
        vec![
            ("src/api", 2, 4),
            ("src/app", 3, 7),
            ("src/app/store", 1, 2)
        ]
    );
    // src/api calls into src/app twice and src/app into its store once
    assert_eq!(
        edges_of(&graph["edges"]),
        vec![("src/app", "src/api", 2), ("src/app/store", "src/app", 1)]
    );
    assert_eq!(graph["cycleEdges"], json!([]));
    assert_eq!(graph["foldersLeftOut"], 0);
    assert_eq!(graph["edgesLeftOut"], 0);
    // one repository: the name is optional and the same answer comes by id or name
    for query in [
        "?repository=Arches",
        "?repository=arches",
        &format!("?repository={}", m.repository.as_uuid()),
    ] {
        let (status, named) = get(&m, &url(&m, &format!("/graph{query}"))).await;
        assert_eq!(status, 200, "{query}");
        assert_eq!(named, graph, "{query}");
    }
}

#[tokio::test]
async fn a_repository_without_a_map_has_an_empty_graph() {
    let m = mapped().await;
    let dir = tempfile::tempdir().unwrap();
    let (other, _, _) = fixture::bind(&m, "NEW", "Fresh", dir.path()).await;
    let (status, graph) = get(&m, &format!("/api/v1/projects/{other}/code-map/graph")).await;
    assert_eq!(status, 200, "{graph}");
    assert_eq!(graph["map"]["state"], "missing");
    assert_eq!(graph["nodes"], json!([]));
    assert_eq!(graph["edges"], json!([]));
    assert_eq!(graph["cycleEdges"], json!([]));
    assert_eq!(
        (
            graph["foldersLeftOut"].as_u64(),
            graph["edgesLeftOut"].as_u64()
        ),
        (Some(0), Some(0))
    );
}

#[tokio::test]
async fn two_folders_referring_to_each_other_split_off_one_edge() {
    let back = rust_file(
        "src/app/store/back.rs",
        vec![
            sym(
                SymbolKind::Module,
                "back",
                "app::app::store::back",
                None,
                (1, 9),
            ),
            sym(
                SymbolKind::Function,
                "again",
                "app::app::store::back::again",
                Some(0),
                (2, 8),
            ),
        ],
        vec![call(1, "run", Some("app::app::service::Service::run"), 5)],
    );
    let m = mapped_with(vec![back]).await;
    let (_, graph) = get(&m, &url(&m, "/graph")).await;
    assert_eq!(
        edges_of(&graph["edges"]),
        vec![("src/app", "src/api", 2), ("src/app", "src/app/store", 1)]
    );
    assert_eq!(
        edges_of(&graph["cycleEdges"]),
        vec![("src/app/store", "src/app", 1)]
    );
}

/// Files `t00/f.rs` and so on with one function each, and a caller of the nth one n + 1 times.
fn fan_out(targets: usize) -> Vec<nullradix_domain::IndexedFile> {
    let mut files: Vec<_> = (0..targets)
        .map(|at| {
            rust_file(
                &format!("t{at:02}/f.rs"),
                vec![
                    sym(
                        SymbolKind::Module,
                        "f",
                        &format!("app::t{at:02}::f"),
                        None,
                        (1, 9),
                    ),
                    sym(
                        SymbolKind::Function,
                        &format!("go{at:02}"),
                        &format!("app::t{at:02}::f::go{at:02}"),
                        Some(0),
                        (2, 8),
                    ),
                ],
                Vec::new(),
            )
        })
        .collect();
    let calls = (0..targets)
        .flat_map(|at| {
            (0..=at).map(move |time| {
                call(
                    1,
                    &format!("go{at:02}"),
                    Some(&format!("app::t{at:02}::f::go{at:02}")),
                    u32::try_from(time).unwrap() + 3,
                )
            })
        })
        .collect();
    files.push(rust_file(
        "caller/c.rs",
        vec![
            sym(SymbolKind::Module, "c", "app::caller::c", None, (1, 99)),
            sym(
                SymbolKind::Function,
                "all",
                "app::caller::c::all",
                Some(0),
                (2, 98),
            ),
        ],
        calls,
    ));
    files
}

#[tokio::test]
async fn a_folder_keeps_its_sixteen_most_referred_to_folders_and_counts_the_rest() {
    let m = mapped_with(fan_out(20)).await;
    let (_, graph) = get(&m, &url(&m, "/graph")).await;
    let edges = edges_of(&graph["edges"]);
    let caller: Vec<_> = edges
        .iter()
        .filter(|(_, to, _)| *to == "caller")
        .copied()
        .collect();
    assert_eq!(caller.len(), 16);
    // t04 to t19 are referred to 5 to 20 times; t00 to t03 are left out
    assert_eq!(caller.iter().map(|edge| edge.2).min(), Some(5));
    assert_eq!(caller.iter().map(|edge| edge.2).max(), Some(20));
    assert!(caller.iter().all(|(from, _, _)| *from >= "t04"));
    assert_eq!(graph["edgesLeftOut"], 4);
    assert_eq!(graph["foldersLeftOut"], 0);
}

/// `count` files in as many folders, named so they sort before the folders of the fixture.
fn many_folders(count: usize) -> Vec<nullradix_domain::IndexedFile> {
    (0..count)
        .map(|at| {
            rust_file(
                &format!("d{at:04}/x.rs"),
                vec![sym(SymbolKind::Module, "x", "app::x", None, (1, 1))],
                Vec::new(),
            )
        })
        .collect()
}

#[tokio::test]
async fn the_graph_shows_the_first_two_thousand_folders_and_counts_the_rest() {
    let m = mapped_with(many_folders(2005)).await;
    let (status, graph) = get(&m, &url(&m, "/graph")).await;
    assert_eq!(status, 200);
    let nodes = graph["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 2000);
    assert_eq!(nodes[0]["folder"], "d0000");
    assert_eq!(nodes[1999]["folder"], "d1999");
    // five more of the bulk and the three folders of the fixture
    assert_eq!(graph["foldersLeftOut"], 8);
    // the references of the fixture lead between folders that are left out
    assert_eq!(graph["edges"], json!([]));
    assert_eq!(graph["edgesLeftOut"], 0);
}

#[tokio::test]
async fn the_graph_names_the_repository_of_a_project_with_several() {
    let m = two_repositories().await;
    let (status, problem) = get(&m, &url(&m, "/graph")).await;
    assert_eq!(
        (status, problem["code"].as_str()),
        (422, Some("code-graph-needs-repository"))
    );
    assert_eq!(problem["errors"][0]["field"], "repository");
    let (status, problem) = get(&m, &url(&m, "/graph?repository=Nope")).await;
    assert_eq!(
        (status, problem["code"].as_str()),
        (422, Some("code-repository-unknown"))
    );
    let (status, graph) = get(&m, &url(&m, "/graph?repository=second")).await;
    assert_eq!(status, 200, "{graph}");
    assert_eq!(graph["repository"]["name"], "Second");
    let folders: Vec<&str> = names(&graph["nodes"], "folder");
    assert_eq!(folders, ["app", "lib"]);
}
