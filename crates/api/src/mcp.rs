//! The memory MCP server: JSON-RPC 2.0 over Streamable HTTP, answered with plain JSON.

use std::fmt::Write as _;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use nullradix_app::AppError;
use nullradix_app::auth::Principal;
use nullradix_app::memory::{
    MATCH_END, MATCH_START, MemoryActor, MemoryFilter, MemoryInput, MemorySummary, MemoryView,
    ScopeFilter, ScopeInput, memory_invalid, scope_label, scope_refused,
};
use nullradix_domain::{MemoryKind, MemoryQuery, MemoryState, memory_tags};
use serde_json::{Map, Value, json};
use strum::VariantArray as _;

use crate::auth::{RUN_HEADER, SESSION_HEADER, require_token};
use crate::mcp_code::{self, Origin};
use crate::mcp_docs;
use crate::memory::agent;
use crate::{ApiError, ApiState, Problem};

/// Versions answered as asked; any other gets the first. 2025-03-26 asks for batches.
const PROTOCOL_VERSIONS: [&str; 2] = ["2025-06-18", "2024-11-05"];
/// Largest message in bytes.
pub const MCP_MESSAGE_MAX: usize = 1024 * 1024;
/// Hits one search returns at most.
const SEARCH_LIMIT_MAX: u32 = 50;
const SEARCH_LIMIT_DEFAULT: u32 = 10;

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

const INSTRUCTIONS: &str = "Memory of NULLRADIX: rules, constraints, decisions, knowledge, docs \
    and experiences the person keeps. Search before you decide something the person may have \
    settled and read hits with memory_get. The code of the project is mapped: code_overview, \
    code_find, code_outline and code_deps tell where things are defined and who uses them, so \
    ask them before you search or read many files. doc_comments lists what people commented on \
    in specs, plans and other documents; doc_comment_resolve settles one.";
const PROPOSE_INSTRUCTIONS: &str = " Propose what you learn with memory_propose. Rules, \
    constraints, decisions, knowledge and docs wait for the person; a plain experience counts \
    at once.";

fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn result(id: &Value, result: Value) -> Value {
    Value::Object(Map::from_iter([
        (String::from("jsonrpc"), json!("2.0")),
        (String::from("id"), id.clone()),
        (String::from("result"), result),
    ]))
}

pub(crate) fn string_schema(description: &str) -> Value {
    json!({ "type": "string", "description": description })
}

fn kind_schema(description: &str) -> Value {
    let kinds: Vec<&str> = MemoryKind::VARIANTS
        .iter()
        .map(|kind| kind.as_str())
        .collect();
    json!({ "type": "string", "enum": kinds, "description": description })
}

/// The tools with their input schemas; proposing needs a run or session to name.
fn tools(actor: &MemoryActor) -> Value {
    let mut tools = json!([
        {
            "name": "memory_search",
            "title": "Search memory",
            "description": "Finds active memory entries whose title, body or tags contain every word \
                of the query. Narrow by kind, tag, project or board; global entries are always \
                included. Returns ids, titles and the text around each hit.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": string_schema("Words every hit contains; empty lists the newest entries"),
                    "kind": kind_schema("Only entries of this kind"),
                    "tag": string_schema("Only entries with this tag"),
                    "project": string_schema("Project key such as ARC, or project id"),
                    "board": string_schema("Board id"),
                    "limit": { "type": "integer", "minimum": 1, "maximum": SEARCH_LIMIT_MAX,
                        "description": "Hits to return, 10 when left out" }
                },
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": true, "openWorldHint": false }
        },
        {
            "name": "memory_get",
            "title": "Read a memory entry",
            "description": "Returns one memory entry in full: an active one or a proposal of your own.",
            "inputSchema": {
                "type": "object",
                "properties": { "id": string_schema("Id of the entry") },
                "required": ["id"],
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": true, "openWorldHint": false }
        },
        {
            "name": "memory_propose",
            "title": "Propose a memory entry",
            "description": "Proposes an entry to the person. Rules, constraints, decisions, knowledge \
                and docs wait for their confirmation; an experience counts at once unless it asks \
                for always. Always entries go into every run prompt of their scope.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "kind": kind_schema("What the entry is"),
                    "title": string_schema("One line, at most 200 characters"),
                    "body": string_schema("Markdown, at most 256 KiB"),
                    "tags": { "type": "array", "items": { "type": "string" }, "maxItems": 20,
                        "description": "Tags of a-z, 0-9 and - _ . : /" },
                    "scope": { "type": "string", "enum": ["global", "project", "board"],
                        "description": "Where it applies, global when left out" },
                    "project": string_schema("Project key or id, for a project scope"),
                    "board": string_schema("Board id, for a board scope"),
                    "always": { "type": "boolean", "description": "Ask for it in every run prompt" },
                    "validFrom": { "type": "integer", "description": "Unix milliseconds" },
                    "validUntil": { "type": "integer", "description": "Unix milliseconds" }
                },
                "required": ["kind", "title", "body"],
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false,
                "idempotentHint": false, "openWorldHint": false }
        }
    ]);
    if !can_propose(actor)
        && let Some(list) = tools.as_array_mut()
    {
        list.retain(|tool| tool["name"] != "memory_propose");
    }
    if let (Some(list), Value::Array(code)) = (tools.as_array_mut(), mcp_code::tools()) {
        list.extend(code);
    }
    if let (Some(list), Value::Array(docs)) = (tools.as_array_mut(), mcp_docs::tools()) {
        list.extend(docs);
    }
    tools
}

