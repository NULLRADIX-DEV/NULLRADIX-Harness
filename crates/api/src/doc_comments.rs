//! Comments on passages of documents: listed, added, answered and removed.

use std::fmt::Write as _;

use axum::extract::{FromRequestParts, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::{Extension, Json};
use nullradix_app::auth::decision_needs_person;
use nullradix_app::docs::{CommentFilter, CommentList, LocatedComment, NewComment};
use nullradix_app::{AppError, ErrorKind};
use nullradix_domain::{COMMENT_NAME_MAX, CommentStatus, Id, Run};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::{AgentContext, RUN_HEADER};
use crate::{API_PREFIX, ApiError, ApiJson, ApiPath, ApiQuery, ApiState, Problem};

/// Largest body of the comment routes; text, quote and heading fit it many times over.
pub(crate) const COMMENT_BODY_MAX: usize = 64 * 1024;

/// The name an agent resolves comments under when its request names no run to call it by.
const AGENT_NAME: &str = "claude";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum DocCommentStatusDto {
    Open,
    Resolved,
}

impl From<CommentStatus> for DocCommentStatusDto {
    fn from(status: CommentStatus) -> Self {
        match status {
            CommentStatus::Open => Self::Open,
            CommentStatus::Resolved => Self::Resolved,
        }
    }
}

/// Which comments a list holds.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum DocCommentFilterDto {
    #[default]
    Open,
    Resolved,
    All,
}

impl From<DocCommentFilterDto> for CommentFilter {
    fn from(filter: DocCommentFilterDto) -> Self {
        match filter {
            DocCommentFilterDto::Open => Self::Open,
            DocCommentFilterDto::Resolved => Self::Resolved,
            DocCommentFilterDto::All => Self::All,
        }
    }
}

/// A comment on a passage of a document; timestamps are Unix milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocCommentDto {
    /// `K-` and 8 lower-case hex digits.
    pub id: String,
    /// The document it belongs to, relative to the checkout.
    pub path: String,
    pub status: DocCommentStatusDto,
    pub text: String,
    /// The selected text, at most 500 characters.
    pub quote: String,
    /// The heading around the passage.
    pub heading: Option<String>,
    /// From 1, on the text of the document as the read gave it.
    pub start_line: Option<u32>,
    /// Included.
    pub end_line: Option<u32>,
    /// The answer of whoever resolved it.
    pub resolution: Option<String>,
    /// Comments written before authors were kept have none.
    pub author: Option<String>,
    pub created_at: i64,
    pub resolved_at: Option<i64>,
    pub resolved_by: Option<String>,
    /// Sent back with a change to the comment.
    pub version: i64,
}

fn line(number: usize) -> u32 {
    u32::try_from(number).unwrap_or(u32::MAX)
}

