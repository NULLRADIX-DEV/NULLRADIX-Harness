use axum::body::Body;
use axum::http::{Request, header};
use serde_json::{Value, json};

use super::{TEXT_MAX, UNREADABLE_SHOWN, listing};
use crate::tests::{TestApi, bearer, send, test_api};
use crate::{DocCommentDto, DocCommentFilterDto, DocCommentStatusDto, RUN_HEADER};

const SPEC: &str = "docs/superpowers/specs/2026-01-02-login-design.md";
const PLAN: &str = "docs/superpowers/plans/2026-01-02-login.md";

struct Repo {
    api: TestApi,
    dir: tempfile::TempDir,
    base: String,
    board: String,
}

fn git(dir: &std::path::Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

/// A board whose checkout holds a spec and a plan.
async fn repo() -> Repo {
    let api = test_api().await;
    let dir = tempfile::tempdir().unwrap();
    let project = api.projects.create("ARC", "Arches").await.unwrap();
    let board = api
        .boards
        .create(project.id(), "Main", &api.person)
        .await
        .unwrap()
        .board;
    git(dir.path(), &["init", "-q", "-b", "main"]);
    for (path, text) in [
        (SPEC, "# Login\ntext\n## Flow\nmore\n"),
        (PLAN, "# Plan\nsteps\n"),
    ] {
        let file = dir.path().join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    api.boards
        .set_repository(
            project.id(),
            board.id(),
            api.runners.local().id(),
            &dir.path().to_string_lossy(),
            board.version(),
        )
        .await
        .unwrap();
    let board_id = board.id().as_uuid().to_string();
    let base = format!(
        "/api/v1/projects/{}/boards/{board_id}/docs/comments",
        project.id().as_uuid()
    );
    Repo {
        api,
        dir,
        base,
        board: board_id,
    }
}

async fn rpc(api: &TestApi, method: &str, params: Value, run: Option<&str>) -> Value {
    let message = json!({ "jsonrpc": "2.0", "id": 3, "method": method, "params": params });
    let mut request = bearer(Request::post("/api/v1/memory/rpc"), &api.token)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(run) = run {
        request = request.header(RUN_HEADER, run);
    }
    let (status, _, answer) = send(
        &api.router,
        request.body(Body::from(message.to_string())).unwrap(),
    )
    .await;
    assert_eq!(status.as_u16(), 200, "{answer}");
    answer
}

/// A tool call as an agent of the run `run-1` makes it.
async fn tool(repo: &Repo, name: &str, arguments: Value) -> Value {
    let params = json!({ "name": name, "arguments": arguments });
    rpc(&repo.api, "tools/call", params, Some("run-1")).await["result"].clone()
}

fn text(result: &Value) -> &str {
    result["content"][0]["text"].as_str().unwrap()
}

fn code_of(result: &Value) -> &str {
    assert_eq!(result["isError"], true, "{result}");
    result["structuredContent"]["code"].as_str().unwrap()
}

/// A person comments on `path`; the comment as the route answers it.
async fn comment(repo: &Repo, path: &str, body: &str, quote: &str, heading: Option<&str>) -> Value {
    let input = json!({
        "path": path, "text": body, "quote": quote, "heading": heading,
        "startLine": heading.map(|_| 2), "endLine": heading.map(|_| 2),
    });
    let request = bearer(Request::post(&repo.base), &repo.api.token)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(input.to_string()))
        .unwrap();
    let (status, _, answer) = send(&repo.api.router, request).await;
    assert_eq!(status.as_u16(), 201, "{answer}");
    answer
}

fn sidecar(repo: &Repo, path: &str) -> Value {
    let file = repo.dir.path().join(path.replace(".md", ".comments.json"));
    serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
}

fn dto(n: usize, text: &str, resolved: bool) -> DocCommentDto {
    DocCommentDto {
        id: format!("K-{n:08x}"),
        path: String::from(SPEC),
        status: if resolved {
            DocCommentStatusDto::Resolved
        } else {
            DocCommentStatusDto::Open
        },
        text: text.to_owned(),
        quote: "q".repeat(500),
        heading: Some("h".repeat(200)),
        start_line: Some(7),
        end_line: Some(9),
        resolution: resolved.then(|| text.to_owned()),
        author: None,
        created_at: 0,
        resolved_at: None,
        resolved_by: None,
        version: 1,
    }
}

#[tokio::test]
async fn both_tools_are_offered_to_every_caller_and_no_other_comment_tool_exists() {
    let repo = repo().await;
    for run in [None, Some("run-1")] {
        let tools = rpc(&repo.api, "tools/list", Value::Null, run).await["result"]["tools"].clone();
        let names: Vec<&str> = tools
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"doc_comments"), "{names:?}");
        assert!(names.contains(&"doc_comment_resolve"), "{names:?}");
        assert!(
            names
                .iter()
                .all(|name| !name.starts_with("doc_comment_") || *name == "doc_comment_resolve"),
            "{names:?}"
        );
    }
    for name in [
        "doc_comment_create",
        "doc_comment_edit",
        "doc_comment_reopen",
        "doc_comment_delete",
    ] {
        let params = json!({ "name": name, "arguments": {} });
        let answer = rpc(&repo.api, "tools/call", params, Some("run-1")).await;
        assert_eq!(answer["error"]["code"], -32602, "{name}");
    }
}