fn can_propose(actor: &MemoryActor) -> bool {
    matches!(actor, MemoryActor::Agent { proposer: Some(_) })
}

/// What a tool call ends in: its text, the data behind it and whether it failed.
struct Outcome {
    text: String,
    data: Value,
    failed: bool,
}

impl Outcome {
    fn into_result(self) -> Value {
        json!({
            "content": [{ "type": "text", "text": self.text }],
            "structuredContent": self.data,
            "isError": self.failed,
        })
    }

    fn refused(problem: &AppError) -> Self {
        let mut text = format!("{}: {}", problem.code(), problem.message());
        for field in problem.fields() {
            let _ = write!(text, "\n- {}: {}", field.field, field.message);
        }
        Self {
            text,
            data: json!({ "code": problem.code() }),
            failed: true,
        }
    }
}

pub(crate) fn arguments_problem(message: &str) -> AppError {
    AppError::invalid("mcp-arguments-invalid", message.to_owned())
}

pub(crate) fn text_argument(
    arguments: &Map<String, Value>,
    name: &str,
) -> Result<Option<String>, AppError> {
    match arguments.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(arguments_problem(&format!("{name} must be a string"))),
    }
}

pub(crate) fn number_argument(
    arguments: &Map<String, Value>,
    name: &str,
) -> Result<Option<i64>, AppError> {
    match arguments.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_i64()
            .map(Some)
            .ok_or_else(|| arguments_problem(&format!("{name} must be a whole number"))),
    }
}

/// The snippet with its match marks shown as brackets, for reading.
fn readable(snippet: &str) -> String {
    snippet
        .replace(MATCH_START, "[")
        .replace(MATCH_END, "]")
        .replace('\n', " ")
}

fn summary(item: &MemorySummary) -> Result<Value, AppError> {
    Ok(json!({
        "id": item.id.to_string(),
        "kind": item.kind.as_str(),
        "state": item.state.as_str(),
        "title": item.title,
        "scope": scope_label(item.id, item.scope, item.project_key.as_deref())?,
        "tags": item.tags,
        "always": item.always,
        "excerpt": item.excerpt,
        "snippet": item.snippet.as_deref().map(readable),
    }))
}

fn entry_data(view: &MemoryView) -> Result<Value, AppError> {
    let record = view.entry.record();
    Ok(json!({
        "id": record.id.to_string(),
        "kind": record.kind.as_str(),
        "state": record.state.as_str(),
        "title": record.title,
        "scope": scope_label(record.id, record.scope, view.project_key.as_deref())?,
        "tags": record.tags,
        "always": record.always,
    }))
}

async fn search(
    state: &ApiState,
    actor: &MemoryActor,
    arguments: &Map<String, Value>,
) -> Result<Outcome, AppError> {
    let query = text_argument(arguments, "query")?.unwrap_or_default();
    let kind = text_argument(arguments, "kind")?
        .map(|kind| MemoryKind::parse(&kind).map_err(|error| memory_invalid(&error)))
        .transpose()?;
    let project = match text_argument(arguments, "project")? {
        Some(text) => Some(state.memory.project(&text).await?),
        None => None,
    };
    let board = match text_argument(arguments, "board")? {
        Some(text) => Some(state.memory.board(&text).await?),
        None => None,
    };
    // a limit beyond the range of u32 is as good as the largest one
    let limit = number_argument(arguments, "limit")?.map_or(SEARCH_LIMIT_DEFAULT, |limit| {
        u32::try_from(limit.max(1)).map_or(SEARCH_LIMIT_MAX, |limit| limit.min(SEARCH_LIMIT_MAX))
    });
    let tag = match text_argument(arguments, "tag")? {
        Some(tag) => memory_tags(&[tag])
            .map_err(|error| memory_invalid(&error))?
            .pop(),
        None => None,
    };
    let scope = match (project, board) {
        (None, None) => ScopeFilter::Any,
        (Some(project), Some((owner, _))) if project != owner => {
            return Err(scope_refused(
                "board",
                "the board belongs to another project",
            ));
        }
        (project, board) => ScopeFilter::AppliesTo {
            project: board.map(|(owner, _)| owner).or(project),
            board: board.map(|(_, board)| board),
        },
    };
    let filter = MemoryFilter {
        query: MemoryQuery::parse(&query).map_err(|error| memory_invalid(&error))?,
        kind,
        tag,
        scope,
        limit,
        ..MemoryFilter::default()
    };
    let page = state.memory.list(actor, &filter).await?;
    let mut text = String::new();
    if page.items.is_empty() {
        text.push_str("No memory entry matches.\n");
    }
    let more = page.next.is_some();
    let mut items = Vec::with_capacity(page.items.len());
    for item in &page.items {
        let _ = writeln!(
            text,
            "- {} [{}, {}] {}",
            item.id,
            item.kind.as_str(),
            scope_label(item.id, item.scope, item.project_key.as_deref())?,
            item.title
        );
        items.push(summary(item)?);
        if let Some(snippet) = &item.snippet {
            let _ = writeln!(text, "  {}", readable(snippet));
        }
    }
    if more {
        text.push_str("More entries match; narrow the search.\n");
    }
    Ok(Outcome {
        text,
        data: json!({
            "items": items,
            "more": more,
        }),
        failed: false,
    })
}