impl From<LocatedComment> for DocCommentDto {
    fn from(located: LocatedComment) -> Self {
        let record = located.comment.record();
        Self {
            id: record.id.to_string(),
            path: located.path.as_str().to_owned(),
            status: record.status.into(),
            text: record.text.clone(),
            quote: record.quote.clone(),
            heading: record.heading.clone(),
            start_line: record.lines.map(|(start, _)| line(start)),
            end_line: record.lines.map(|(_, end)| line(end)),
            resolution: record.resolution.clone(),
            author: record.author.clone(),
            created_at: record.created_at.as_millis(),
            resolved_at: record
                .resolved_at
                .map(nullradix_domain::Timestamp::as_millis),
            resolved_by: record.resolved_by.clone(),
            version: record.version.value(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocCommentListDto {
    /// By document path, then oldest first; at most 5000.
    pub items: Vec<DocCommentDto>,
    /// Documents whose comments file cannot be read; their comments are left out.
    pub unreadable: Vec<String>,
    /// More comments than the limit were there.
    pub truncated: bool,
}

impl From<CommentList> for DocCommentListDto {
    fn from(list: CommentList) -> Self {
        Self {
            items: list.items.into_iter().map(Into::into).collect(),
            unreadable: list.unreadable,
            truncated: list.truncated,
        }
    }
}

/// What to say when a list holds no comment.
#[must_use]
pub const fn no_comments(filter: DocCommentFilterDto) -> &'static str {
    match filter {
        DocCommentFilterDto::Open => "No open comments.",
        DocCommentFilterDto::Resolved => "No resolved comments.",
        DocCommentFilterDto::All => "No comments.",
    }
}

/// A control character or a Bidi control, which a terminal or a reader would act on.
fn is_hidden(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
        )
}

/// Text on one line, without control characters.
fn one_line(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_whitespace() || !is_hidden(*c))
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// A labelled text; later lines are indented, hidden characters other than tab are dropped.
fn labelled(label: &str, text: &str) -> String {
    let clean: String = text
        .chars()
        .filter(|c| matches!(c, '\n' | '\t') || !is_hidden(*c))
        .collect();
    format!("  {label}: {}", clean.trim().replace('\n', "\n    "))
}

/// One comment as the CLI and the MCP list it; a resolved one also gives its answer.
#[must_use]
pub fn comment_text(comment: &DocCommentDto) -> String {
    let mut text = format!("{}  {}", comment.id, comment.path);
    let heading = one_line(comment.heading.as_deref().unwrap_or_default());
    if !heading.is_empty() {
        let _ = write!(text, "  section \"{heading}\"");
    }
    if let Some(line) = comment.start_line {
        let _ = write!(text, "  line {line}");
    }
    if comment.status == DocCommentStatusDto::Resolved {
        text.push_str("  resolved");
    }
    let quote = one_line(&comment.quote);
    if !quote.is_empty() {
        let _ = write!(text, "\n  Quote: \"{quote}\"");
    }
    let _ = write!(text, "\n{}", labelled("Comment", &comment.text));
    if let Some(answer) = comment
        .resolution
        .as_deref()
        .filter(|answer| !answer.trim().is_empty())
    {
        let _ = write!(text, "\n{}", labelled("Answer", answer));
    }
    text
}

/// A new comment; text and quote are trimmed.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateDocComment {
    /// The document, relative to the checkout.
    pub path: String,
    /// 1 to 4000 characters.
    pub text: String,
    /// The selected text; cut to 500 characters.
    pub quote: String,
    /// The heading around the passage; cut to 200 characters.
    #[serde(default)]
    pub heading: Option<String>,
    /// From 1; with `endLine`.
    #[serde(default)]
    pub start_line: Option<i64>,
    /// Included; not before `startLine`.
    #[serde(default)]
    pub end_line: Option<i64>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EditDocComment {
    /// The version the change is based on.
    pub version: i64,
    /// 1 to 4000 characters.
    pub text: String,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResolveDocComment {
    /// The version the change is based on.
    pub version: i64,
    /// What was done about it, 1 to 4000 characters.
    #[serde(default)]
    pub resolution: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReopenDocComment {
    /// The version the change is based on.
    pub version: i64,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Path, rename_all = "camelCase")]
pub(crate) struct DocCommentsPath {
    /// Project id.
    project_id: Uuid,
    /// Board id.
    board_id: Uuid,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Path)]
pub(crate) struct DocCommentPath {
    /// Project id.
    #[serde(rename = "projectId")]
    project: Uuid,
    /// Board id.
    #[serde(rename = "boardId")]
    board: Uuid,
    /// Comment id, such as `K-1a2b3c4d`.
    #[serde(rename = "commentId")]
    comment: String,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
pub(crate) struct DocCommentsQuery {
    /// One document, relative to the checkout; every document of the board when left out.
    path: Option<String>,
    /// Which comments; `open` when left out.
    #[serde(default)]
    status: DocCommentFilterDto,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
pub(crate) struct DocCommentVersionQuery {
    /// The version the deletion is based on.
    version: i64,
}

fn projects(
    path: &DocCommentsPath,
) -> (Id<nullradix_domain::Project>, Id<nullradix_domain::Board>) {
    (Id::from_uuid(path.project_id), Id::from_uuid(path.board_id))
}

fn comment_scope(
    path: &DocCommentPath,
) -> (Id<nullradix_domain::Project>, Id<nullradix_domain::Board>) {
    (Id::from_uuid(path.project), Id::from_uuid(path.board))
}

/// A line number below 1 is no line; the domain refuses the 0 it becomes.
fn line_of(number: i64) -> usize {
    usize::try_from(number).unwrap_or(0)
}

fn needs_person() -> AppError {
    decision_needs_person("changing document comments")
}

/// Lets a person through and refuses an agent before the rest of the request is read.
pub(crate) struct Person;

impl Person {
    fn of(parts: &Parts) -> Result<Self, ApiError> {
        let context = parts
            .extensions
            .get::<AgentContext>()
            .copied()
            .ok_or_else(|| AppError::internal(std::io::Error::other("no agent context")))?;
        if context.is_agent() {
            Err(needs_person().into())
        } else {
            Ok(Self)
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Person {
    type Rejection = ApiError;

    fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        std::future::ready(Self::of(parts))
    }
}

/// What an agent resolves a comment as: the label of the run its request names, else `claude`.
async fn agent_name(state: &ApiState, headers: &HeaderMap) -> Result<String, AppError> {
    let run = headers
        .get(RUN_HEADER)
        .and_then(|value| value.to_str().ok());
    agent_label(state, run).await
}

/// The name of the agent that works in the run `run` names, else `claude`.
pub(crate) async fn agent_label(state: &ApiState, run: Option<&str>) -> Result<String, AppError> {
    let run = run.and_then(|text| text.trim().parse::<Id<Run>>().ok());
    if let Some(run) = run {
        match state.runs.get(run).await {
            Ok(run) => {
                let label: String = run
                    .label()
                    .as_str()
                    .chars()
                    .take(COMMENT_NAME_MAX)
                    .collect();
                let label = label.trim();
                if !label.is_empty() {
                    return Ok(label.to_owned());
                }
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(AGENT_NAME.to_owned())
}

#[utoipa::path(
    get,
    path = "/projects/{projectId}/boards/{boardId}/docs/comments",
    tag = "docs",
    params(DocCommentsPath, DocCommentsQuery),
    responses(
        (status = 200, body = DocCommentListDto),
        (status = 401, body = Problem),
        (status = 404, description = "`project-not-found`, `board-not-found`, `doc-not-found` for a path that is no document of the board or is gone", body = Problem),
        (status = 422, description = "`board-repository-missing`, `checkout-missing`, `doc-comments-unreadable` for the comments file of the one document asked for, `query-invalid`, `path-invalid` for an id that is no UUID", body = Problem),
    )
)]
pub(crate) async fn list_doc_comments(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<DocCommentsPath>,
    ApiQuery(query): ApiQuery<DocCommentsQuery>,
) -> Result<Json<DocCommentListDto>, ApiError> {
    let (project, board) = projects(&path);
    let list = state
        .doc_comments
        .list(project, board, query.path.as_deref(), query.status.into())
        .await?;
    Ok(Json(list.into()))
}

#[utoipa::path(
    post,
    path = "/projects/{projectId}/boards/{boardId}/docs/comments",
    tag = "docs",
    params(DocCommentsPath),
    request_body = CreateDocComment,
    responses(
        (status = 201, body = DocCommentDto,
            headers(("Location" = String, description = "URL of the new comment"))),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, description = "`project-not-found`, `board-not-found`, `doc-not-found` for a path that is no document of the board or is gone", body = Problem),
        (status = 409, description = "`doc-comments-changed` when the comments of the document changed meanwhile", body = Problem),
        (status = 422, description = "`board-repository-missing`, `checkout-missing`, `doc-comment-invalid` with the field `text`, `startLine` or `endLine`, `doc-comments-unreadable`, `doc-comments-full`, `input-invalid`, `path-invalid` for an id that is no UUID", body = Problem),
    )
)]
pub(crate) async fn create_doc_comment(
    _person: Person,
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<DocCommentsPath>,
    ApiJson(input): ApiJson<CreateDocComment>,
) -> Result<(StatusCode, HeaderMap, Json<DocCommentDto>), ApiError> {
    let (project, board) = projects(&path);
    let located = state
        .doc_comments
        .create(
            project,
            board,
            &NewComment {
                path: &input.path,
                text: &input.text,
                quote: &input.quote,
                heading: input.heading.as_deref(),
                start_line: input.start_line.map(line_of),
                end_line: input.end_line.map(line_of),
            },
            state.person.name().as_str(),
        )
        .await?;
    let dto = DocCommentDto::from(located);
    let location = format!(
        "{API_PREFIX}/projects/{}/boards/{}/docs/comments/{}",
        path.project_id, path.board_id, dto.id
    );
    let mut headers = HeaderMap::new();
    if let Ok(value) = HeaderValue::from_str(&location) {
        headers.insert(header::LOCATION, value);
    }
    Ok((StatusCode::CREATED, headers, Json(dto)))
}

#[utoipa::path(
    get,
    path = "/projects/{projectId}/boards/{boardId}/docs/comments/{commentId}",
    tag = "docs",
    params(DocCommentPath),
    responses(
        (status = 200, body = DocCommentDto),
        (status = 401, body = Problem),
        (status = 404, description = "`project-not-found`, `board-not-found`, `doc-comment-not-found`", body = Problem),
        (status = 422, description = "`board-repository-missing`, `checkout-missing`, `path-invalid` for an id that is no UUID", body = Problem),
    )
)]
pub(crate) async fn get_doc_comment(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<DocCommentPath>,
) -> Result<Json<DocCommentDto>, ApiError> {
    let (project, board) = comment_scope(&path);
    let located = state
        .doc_comments
        .get(project, board, &path.comment)
        .await?;
    Ok(Json(located.into()))
}

#[utoipa::path(
    patch,
    path = "/projects/{projectId}/boards/{boardId}/docs/comments/{commentId}",
    tag = "docs",
    params(DocCommentPath),
    request_body = EditDocComment,
    responses(
        (status = 200, body = DocCommentDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, description = "`project-not-found`, `board-not-found`, `doc-not-found` when the document is gone, `doc-comment-not-found`", body = Problem),
        (status = 409, description = "`version-conflict` for a stale version, `doc-comments-changed` when the comments of the document changed meanwhile", body = Problem),
        (status = 422, description = "`board-repository-missing`, `checkout-missing`, `doc-comment-invalid` with the field `text`, `doc-comments-full`, `version-invalid`, `input-invalid`, `path-invalid` for an id that is no UUID", body = Problem),
    )
)]
pub(crate) async fn edit_doc_comment(
    _person: Person,
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<DocCommentPath>,
    ApiJson(input): ApiJson<EditDocComment>,
) -> Result<Json<DocCommentDto>, ApiError> {
    let (project, board) = comment_scope(&path);
    let located = state
        .doc_comments
        .edit(
            project,
            board,
            &path.comment,
            AppError::client_version(input.version)?,
            &input.text,
        )
        .await?;
    Ok(Json(located.into()))
}