#[tokio::test]
async fn the_open_comments_are_listed_as_the_cli_prints_them() {
    let repo = repo().await;
    let none = tool(&repo, "doc_comments", json!({ "board": repo.board })).await;
    assert_eq!(text(&none), "No open comments.\n");
    assert_eq!(none["structuredContent"]["items"], json!([]));

    let first = comment(
        &repo,
        SPEC,
        "Why a second step?",
        "Step  one\nof two",
        Some("Flow"),
    )
    .await;
    let second = comment(&repo, PLAN, "Add a test.", "", None).await;
    let all = tool(&repo, "doc_comments", json!({ "board": repo.board })).await;
    let (first, second) = (
        first["id"].as_str().unwrap(),
        second["id"].as_str().unwrap(),
    );
    // by document path, so the plan comes before the spec
    assert_eq!(
        text(&all),
        format!(
            "{second}  {PLAN}\n  Comment: Add a test.\n{first}  {SPEC}  section \"Flow\"  line 2\n  Quote: \"Step one of two\"\n  Comment: Why a second step?\n"
        )
    );
    assert_eq!(all["structuredContent"]["more"], false);

    let one = tool(
        &repo,
        "doc_comments",
        json!({ "board": repo.board, "path": PLAN }),
    )
    .await;
    assert_eq!(
        one["structuredContent"]["items"].as_array().unwrap().len(),
        1
    );
    assert!(text(&one).contains("Add a test."), "{one}");
    assert!(!text(&one).contains("Why a second"), "{one}");
}

#[tokio::test]
async fn the_status_decides_which_comments_are_listed() {
    let repo = repo().await;
    let made = comment(&repo, SPEC, "Settle this.", "text", Some("Login")).await;
    let id = made["id"].as_str().unwrap();
    let resolved = tool(
        &repo,
        "doc_comment_resolve",
        json!({ "board": repo.board, "id": id, "resolution": "Done in the flow." }),
    )
    .await;
    assert_eq!(resolved["isError"], false, "{resolved}");

    let open = tool(&repo, "doc_comments", json!({ "board": repo.board })).await;
    assert_eq!(text(&open), "No open comments.\n");
    let done = tool(
        &repo,
        "doc_comments",
        json!({ "board": repo.board, "status": "resolved" }),
    )
    .await;
    assert!(text(&done).contains("  resolved\n"), "{done}");
    assert!(
        text(&done).ends_with("  Answer: Done in the flow.\n"),
        "{done}"
    );
    let all = tool(
        &repo,
        "doc_comments",
        json!({ "board": repo.board, "status": "all" }),
    )
    .await;
    assert_eq!(text(&all), text(&done));
    let bad = tool(
        &repo,
        "doc_comments",
        json!({ "board": repo.board, "status": "new" }),
    )
    .await;
    assert_eq!(code_of(&bad), "mcp-arguments-invalid");
}

#[tokio::test]
async fn resolving_through_the_tool_changes_the_comments_file() {
    let repo = repo().await;
    let made = comment(&repo, SPEC, "Settle this.", "text", Some("Login")).await;
    let id = made["id"].as_str().unwrap();
    let result = tool(
        &repo,
        "doc_comment_resolve",
        json!({ "board": repo.board, "id": id, "resolution": "Worked into the flow." }),
    )
    .await;
    assert_eq!(result["isError"], false, "{result}");
    assert_eq!(text(&result), format!("Comment {id} resolved."));
    let stored = &sidecar(&repo, SPEC)["comments"][0];
    assert_eq!(stored["status"], "resolved");
    assert_eq!(stored["resolution"], "Worked into the flow.");
    assert_eq!(stored["resolvedBy"], "claude");
    assert_eq!(stored["version"], 2);
}

#[tokio::test]
async fn a_comment_changed_since_it_was_read_is_a_conflict_in_the_text() {
    let repo = repo().await;
    let made = comment(&repo, SPEC, "Settle this.", "text", Some("Login")).await;
    let id = made["id"].as_str().unwrap();
    let request = bearer(
        Request::patch(format!("{}/{id}", repo.base)),
        &repo.api.token,
    )
    .header(header::CONTENT_TYPE, "application/json")
    .body(Body::from(
        json!({ "version": 1, "text": "Settle that." }).to_string(),
    ))
    .unwrap();
    assert_eq!(send(&repo.api.router, request).await.0.as_u16(), 200);
    let stale = tool(
        &repo,
        "doc_comment_resolve",
        json!({ "board": repo.board, "id": id, "resolution": "Done.", "version": 1 }),
    )
    .await;
    assert_eq!(code_of(&stale), "version-conflict");
    assert!(text(&stale).starts_with("version-conflict: "), "{stale}");
    assert_eq!(sidecar(&repo, SPEC)["comments"][0]["status"], "open");
    let current = tool(
        &repo,
        "doc_comment_resolve",
        json!({ "board": repo.board, "id": id, "resolution": "Done.", "version": 2 }),
    )
    .await;
    assert_eq!(current["isError"], false, "{current}");
}

