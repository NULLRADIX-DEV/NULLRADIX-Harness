use axum::body::Body;
use axum::http::{Request, header};
use nullradix_app::code_map::CodeIndexRepository;
use nullradix_domain::{Id, IndexState, IndexedFile, Project, SymbolKind};
use serde_json::{Value, json};

use super::{HINT_ROOM, HINT_TOO_LONG, Page, TEXT_MAX};
use crate::code_map::fixture::{
    Mapped, bind_board, build_map, bulk_files, call, mapped, mapped_with, rust_file, sym,
};
use crate::tests::{TestApi, bearer, send};
use crate::{RUN_HEADER, SESSION_HEADER};

async fn rpc(api: &TestApi, method: &str, params: Value, headers: &[(&str, &str)]) -> Value {
    let message = json!({ "jsonrpc": "2.0", "id": 3, "method": method, "params": params });
    let mut request = bearer(Request::post("/api/v1/memory/rpc"), &api.token)
        .header(header::CONTENT_TYPE, "application/json");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let (status, _, answer) = send(
        &api.router,
        request.body(Body::from(message.to_string())).unwrap(),
    )
    .await;
    assert_eq!(status.as_u16(), 200, "{answer}");
    answer
}

/// A tool call as the agent of `headers` makes it; the result of the call.
async fn tool_as(api: &TestApi, name: &str, arguments: Value, headers: &[(&str, &str)]) -> Value {
    let answer = rpc(
        api,
        "tools/call",
        json!({ "name": name, "arguments": arguments }),
        headers,
    )
    .await;
    answer["result"].clone()
}

/// A tool call naming the project `ARC`.
async fn tool(m: &Mapped, name: &str, mut arguments: Value) -> Value {
    arguments["project"] = json!("ARC");
    tool_as(m, name, arguments, &[]).await
}

fn text(result: &Value) -> &str {
    result["content"][0]["text"].as_str().unwrap()
}

fn code_of(result: &Value) -> &str {
    assert_eq!(result["isError"], true, "{result}");
    result["structuredContent"]["code"].as_str().unwrap()
}

async fn board_of(m: &Mapped) -> String {
    let project = m.project.parse::<Id<Project>>().unwrap();
    let boards = m.boards.list(Some(project)).await.unwrap();
    boards[0].board.id().as_uuid().to_string()
}