#[utoipa::path(
    post,
    path = "/projects/{projectId}/boards/{boardId}/docs/comments/{commentId}/resolve",
    tag = "docs",
    params(DocCommentPath),
    request_body = ResolveDocComment,
    responses(
        (status = 200, description = "Agents may resolve; `resolvedBy` names the person, or the label of the agent run, or `claude`", body = DocCommentDto),
        (status = 401, body = Problem),
        (status = 404, description = "`project-not-found`, `board-not-found`, `doc-not-found` when the document is gone, `doc-comment-not-found`", body = Problem),
        (status = 409, description = "`version-conflict` for a stale version, `doc-comments-changed` when the comments of the document changed meanwhile", body = Problem),
        (status = 422, description = "`board-repository-missing`, `checkout-missing`, `doc-comment-invalid` with the field `resolution`, `doc-comments-full`, `version-invalid`, `input-invalid`, `path-invalid` for an id that is no UUID", body = Problem),
    )
)]
pub(crate) async fn resolve_doc_comment(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiPath(path): ApiPath<DocCommentPath>,
    ApiJson(input): ApiJson<ResolveDocComment>,
) -> Result<Json<DocCommentDto>, ApiError> {
    let (project, board) = comment_scope(&path);
    let agent = if context.is_agent() {
        Some(agent_name(&state, &headers).await?)
    } else {
        None
    };
    let by = agent
        .as_deref()
        .unwrap_or_else(|| state.person.name().as_str());
    let located = state
        .doc_comments
        .resolve(
            project,
            board,
            &path.comment,
            AppError::client_version(input.version)?,
            input.resolution.as_deref(),
            by,
        )
        .await?;
    Ok(Json(located.into()))
}