#[tokio::test]
async fn bad_arguments_are_tool_errors_with_the_code_of_the_rule() {
    let repo = repo().await;
    let made = comment(&repo, SPEC, "Settle this.", "text", Some("Login")).await;
    let id = made["id"].as_str().unwrap();
    for (name, arguments, code) in [
        ("doc_comments", json!({}), "mcp-arguments-invalid"),
        (
            "doc_comments",
            json!({ "board": 5 }),
            "mcp-arguments-invalid",
        ),
        (
            "doc_comments",
            json!({ "board": "nope" }),
            "memory-scope-invalid",
        ),
        (
            "doc_comments",
            json!({ "board": repo.board, "path": "../x.md" }),
            "doc-not-found",
        ),
        (
            "doc_comments",
            json!({ "board": repo.board, "path": "docs/superpowers/specs/none.md" }),
            "doc-not-found",
        ),
        (
            "doc_comment_resolve",
            json!({ "board": repo.board, "resolution": "x" }),
            "mcp-arguments-invalid",
        ),
        (
            "doc_comment_resolve",
            json!({ "board": repo.board, "id": id }),
            "mcp-arguments-invalid",
        ),
        (
            "doc_comment_resolve",
            json!({ "board": repo.board, "id": "K-ffffffff", "resolution": "x" }),
            "doc-comment-not-found",
        ),
        (
            "doc_comment_resolve",
            json!({ "board": repo.board, "id": id, "resolution": "  " }),
            "doc-comment-invalid",
        ),
        (
            "doc_comment_resolve",
            json!({ "board": repo.board, "id": id, "resolution": "x", "version": 0 }),
            "version-invalid",
        ),
    ] {
        let result = tool(&repo, name, arguments.clone()).await;
        assert_eq!(code_of(&result), code, "{name} {arguments}");
    }
    assert_eq!(sidecar(&repo, SPEC)["comments"][0]["status"], "open");
}

#[tokio::test]
async fn a_comments_file_that_cannot_be_read_is_named_and_left_alone() {
    let repo = repo().await;
    comment(&repo, PLAN, "Add a test.", "", None).await;
    let broken = repo.dir.path().join(SPEC.replace(".md", ".comments.json"));
    std::fs::write(&broken, "{not json").unwrap();
    let listed = tool(&repo, "doc_comments", json!({ "board": repo.board })).await;
    assert!(text(&listed).contains("Add a test."), "{listed}");
    assert!(
        text(&listed).ends_with(&format!("The comments file of {SPEC} cannot be read.\n")),
        "{listed}"
    );
    assert_eq!(listed["structuredContent"]["unreadable"], json!([SPEC]));
    assert_eq!(std::fs::read_to_string(&broken).unwrap(), "{not json");
}

#[test]
fn a_list_stops_at_the_limit_and_counts_what_it_leaves_out() {
    let text = "t".repeat(4000);
    let items: Vec<DocCommentDto> = (0..20).map(|n| dto(n, &text, true)).collect();
    let answer = listing(&items, &[], false, DocCommentFilterDto::All).unwrap();
    assert!(answer.text.len() <= TEXT_MAX, "{}", answer.text.len());
    let shown = answer.data["items"].as_array().unwrap().len();
    assert!(shown > 0 && shown < 20, "{shown}");
    assert!(
        answer.text.contains(&format!(
            "{} more comments are not shown; ask for one document with path.",
            20 - shown
        )),
        "{}",
        &answer.text[answer.text.len() - 120..]
    );
    assert_eq!(answer.data["more"], true);
}

#[test]
fn the_largest_comment_fits_the_limit_with_room_for_what_follows() {
    let text = "t".repeat(4000);
    let items = [dto(1, &text, true)];
    let unreadable: Vec<String> = (0..UNREADABLE_SHOWN + 2)
        .map(|n| format!("docs/superpowers/specs/{n:0>190}.md"))
        .collect();
    let answer = listing(&items, &unreadable, true, DocCommentFilterDto::All).unwrap();
    assert_eq!(answer.data["items"].as_array().unwrap().len(), 1);
    assert!(answer.text.len() <= TEXT_MAX, "{}", answer.text.len());
    assert!(
        answer
            .text
            .contains("2 more comments files cannot be read."),
        "{}",
        answer.text
    );
    assert_eq!(
        answer.data["unreadable"].as_array().unwrap().len(),
        UNREADABLE_SHOWN
    );
    assert!(
        answer
            .text
            .contains("More comments exist than a list holds"),
        "{}",
        answer.text
    );
}