/// A run for a ticket of `ARC` whose folder is the repository.
async fn run_in_repository(m: &Mapped) -> String {
    let board = board_of(m).await;
    let create = bearer(
        Request::post(format!(
            "/api/v1/projects/{}/boards/{board}/tickets",
            m.project
        )),
        &m.token,
    )
    .header(header::CONTENT_TYPE, "application/json")
    .body(Body::from(json!({ "title": "Map it" }).to_string()))
    .unwrap();
    assert_eq!(send(&m.router, create).await.0.as_u16(), 201);
    let start = json!({
        "kind": "work", "subjectKey": "ARC-1", "prompt": "Go.", "cwd": m.root
    });
    let request = bearer(Request::post("/api/v1/dispatcher/runs"), &m.token)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(start.to_string()))
        .unwrap();
    // the test runner refuses to start it and the run is kept
    assert_eq!(send(&m.router, request).await.0.as_u16(), 503);
    let request = bearer(
        Request::get("/api/v1/runs?ticketKey=ARC-1&kind=work"),
        &m.token,
    )
    .body(Body::empty())
    .unwrap();
    let (_, _, runs) = send(&m.router, request).await;
    runs["items"][0]["id"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn the_code_tools_are_listed_for_every_caller_and_only_read() {
    let m = mapped().await;
    for headers in [
        vec![],
        vec![(RUN_HEADER, "run-1")],
        vec![(SESSION_HEADER, "s-1")],
    ] {
        let answer = rpc(&m, "tools/list", Value::Null, &headers).await;
        let tools = answer["result"]["tools"].as_array().unwrap();
        let names: Vec<&str> = tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        for name in ["code_overview", "code_find", "code_outline", "code_deps"] {
            assert!(names.contains(&name), "{name} in {names:?}");
        }
        for tool in tools
            .iter()
            .filter(|tool| tool["name"].as_str().unwrap().starts_with("code_"))
        {
            assert_eq!(tool["inputSchema"]["type"], "object", "{tool}");
            assert_eq!(tool["inputSchema"]["additionalProperties"], false, "{tool}");
            assert_eq!(tool["annotations"]["readOnlyHint"], true, "{tool}");
            assert!(
                tool["inputSchema"]["properties"]["project"].is_object(),
                "{tool}"
            );
        }
        let required = |name: &str| -> Value {
            tools.iter().find(|tool| tool["name"] == name).unwrap()["inputSchema"]["required"]
                .clone()
        };
        assert_eq!(required("code_find"), json!(["query"]));
        assert_eq!(required("code_deps"), json!(["symbol"]));
    }
    let start = rpc(
        &m,
        "initialize",
        json!({ "protocolVersion": "2025-06-18" }),
        &[],
    )
    .await;
    let instructions = start["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("code_find"), "{instructions}");
    assert!(!instructions.contains('\n'), "{instructions}");
}

#[tokio::test]
async fn find_prints_the_kind_the_qualified_name_the_place_and_the_signature() {
    let m = mapped().await;
    let found = tool(&m, "code_find", json!({ "query": "run" })).await;
    assert_eq!(found["isError"], false, "{found}");
    assert_eq!(
        text(&found),
        "method app::app::service::Service::run src/app/service.rs:10\n  method run()\n"
    );
    assert_eq!(found["structuredContent"]["cut"], false);
    assert_eq!(
        found["structuredContent"]["repositories"][0]["repository"],
        "Arches"
    );
    assert_eq!(found["structuredContent"]["repositories"][0]["more"], false);
    let none = tool(&m, "code_find", json!({ "query": "absent" })).await;
    assert_eq!(text(&none), "No symbol matches \"absent\".\n");
    let only = tool(
        &m,
        "code_find",
        json!({ "query": "serv", "kind": "struct" }),
    )
    .await;
    assert_eq!(
        text(&only),
        "struct app::app::service::Service src/app/service.rs:3\n  struct Service()\n"
    );
}

#[tokio::test]
async fn a_call_names_its_project_or_comes_from_a_run_or_session_in_its_repository() {
    let m = mapped().await;
    let ask = json!({ "query": "run" });
    // neither argument nor header: there is no project to take
    let lost = tool_as(&m, "code_find", ask.clone(), &[]).await;
    assert_eq!(code_of(&lost), "code-scope-missing");
    // the argument, by key or by id
    for project in ["ARC", "arc", m.project.as_str()] {
        let found = tool_as(
            &m,
            "code_find",
            json!({ "query": "run", "project": project }),
            &[],
        )
        .await;
        assert_eq!(found["isError"], false, "{project}: {found}");
        assert!(text(&found).contains("Service::run"));
    }
    let unknown = tool_as(
        &m,
        "code_find",
        json!({ "query": "run", "project": "NOPE" }),
        &[],
    )
    .await;
    assert_eq!(code_of(&unknown), "code-project-unknown");

    // the run works in the repository
    let run = run_in_repository(&m).await;
    let found = tool_as(&m, "code_find", ask.clone(), &[(RUN_HEADER, run.as_str())]).await;
    assert_eq!(found["isError"], false, "{found}");
    assert!(text(&found).contains("Service::run"));
    // a run the daemon does not know leaves nothing to go by
    let ghost = "0190a000-0000-7000-8000-000000000000";
    let lost = tool_as(&m, "code_find", ask.clone(), &[(RUN_HEADER, ghost)]).await;
    assert_eq!(code_of(&lost), "code-scope-missing");
    let lost = tool_as(&m, "code_find", ask.clone(), &[(RUN_HEADER, "run-1")]).await;
    assert_eq!(code_of(&lost), "code-scope-missing");

    // the session starts in the repository
    let start = json!({
        "id": uuid::Uuid::now_v7().to_string(), "sessionId": "s-1", "cwd": m.root, "occurredAt": 1
    });
    let request = bearer(Request::post("/api/v1/hooks/session-start"), &m.token)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(start.to_string()))
        .unwrap();
    assert_eq!(send(&m.router, request).await.0.as_u16(), 200);
    let found = tool_as(&m, "code_find", ask.clone(), &[(SESSION_HEADER, "s-1")]).await;
    assert_eq!(found["isError"], false, "{found}");
    assert!(text(&found).contains("Service::run"));
    let lost = tool_as(&m, "code_find", ask.clone(), &[(SESSION_HEADER, "s-2")]).await;
    assert_eq!(code_of(&lost), "code-scope-missing");
    // the argument wins over the headers
    let other = tool_as(
        &m,
        "code_find",
        json!({ "query": "run", "project": "NOPE" }),
        &[(SESSION_HEADER, "s-1")],
    )
    .await;
    assert_eq!(code_of(&other), "code-project-unknown");
}

#[tokio::test]
async fn deps_keep_exact_by_name_name_only_external_and_unresolved_apart() {
    let m = mapped().await;
    let callers = tool(
        &m,
        "code_deps",
        json!({ "symbol": "app::app::service::Service::run", "direction": "in" }),
    )
    .await;
    assert_eq!(
        text(&callers),
        "method app::app::service::Service::run src/app/service.rs:10  direction in, depth 1\n\
         References (exact unless marked):\n\
         src/api/routes.rs:7 calls <- app::api::routes::handle\n\
         src/api/auth.rs:6 calls <- app::api::auth::check\n\
         Name-only callers (the receiver type is unknown, so they may or may not call it):\n\
         src/api/routes.rs:9 calls <- app::api::routes::handle\n"
    );
    let out = tool(
        &m,
        "code_deps",
        json!({ "symbol": "app::api::routes::handle", "direction": "out" }),
    )
    .await;
    assert_eq!(
        text(&out),
        "function app::api::routes::handle src/api/routes.rs:5  direction out, depth 1\n\
         References (exact unless marked):\n\
         src/api/routes.rs:7 calls app::app::service::Service::run (src/app/service.rs:10)\n\
         External references:\n\
         src/api/routes.rs:11 calls tokio::spawn [external]\n\
         Name-only references (the receiver type is unknown, so the callee is not proven):\n\
         src/api/routes.rs:9 calls .run [name-only, receiver type unknown]\n\
         Unresolved references:\n\
         src/api/routes.rs:12 calls nowhere [unresolved]\n"
    );
    let by_name = tool(
        &m,
        "code_deps",
        json!({ "symbol": "app::app::lookup::find", "direction": "out" }),
    )
    .await;
    assert!(
        text(&by_name).contains(
            "src/app/lookup.rs:4 calls app::app::util::helper (src/app/util.rs:2) [by name, not proven]\n"
        ),
        "{}",
        text(&by_name)
    );
    let deep = tool(
        &m,
        "code_deps",
        json!({ "symbol": "app::app::store::db::get", "direction": "in", "depth": 2 }),
    )
    .await;
    assert!(
        text(&deep).contains(
            "
d2 src/api/routes.rs:7 calls app::api::routes::handle -> app::app::service::Service::run (src/app/service.rs:10)
"
        ),
        "{}",
        text(&deep)
    );
    let both = tool(
        &m,
        "code_deps",
        json!({ "symbol": "app::app::service::Service::run", "kinds": ["calls"] }),
    )
    .await;
    assert!(text(&both).contains("direction both, depth 1"));
    assert!(text(&both).contains("<- app::api::auth::check"));
    assert!(text(&both).contains("calls app::app::store::db::get"));
    let none = tool(
        &m,
        "code_deps",
        json!({ "symbol": "app::app::service::Service::run", "kinds": "imports" }),
    )
    .await;
    assert!(text(&none).contains("No references."), "{}", text(&none));
}

#[tokio::test]
async fn deps_of_a_name_that_fits_several_symbols_list_them_and_an_unknown_one_is_an_error() {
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
    let ambiguous = tool(&m, "code_deps", json!({ "symbol": "run" })).await;
    assert_eq!(ambiguous["isError"], false, "{ambiguous}");
    let listed = text(&ambiguous);
    assert!(
        listed.starts_with("\"run\" fits several symbols"),
        "{listed}"
    );
    assert!(listed.contains("function app::app::other::run src/app/other.rs:3\n"));
    assert!(listed.contains("method app::app::service::Service::run src/app/service.rs:10\n"));
    let placed = tool(&m, "code_deps", json!({ "symbol": "src/app/other.rs:3" })).await;
    assert!(
        text(&placed).starts_with("function app::app::other::run src/app/other.rs:3"),
        "{}",
        text(&placed)
    );
    let unknown = tool(&m, "code_deps", json!({ "symbol": "nothing" })).await;
    assert_eq!(code_of(&unknown), "code-symbol-unknown");
}

#[tokio::test]
async fn outlines_are_trees_of_a_file_a_folder_and_a_symbol() {
    let m = mapped().await;
    let file = tool(&m, "code_outline", json!({ "path": "src/app/service.rs" })).await;
    assert_eq!(
        text(&file),
        "src/app/service.rs  3 symbols\n\
         1-60 module module service()\n\
         \x20 3-50 struct struct Service()\n\
         \x20   10-30 method method run()\n"
    );
    let folder = tool(&m, "code_outline", json!({ "path": "src/app" })).await;
    assert_eq!(
        text(&folder),
        "src/app/\n\
         lookup.rs  rust 2 symbols\n\
         service.rs  rust 3 symbols\n\
         store/  1 files, 2 symbols\n\
         util.rs  rust 2 symbols\n"
    );
    let symbol = tool(
        &m,
        "code_outline",
        json!({ "module": "app::app::service::Service" }),
    )
    .await;
    assert_eq!(
        text(&symbol),
        "struct app::app::service::Service src/app/service.rs:3\n10-30 method method run()\n"
    );
    let missing = tool(&m, "code_outline", json!({ "path": "src/nothing.rs" })).await;
    assert_eq!(code_of(&missing), "code-path-unknown");
    let neither = tool(&m, "code_outline", json!({})).await;
    assert_eq!(code_of(&neither), "mcp-arguments-invalid");
}

#[tokio::test]
async fn the_overview_lists_folders_with_their_files_and_what_they_depend_on() {
    let m = mapped().await;
    let overview = tool(&m, "code_overview", json!({})).await;
    assert_eq!(
        text(&overview),
        "src/api  2 files, 4 symbols  -> src/app (2)\n\
         src/app  3 files, 7 symbols  -> src/app/store (1)\n\
         src/app/store  1 files, 2 symbols\n"
    );
    let after = tool(&m, "code_overview", json!({ "after": "src/app" })).await;
    assert_eq!(text(&after), "src/app/store  1 files, 2 symbols\n");
    let past = tool(&m, "code_overview", json!({ "after": "zzz" })).await;
    assert_eq!(text(&past), "No folders after that one.\n");
}

fn assert_within_the_cap(result: &Value) {
    assert!(
        text(result).len() <= TEXT_MAX,
        "{} bytes",
        text(result).len()
    );
}

/// The folder or entry the hint of an answer says to continue after.
fn continue_after(result: &Value) -> Option<String> {
    let text = text(result);
    let start = text.find("after=\"")? + "after=\"".len();
    let end = text[start..].find('"')? + start;
    Some(text[start..end].to_owned())
}

#[tokio::test]
async fn an_answer_never_passes_8_kib_and_says_how_to_go_on() {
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
    let mut extra = bulk_files(450);
    extra.push(many);
    let m = mapped_with(extra).await;

    let found = tool(
        &m,
        "code_find",
        json!({ "query": "bulk_item", "limit": 200 }),
    )
    .await;
    assert_within_the_cap(&found);
    assert!(
        text(&found)
            .trim_end()
            .ends_with("lower limit and ask again."),
        "{}",
        text(&found)
    );
    assert_eq!(found["structuredContent"]["cut"], true);
    assert_eq!(found["structuredContent"]["repositories"][0]["more"], true);
    // a limit of 3 is under the cap and under the matches: the hint says so as well
    let few = tool(&m, "code_find", json!({ "query": "bulk_item", "limit": 3 })).await;
    assert_eq!(few["structuredContent"]["cut"], false);
    assert!(text(&few).contains("More symbols match"));

    let deps = tool(
        &m,
        "code_deps",
        json!({ "symbol": "app::app::service::Service::run", "direction": "in", "limit": 200 }),
    )
    .await;
    assert_within_the_cap(&deps);
    assert!(
        text(&deps).contains("capped at 8 KiB") && !text(&deps).contains("raise limit"),
        "{}",
        text(&deps)
    );
    assert_eq!(deps["structuredContent"]["cut"], true);

    let file = tool(&m, "code_outline", json!({ "path": "src/bulk.rs" })).await;
    assert_within_the_cap(&file);
    assert!(
        text(&file).contains("The outline is cut"),
        "{}",
        text(&file)
    );
}

#[tokio::test]
async fn overview_and_folder_outline_continue_after_the_last_entry_shown() {
    let long = |at: usize| format!("{}{at:03}", "d".repeat(150));
    let folders: Vec<IndexedFile> = (0..120)
        .map(|at| {
            rust_file(
                &format!("{}/m.rs", long(at)),
                vec![
                    sym(
                        SymbolKind::Module,
                        "m",
                        &format!("app::d{at}"),
                        None,
                        (1, 9),
                    ),
                    sym(
                        SymbolKind::Function,
                        "go",
                        &format!("app::d{at}::go"),
                        Some(0),
                        (2, 8),
                    ),
                ],
                vec![call(1, "helper", Some("app::app::util::helper"), 4)],
            )
        })
        .collect();
    let long_files: Vec<IndexedFile> = (0..80)
        .map(|at| {
            rust_file(
                &format!("src/long/{}{at:02}.rs", "f".repeat(200)),
                vec![sym(
                    SymbolKind::Module,
                    "f",
                    &format!("app::f{at}"),
                    None,
                    (1, 2),
                )],
                Vec::new(),
            )
        })
        .collect();
    let mut extra = folders;
    extra.extend(long_files);
    let m = mapped_with(extra).await;

    let mut seen = Vec::new();
    let mut after: Option<String> = None;
    let mut pages = 0;
    loop {
        let arguments = after
            .as_ref()
            .map_or(json!({}), |folder| json!({ "after": folder }));
        let page = tool(&m, "code_overview", arguments).await;
        assert_within_the_cap(&page);
        seen.extend(
            text(&page)
                .lines()
                .filter(|line| !line.starts_with("More folders"))
                .map(|line| line.split("  ").next().unwrap().to_owned()),
        );
        pages += 1;
        assert!(pages < 40, "the pages never end");
        match continue_after(&page) {
            Some(folder) => after = Some(folder),
            None => break,
        }
    }
    // every folder of the map comes once, in order, over several pages
    let mut expected: Vec<String> = (0..120).map(long).collect();
    expected.extend(["src/api", "src/app", "src/app/store", "src/long"].map(str::to_owned));
    expected.sort();
    assert_eq!(seen, expected);
    assert!(pages > 3, "the cap cut the pages short: {pages}");

    let mut entries = Vec::new();
    let mut after: Option<String> = None;
    let mut pages = 0;
    loop {
        let mut arguments = json!({ "path": "src/long" });
        if let Some(entry) = &after {
            arguments["after"] = json!(entry);
        }
        let page = tool(&m, "code_outline", arguments).await;
        assert_within_the_cap(&page);
        entries.extend(
            text(&page)
                .lines()
                .skip(1)
                .filter(|line| !line.starts_with("More follows"))
                .map(|line| line.split("  ").next().unwrap().to_owned()),
        );
        pages += 1;
        assert!(pages < 40, "the pages never end");
        match continue_after(&page) {
            Some(entry) => after = Some(entry),
            None => break,
        }
    }
    let mut expected: Vec<String> = (0..80)
        .map(|at| format!("{}{at:02}.rs", "f".repeat(200)))
        .collect();
    expected.sort();
    assert_eq!(entries, expected);
    assert!(pages > 1);
}

#[tokio::test]
async fn a_map_being_rebuilt_failed_or_missing_is_told_in_the_answer() {
    let m = mapped().await;
    m.put_state(IndexState::Failed).await;
    let failed = tool(&m, "code_find", json!({ "query": "run" })).await;
    assert_eq!(failed["isError"], false);
    assert!(
        text(&failed).starts_with(
            "The last indexing of Arches failed (the walk of the checkout failed); the answer comes from the map before.\n"
        ),
        "{}",
        text(&failed)
    );
    assert!(text(&failed).contains("Service::run"));
    assert_eq!(
        failed["structuredContent"]["repositories"][0]["map"],
        "failed"
    );

    m.put_state(IndexState::Idle).await;
    m.put_state(IndexState::Indexing).await;
    let building = tool(&m, "code_overview", json!({})).await;
    assert!(
        text(&building).starts_with(
            "The code map of Arches is being rebuilt; the answer may be old or incomplete.\n"
        ),
        "{}",
        text(&building)
    );
    assert!(text(&building).contains("src/api  2 files"));
    assert_eq!(
        building["structuredContent"]["repositories"][0]["map"],
        "indexing"
    );

    let dir = tempfile::tempdir().unwrap();
    let project = m.projects.create("NEW", "New").await.unwrap();
    bind_board(&m, project.id(), "Fresh", dir.path()).await;
    for (name, arguments) in [
        ("code_find", json!({ "query": "run" })),
        ("code_overview", json!({})),
        ("code_outline", json!({ "path": "src" })),
        ("code_deps", json!({ "symbol": "run" })),
    ] {
        let mut arguments = arguments;
        arguments["project"] = json!("NEW");
        let none = tool_as(&m, name, arguments, &[]).await;
        assert_eq!(none["isError"], false, "{name}: {none}");
        assert_eq!(
            text(&none),
            "The code map of Fresh is not built yet; the daemon maps a repository after it starts or is added.\n",
            "{name}"
        );
        assert_eq!(
            none["structuredContent"]["repositories"][0]["map"],
            "missing"
        );
    }
}

#[tokio::test]
async fn a_control_character_in_a_query_is_a_tool_error_naming_the_field() {
    let m = mapped().await;
    for (name, arguments, field) in [
        ("code_find", json!({ "query": "abc\u{0}def" }), "query"),
        ("code_find", json!({ "query": "a\u{0}" }), "query"),
        ("code_deps", json!({ "symbol": "abc\u{0}def" }), "query"),
        ("code_outline", json!({ "path": "abc\u{0}def" }), "path"),
    ] {
        let result = tool(&m, name, arguments.clone()).await;
        let code = format!("{field}-control");
        assert_eq!(code_of(&result), code, "{name} {arguments}");
        let line = format!("- {field}:");
        assert!(text(&result).contains(&line), "{}", text(&result));
    }
}

#[tokio::test]
async fn bad_arguments_are_tool_errors_naming_the_field() {
    let m = mapped().await;
    for (name, arguments, code) in [
        ("code_find", json!({}), "mcp-arguments-invalid"),
        ("code_find", json!({ "query": 5 }), "mcp-arguments-invalid"),
        ("code_find", json!({ "query": " " }), "query-empty"),
        (
            "code_find",
            json!({ "query": "x", "kind": "field" }),
            "code-kind-invalid",
        ),
        (
            "code_find",
            json!({ "query": "x", "limit": 0 }),
            "limit-invalid",
        ),
        (
            "code_find",
            json!({ "query": "x", "limit": 201 }),
            "limit-invalid",
        ),
        (
            "code_find",
            json!({ "query": "x", "limit": -3 }),
            "limit-invalid",
        ),
        (
            "code_find",
            json!({ "query": "x", "limit": 9_999_999_999_i64 }),
            "limit-invalid",
        ),
        (
            "code_find",
            json!({ "query": "x", "limit": "many" }),
            "mcp-arguments-invalid",
        ),
        ("code_deps", json!({}), "mcp-arguments-invalid"),
        (
            "code_deps",
            json!({ "symbol": "run", "depth": 4 }),
            "depth-invalid",
        ),
        (
            "code_deps",
            json!({ "symbol": "run", "depth": 0 }),
            "depth-invalid",
        ),
        (
            "code_deps",
            json!({ "symbol": "run", "depth": 300 }),
            "depth-invalid",
        ),
        (
            "code_deps",
            json!({ "symbol": "run", "direction": "up" }),
            "code-direction-invalid",
        ),
        (
            "code_deps",
            json!({ "symbol": "run", "kinds": ["reads"] }),
            "code-edge-kind-invalid",
        ),
        (
            "code_deps",
            json!({ "symbol": "run", "kinds": [5] }),
            "mcp-arguments-invalid",
        ),
        (
            "code_deps",
            json!({ "symbol": "run", "kinds": 5 }),
            "mcp-arguments-invalid",
        ),
        (
            "code_deps",
            json!({ "symbol": "run", "limit": 201 }),
            "limit-invalid",
        ),
        ("code_outline", json!({ "path": " " }), "path-empty"),
        ("code_overview", json!({ "after": " " }), "path-empty"),
        (
            "code_overview",
            json!({ "after": 5 }),
            "mcp-arguments-invalid",
        ),
    ] {
        let result = tool(&m, name, arguments.clone()).await;
        assert_eq!(code_of(&result), code, "{name} {arguments}");
    }
    let long = "q".repeat(201);
    let result = tool(&m, "code_find", json!({ "query": long })).await;
    assert_eq!(code_of(&result), "value-too-long");
    assert!(text(&result).contains("- query:"), "{}", text(&result));
    let unknown = rpc(&m, "tools/call", json!({ "name": "code_nothing" }), &[]).await;
    assert_eq!(unknown["error"]["code"], -32602);
}

#[tokio::test]
async fn a_project_with_several_repositories_answers_per_repository() {
    let m = mapped().await;
    let dir = tempfile::tempdir().unwrap();
    let project = m.project.parse::<Id<Project>>().unwrap();
    let (second, root) = bind_board(&m, project, "Second", dir.path()).await;
    let other = rust_file(
        "lib/run.rs",
        vec![
            sym(SymbolKind::Module, "run", "lib::run", None, (1, 9)),
            sym(
                SymbolKind::Function,
                "run",
                "lib::run::run",
                Some(0),
                (2, 8),
            ),
        ],
        Vec::new(),
    );
    build_map(&m, second, &root, &[other]).await;
    let found = tool(&m, "code_find", json!({ "query": "run" })).await;
    assert_eq!(
        text(&found),
        "== Arches ==\n\
         method app::app::service::Service::run src/app/service.rs:10\n\
         \x20 method run()\n\
         == Second ==\n\
         module lib::run lib/run.rs:1\n\
         \x20 module run()\n\
         function lib::run::run lib/run.rs:2\n\
         \x20 function run()\n"
    );
    assert_eq!(
        found["structuredContent"]["repositories"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    // a path that only one of them holds is found there, and unknown to both is an error
    let folder = tool(&m, "code_outline", json!({ "path": "lib" })).await;
    assert!(
        text(&folder).contains("== Second ==\nlib/\nrun.rs  rust 2 symbols\n"),
        "{}",
        text(&folder)
    );
    assert!(
        text(&folder).contains("== Arches ==\nNo file, folder or symbol \"lib\" in this map.\n")
    );
    let neither = tool(&m, "code_outline", json!({ "path": "nowhere" })).await;
    assert_eq!(code_of(&neither), "code-path-unknown");
}

#[tokio::test]
async fn a_project_with_more_repositories_than_the_bound_searches_the_first_ones() {
    let m = mapped().await;
    let dir = tempfile::tempdir().unwrap();
    let project = m.project.parse::<Id<Project>>().unwrap();
    for at in 0..8 {
        bind_board(&m, project, &format!("Repo{at}"), dir.path()).await;
    }
    let found = tool(&m, "code_find", json!({ "query": "run" })).await;
    let sections = text(&found)
        .lines()
        .filter(|line| line.starts_with("== "))
        .count();
    assert_eq!(sections, 8);
    assert!(
        text(&found).contains("1 more repositories of the project are left out; only the first 8 by name are searched."),
        "{}",
        text(&found)
    );
    let (status, map) = {
        let request = bearer(
            Request::get(format!("/api/v1/projects/{}/code-map", m.project)),
            &m.token,
        )
        .body(Body::empty())
        .unwrap();
        let (status, _, json) = send(&m.router, request).await;
        (status.as_u16(), json)
    };
    assert_eq!(status, 200);
    assert_eq!(
        (
            map["repositories"].as_array().unwrap().len(),
            map["omitted"].as_u64()
        ),
        (8, Some(1))
    );
}

#[tokio::test]
async fn the_tools_only_read() {
    let m = mapped().await;
    let before = m.store.find(m.repository).await.unwrap().unwrap();
    let feed = m.changes.head().await.unwrap();
    for (name, arguments) in [
        ("code_overview", json!({})),
        ("code_find", json!({ "query": "run" })),
        ("code_outline", json!({ "path": "src" })),
        (
            "code_deps",
            json!({ "symbol": "app::app::service::Service::run" }),
        ),
    ] {
        let result = tool(&m, name, arguments).await;
        assert_eq!(result["isError"], false, "{name}: {result}");
    }
    assert_eq!(m.store.find(m.repository).await.unwrap().unwrap(), before);
    assert_eq!(m.changes.head().await.unwrap(), feed);
    assert_eq!(m.index_requests.taken(), Vec::new());
}

#[test]
fn a_page_keeps_room_for_the_hint_and_never_passes_the_cap() {
    let mut page = Page::new();
    let line = "x".repeat(99);
    let mut added = 0;
    while page.line(&line) {
        added += 1;
    }
    // 100 bytes a line; what fits next to the room for the hint
    assert_eq!(added, (TEXT_MAX - HINT_ROOM) / 100);
    assert!(page.cut);
    // a line that does not fit stays out even when a shorter one would
    assert!(!page.line("y"));
    let text = page.finish(Some("z".repeat(HINT_ROOM * 2)));
    assert!(text.len() <= TEXT_MAX, "{}", text.len());
    // a hint that does not fit gives way to a short one; it is never cut
    assert!(text.ends_with(&format!("{HINT_TOO_LONG}\n")));
    assert!(!text.contains("zz"));
    // the room is counted in bytes: 300 characters of two bytes do not fit
    let mut wide = Page::new();
    assert!(wide.line("one"));
    let text = wide.finish(Some("\u{e9}".repeat(300)));
    assert!(text.ends_with(&format!("{HINT_TOO_LONG}\n")), "{text}");
    // a hint that fits is kept whole
    let mut fits = Page::new();
    assert!(fits.line("one"));
    let hint = "h".repeat(HINT_ROOM - 1);
    assert_eq!(fits.finish(Some(hint.clone())), format!("one\n{hint}\n"));
    // without a hint nothing is added
    let mut short = Page::new();
    assert!(short.line("one"));
    assert_eq!(short.finish(None), "one\n");
}

/// The repository and cursor of each way a hint says to go on.
fn asks_of(result: &Value, tool: &str) -> Vec<(String, Option<String>)> {
    let text = text(result);
    let Some(start) = text.find(&format!("call {tool} again with ")) else {
        return Vec::new();
    };
    let rest = &text[start + format!("call {tool} again with ").len()..];
    let rest = rest.split([';', '\n']).next().unwrap();
    let rest = rest.split(", with the same path").next().unwrap();
    rest.split(" or ")
        .map(|ask| {
            let quoted = |key: &str| -> Option<String> {
                let from = ask.find(&format!("{key}=\""))? + key.len() + 2;
                let to = ask[from..].find('"')? + from;
                Some(ask[from..to].to_owned())
            };
            (quoted("repository").unwrap(), quoted("after"))
        })
        .collect()
}

/// `count` folders of one file each, with names long enough for the cap to cut a page.
fn many_folders(prefix: &str, count: usize) -> Vec<IndexedFile> {
    (0..count)
        .map(|at| {
            rust_file(
                &format!("{prefix}{}{at:02}/m.rs", "d".repeat(160)),
                vec![sym(SymbolKind::Module, "m", "app::m", None, (1, 2))],
                Vec::new(),
            )
        })
        .collect()
}

#[tokio::test]
async fn a_cursor_belongs_to_one_repository_and_following_the_hints_visits_every_folder_once() {
    let m = mapped_with(many_folders("a", 60)).await;
    let dir = tempfile::tempdir().unwrap();
    let project = m.project.parse::<Id<Project>>().unwrap();
    let (second, root) = bind_board(&m, project, "Second", dir.path()).await;
    build_map(&m, second, &root, &many_folders("b", 60)).await;

    let mut seen: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    let mut queue: Vec<(Option<String>, Option<String>)> = vec![(None, None)];
    let mut calls = 0;
    while let Some((repository, after)) = queue.pop() {
        calls += 1;
        assert!(calls < 60, "the pages never end");
        let mut arguments = json!({});
        if let Some(repository) = &repository {
            arguments["repository"] = json!(repository);
        }
        if let Some(after) = &after {
            arguments["after"] = json!(after);
        }
        let page = tool(&m, "code_overview", arguments).await;
        assert_eq!(page["isError"], false, "{page}");
        assert_within_the_cap(&page);
        let mut current = repository.clone();
        for line in text(&page).lines() {
            if let Some(name) = line
                .strip_prefix("== ")
                .and_then(|line| line.strip_suffix(" =="))
            {
                current = Some(name.to_owned());
            } else if line.starts_with("More folders") {
                break;
            } else {
                let folder = line.split("  ").next().unwrap().to_owned();
                seen.entry(current.clone().unwrap())
                    .or_default()
                    .push(folder);
            }
        }
        for (name, after) in asks_of(&page, "code_overview") {
            queue.push((Some(name), after));
        }
    }
    let expected = |prefix: &str, extra: &[&str]| -> Vec<String> {
        let mut folders: Vec<String> = (0..60)
            .map(|at| format!("{prefix}{}{at:02}", "d".repeat(160)))
            .collect();
        folders.extend(extra.iter().map(|folder| (*folder).to_owned()));
        folders.sort();
        folders
    };
    let mut arches = seen.remove("Arches").unwrap();
    arches.sort();
    assert_eq!(
        arches,
        expected("a", &["src/api", "src/app", "src/app/store"])
    );
    let mut other = seen.remove("Second").unwrap();
    other.sort();
    assert_eq!(other, expected("b", &[]));
    assert!(calls >= 4, "the cap cut the pages short: {calls}");
}

#[tokio::test]
async fn an_answer_that_leaves_a_repository_out_names_it() {
    let m = mapped_with(many_folders("a", 60)).await;
    let dir = tempfile::tempdir().unwrap();
    let project = m.project.parse::<Id<Project>>().unwrap();
    let (second, root) = bind_board(&m, project, "Second", dir.path()).await;
    build_map(&m, second, &root, &many_folders("b", 3)).await;
    let page = tool(&m, "code_overview", json!({})).await;
    assert_eq!(page["structuredContent"]["cut"], true, "{}", text(&page));
    assert!(
        text(&page).contains("(no room for Second)"),
        "{}",
        text(&page)
    );
    assert!(!text(&page).contains("== Second =="));
    let asks = asks_of(&page, "code_overview");
    assert_eq!(asks[0].0, "Arches");
    assert!(asks[0].1.is_some());
    assert_eq!(asks[1], (String::from("Second"), None));
    assert_eq!(page["structuredContent"]["repositories"][1]["shown"], false);
    // a search that has no room for the second repository says so too
    let bulk = mapped_with(bulk_files(260)).await;
    let dir = tempfile::tempdir().unwrap();
    let project = bulk.project.parse::<Id<Project>>().unwrap();
    let (other, root) = bind_board(&bulk, project, "Second", dir.path()).await;
    build_map(&bulk, other, &root, &bulk_files(3)).await;
    let found = tool(
        &bulk,
        "code_find",
        json!({ "query": "bulk_item", "limit": 200 }),
    )
    .await;
    assert!(
        text(&found).contains("Not shown for lack of room: Second;"),
        "{}",
        text(&found)
    );
    assert!(text(&found).contains("call code_find again with repository=\"Second\""));
}

#[tokio::test]
async fn a_cursor_needs_its_repository_when_the_project_has_several() {
    let m = mapped().await;
    let dir = tempfile::tempdir().unwrap();
    let project = m.project.parse::<Id<Project>>().unwrap();
    let (second, root) = bind_board(&m, project, "Second", dir.path()).await;
    build_map(&m, second, &root, &many_folders("b", 2)).await;
    for (name, arguments) in [
        ("code_overview", json!({ "after": "src" })),
        ("code_outline", json!({ "path": ".", "after": "src" })),
    ] {
        let result = tool(&m, name, arguments).await;
        assert_eq!(code_of(&result), "code-after-needs-repository", "{name}");
    }
    let result = tool(&m, "code_overview", json!({ "repository": "Nope" })).await;
    assert_eq!(code_of(&result), "code-repository-unknown");
    assert!(
        text(&result).contains("Arches, Second"),
        "{}",
        text(&result)
    );
    // one repository by name, in any case, answers alone and takes its cursor
    let one = tool(&m, "code_overview", json!({ "repository": "second" })).await;
    assert!(!text(&one).contains("== "), "{}", text(&one));
    assert!(text(&one).starts_with('b'), "{}", text(&one));
    let after = tool(
        &m,
        "code_overview",
        json!({ "repository": "Arches", "after": "src/api" }),
    )
    .await;
    assert_eq!(
        text(&after),
        "src/app  3 files, 7 symbols  -> src/app/store (1)\nsrc/app/store  1 files, 2 symbols\n"
    );
    let outline = tool(
        &m,
        "code_outline",
        json!({ "repository": "Arches", "path": "src/app", "after": "service.rs" }),
    )
    .await;
    assert!(
        text(&outline).starts_with("src/app/\nstore/"),
        "{}",
        text(&outline)
    );
}

#[tokio::test]
async fn a_step_after_a_by_name_step_is_marked_not_proven_for_agents() {
    let module =
        |name: &str, qualified: &str| sym(SymbolKind::Module, name, qualified, None, (1, 9));
    let function =
        |name: &str, qualified: &str| sym(SymbolKind::Function, name, qualified, Some(0), (2, 8));
    let m = mapped_with(vec![
        rust_file(
            "src/app/guess.rs",
            vec![
                module("guess", "app::g"),
                function("guess", "app::g::guess"),
            ],
            vec![call(1, "mid", Some("app::g::mid"), 4)],
        ),
        rust_file(
            "src/app/mid.rs",
            vec![module("mid", "app::m"), function("mid", "app::m::mid")],
            vec![
                call(1, "get", Some("app::app::store::db::get"), 4),
                call(1, "tokio::spawn", None, 5),
            ],
        ),
    ])
    .await;
    let deep = tool(
        &m,
        "code_deps",
        json!({ "symbol": "app::g::guess", "direction": "out", "depth": 2 }),
    )
    .await;
    let lines: Vec<&str> = text(&deep).lines().collect();
    assert!(
        lines.contains(
            &"src/app/guess.rs:4 calls app::m::mid (src/app/mid.rs:2) [by name, not proven]"
        ),
        "{}",
        text(&deep)
    );
    assert!(
        lines.iter().any(|line| line
            .starts_with("d2 src/app/mid.rs:4 calls app::m::mid -> app::app::store::db::get")
            && line.ends_with("[not proven: reached through a by-name step]")),
        "{}",
        text(&deep)
    );
    // a step that is exact all the way carries no mark
    let sure = tool(
        &m,
        "code_deps",
        json!({ "symbol": "app::m::mid", "direction": "out", "depth": 2 }),
    )
    .await;
    assert!(text(&sure).contains("[external]"), "{}", text(&sure));
    assert!(!text(&sure).contains("by-name step"), "{}", text(&sure));
}

#[tokio::test]
async fn a_caller_found_by_name_is_marked_on_incoming_lines_too() {
    let m = mapped().await;
    let callers = tool(
        &m,
        "code_deps",
        json!({ "symbol": "app::app::util::helper", "direction": "in" }),
    )
    .await;
    assert_eq!(
        text(&callers),
        "function app::app::util::helper src/app/util.rs:2  direction in, depth 1\n\
         References (exact unless marked):\n\
         src/app/lookup.rs:4 calls <- app::app::lookup::find [by name, not proven]\n"
    );
    // an exact caller carries no mark
    let exact = tool(
        &m,
        "code_deps",
        json!({ "symbol": "app::app::store::db::get", "direction": "in" }),
    )
    .await;
    assert!(!text(&exact).contains("by name"), "{}", text(&exact));
}

#[tokio::test]
async fn a_cut_of_the_limit_alone_says_to_raise_it() {
    let callers: Vec<_> = (0..20)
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
    let deps = tool(
        &m,
        "code_deps",
        json!({ "symbol": "app::app::service::Service::run", "direction": "in", "limit": 3 }),
    )
    .await;
    assert_eq!(deps["structuredContent"]["cut"], false);
    assert!(text(&deps).contains("raise limit"), "{}", text(&deps));
    assert!(!text(&deps).contains("capped"));
}