#[utoipa::path(
    post,
    path = "/projects/{projectId}/boards/{boardId}/docs/comments/{commentId}/reopen",
    tag = "docs",
    params(DocCommentPath),
    request_body = ReopenDocComment,
    responses(
        (status = 200, body = DocCommentDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, description = "`project-not-found`, `board-not-found`, `doc-not-found` when the document is gone, `doc-comment-not-found`", body = Problem),
        (status = 409, description = "`version-conflict` for a stale version, `doc-comments-changed` when the comments of the document changed meanwhile", body = Problem),
        (status = 422, description = "`board-repository-missing`, `checkout-missing`, `doc-comments-full`, `version-invalid`, `input-invalid`, `path-invalid` for an id that is no UUID", body = Problem),
    )
)]
pub(crate) async fn reopen_doc_comment(
    _person: Person,
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<DocCommentPath>,
    ApiJson(input): ApiJson<ReopenDocComment>,
) -> Result<Json<DocCommentDto>, ApiError> {
    let (project, board) = comment_scope(&path);
    let located = state
        .doc_comments
        .reopen(
            project,
            board,
            &path.comment,
            AppError::client_version(input.version)?,
        )
        .await?;
    Ok(Json(located.into()))
}

#[utoipa::path(
    delete,
    path = "/projects/{projectId}/boards/{boardId}/docs/comments/{commentId}",
    tag = "docs",
    params(DocCommentPath, DocCommentVersionQuery),
    responses(
        (status = 204, description = "The comment is gone"),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, description = "`project-not-found`, `board-not-found`, `doc-not-found` when the document is gone, `doc-comment-not-found`", body = Problem),
        (status = 409, description = "`version-conflict` for a stale version, `doc-comments-changed` when the comments of the document changed meanwhile", body = Problem),
        (status = 422, description = "`board-repository-missing`, `checkout-missing`, `doc-comments-full`, `version-invalid`, `query-invalid`, `path-invalid` for an id that is no UUID", body = Problem),
    )
)]
pub(crate) async fn delete_doc_comment(
    _person: Person,
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<DocCommentPath>,
    ApiQuery(query): ApiQuery<DocCommentVersionQuery>,
) -> Result<StatusCode, ApiError> {
    let (project, board) = comment_scope(&path);
    state
        .doc_comments
        .delete(
            project,
            board,
            &path.comment,
            AppError::client_version(query.version)?,
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use crate::tests::{TestApi, bearer, in_run, in_session, send, test_api};

    type From = fn(axum::http::request::Builder) -> axum::http::request::Builder;

    const SPEC: &str = "docs/superpowers/specs/a.md";
    const SIDECAR: &str = "docs/superpowers/specs/a.comments.json";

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

    /// A board with `SPEC` and the glossary; the answer is the base of its comment routes.
    async fn board_with_spec(api: &TestApi, dir: &nullradix_testkit::TestDir) -> String {
        let project = api.projects.create("ARC", "Arches").await.unwrap();
        let board = api
            .boards
            .create(project.id(), "Main", &api.person)
            .await
            .unwrap()
            .board;
        git(dir.path(), &["init", "-q", "-b", "main"]);
        std::fs::create_dir_all(dir.path().join("docs/superpowers/specs")).unwrap();
        std::fs::write(dir.path().join(SPEC), "# One\ntext\n## Two\nmore\n").unwrap();
        std::fs::write(dir.path().join("GLOSSARY.md"), "# Words\n").unwrap();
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
        format!(
            "/api/v1/projects/{}/boards/{}/docs/comments",
            project.id().as_uuid(),
            board.id().as_uuid()
        )
    }

    fn with_body(
        api: &TestApi,
        builder: axum::http::request::Builder,
        body: &Value,
    ) -> Request<Body> {
        bearer(builder, &api.token)
            .header(axum::http::header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    fn plain(api: &TestApi, builder: axum::http::request::Builder) -> Request<Body> {
        bearer(builder, &api.token).body(Body::empty()).unwrap()
    }

    fn comment(text: &str) -> Value {
        json!({
            "path": SPEC,
            "text": text,
            "quote": "text",
            "heading": "One",
            "startLine": 1,
            "endLine": 2,
        })
    }

    async fn created(api: &TestApi, base: &str, text: &str) -> Value {
        let request = with_body(api, Request::post(base), &comment(text));
        let (status, _, body) = send(&api.router, request).await;
        assert_eq!(status, 201, "{body}");
        body
    }

    fn problem(status: axum::http::StatusCode, body: &Value) -> (u16, &str) {
        (status.as_u16(), body["code"].as_str().unwrap_or_default())
    }

    #[tokio::test]
    async fn a_comment_is_created_listed_read_edited_resolved_reopened_and_deleted() {
        let api = test_api().await;
        let dir = nullradix_testkit::tempdir();
        let base = board_with_spec(&api, &dir).await;

        let request = with_body(&api, Request::post(&base), &comment("  Why?  "));
        let response = api.router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), 201);
        let location = response.headers()["location"].to_str().unwrap().to_owned();
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap();
        let made: Value = serde_json::from_slice(&bytes).unwrap();
        let id = made["id"].as_str().unwrap().to_owned();
        assert!(id.starts_with("K-") && id.len() == 10, "{id}");
        assert_eq!(location, format!("{base}/{id}"));
        assert_eq!(made["path"], SPEC);
        assert_eq!(made["status"], "open");
        assert_eq!(made["text"], "Why?");
        assert_eq!(made["quote"], "text");
        assert_eq!(made["heading"], "One");
        assert_eq!(
            (&made["startLine"], &made["endLine"]),
            (&json!(1), &json!(2))
        );
        assert_eq!(made["author"], "tester");
        assert_eq!(made["version"], 1);
        assert_eq!(made["resolution"], Value::Null);
        assert!(made["createdAt"].as_i64().unwrap() > 0);

        let (_, _, list) = send(&api.router, plain(&api, Request::get(&base))).await;
        assert_eq!(list["items"][0], made);
        assert_eq!(list["unreadable"], json!([]));
        assert_eq!(list["truncated"], false);
        let (_, _, same) = send(
            &api.router,
            plain(&api, Request::get(format!("{base}/{id}"))),
        )
        .await;
        assert_eq!(same, made);

        let patch = |version: i64, text: &str| {
            with_body(
                &api,
                Request::patch(format!("{base}/{id}")),
                &json!({ "version": version, "text": text }),
            )
        };
        let (status, _, edited) = send(&api.router, patch(1, "Why not?")).await;
        assert_eq!(status, 200);
        assert_eq!(
            (&edited["text"], &edited["version"]),
            (&json!("Why not?"), &json!(2))
        );
        let (status, _, stale) = send(&api.router, patch(1, "late")).await;
        assert_eq!(problem(status, &stale), (409, "version-conflict"));

        let resolve = with_body(
            &api,
            Request::post(format!("{base}/{id}/resolve")),
            &json!({ "version": 2, "resolution": "Done." }),
        );
        let (status, _, resolved) = send(&api.router, resolve).await;
        assert_eq!(status, 200);
        assert_eq!(resolved["status"], "resolved");
        assert_eq!(resolved["resolution"], "Done.");
        assert_eq!(resolved["resolvedBy"], "tester");
        assert!(resolved["resolvedAt"].as_i64().unwrap() > 0);
        let (_, _, open) = send(&api.router, plain(&api, Request::get(&base))).await;
        assert_eq!(open["items"], json!([]));
        let by_status = plain(
            &api,
            Request::get(format!("{base}?path={SPEC}&status=resolved")),
        );
        let (_, _, all) = send(&api.router, by_status).await;
        assert_eq!(all["items"][0]["id"], id.as_str());

        let reopen = with_body(
            &api,
            Request::post(format!("{base}/{id}/reopen")),
            &json!({ "version": 3 }),
        );
        let (status, _, reopened) = send(&api.router, reopen).await;
        assert_eq!(status, 200);
        assert_eq!(
            (&reopened["status"], &reopened["version"]),
            (&json!("open"), &json!(4))
        );
        assert_eq!(reopened["resolution"], Value::Null);

        let delete = |version: i64| {
            plain(
                &api,
                Request::delete(format!("{base}/{id}?version={version}")),
            )
        };
        let (status, _, stale) = send(&api.router, delete(3)).await;
        assert_eq!(problem(status, &stale), (409, "version-conflict"));
        let (status, _, _) = send(&api.router, delete(4)).await;
        assert_eq!(status, 204);
        let (status, _, gone) = send(
            &api.router,
            plain(&api, Request::get(format!("{base}/{id}"))),
        )
        .await;
        assert_eq!(problem(status, &gone), (404, "doc-comment-not-found"));
    }

    #[tokio::test]
    async fn bad_input_names_its_field_and_unknown_things_are_refused() {
        let api = test_api().await;
        let dir = nullradix_testkit::tempdir();
        let base = board_with_spec(&api, &dir).await;
        for (change, field) in [
            (json!({ "text": " " }), "text"),
            (json!({ "text": "x".repeat(4001) }), "text"),
            (json!({ "startLine": 0 }), "startLine"),
            (json!({ "startLine": -2 }), "startLine"),
            (json!({ "startLine": 3, "endLine": 2 }), "endLine"),
            (json!({ "startLine": 3, "endLine": null }), "endLine"),
            (json!({ "startLine": null, "endLine": 3 }), "startLine"),
        ] {
            let mut body = comment("x");
            body.as_object_mut()
                .unwrap()
                .extend(change.as_object().unwrap().clone());
            let (status, _, bad) =
                send(&api.router, with_body(&api, Request::post(&base), &body)).await;
            assert_eq!(
                problem(status, &bad),
                (422, "doc-comment-invalid"),
                "{body}"
            );
            assert_eq!(bad["errors"][0]["field"], field, "{body}");
        }
        let post = |body: &Value| with_body(&api, Request::post(&base), body);
        let mut unknown = comment("x");
        unknown["extra"] = true.into();
        let (status, _, bad) = send(&api.router, post(&unknown)).await;
        assert_eq!(problem(status, &bad), (422, "input-invalid"));
        for path in ["../a.md", "docs/adr/none.md"] {
            let mut body = comment("x");
            body["path"] = path.into();
            let (status, _, bad) = send(&api.router, post(&body)).await;
            assert_eq!(problem(status, &bad), (404, "doc-not-found"), "{path}");
        }
        let by_bad_status = plain(&api, Request::get(format!("{base}?status=bogus")));
        let (status, _, bad) = send(&api.router, by_bad_status).await;
        assert_eq!(problem(status, &bad), (422, "query-invalid"));
        let unknown_id = plain(&api, Request::get(format!("{base}/K-00000001")));
        let (status, _, bad) = send(&api.router, unknown_id).await;
        assert_eq!(problem(status, &bad), (404, "doc-comment-not-found"));
        let bad_version = with_body(
            &api,
            Request::patch(format!("{base}/K-00000001")),
            &json!({ "version": 0, "text": "x" }),
        );
        let (status, _, bad) = send(&api.router, bad_version).await;
        assert_eq!(problem(status, &bad), (422, "version-invalid"));
        assert!(!dir.path().join(SIDECAR).exists());
    }

    #[tokio::test]
    async fn a_comment_can_be_added_to_the_read_only_glossary() {
        let api = test_api().await;
        let dir = nullradix_testkit::tempdir();
        let base = board_with_spec(&api, &dir).await;
        let mut body = comment("a word is missing");
        body["path"] = "GLOSSARY.md".into();
        let (status, _, made) =
            send(&api.router, with_body(&api, Request::post(&base), &body)).await;
        assert_eq!(status, 201);
        assert_eq!(made["path"], "GLOSSARY.md");
        assert!(dir.path().join("GLOSSARY.comments.json").is_file());
    }

    #[tokio::test]
    async fn a_run_or_session_of_an_agent_cannot_create_edit_reopen_or_delete_but_can_resolve() {
        let api = test_api().await;
        let dir = nullradix_testkit::tempdir();
        let base = board_with_spec(&api, &dir).await;
        let made = created(&api, &base, "q").await;
        let id = made["id"].as_str().unwrap().to_owned();
        let file = std::fs::read_to_string(dir.path().join(SIDECAR)).unwrap();
        for from in [in_run as From, in_session as From] {
            let attempts = [
                with_body(&api, from(Request::post(&base)), &comment("agent")),
                with_body(
                    &api,
                    from(Request::patch(format!("{base}/{id}"))),
                    &json!({ "version": 1, "text": "agent" }),
                ),
                with_body(
                    &api,
                    from(Request::post(format!("{base}/{id}/reopen"))),
                    &json!({ "version": 1 }),
                ),
                plain(
                    &api,
                    from(Request::delete(format!("{base}/{id}?version=1"))),
                ),
            ];
            for request in attempts {
                let (status, _, refused) = send(&api.router, request).await;
                assert_eq!(problem(status, &refused), (403, "decision-needs-person"));
            }
            assert_eq!(
                std::fs::read_to_string(dir.path().join(SIDECAR)).unwrap(),
                file
            );
        }
        let resolve = with_body(
            &api,
            in_run(Request::post(format!("{base}/{id}/resolve"))),
            &json!({ "version": 1, "resolution": "Worked into the document." }),
        );
        let (status, _, resolved) = send(&api.router, resolve).await;
        assert_eq!(status, 200);
        assert_eq!(resolved["status"], "resolved");
        assert_eq!(resolved["resolvedBy"], "claude");
        assert_eq!(resolved["resolution"], "Worked into the document.");
        let again = with_body(
            &api,
            in_session(Request::post(format!("{base}/{id}/resolve"))),
            &json!({ "version": 2 }),
        );
        let (status, _, again) = send(&api.router, again).await;
        assert_eq!(status, 200);
        // no new answer keeps the earlier one
        assert_eq!(
            (&again["resolution"], &again["version"]),
            (&json!("Worked into the document."), &json!(3))
        );
    }

    #[tokio::test]
    async fn an_agent_is_refused_before_its_body_or_query_is_read() {
        let api = test_api().await;
        let dir = nullradix_testkit::tempdir();
        let base = board_with_spec(&api, &dir).await;
        let made = created(&api, &base, "q").await;
        let id = made["id"].as_str().unwrap().to_owned();
        let file = std::fs::read_to_string(dir.path().join(SIDECAR)).unwrap();
        let wrong = |request: axum::http::request::Builder, body: &str| {
            bearer(request, &api.token)
                .header(axum::http::header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_owned()))
                .unwrap()
        };
        for from in [in_run as From, in_session as From] {
            let attempts = [
                wrong(from(Request::post(&base)), "not json"),
                wrong(from(Request::post(&base)), r#"{"nope": 1}"#),
                wrong(
                    from(Request::patch(format!("{base}/{id}"))),
                    r#"{"text": 5}"#,
                ),
                wrong(
                    from(Request::post(format!("{base}/{id}/reopen"))),
                    r#"{"version": "x"}"#,
                ),
                plain(
                    &api,
                    from(Request::delete(format!("{base}/{id}?version=abc"))),
                ),
                plain(&api, from(Request::delete(format!("{base}/{id}")))),
            ];
            for request in attempts {
                let (status, _, refused) = send(&api.router, request).await;
                assert_eq!(problem(status, &refused), (403, "decision-needs-person"));
            }
        }
        assert_eq!(
            std::fs::read_to_string(dir.path().join(SIDECAR)).unwrap(),
            file
        );
        // a person with the same wrong body still learns what is wrong with it
        let (status, _, bad) = send(&api.router, wrong(Request::post(&base), "not json")).await;
        assert_eq!(problem(status, &bad), (422, "input-invalid"));
    }

    /// The id of a run the daemon has recorded under `label`.
    async fn run_labelled(api: &TestApi, label: &str) -> String {
        let cwd = std::env::temp_dir();
        let body = json!({ "label": label, "program": "echo", "cwd": cwd });
        let request = with_body(api, Request::post("/api/v1/runs"), &body);
        // no runner runs it, but the failed run is recorded
        let (_, _, _) = send(&api.router, request).await;
        let (_, _, list) = send(&api.router, plain(api, Request::get("/api/v1/runs"))).await;
        list["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|run| run["label"] == label.trim())
            .map(|run| run["id"].as_str().unwrap().to_owned())
            .unwrap()
    }

    #[tokio::test]
    async fn an_agent_resolves_under_the_label_of_its_run_else_claude() {
        let api = test_api().await;
        let dir = nullradix_testkit::tempdir();
        let base = board_with_spec(&api, &dir).await;
        let run = run_labelled(&api, "Work on ARC-0007").await;
        let long = run_labelled(&api, &"w".repeat(150)).await;
        let resolve = |id: &str, header: (&'static str, String), version: i64| {
            with_body(
                &api,
                Request::post(format!("{base}/{id}/resolve")).header(header.0, header.1),
                &json!({ "version": version }),
            )
        };
        let by = |resolved: &Value| resolved["resolvedBy"].as_str().unwrap().to_owned();
        let mut seen = Vec::new();
        for header in [
            (crate::RUN_HEADER, run),
            (crate::RUN_HEADER, long),
            (crate::SESSION_HEADER, String::from("session-1")),
            (crate::RUN_HEADER, String::from("run-1")),
            (
                crate::RUN_HEADER,
                String::from("0190a0b0-0000-7000-8000-00000000dead"),
            ),
        ] {
            let id = created(&api, &base, "q").await["id"]
                .as_str()
                .unwrap()
                .to_owned();
            let (status, _, resolved) = send(&api.router, resolve(&id, header, 1)).await;
            assert_eq!(status, 200, "{resolved}");
            seen.push(by(&resolved));
        }
        assert_eq!(seen[0], "Work on ARC-0007");
        assert_eq!(seen[1], "w".repeat(100));
        assert_eq!(&seen[2..], ["claude", "claude", "claude"]);
        // a person is named as the person
        let id = created(&api, &base, "q").await["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let person = with_body(
            &api,
            Request::post(format!("{base}/{id}/resolve")),
            &json!({ "version": 1 }),
        );
        let (_, _, resolved) = send(&api.router, person).await;
        assert_eq!(resolved["resolvedBy"], "tester");
    }

    #[tokio::test]
    async fn a_body_over_the_limit_is_refused_before_it_is_read_and_a_big_quote_is_cut() {
        let api = test_api().await;
        let dir = nullradix_testkit::tempdir();
        let base = board_with_spec(&api, &dir).await;
        let mut body = comment("x");
        body["quote"] = "q".repeat(super::COMMENT_BODY_MAX).into();
        let (status, _, refused) =
            send(&api.router, with_body(&api, Request::post(&base), &body)).await;
        assert_eq!(problem(status, &refused), (422, "input-invalid"));
        assert!(!dir.path().join(SIDECAR).exists());
        body["quote"] = "q".repeat(super::COMMENT_BODY_MAX / 2).into();
        let (status, _, made) =
            send(&api.router, with_body(&api, Request::post(&base), &body)).await;
        assert_eq!(status, 201);
        assert_eq!(made["quote"].as_str().unwrap().chars().count(), 500);
    }

    #[test]
    fn a_listed_comment_has_no_control_or_bidi_characters_but_keeps_its_lines() {
        let bidi = "\u{061C}\u{200E}\u{200F}\u{202A}\u{202B}\u{202C}\u{202D}\u{202E}\u{2066}\u{2067}\u{2068}\u{2069}";
        let comment = super::DocCommentDto {
            id: String::from("K-0000000a"),
            path: String::from("docs/x.md"),
            status: super::DocCommentStatusDto::Resolved,
            text: String::from("first\u{1b}[31m red\r\nsecond\u{9b}\u{0}\u{200E}x\n\tthird"),
            quote: String::from("a\u{0}b\u{200F}c\u{61C}d\nline\u{2066}two\u{2069}"),
            heading: Some(String::from("Fl\u{1b}[2Jow\u{202E}x\r\ny\u{9b}z")),
            start_line: Some(3),
            end_line: Some(3),
            resolution: Some(format!("a{bidi}b\u{85}\nc")),
            author: None,
            created_at: 0,
            resolved_at: None,
            resolved_by: None,
            version: 2,
        };
        assert_eq!(
            super::comment_text(&comment),
            "K-0000000a  docs/x.md  section \"Fl[2Jowx yz\"  line 3  resolved\n  \
             Quote: \"abcd linetwo\"\n  \
             Comment: first[31m red\n    secondx\n    \tthird\n  \
             Answer: ab\n    c"
        );
    }
}