async fn get(
    state: &ApiState,
    actor: &MemoryActor,
    arguments: &Map<String, Value>,
) -> Result<Outcome, AppError> {
    let id = text_argument(arguments, "id")?.ok_or_else(|| arguments_problem("id is required"))?;
    let view = state.memory.get(actor, &id).await?;
    let record = view.entry.record();
    let data = entry_data(&view)?;
    let tags = if record.tags.is_empty() {
        String::from("none")
    } else {
        record.tags.join(", ")
    };
    Ok(Outcome {
        text: format!(
            "# {}\n\nKind: {}. Scope: {}. State: {}. Tags: {}.\n\n{}",
            record.title,
            record.kind.as_str(),
            scope_label(record.id, record.scope, view.project_key.as_deref())?,
            record.state.as_str(),
            tags,
            record.body
        ),
        data,
        failed: false,
    })
}

fn tags_argument(arguments: &Map<String, Value>) -> Result<Vec<String>, AppError> {
    match arguments.get("tags") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| arguments_problem("tags must be strings"))
            })
            .collect(),
        Some(_) => Err(arguments_problem("tags must be a list of strings")),
    }
}

async fn propose(
    state: &ApiState,
    actor: &MemoryActor,
    arguments: &Map<String, Value>,
) -> Result<Outcome, AppError> {
    let required = |name: &str| {
        text_argument(arguments, name)?
            .ok_or_else(|| arguments_problem(&format!("{name} is required")))
    };
    let always = match arguments.get("always") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(always)) => *always,
        Some(_) => return Err(arguments_problem("always must be true or false")),
    };
    let input = MemoryInput {
        scope: ScopeInput {
            scope: text_argument(arguments, "scope")?.unwrap_or_else(|| String::from("global")),
            project: text_argument(arguments, "project")?,
            board: text_argument(arguments, "board")?,
        },
        kind: required("kind")?,
        title: required("title")?,
        body: required("body")?,
        tags: tags_argument(arguments)?,
        always,
        valid_from: number_argument(arguments, "validFrom")?,
        valid_until: number_argument(arguments, "validUntil")?,
    };
    let view = state.memory.create(actor, &input).await?;
    let record = view.entry.record();
    let text = if record.state == MemoryState::Active {
        format!(
            "Stored {} as an active {}.",
            record.id,
            record.kind.as_str()
        )
    } else {
        format!(
            "Proposed {}; it waits for the person to confirm it.",
            record.id
        )
    };
    Ok(Outcome {
        text,
        data: entry_data(&view)?,
        failed: false,
    })
}

async fn call(
    state: &ApiState,
    actor: &MemoryActor,
    origin: &Origin<'_>,
    id: &Value,
    params: &Value,
) -> Value {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return error(id, INVALID_PARAMS, "tools/call needs a tool name");
    };
    let empty = Map::new();
    let arguments = match params.get("arguments") {
        None | Some(Value::Null) => &empty,
        Some(Value::Object(arguments)) => arguments,
        Some(_) => return error(id, INVALID_PARAMS, "the arguments must be an object"),
    };
    let outcome = match name {
        "memory_search" => search(state, actor, arguments).await,
        "memory_get" => get(state, actor, arguments).await,
        "memory_propose" => propose(state, actor, arguments).await,
        code if mcp_code::is_code_tool(code) => mcp_code::call(state, origin, code, arguments)
            .await
            .map(|answer| Outcome {
                text: answer.text,
                data: answer.data,
                failed: false,
            }),
        docs if mcp_docs::is_doc_tool(docs) => mcp_docs::call(state, origin, docs, arguments)
            .await
            .map(|answer| Outcome {
                text: answer.text,
                data: answer.data,
                failed: false,
            }),
        other => return error(id, INVALID_PARAMS, &format!("there is no tool {other}")),
    };
    let outcome = outcome.unwrap_or_else(|problem| Outcome::refused(&problem));
    result(id, outcome.into_result())
}

