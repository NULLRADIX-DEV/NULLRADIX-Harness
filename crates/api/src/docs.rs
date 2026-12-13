//! The documents of a board: listed, read and searched in the checkout of its repository.

use axum::extract::State;
use axum::{Extension, Json};
use nullradix_app::auth::decision_needs_person;
use nullradix_app::docs::progress::DocTicket;
use nullradix_app::docs::{
    DocFile, DocHit, DocItem, DocList, DocSearch, SectionWrite, SourceState,
};
use nullradix_domain::{DOC_BYTES_MAX, DocGroup, DocSection, Id};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::{AgentContext, refuse_agent};
use crate::tickets::{ColumnDto, TicketStatusDto};
use crate::{ApiError, ApiJson, ApiPath, ApiQuery, ApiState, Problem};

/// Largest body of the docs routes: 2x a document covers escaped quotes and backslashes.
pub(crate) const SECTION_BODY_MAX: usize = 2 * DOC_BYTES_MAX + 16 * 1024;

/// The kind of a document, named after the folder it lives in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum DocGroupDto {
    Spec,
    Plan,
    Map,
    Glossary,
    Adr,
}

impl From<DocGroup> for DocGroupDto {
    fn from(group: DocGroup) -> Self {
        match group {
            DocGroup::Spec => Self::Spec,
            DocGroup::Plan => Self::Plan,
            DocGroup::Map => Self::Map,
            DocGroup::Glossary => Self::Glossary,
            DocGroup::Adr => Self::Adr,
        }
    }
}

/// Where the documents of a board stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum DocSourceStateDto {
    Ready,
    /// The board points to no repository.
    NoRepository,
    /// The repository has no checkout on this machine.
    NoCheckout,
    /// The folder of the checkout is gone.
    CheckoutGone,
}