fn initialize(actor: &MemoryActor, id: &Value, params: &Value) -> Value {
    let asked = params.get("protocolVersion").and_then(Value::as_str);
    let version = PROTOCOL_VERSIONS
        .iter()
        .find(|version| Some(**version) == asked)
        .unwrap_or(&PROTOCOL_VERSIONS[0]);
    result(
        id,
        json!({
            "protocolVersion": version,
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": { "name": "nullradix-memory", "version": env!("CARGO_PKG_VERSION") },
            "instructions": if can_propose(actor) {
                format!("{INSTRUCTIONS}{PROPOSE_INSTRUCTIONS}")
            } else {
                INSTRUCTIONS.to_owned()
            },
        }),
    )
}

/// The answer to one message; none for notifications and for responses.
async fn answer(
    state: &ApiState,
    actor: &MemoryActor,
    origin: &Origin<'_>,
    message: &Value,
) -> Option<Value> {
    let Some(object) = message.as_object() else {
        return Some(error(
            &Value::Null,
            INVALID_REQUEST,
            "a message is one JSON object; batches are not taken",
        ));
    };
    let method = object.get("method");
    let Some(id) = object.get("id") else {
        // notifications and answers to requests the server never sends need no reply
        return None;
    };
    let Some(method) = method.and_then(Value::as_str) else {
        if method.is_none() && (object.contains_key("result") || object.contains_key("error")) {
            return None;
        }
        return Some(error(
            id,
            INVALID_REQUEST,
            "a request names its method as a string",
        ));
    };
    if object.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Some(error(id, INVALID_REQUEST, "only JSON-RPC 2.0 is spoken"));
    }
    let params = object.get("params").unwrap_or(&Value::Null);
    Some(match method {
        "initialize" => initialize(actor, id, params),
        "ping" => result(id, json!({})),
        "tools/list" => result(id, json!({ "tools": tools(actor) })),
        "tools/call" => call(state, actor, origin, id, params).await,
        other => error(id, METHOD_NOT_FOUND, &format!("there is no method {other}")),
    })
}

fn header_text<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

#[utoipa::path(
    post,
    path = "/memory/rpc",
    tag = "mcp",
    request_body(content = Object, description = "One JSON-RPC 2.0 message of the Model Context Protocol"),
    responses(
        (status = 200, description = "The JSON-RPC answer to a request", body = Object),
        (status = 202, description = "A notification or response was taken"),
        (status = 400, description = "Not JSON: a JSON-RPC parse error", body = Object),
        (status = 401, body = Problem),
        (status = 403, description = "`token-required`: browser sessions cannot use the memory tools", body = Problem),
        (status = 422, description = "`mcp-message-too-large`: more than 1 MiB", body = Problem),
    )
)]
pub(crate) async fn mcp(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    require_token(&principal, "use the memory tools")?;
    if body.len() > MCP_MESSAGE_MAX {
        return Err(AppError::invalid(
            "mcp-message-too-large",
            format!("an MCP message has at most {MCP_MESSAGE_MAX} bytes"),
        )
        .into());
    }
    let Ok(message) = serde_json::from_slice::<Value>(&body) else {
        let answer = error(&Value::Null, PARSE_ERROR, "the message is no JSON");
        return Ok((StatusCode::BAD_REQUEST, Json(answer)).into_response());
    };
    // every caller of the memory tools is an agent, headers or not
    let actor = agent(&state, &headers).await?;
    let origin = Origin {
        run: header_text(&headers, RUN_HEADER),
        session: header_text(&headers, SESSION_HEADER),
    };
    Ok(match answer(&state, &actor, &origin, &message).await {
        Some(answer) => Json(answer).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    })
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, header};
    use serde_json::{Value, json};

    use super::MCP_MESSAGE_MAX;
    use crate::RUN_HEADER;
    use crate::tests::{TestApi, as_person, bearer, open_session, send, test_api};

    /// What a caller who cannot propose is offered.
    const MEMORY_AND_CODE: [&str; 8] = [
        "memory_search",
        "memory_get",
        "code_overview",
        "code_find",
        "code_outline",
        "code_deps",
        "doc_comments",
        "doc_comment_resolve",
    ];

    /// A test daemon with a work run whose agent may propose.
    struct McpApi {
        api: TestApi,
        run: String,
    }

    impl std::ops::Deref for McpApi {
        type Target = TestApi;

        fn deref(&self) -> &TestApi {
            &self.api
        }
    }

    async fn mcp_api() -> McpApi {
        let api = test_api().await;
        let run = running_run(&api, "work").await;
        McpApi { api, run }
    }

    /// A running run of `kind`, stored with the settings of a recorded one.
    async fn running_run(api: &TestApi, kind: &str) -> String {
        use nullradix_app::runs::RunRepository as _;
        use nullradix_domain::{Id, Run, RunLabel, Timestamp};
        let recorded = dispatched_run(api, kind).await;
        let recorded = api
            .store
            .get(recorded.parse().unwrap())
            .await
            .unwrap()
            .unwrap();
        let now = Timestamp::from_millis(1_764_000_000_000);
        let run = Run::new(
            Id::from_uuid(uuid::Uuid::now_v7()),
            RunLabel::parse(&format!("{kind} RUN-0001")).unwrap(),
            now,
        )
        .with_dispatch(recorded.dispatch().unwrap().clone())
        .started(4242, now)
        .unwrap();
        api.store.insert(&run).await.unwrap();
        run.id().to_string()
    }

    /// A run of `kind` on a ticket of project RUN; the test runner records it as failed at once.
    async fn dispatched_run(api: &TestApi, kind: &str) -> String {
        if api
            .projects
            .list()
            .await
            .unwrap()
            .iter()
            .all(|p| p.key().as_str() != "RUN")
        {
            let project = api.projects.create("RUN", "Runs").await.unwrap();
            let board = api
                .boards
                .create(project.id(), "Main", &api.person)
                .await
                .unwrap()
                .board;
            let path = format!(
                "/api/v1/projects/{}/boards/{}/tickets",
                project.id().as_uuid(),
                board.id().as_uuid()
            );
            let (status, _) = http(api, "POST", &path, json!({ "title": "Work" })).await;
            assert_eq!(status, 201);
        }
        let start = json!({
            "kind": kind, "subjectKey": "RUN-1", "prompt": "Go.", "cwd": std::env::temp_dir()
        });
        let (status, _) = http(api, "POST", "/api/v1/dispatcher/runs", start).await;
        assert_eq!(status, 503, "the test runner refuses, the run is kept");
        let (_, runs) = http(
            api,
            "GET",
            &format!("/api/v1/runs?ticketKey=RUN-1&kind={kind}"),
            Value::Null,
        )
        .await;
        runs["items"][0]["id"].as_str().unwrap().to_owned()
    }

    async fn post_as(api: &TestApi, body: String, run: Option<&str>) -> (u16, Value) {
        let mut request = bearer(Request::post("/api/v1/memory/rpc"), &api.token)
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(run) = run {
            request = request.header(RUN_HEADER, run);
        }
        let (status, _, json) = send(&api.router, request.body(Body::from(body)).unwrap()).await;
        (status.as_u16(), json)
    }

    async fn post(api: &McpApi, body: String, run: bool) -> (u16, Value) {
        post_as(api, body, run.then_some(api.run.as_str())).await
    }

    async fn rpc(api: &McpApi, method: &str, params: Value) -> Value {
        let message = json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params });
        let (status, answer) = post(api, message.to_string(), true).await;
        assert_eq!(status, 200, "{answer}");
        assert_eq!(answer["jsonrpc"], "2.0");
        assert_eq!(answer["id"], 7);
        answer
    }

    async fn tool(api: &McpApi, name: &str, arguments: Value) -> Value {
        let answer = rpc(
            api,
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        )
        .await;
        answer["result"].clone()
    }

    async fn http(api: &TestApi, method: &str, path: &str, body: Value) -> (u16, Value) {
        let request = bearer(Request::builder().method(method).uri(path), &api.token)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        (status.as_u16(), json)
    }

    fn text(result: &Value) -> &str {
        result["content"][0]["text"].as_str().unwrap()
    }

    #[tokio::test]
    async fn initialize_echoes_known_versions_and_offers_the_newest_otherwise() {
        let api = mcp_api().await;
        for (asked, answered) in [
            ("2025-06-18", "2025-06-18"),
            // 2025-03-26 asks for batches; those are not taken
            ("2025-03-26", "2025-06-18"),
            ("2024-11-05", "2024-11-05"),
            ("1999-01-01", "2025-06-18"),
        ] {
            let params = json!({
                "protocolVersion": asked,
                "capabilities": {},
                "clientInfo": { "name": "test", "version": "1" }
            });
            let result = rpc(&api, "initialize", params).await["result"].clone();
            assert_eq!(result["protocolVersion"], answered);
            assert_eq!(result["serverInfo"]["name"], "nullradix-memory");
            assert_eq!(result["capabilities"]["tools"]["listChanged"], false);
        }
    }

    #[tokio::test]
    async fn the_memory_code_and_comment_tools_are_listed_and_none_decides() {
        let api = mcp_api().await;
        let tools = rpc(&api, "tools/list", Value::Null).await["result"]["tools"].clone();
        let names: Vec<&str> = tools
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "memory_search",
                "memory_get",
                "memory_propose",
                "code_overview",
                "code_find",
                "code_outline",
                "code_deps",
                "doc_comments",
                "doc_comment_resolve"
            ]
        );
        for tool in tools.as_array().unwrap() {
            assert_eq!(tool["inputSchema"]["type"], "object", "{tool}");
        }
        let refused = rpc(&api, "tools/call", json!({ "name": "memory_confirm" })).await;
        assert_eq!(refused["error"]["code"], -32602);
        let start = json!({ "protocolVersion": "2025-06-18", "capabilities": {} });
        let instructions = rpc(&api, "initialize", start).await["result"]["instructions"].clone();
        assert!(instructions.as_str().unwrap().contains("memory_propose"));
    }

    #[tokio::test]
    async fn a_caller_without_a_run_or_session_is_not_offered_to_propose() {
        let api = mcp_api().await;
        let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
        let (_, answer) = post(&api, list.to_string(), false).await;
        let names: Vec<&str> = answer["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, MEMORY_AND_CODE);
        let start = json!({ "jsonrpc": "2.0", "id": 2, "method": "initialize",
            "params": { "protocolVersion": "2025-06-18", "capabilities": {} } });
        let (_, answer) = post(&api, start.to_string(), false).await;
        let instructions = answer["result"]["instructions"].as_str().unwrap();
        assert!(!instructions.contains("memory_propose"), "{instructions}");
    }

    #[tokio::test]
    async fn only_running_work_and_merge_runs_propose() {
        let api = mcp_api().await;
        let plan = running_run(&api, "plan").await;
        let finished = dispatched_run(&api, "work").await;
        let missing = String::from("0190a000-0000-7000-8000-000000000000");
        for run in [
            Some(plan.as_str()),
            Some(finished.as_str()),
            Some("run-1"),
            Some(missing.as_str()),
            None,
        ] {
            let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
            let (_, answer) = post_as(&api, list.to_string(), run).await;
            let names: Vec<&str> = answer["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|tool| tool["name"].as_str().unwrap())
                .collect();
            assert_eq!(names, MEMORY_AND_CODE, "{run:?}");
            let call = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
                "name": "memory_propose",
                "arguments": { "kind": "experience", "title": "T", "body": "x" }
            }});
            let (_, answer) = post_as(&api, call.to_string(), run).await;
            assert_eq!(
                answer["result"]["structuredContent"]["code"], "memory-proposer-unknown",
                "{run:?}"
            );
        }
        let work = Some(api.run.as_str());
        let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
        let (_, answer) = post_as(&api, list.to_string(), work).await;
        assert_eq!(answer["result"]["tools"].as_array().unwrap().len(), 9);
    }

    #[tokio::test]
    async fn a_get_is_not_allowed() {
        let api = mcp_api().await;
        let (status, _) = http(&api, "GET", "/api/v1/memory/rpc", Value::Null).await;
        assert_eq!(status, 405);
    }

    #[tokio::test]
    async fn notifications_and_responses_get_no_answer() {
        let api = mcp_api().await;
        let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        assert_eq!(
            post(&api, note.to_string(), false).await,
            (202, Value::Null)
        );
        let response = json!({ "jsonrpc": "2.0", "id": 1, "result": {} });
        assert_eq!(
            post(&api, response.to_string(), false).await,
            (202, Value::Null)
        );
    }

    #[tokio::test]
    async fn protocol_errors_are_json_rpc_errors() {
        let api = mcp_api().await;
        let (status, answer) = post(&api, String::from("{not json"), false).await;
        assert_eq!(
            (status, answer["error"]["code"].as_i64()),
            (400, Some(-32700))
        );
        assert_eq!(answer["id"], Value::Null);
        let (status, answer) = post(&api, String::from("[]"), false).await;
        assert_eq!(
            (status, answer["error"]["code"].as_i64()),
            (200, Some(-32600))
        );
        for nameless in [
            json!({ "jsonrpc": "2.0", "id": 3 }),
            json!({ "jsonrpc": "2.0", "id": 3, "method": 5 }),
        ] {
            let (_, answer) = post(&api, nameless.to_string(), false).await;
            assert_eq!(answer["error"]["code"], -32600, "{nameless}");
            assert_eq!(answer["id"], 3);
        }
        let old = json!({ "jsonrpc": "1.0", "id": 1, "method": "ping" });
        let (_, answer) = post(&api, old.to_string(), false).await;
        assert_eq!(answer["error"]["code"], -32600);
        assert_eq!(
            rpc(&api, "resources/list", Value::Null).await["error"]["code"],
            -32601
        );
        assert_eq!(rpc(&api, "ping", Value::Null).await["result"], json!({}));
        let arguments = json!({ "name": "memory_get", "arguments": [1] });
        assert_eq!(
            rpc(&api, "tools/call", arguments).await["error"]["code"],
            -32602
        );
    }

    #[tokio::test]
    async fn a_message_over_the_cap_is_refused() {
        let api = mcp_api().await;
        let padding = "x".repeat(MCP_MESSAGE_MAX);
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping", "params": padding });
        let (status, problem) = post(&api, message.to_string(), false).await;
        assert_eq!(status, 422);
        assert_eq!(problem["code"], "mcp-message-too-large");
    }

    #[tokio::test]
    async fn browser_sessions_cannot_use_the_tools() {
        let api = mcp_api().await;
        let cookie = open_session(&api).await;
        let request = as_person(Request::post("/api/v1/memory/rpc"), &cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }).to_string(),
            ))
            .unwrap();
        let (status, _, problem) = send(&api.router, request).await;
        assert_eq!(status.as_u16(), 403);
        assert_eq!(problem["code"], "token-required");
    }

    #[tokio::test]
    async fn a_proposed_rule_waits_and_a_plain_experience_is_found_at_once() {
        let api = mcp_api().await;
        let rule = tool(
            &api,
            "memory_propose",
            json!({ "kind": "rule", "title": "Never skip hooks", "body": "Commit with hooks on." }),
        )
        .await;
        assert_eq!(rule["isError"], false, "{rule}");
        assert_eq!(rule["structuredContent"]["state"], "proposed");
        assert!(text(&rule).contains("waits for the person"), "{rule}");
        let experience = tool(
            &api,
            "memory_propose",
            json!({ "kind": "experience", "title": "Hooks take a second",
                "body": "The commit hook is slow on Windows.", "tags": ["Git"] }),
        )
        .await;
        assert_eq!(experience["structuredContent"]["state"], "active");

        let found = tool(&api, "memory_search", json!({ "query": "hooks" })).await;
        let items = found["structuredContent"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 1, "{found}");
        assert_eq!(items[0]["title"], "Hooks take a second");
        assert_eq!(items[0]["tags"], json!(["git"]));
        assert!(text(&found).contains("[experience, global] Hooks take a second"));

        let id = rule["structuredContent"]["id"].as_str().unwrap();
        let (status, stored) =
            http(&api, "GET", &format!("/api/v1/memory/{id}"), Value::Null).await;
        assert_eq!(status, 200);
        assert_eq!(stored["proposedBy"], format!("run:{}", api.run));
        assert_eq!(stored["origin"], "agent");
    }

    #[tokio::test]
    async fn a_caller_without_a_run_or_session_cannot_propose() {
        let api = mcp_api().await;
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
            "name": "memory_propose",
            "arguments": { "kind": "constraint", "title": "Loopback only", "body": "No LAN." }
        }});
        let (_, answer) = post(&api, message.to_string(), false).await;
        assert_eq!(answer["result"]["isError"], true);
        assert_eq!(
            answer["result"]["structuredContent"]["code"],
            "memory-proposer-unknown"
        );
    }

    #[tokio::test]
    async fn get_shows_entries_in_force_and_own_proposals_only() {
        let api = mcp_api().await;
        let own = tool(
            &api,
            "memory_propose",
            json!({ "kind": "decision", "title": "Squash merges", "body": "One commit." }),
        )
        .await;
        let id = own["structuredContent"]["id"].as_str().unwrap().to_owned();
        let read = tool(&api, "memory_get", json!({ "id": id })).await;
        assert_eq!(read["isError"], false);
        assert!(text(&read).starts_with("# Squash merges"), "{read}");
        assert!(text(&read).ends_with("One commit."), "{read}");
        assert_eq!(read["structuredContent"]["body"], Value::Null);

        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
            "name": "memory_get", "arguments": { "id": id }
        }});
        let (_, other) = post(&api, message.to_string(), false).await;
        assert_eq!(other["result"]["isError"], true);
        assert_eq!(
            other["result"]["structuredContent"]["code"],
            "memory-not-found"
        );

        let confirm = json!({ "version": 1 });
        let path = format!("/api/v1/memory/{id}/confirm");
        assert_eq!(http(&api, "POST", &path, confirm).await.0, 200);
        let (_, other) = post(&api, message.to_string(), false).await;
        assert_eq!(other["result"]["isError"], false);
    }

    #[tokio::test]
    async fn search_leaves_out_proposals_expired_and_archived_entries() {
        let api = mcp_api().await;
        tool(
            &api,
            "memory_propose",
            json!({ "kind": "rule", "title": "Proposed fact", "body": "fact" }),
        )
        .await;
        let entry = |title: &str, until: Option<i64>| json!({ "kind": "knowledge", "title": title, "body": "fact", "validUntil": until });
        http(
            &api,
            "POST",
            "/api/v1/memory",
            entry("Expired fact", Some(5)),
        )
        .await;
        let (_, archived) =
            http(&api, "POST", "/api/v1/memory", entry("Archived fact", None)).await;
        let path = format!(
            "/api/v1/memory/{}/archive",
            archived["id"].as_str().unwrap()
        );
        assert_eq!(
            http(&api, "POST", &path, json!({ "version": 1 })).await.0,
            200
        );
        http(&api, "POST", "/api/v1/memory", entry("Current fact", None)).await;
        let found = tool(&api, "memory_search", json!({ "query": "fact" })).await;
        let titles: Vec<&str> = found["structuredContent"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["title"].as_str().unwrap())
            .collect();
        assert_eq!(titles, ["Current fact"]);
        let none = tool(&api, "memory_search", json!({ "query": "absent" })).await;
        assert_eq!(text(&none), "No memory entry matches.\n");
    }

    #[tokio::test]
    async fn search_caps_the_limit_and_says_when_more_match() {
        let api = mcp_api().await;
        for n in 0..3 {
            let body = json!({ "kind": "doc", "title": format!("Doc {n}"), "body": "text" });
            http(&api, "POST", "/api/v1/memory", body).await;
        }
        let one = tool(&api, "memory_search", json!({ "limit": 1 })).await;
        assert_eq!(
            one["structuredContent"]["items"].as_array().unwrap().len(),
            1
        );
        assert_eq!(one["structuredContent"]["more"], true);
        let all = tool(
            &api,
            "memory_search",
            json!({ "limit": 9999, "kind": "doc" }),
        )
        .await;
        assert_eq!(
            all["structuredContent"]["items"].as_array().unwrap().len(),
            3
        );
    }

    #[tokio::test]
    async fn bad_arguments_are_tool_errors_naming_the_field() {
        let api = mcp_api().await;
        for (name, arguments, code) in [
            (
                "memory_propose",
                json!({ "kind": "rule", "body": "x" }),
                "mcp-arguments-invalid",
            ),
            (
                "memory_propose",
                json!({ "kind": "idea", "title": "T", "body": "x" }),
                "memory-kind-invalid",
            ),
            (
                "memory_propose",
                json!({ "kind": "rule", "title": "T", "body": "x", "tags": "a" }),
                "mcp-arguments-invalid",
            ),
            (
                "memory_propose",
                json!({ "kind": "rule", "title": "T", "body": "x", "scope": "project" }),
                "memory-scope-invalid",
            ),
            (
                "memory_search",
                json!({ "query": 5 }),
                "mcp-arguments-invalid",
            ),
            (
                "memory_search",
                json!({ "limit": "many" }),
                "mcp-arguments-invalid",
            ),
            (
                "memory_search",
                json!({ "project": "NOPE" }),
                "memory-scope-invalid",
            ),
            ("memory_get", json!({}), "mcp-arguments-invalid"),
            ("memory_get", json!({ "id": "nope" }), "memory-not-found"),
        ] {
            let result = tool(&api, name, arguments.clone()).await;
            assert_eq!(result["isError"], true, "{name} {arguments}");
            assert_eq!(
                result["structuredContent"]["code"], code,
                "{name} {arguments}"
            );
        }
        let scoped = tool(
            &api,
            "memory_propose",
            json!({ "kind": "rule", "title": "T", "body": "x", "scope": "project" }),
        )
        .await;
        assert!(text(&scoped).contains("- project:"), "{scoped}");
    }

    #[tokio::test]
    async fn search_refuses_a_board_of_another_project() {
        let api = mcp_api().await;
        let mut projects = Vec::new();
        for key in ["ARC", "BOX"] {
            let (status, project) = http(
                &api,
                "POST",
                "/api/v1/projects",
                json!({ "key": key, "name": key }),
            )
            .await;
            assert_eq!(status, 201, "{project}");
            projects.push(project["id"].as_str().unwrap().to_owned());
        }
        let (status, board) = http(
            &api,
            "POST",
            &format!("/api/v1/projects/{}/boards", projects[1]),
            json!({ "name": "Main" }),
        )
        .await;
        assert_eq!(status, 201, "{board}");
        let board = board["id"].as_str().unwrap();
        let mixed = tool(
            &api,
            "memory_search",
            json!({ "project": "ARC", "board": board }),
        )
        .await;
        assert_eq!(mixed["isError"], true, "{mixed}");
        assert_eq!(mixed["structuredContent"]["code"], "memory-scope-invalid");
        let same = tool(
            &api,
            "memory_search",
            json!({ "project": "BOX", "board": board }),
        )
        .await;
        assert_eq!(same["isError"], false, "{same}");
    }
}