impl From<SourceState> for DocSourceStateDto {
    fn from(state: SourceState) -> Self {
        match state {
            SourceState::Ready => Self::Ready,
            SourceState::NoRepository => Self::NoRepository,
            SourceState::NoCheckout => Self::NoCheckout,
            SourceState::CheckoutGone => Self::CheckoutGone,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocSourceDto {
    pub state: DocSourceStateDto,
    /// The checkout of the board's repository on this machine.
    pub root: Option<String>,
    pub repository_name: Option<String>,
}

/// A document of the board; timestamps are Unix milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocDto {
    /// Relative to the checkout, with `/`.
    pub path: String,
    /// The first level-1 heading in the first 4 KiB, else the file name without `.md`.
    pub title: String,
    pub group: DocGroupDto,
    /// Specs, plans and maps may be changed through the app.
    pub editable: bool,
    /// `YYYY-MM-DD` when the file name starts with a date and a dash.
    pub date: Option<String>,
    /// The file name without date, `-design` and `.md`.
    pub topic: String,
    pub modified_at: i64,
    pub size: u64,
    /// Over 2 MiB; such a document cannot be read.
    pub too_large: bool,
    /// The values of a ticket's `spec` that point at this document.
    pub spec_names: Vec<String>,
}

impl From<DocItem> for DocDto {
    fn from(item: DocItem) -> Self {
        let path = &item.path;
        Self {
            path: path.as_str().to_owned(),
            title: item.title.clone(),
            group: path.group().into(),
            editable: path.group().editable(),
            date: path.date().map(str::to_owned),
            topic: path.topic().to_owned(),
            modified_at: item.modified_at.as_millis(),
            size: item.size,
            too_large: item.too_large(),
            spec_names: path.spec_names(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocListDto {
    pub source: DocSourceDto,
    /// By path; at most 500.
    pub items: Vec<DocDto>,
    /// More documents than the limit were there; the newest are listed.
    pub truncated: bool,
}

impl From<DocList> for DocListDto {
    fn from(list: DocList) -> Self {
        Self {
            source: DocSourceDto {
                state: list.state.into(),
                root: list.root,
                repository_name: list.repository_name,
            },
            items: list.items.into_iter().map(Into::into).collect(),
            truncated: list.truncated,
        }
    }
}

/// A heading with the lines of its section; lines count from 1 and the end is included.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocSectionDto {
    pub heading: String,
    pub level: u8,
    pub start_line: u32,
    pub end_line: u32,
}

impl From<DocSection> for DocSectionDto {
    fn from(section: DocSection) -> Self {
        Self {
            heading: section.heading,
            level: u8::try_from(section.level).unwrap_or(u8::MAX),
            start_line: u32::try_from(section.start_line).unwrap_or(u32::MAX),
            end_line: u32::try_from(section.end_line).unwrap_or(u32::MAX),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocFileDto {
    pub path: String,
    pub title: String,
    pub group: DocGroupDto,
    pub editable: bool,
    /// With LF line ends and without a byte order mark, as the sections and the hash count.
    pub content: String,
    /// SHA-256 of the content as lower-case hex.
    pub hash: String,
    pub sections: Vec<DocSectionDto>,
    pub modified_at: i64,
}

impl From<DocFile> for DocFileDto {
    fn from(file: DocFile) -> Self {
        Self {
            path: file.path.as_str().to_owned(),
            title: file.title,
            group: file.path.group().into(),
            editable: file.path.group().editable(),
            content: file.content,
            hash: file.hash,
            sections: file.sections.into_iter().map(Into::into).collect(),
            modified_at: file.modified_at.as_millis(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocHitDto {
    pub path: String,
    /// From 1.
    pub line: u32,
    /// At most 160 characters of the line around the hit.
    pub excerpt: String,
}

impl From<DocHit> for DocHitDto {
    fn from(hit: DocHit) -> Self {
        Self {
            path: hit.path,
            line: u32::try_from(hit.line).unwrap_or(u32::MAX),
            excerpt: hit.excerpt,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocSearchDto {
    /// By path and line; at most 100.
    pub items: Vec<DocHitDto>,
    pub truncated: bool,
}

impl From<DocSearch> for DocSearchDto {
    fn from(search: DocSearch) -> Self {
        Self {
            items: search.items.into_iter().map(Into::into).collect(),
            truncated: search.truncated,
        }
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Path, rename_all = "camelCase")]
pub(crate) struct DocsPath {
    /// Project id.
    pub(crate) project_id: Uuid,
    /// Board id.
    pub(crate) board_id: Uuid,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
pub(crate) struct DocFileQuery {
    /// Path of the document relative to the checkout, such as `docs/adr/0001-x.md`.
    path: String,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
pub(crate) struct DocSearchQuery {
    /// 2 to 200 characters after trimming; the case is ignored.
    q: String,
}

#[utoipa::path(
    get,
    path = "/projects/{projectId}/boards/{boardId}/docs",
    tag = "docs",
    params(DocsPath),
    responses(
        (status = 200, description = "Empty with a `source.state` naming the cause when the board has no checkout here", body = DocListDto),
        (status = 401, body = Problem),
        (status = 404, description = "`project-not-found`, `board-not-found`", body = Problem),
        (status = 422, description = "`path-invalid` for an id that is no UUID", body = Problem),
    )
)]
pub(crate) async fn list_docs(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<DocsPath>,
) -> Result<Json<DocListDto>, ApiError> {
    let list = state
        .docs
        .list(Id::from_uuid(path.project_id), Id::from_uuid(path.board_id))
        .await?;
    Ok(Json(list.into()))
}

#[utoipa::path(
    get,
    path = "/projects/{projectId}/boards/{boardId}/docs/file",
    tag = "docs",
    params(DocsPath, DocFileQuery),
    responses(
        (status = 200, body = DocFileDto),
        (status = 401, body = Problem),
        (status = 404, description = "`project-not-found`, `board-not-found`, `doc-not-found` for a path that is no document of the board or is gone", body = Problem),
        (status = 422, description = "`board-repository-missing`, `checkout-missing`, `doc-too-large`, `query-invalid`, `path-invalid` for an id that is no UUID", body = Problem),
    )
)]
pub(crate) async fn read_doc(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<DocsPath>,
    ApiQuery(query): ApiQuery<DocFileQuery>,
) -> Result<Json<DocFileDto>, ApiError> {
    let file = state
        .docs
        .read(
            Id::from_uuid(path.project_id),
            Id::from_uuid(path.board_id),
            &query.path,
        )
        .await?;
    Ok(Json(file.into()))
}

#[utoipa::path(
    get,
    path = "/projects/{projectId}/boards/{boardId}/docs/search",
    tag = "docs",
    params(DocsPath, DocSearchQuery),
    responses(
        (status = 200, body = DocSearchDto),
        (status = 401, body = Problem),
        (status = 404, description = "`project-not-found`, `board-not-found`", body = Problem),
        (status = 422, description = "`board-repository-missing`, `checkout-missing`, `doc-query-invalid` with the field `q`, `query-invalid`, `path-invalid` for an id that is no UUID", body = Problem),
    )
)]
pub(crate) async fn search_docs(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<DocsPath>,
    ApiQuery(query): ApiQuery<DocSearchQuery>,
) -> Result<Json<DocSearchDto>, ApiError> {
    let _search = state.limits.doc_search().await?;
    let found = state
        .docs
        .search(
            Id::from_uuid(path.project_id),
            Id::from_uuid(path.board_id),
            &query.q,
        )
        .await?;
    Ok(Json(found.into()))
}

/// A ticket whose spec points at a document, with the place of the document it came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocTicketDto {
    pub key: String,
    pub title: String,
    pub status: TicketStatusDto,
    pub column: ColumnDto,
    /// The heading of its `Source:` line; none without a heading or a source line.
    pub heading: Option<String>,
    /// From 1; none without a source line.
    pub start_line: Option<u32>,
    /// Included; none without a source line.
    pub end_line: Option<u32>,
}

impl From<DocTicket> for DocTicketDto {
    fn from(ticket: DocTicket) -> Self {
        let line = |number: usize| u32::try_from(number).unwrap_or(u32::MAX);
        let source = ticket.source;
        Self {
            key: ticket.key.to_string(),
            title: ticket.title,
            status: ticket.status.into(),
            column: ticket.column.into(),
            start_line: source.as_ref().map(|source| line(source.start_line)),
            end_line: source.as_ref().map(|source| line(source.end_line)),
            heading: source.and_then(|source| source.heading),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocTicketsDto {
    /// By start line, tickets without a source last, then by key; at most 500.
    pub items: Vec<DocTicketDto>,
    /// More than 500 tickets matched; the lowest numbers are listed.
    pub truncated: bool,
}

#[utoipa::path(
    get,
    path = "/projects/{projectId}/boards/{boardId}/docs/tickets",
    tag = "docs",
    params(DocsPath, DocFileQuery),
    responses(
        (status = 200, description = "The tickets of the project whose spec is the path, the file name without `.md` or the topic of the document; `heading` and lines only when their `Source:` line names this document", body = DocTicketsDto),
        (status = 401, body = Problem),
        (status = 404, description = "`project-not-found`, `board-not-found`, `doc-not-found` for a path that is no document of a board", body = Problem),
        (status = 422, description = "`query-invalid`, `path-invalid` for an id that is no UUID", body = Problem),
    )
)]
pub(crate) async fn doc_tickets(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<DocsPath>,
    ApiQuery(query): ApiQuery<DocFileQuery>,
) -> Result<Json<DocTicketsDto>, ApiError> {
    let tickets = state
        .spec_progress
        .document_tickets(
            Id::from_uuid(path.project_id),
            Id::from_uuid(path.board_id),
            &query.path,
        )
        .await?;
    Ok(Json(DocTicketsDto {
        items: tickets.items.into_iter().map(Into::into).collect(),
        truncated: tickets.truncated,
    }))
}

/// Lines of a document to replace; they count on the content the read gave.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WriteSection {
    /// Relative to the checkout; only specs, plans and maps can be changed.
    pub path: String,
    /// From 1.
    pub start_line: i64,
    /// Included; not before `startLine`, not past the last line.
    pub end_line: i64,
    /// The new text of the lines; the document after the change is at most 2 MiB.
    pub content: String,
    /// The `hash` of the read the lines come from.
    pub expected_hash: String,
}

/// A line number below 1 is no line; the domain refuses the 0 it becomes.
pub(crate) fn line_of(number: i64) -> usize {
    usize::try_from(number).unwrap_or(0)
}

#[utoipa::path(
    put,
    path = "/projects/{projectId}/boards/{boardId}/docs/section",
    tag = "docs",
    params(DocsPath),
    request_body = WriteSection,
    responses(
        (status = 200, description = "The document as it is now", body = DocFileDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, description = "`project-not-found`, `board-not-found`, `doc-not-found` for a path that is no document of the board or is gone", body = Problem),
        (status = 409, description = "`doc-changed` when the document no longer has `expectedHash`", body = Problem),
        (status = 422, description = "`board-repository-missing`, `checkout-missing`, `doc-not-editable`, `doc-too-large`, `doc-range-invalid` with the field `startLine` or `endLine`, `input-invalid`, `path-invalid` for an id that is no UUID", body = Problem),
    )
)]
pub(crate) async fn write_doc_section(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<DocsPath>,
    ApiJson(input): ApiJson<WriteSection>,
) -> Result<Json<DocFileDto>, ApiError> {
    refuse_agent(context, || decision_needs_person("editing documents"))?;
    let file = state
        .docs
        .write_section(
            Id::from_uuid(path.project_id),
            Id::from_uuid(path.board_id),
            &SectionWrite {
                path: &input.path,
                start_line: line_of(input.start_line),
                end_line: line_of(input.end_line),
                content: &input.content,
                expected_hash: &input.expected_hash,
            },
        )
        .await?;
    Ok(Json(file.into()))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use nullradix_app::docs::DocItem;
    use nullradix_domain::{DocPath, Timestamp};

    use super::*;
    use crate::tests::{bearer, send, test_api};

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

    #[test]
    fn a_document_shows_its_group_date_topic_and_spec_names() {
        let item = DocItem {
            path: DocPath::parse("docs/superpowers/specs/2026-01-02-login-design.md").unwrap(),
            title: String::from("Login"),
            size: 3,
            modified_at: Timestamp::from_millis(7),
        };
        let dto = DocDto::from(item);
        assert_eq!(dto.group, DocGroupDto::Spec);
        assert!(dto.editable && !dto.too_large);
        assert_eq!(dto.date.as_deref(), Some("2026-01-02"));
        assert_eq!(dto.topic, "login");
        assert_eq!(
            dto.spec_names,
            [
                "docs/superpowers/specs/2026-01-02-login-design.md",
                "2026-01-02-login-design",
                "login"
            ]
        );
        let adr = DocItem {
            path: DocPath::parse("docs/adr/0001-x.md").unwrap(),
            title: String::new(),
            size: 3,
            modified_at: Timestamp::from_millis(7),
        };
        assert!(!DocDto::from(adr).editable);
    }

    #[tokio::test]
    async fn the_three_routes_list_read_and_search_the_checkout() {
        let api = test_api().await;
        let project = api.projects.create("ARC", "Arches").await.unwrap();
        let board = api
            .boards
            .create(project.id(), "Main", &api.person)
            .await
            .unwrap()
            .board;
        let base = format!(
            "/api/v1/projects/{}/boards/{}/docs",
            project.id().as_uuid(),
            board.id().as_uuid()
        );
        let get = |url: String| {
            bearer(Request::get(url), &api.token)
                .body(Body::empty())
                .unwrap()
        };

        let (status, _, none) = send(&api.router, get(base.clone())).await;
        assert_eq!(status, 200);
        assert_eq!(none["source"]["state"], "no-repository");
        assert_eq!(none["items"], serde_json::json!([]));
        let (status, _, problem) =
            send(&api.router, get(format!("{base}/file?path=docs/adr/a.md"))).await;
        assert_eq!(
            (status.as_u16(), problem["code"].as_str()),
            (422, Some("board-repository-missing"))
        );

        let dir = nullradix_testkit::tempdir();
        git(dir.path(), &["init", "-q", "-b", "main"]);
        std::fs::create_dir_all(dir.path().join("docs/adr")).unwrap();
        std::fs::write(
            dir.path().join("docs/adr/0001-x.md"),
            "# Decision\nfind the Needle\n",
        )
        .unwrap();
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

        let (_, _, list) = send(&api.router, get(base.clone())).await;
        assert_eq!(list["source"]["state"], "ready");
        assert_eq!(list["truncated"], false);
        assert_eq!(list["items"][0]["path"], "docs/adr/0001-x.md");
        assert_eq!(list["items"][0]["title"], "Decision");
        assert_eq!(list["items"][0]["group"], "adr");
        assert_eq!(list["items"][0]["editable"], false);

        let (status, _, file) = send(
            &api.router,
            get(format!("{base}/file?path=docs/adr/0001-x.md")),
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(file["content"], "# Decision\nfind the Needle\n");
        assert_eq!(file["hash"].as_str().unwrap().len(), 64);
        assert_eq!(file["sections"][0]["heading"], "Decision");
        assert_eq!(file["sections"][0]["endLine"], 3);

        let (status, _, problem) =
            send(&api.router, get(format!("{base}/file?path=../x.md"))).await;
        assert_eq!(
            (status.as_u16(), problem["code"].as_str()),
            (404, Some("doc-not-found"))
        );
        let (status, _, problem) = send(&api.router, get(format!("{base}/file"))).await;
        assert_eq!(
            (status.as_u16(), problem["code"].as_str()),
            (422, Some("query-invalid"))
        );

        let (status, _, found) = send(&api.router, get(format!("{base}/search?q=needle"))).await;
        assert_eq!(status, 200);
        assert_eq!(found["items"][0]["line"], 2);
        assert_eq!(found["items"][0]["excerpt"], "find the Needle");
        let (status, _, problem) = send(&api.router, get(format!("{base}/search?q=a"))).await;
        assert_eq!(
            (status.as_u16(), problem["code"].as_str()),
            (422, Some("doc-query-invalid"))
        );
        assert_eq!(problem["errors"][0]["field"], "q");
    }

    const SPEC: &str = "docs/superpowers/specs/a.md";

    /// A board whose checkout holds `SPEC`; the answer is the base of its docs routes.
    async fn board_with_spec(
        api: &crate::tests::TestApi,
        dir: &nullradix_testkit::TestDir,
    ) -> String {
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
            "/api/v1/projects/{}/boards/{}/docs",
            project.id().as_uuid(),
            board.id().as_uuid()
        )
    }

    fn put_section(
        api: &crate::tests::TestApi,
        base: &str,
        body: &serde_json::Value,
    ) -> Request<Body> {
        bearer(Request::put(format!("{base}/section")), &api.token)
            .header(axum::http::header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    fn section(start: i64, end: i64, content: &str, hash: &str) -> serde_json::Value {
        serde_json::json!({
            "path": SPEC,
            "startLine": start,
            "endLine": end,
            "content": content,
            "expectedHash": hash,
        })
    }

    #[tokio::test]
    async fn a_section_is_replaced_and_the_answer_is_the_new_document() {
        let api = test_api().await;
        let dir = nullradix_testkit::tempdir();
        let base = board_with_spec(&api, &dir).await;
        let get = |url: String| {
            bearer(Request::get(url), &api.token)
                .body(Body::empty())
                .unwrap()
        };
        let (_, _, before) = send(&api.router, get(format!("{base}/file?path={SPEC}"))).await;
        let hash = before["hash"].as_str().unwrap().to_owned();

        let (status, _, written) = send(
            &api.router,
            put_section(&api, &base, &section(3, 4, "## Two\nchanged", &hash)),
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(written["content"], "# One\ntext\n## Two\nchanged\n");
        assert_ne!(written["hash"], before["hash"]);
        assert_eq!(written["sections"][1]["heading"], "Two");
        assert_eq!(written["editable"], true);
        assert_eq!(
            std::fs::read_to_string(dir.path().join(SPEC)).unwrap(),
            "# One\ntext\n## Two\nchanged\n"
        );
        let (_, _, again) = send(&api.router, get(format!("{base}/file?path={SPEC}"))).await;
        assert_eq!(again["hash"], written["hash"]);
        assert_eq!(again["modifiedAt"], written["modifiedAt"]);

        let (status, _, stale) = send(
            &api.router,
            put_section(&api, &base, &section(1, 1, "# Other", &hash)),
        )
        .await;
        assert_eq!(
            (status.as_u16(), stale["code"].as_str()),
            (409, Some("doc-changed"))
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join(SPEC)).unwrap(),
            "# One\ntext\n## Two\nchanged\n"
        );
    }

    #[tokio::test]
    async fn a_bad_range_names_the_field_and_a_read_only_document_is_refused() {
        let api = test_api().await;
        let dir = nullradix_testkit::tempdir();
        let base = board_with_spec(&api, &dir).await;
        let (_, _, before) = send(
            &api.router,
            bearer(Request::get(format!("{base}/file?path={SPEC}")), &api.token)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        let hash = before["hash"].as_str().unwrap();
        for (start, end, field) in [
            (0, 1, "startLine"),
            (-3, 1, "startLine"),
            (3, 2, "endLine"),
            (1, 99, "endLine"),
        ] {
            let (status, _, problem) = send(
                &api.router,
                put_section(&api, &base, &section(start, end, "x", hash)),
            )
            .await;
            assert_eq!(
                (status.as_u16(), problem["code"].as_str()),
                (422, Some("doc-range-invalid")),
                "{start}-{end}"
            );
            assert_eq!(problem["errors"][0]["field"], field, "{start}-{end}");
        }
        let mut glossary = section(1, 1, "x", hash);
        glossary["path"] = "GLOSSARY.md".into();
        let (status, _, problem) = send(&api.router, put_section(&api, &base, &glossary)).await;
        assert_eq!(
            (status.as_u16(), problem["code"].as_str()),
            (422, Some("doc-not-editable"))
        );
        let mut outside = section(1, 1, "x", hash);
        outside["path"] = "../a.md".into();
        let (status, _, problem) = send(&api.router, put_section(&api, &base, &outside)).await;
        assert_eq!(
            (status.as_u16(), problem["code"].as_str()),
            (404, Some("doc-not-found"))
        );
        let mut unknown = section(1, 1, "x", hash);
        unknown["extra"] = true.into();
        let (status, _, problem) = send(&api.router, put_section(&api, &base, &unknown)).await;
        assert_eq!(
            (status.as_u16(), problem["code"].as_str()),
            (422, Some("input-invalid"))
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join(SPEC)).unwrap(),
            "# One\ntext\n## Two\nmore\n"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("GLOSSARY.md")).unwrap(),
            "# Words\n"
        );
    }

    #[tokio::test]
    async fn a_run_or_session_of_an_agent_cannot_write_a_section() {
        let api = test_api().await;
        let dir = nullradix_testkit::tempdir();
        let base = board_with_spec(&api, &dir).await;
        let (_, _, before) = send(
            &api.router,
            bearer(Request::get(format!("{base}/file?path={SPEC}")), &api.token)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        let body = section(1, 1, "# Hijacked", before["hash"].as_str().unwrap());
        for from in [
            crate::tests::in_run
                as fn(axum::http::request::Builder) -> axum::http::request::Builder,
            crate::tests::in_session,
        ] {
            let request = from(bearer(Request::put(format!("{base}/section")), &api.token))
                .header(axum::http::header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .unwrap();
            let (status, _, problem) = send(&api.router, request).await;
            assert_eq!(
                (status.as_u16(), problem["code"].as_str()),
                (403, Some("decision-needs-person"))
            );
        }
        assert_eq!(
            std::fs::read_to_string(dir.path().join(SPEC)).unwrap(),
            "# One\ntext\n## Two\nmore\n"
        );
    }

    #[tokio::test]
    async fn a_document_of_the_size_limit_fits_the_body_of_the_route() {
        use tower::ServiceExt;

        let api = test_api().await;
        let dir = nullradix_testkit::tempdir();
        let base = board_with_spec(&api, &dir).await;
        std::fs::write(dir.path().join(SPEC), "# A\n").unwrap();
        let hash = nullradix_domain::doc::doc_hash("# A\n");
        // each quote is escaped, so the body is about twice the content
        let fits = "\"".repeat(DOC_BYTES_MAX - 1);
        let request = put_section(&api, &base, &section(1, 2, &fits, &hash));
        let response = api.router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(
            std::fs::metadata(dir.path().join(SPEC)).unwrap().len(),
            DOC_BYTES_MAX as u64
        );
        std::fs::write(dir.path().join(SPEC), "# A\n").unwrap();
        let over = "\"".repeat(DOC_BYTES_MAX);
        let (status, _, problem) = send(
            &api.router,
            put_section(&api, &base, &section(1, 2, &over, &hash)),
        )
        .await;
        assert_eq!(
            (status.as_u16(), problem["code"].as_str()),
            (422, Some("doc-too-large"))
        );
        let beyond = "a".repeat(SECTION_BODY_MAX);
        let (status, _, problem) = send(
            &api.router,
            put_section(&api, &base, &section(1, 2, &beyond, &hash)),
        )
        .await;
        assert_eq!(
            (status.as_u16(), problem["code"].as_str()),
            (422, Some("input-invalid"))
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join(SPEC)).unwrap(),
            "# A\n"
        );
    }
}
