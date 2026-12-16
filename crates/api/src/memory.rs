//! Memory entries: rules, decisions, knowledge and experiences for agents.

use axum::Json;
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use nullradix_app::memory::{
    AreaCount, GraphCodeLink, GraphFilter, GraphNode, MEMORY_PAGE_DEFAULT, MemoryActor,
    MemoryCursor, MemoryFilter, MemoryGraph, MemoryInput, MemoryPage, MemoryPatch, MemorySummary,
    MemoryView, ScopeFilter, ScopeInput, memory_invalid, scope_refused, tag_filter_invalid,
};
use nullradix_app::{AppError, ErrorKind};
use nullradix_domain::{
    Id, MemoryEdge, MemoryEdgeKind, MemoryError, MemoryKind, MemoryLinkKind, MemoryOrigin,
    MemoryQuery, MemoryScope, MemoryState, Run, RunKind, Timestamp, claude_code_writer,
    memory_tags, memory_writer,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::{
    AgentContext, CLAUDE_CODE_CLIENT, CLIENT_HEADER, CWD_HEADER, RUN_HEADER, SESSION_HEADER,
    folder_of_header,
};
use crate::memory_code_links::MemoryCodeLinkKindDto;
use crate::{API_PREFIX, ApiError, ApiJson, ApiPath, ApiQuery, ApiState, Problem};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum MemoryKindDto {
    Rule,
    Constraint,
    Decision,
    Knowledge,
    Doc,
    Experience,
    Journal,
}

impl From<MemoryKind> for MemoryKindDto {
    fn from(kind: MemoryKind) -> Self {
        match kind {
            MemoryKind::Rule => Self::Rule,
            MemoryKind::Constraint => Self::Constraint,
            MemoryKind::Decision => Self::Decision,
            MemoryKind::Knowledge => Self::Knowledge,
            MemoryKind::Doc => Self::Doc,
            MemoryKind::Experience => Self::Experience,
            MemoryKind::Journal => Self::Journal,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum MemoryStateDto {
    /// Left over from before agents wrote at once: waits for the person.
    Proposed,
    Active,
    Rejected,
    Archived,
}

impl From<MemoryState> for MemoryStateDto {
    fn from(state: MemoryState) -> Self {
        match state {
            MemoryState::Proposed => Self::Proposed,
            MemoryState::Active => Self::Active,
            MemoryState::Rejected => Self::Rejected,
            MemoryState::Archived => Self::Archived,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum MemoryOriginDto {
    Person,
    Agent,
    /// A file of a sync source.
    File,
    /// A Markdown import.
    Import,
}

impl From<MemoryOrigin> for MemoryOriginDto {
    fn from(origin: MemoryOrigin) -> Self {
        match origin {
            MemoryOrigin::Person => Self::Person,
            MemoryOrigin::Agent => Self::Agent,
            MemoryOrigin::File => Self::File,
            MemoryOrigin::Import => Self::Import,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum MemoryScopeDto {
    Global,
    Project,
    Board,
}

impl From<MemoryScope> for MemoryScopeDto {
    fn from(scope: MemoryScope) -> Self {
        match scope {
            MemoryScope::Global => Self::Global,
            MemoryScope::Project(_) => Self::Project,
            MemoryScope::Board { .. } => Self::Board,
        }
    }
}

/// A memory entry; timestamps are Unix milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryDto {
    pub id: Uuid,
    pub scope: MemoryScopeDto,
    pub project_id: Option<Uuid>,
    pub project_key: Option<String>,
    pub board_id: Option<Uuid>,
    pub kind: MemoryKindDto,
    pub state: MemoryStateDto,
    pub title: String,
    /// Markdown.
    pub body: String,
    pub tags: Vec<String>,
    /// Goes into every run prompt of its scope.
    pub always: bool,
    pub origin: MemoryOriginDto,
    /// `run:<id>`, `session:<id>` or `claude-code:<key or none>` for entries an agent wrote.
    pub proposed_by: Option<String>,
    /// The file of a sync source the entry comes from, relative to the source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_path: Option<String>,
    pub valid_from: Option<i64>,
    pub valid_until: Option<i64>,
    pub decided_at: Option<i64>,
    /// Markdown: why the entry holds; at most 4 KiB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Markdown: when and how to apply it; at most 4 KiB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub how_to_apply: Option<String>,
    /// One line for the compact index.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// When the entry is to be looked at again; once past it is stale and leaves the index.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_at: Option<i64>,
    /// `run:<id>`, `session:<id>` or `claude-session:<id>`; an import takes it as given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_ref: Option<String>,
    pub decision_note: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub version: i64,
}

impl From<MemoryView> for MemoryDto {
    fn from(view: MemoryView) -> Self {
        let record = view.entry.record();
        Self {
            id: record.id.as_uuid(),
            scope: record.scope.into(),
            project_id: record.scope.project().map(|id| id.as_uuid()),
            project_key: view.project_key,
            board_id: record.scope.board().map(|id| id.as_uuid()),
            kind: record.kind.into(),
            state: record.state.into(),
            title: record.title.clone(),
            body: record.body.clone(),
            tags: record.tags.clone(),
            always: record.always,
            origin: record.origin.into(),
            proposed_by: record.proposed_by.clone(),
            source_path: record.source.as_ref().map(|source| source.path.clone()),
            valid_from: record.validity.from.map(Timestamp::as_millis),
            valid_until: record.validity.until.map(Timestamp::as_millis),
            decided_at: record.decided_at.map(Timestamp::as_millis),
            decision_note: record.decision_note.clone(),
            why: record.details.why.clone(),
            how_to_apply: record.details.how_to_apply.clone(),
            description: record.details.description.clone(),
            review_at: record.details.review_at.map(Timestamp::as_millis),
            origin_ref: record.details.origin_ref.as_ref().map(ToString::to_string),
            created_at: record.created_at.as_millis(),
            updated_at: record.updated_at.as_millis(),
            version: record.version.value(),
        }
    }
}

/// An entry in a list: the start of its body instead of all of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemorySummaryDto {
    pub id: Uuid,
    pub scope: MemoryScopeDto,
    pub project_id: Option<Uuid>,
    pub project_key: Option<String>,
    pub board_id: Option<Uuid>,
    pub kind: MemoryKindDto,
    pub state: MemoryStateDto,
    pub title: String,
    /// The first 300 characters of the body.
    pub excerpt: String,
    /// Front matter description or first text line, at most 200 characters.
    pub summary: String,
    pub tags: Vec<String>,
    pub always: bool,
    pub origin: MemoryOriginDto,
    pub proposed_by: Option<String>,
    /// The file of a sync source the entry comes from, relative to the source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_path: Option<String>,
    pub valid_from: Option<i64>,
    pub valid_until: Option<i64>,
    /// Text around a search hit; each match runs from U+0002 to U+0003.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
    pub updated_at: i64,
    pub version: i64,
}

impl From<MemorySummary> for MemorySummaryDto {
    fn from(summary: MemorySummary) -> Self {
        Self {
            id: summary.id.as_uuid(),
            scope: summary.scope.into(),
            project_id: summary.scope.project().map(|id| id.as_uuid()),
            project_key: summary.project_key,
            board_id: summary.scope.board().map(|id| id.as_uuid()),
            kind: summary.kind.into(),
            state: summary.state.into(),
            title: summary.title,
            excerpt: summary.excerpt,
            summary: summary.summary,
            tags: summary.tags,
            always: summary.always,
            origin: summary.origin.into(),
            proposed_by: summary.proposed_by,
            source_path: summary.source_path,
            valid_from: summary.validity.from.map(Timestamp::as_millis),
            valid_until: summary.validity.until.map(Timestamp::as_millis),
            snippet: summary.snippet,
            updated_at: summary.updated_at.as_millis(),
            version: summary.version.value(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MemoryList {
    pub items: Vec<MemorySummaryDto>,
    /// Whether another page follows.
    pub more: bool,
    /// Pass as `before` for the next page; none on the last page.
    pub next: Option<String>,
}

impl From<MemoryPage> for MemoryList {
    fn from(page: MemoryPage) -> Self {
        Self {
            items: page.items.into_iter().map(MemorySummaryDto::from).collect(),
            more: page.next.is_some(),
            next: page.next.map(MemoryCursor::encode),
        }
    }
}

/// The entries of one area: General, or a project with its boards.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryAreaCount {
    /// Key of the project; none for General.
    pub project_key: Option<String>,
    pub count: u64,
}

impl From<AreaCount> for MemoryAreaCount {
    fn from(area: AreaCount) -> Self {
        Self {
            project_key: area.project_key,
            count: area.count,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MemoryCounts {
    /// General first, then the projects by key; areas without entries are left out.
    pub items: Vec<MemoryAreaCount>,
}

/// An entry in the graph: no text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryGraphNode {
    pub id: Uuid,
    pub title: String,
    pub kind: MemoryKindDto,
    pub scope: MemoryScopeDto,
    /// Key of the project; none for General.
    pub project_key: Option<String>,
    pub state: MemoryStateDto,
    pub always: bool,
    pub tags: Vec<String>,
}

impl From<GraphNode> for MemoryGraphNode {
    fn from(node: GraphNode) -> Self {
        Self {
            id: node.id.as_uuid(),
            title: node.title,
            kind: node.kind.into(),
            scope: node.scope.into(),
            project_key: node.project_key,
            state: node.state.into(),
            always: node.always,
            tags: node.tags,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum MemoryEdgeKindDto {
    /// A wiki link or a link to a Markdown file.
    Link,
    /// The id of the other entry in the text.
    Mention,
}

/// The text of entry `from` refers to entry `to`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryGraphEdge {
    pub from: Uuid,
    pub to: Uuid,
    pub kind: MemoryEdgeKindDto,
}

impl From<MemoryEdge> for MemoryGraphEdge {
    fn from(edge: MemoryEdge) -> Self {
        Self {
            from: edge.from.as_uuid(),
            to: edge.to.as_uuid(),
            kind: match edge.kind {
                MemoryEdgeKind::Link => MemoryEdgeKindDto::Link,
                MemoryEdgeKind::Mention => MemoryEdgeKindDto::Mention,
            },
        }
    }
}

/// A code link of a node: the entry points at a file or symbol of a repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryGraphCodeLink {
    /// Id of the entry.
    pub entry: Uuid,
    /// Name of the repository.
    pub repository: String,
    pub kind: MemoryCodeLinkKindDto,
    /// Path of the file in the repository.
    pub path: String,
    /// Qualified name of the symbol; none for a file.
    pub symbol: Option<String>,
    /// The target is gone from the code map.
    pub missing: bool,
    /// When an index run last found the target changed.
    pub changed_at: Option<i64>,
}

impl From<GraphCodeLink> for MemoryGraphCodeLink {
    fn from(link: GraphCodeLink) -> Self {
        Self {
            entry: link.entry.as_uuid(),
            repository: link.repository,
            kind: match link.kind {
                MemoryLinkKind::Symbol => MemoryCodeLinkKindDto::Symbol,
                MemoryLinkKind::File | MemoryLinkKind::Supersedes => MemoryCodeLinkKindDto::File,
            },
            path: link.path,
            symbol: link.symbol,
            missing: link.missing,
            changed_at: link.changed_at.map(Timestamp::as_millis),
        }
    }
}

/// The entries and the references between them, derived from their text.
#[allow(
    clippy::struct_excessive_bools,
    reason = "one flag per cap the graph may hit"
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MemoryGraphDto {
    /// At most 500, newest change first.
    pub nodes: Vec<MemoryGraphNode>,
    /// At most one per pair of entries, between the nodes only.
    pub edges: Vec<MemoryGraphEdge>,
    /// Links that name no entry the reader may see.
    pub unresolved: u64,
    /// More entries matched than the nodes hold.
    pub truncated: bool,
    /// References or edges were left out by a cap.
    pub edges_truncated: bool,
    /// More entries are visible than the lookup of link targets holds.
    pub lookup_truncated: bool,
    /// At most 1000 code links of the nodes, by entry.
    pub code: Vec<MemoryGraphCodeLink>,
    /// More code links exist than `code` holds.
    pub code_truncated: bool,
}

impl From<MemoryGraph> for MemoryGraphDto {
    fn from(graph: MemoryGraph) -> Self {
        Self {
            nodes: graph.nodes.into_iter().map(MemoryGraphNode::from).collect(),
            edges: graph.edges.into_iter().map(MemoryGraphEdge::from).collect(),
            unresolved: graph.unresolved,
            truncated: graph.truncated,
            edges_truncated: graph.edges_truncated,
            lookup_truncated: graph.lookup_truncated,
            code_truncated: graph.code.more,
            code: graph
                .code
                .items
                .into_iter()
                .map(MemoryGraphCodeLink::from)
                .collect(),
        }
    }
}

/// A new entry; one of an agent or a Claude Code session is active at once, `always` included.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateMemory {
    /// Global when left out.
    #[schema(value_type = Option<MemoryScopeDto>)]
    pub scope: Option<String>,
    /// Project id or key, for project scopes.
    pub project: Option<String>,
    /// Board id, for board scopes.
    pub board: Option<String>,
    #[schema(value_type = MemoryKindDto)]
    pub kind: String,
    /// One line, at most 200 characters.
    pub title: String,
    /// Markdown, at most 256 KiB.
    pub body: String,
    /// At most 20 tags of a-z, 0-9 and - _ . : /.
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub always: bool,
    pub valid_from: Option<i64>,
    pub valid_until: Option<i64>,
    /// Markdown, at most 4 KiB: why the entry holds.
    pub why: Option<String>,
    /// Markdown, at most 4 KiB: when and how to apply it.
    pub how_to_apply: Option<String>,
    /// One line, at most 300 characters, for the compact index.
    pub description: Option<String>,
}

/// Validity to replace; both ends are set together.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ValidityDto {
    pub from: Option<i64>,
    pub until: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateMemory {
    /// Replaces the scope together with `project` and `board`.
    #[schema(value_type = Option<MemoryScopeDto>)]
    pub scope: Option<String>,
    pub project: Option<String>,
    pub board: Option<String>,
    #[schema(value_type = Option<MemoryKindDto>)]
    pub kind: Option<String>,
    pub title: Option<String>,
    pub body: Option<String>,
    pub tags: Option<Vec<String>>,
    pub always: Option<bool>,
    pub validity: Option<ValidityDto>,
    /// Replaces the why; left out or null keeps it, blank clears it.
    pub why: Option<String>,
    /// Replaces the how to apply; left out or null keeps it, blank clears it.
    pub how_to_apply: Option<String>,
    /// Replaces the description; left out or null keeps it, blank clears it.
    pub description: Option<String>,
    /// Version the change is based on.
    pub version: i64,
}

/// A decision on a proposal left from before agents wrote at once.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DecideMemory {
    /// Why, at most 1000 characters.
    pub note: Option<String>,
    pub version: i64,
}

/// A state change without further input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MemoryVersion {
    pub version: i64,
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub(crate) struct MemoryListQuery {
    /// Words every hit contains, at most 20.
    q: Option<String>,
    #[param(value_type = Option<MemoryKindDto>)]
    kind: Option<String>,
    #[param(value_type = Option<MemoryStateDto>)]
    state: Option<String>,
    #[param(value_type = Option<MemoryOriginDto>)]
    origin: Option<String>,
    tag: Option<String>,
    always: Option<bool>,
    /// `global`, `project` with `project` or `board` with `board`.
    #[param(value_type = Option<MemoryScopeDto>)]
    scope: Option<String>,
    /// Entries of this project id or key, its boards included; not together with `board`.
    project: Option<String>,
    /// Entries of this board id; not together with `project`.
    board: Option<String>,
    /// 1 to 500, 100 when left out.
    limit: Option<u32>,
    /// The `next` of the page before.
    before: Option<String>,
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct MemoryCountsQuery {
    /// Active when left out.
    #[param(value_type = Option<MemoryStateDto>)]
    state: Option<String>,
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct MemoryGraphQuery {
    /// Active and proposed when left out.
    #[param(value_type = Option<MemoryStateDto>)]
    state: Option<String>,
    #[param(value_type = Option<MemoryKindDto>)]
    kind: Option<String>,
    tag: Option<String>,
    /// `global`, `project` with `project` or `board` with `board`.
    #[param(value_type = Option<MemoryScopeDto>)]
    scope: Option<String>,
    /// Entries of this project id or key, its boards included; not together with `board`.
    project: Option<String>,
    /// Entries of this board id; not together with `project`.
    board: Option<String>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Path)]
pub(crate) struct MemoryPath {
    /// Id of the entry.
    pub(crate) id: String,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct DeleteMemoryQuery {
    /// Version the deletion is based on.
    version: i64,
}

fn header_value<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

/// Whether the run a header names is a running work or merge run; only those may write.
async fn writing_run(state: &ApiState, text: &str) -> Result<bool, AppError> {
    let Ok(id) = text.trim().parse::<Id<Run>>() else {
        return Ok(false);
    };
    match state.runs.get(id).await {
        // the bridge is a child of the run's Claude: a finished run cannot ask
        Ok(run) => Ok(run.status().is_active()
            && run
                .dispatch()
                .is_some_and(|dispatch| matches!(dispatch.kind, RunKind::Work | RunKind::Merge))),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// The agent the headers name; a run writes only if the daemon knows it as a work or merge run.
pub(crate) async fn agent(state: &ApiState, headers: &HeaderMap) -> Result<MemoryActor, AppError> {
    let run = header_value(headers, RUN_HEADER);
    if let Some(run) = run.filter(|run| !run.trim().is_empty())
        && !writing_run(state, run).await?
    {
        return Ok(MemoryActor::Agent { writer: None });
    }
    Ok(MemoryActor::Agent {
        writer: memory_writer(run, header_value(headers, SESSION_HEADER)),
    })
}

/// The key of the project a work or merge run belongs to, from the ticket it works on.
pub(crate) async fn run_project_key(
    state: &ApiState,
    headers: &HeaderMap,
) -> Result<Option<String>, AppError> {
    let Some(run) =
        header_value(headers, RUN_HEADER).and_then(|text| text.trim().parse::<Id<Run>>().ok())
    else {
        return Ok(None);
    };
    let run = match state.runs.get(run).await {
        Ok(run) => run,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    // subject keys read ARC-0001 or ARC-Q0007: the project key is what comes before the last dash
    Ok(run
        .dispatch()
        .and_then(|dispatch| dispatch.subject_key.as_deref())
        .and_then(|key| key.rsplit_once('-'))
        .map(|(project, _)| project.to_owned())
        .filter(|project| !project.is_empty()))
}

/// Whether the headers name an interactive Claude Code session: the client, no run or session.
fn claude_code_session(headers: &HeaderMap) -> bool {
    !headers.contains_key(RUN_HEADER)
        && !headers.contains_key(SESSION_HEADER)
        && header_value(headers, CLIENT_HEADER)
            .is_some_and(|client| client.trim().eq_ignore_ascii_case(CLAUDE_CODE_CLIENT))
}

/// Whether `actor`, as the headers name it, may write entries.
pub(crate) fn may_write(actor: &MemoryActor, headers: &HeaderMap) -> bool {
    matches!(actor, MemoryActor::Agent { writer: Some(_) }) || claude_code_session(headers)
}

/// The agent as `agent` names it; a Claude Code session is named by the project of its folder.
pub(crate) async fn writing_agent(
    state: &ApiState,
    headers: &HeaderMap,
) -> Result<MemoryActor, AppError> {
    let actor = agent(state, headers).await?;
    if !claude_code_session(headers) {
        return Ok(actor);
    }
    let project = match header_value(headers, CWD_HEADER).and_then(folder_of_header) {
        Some(folder) => {
            state
                .boards
                .project_key_at(state.runners.local().id(), &folder)
                .await?
        }
        None => None,
    };
    Ok(MemoryActor::Agent {
        writer: Some(claude_code_writer(project.as_deref())),
    })
}

/// The person, or the agent the headers name.
pub(crate) async fn actor(
    state: &ApiState,
    context: AgentContext,
    headers: &HeaderMap,
) -> Result<MemoryActor, AppError> {
    if context.is_agent() {
        agent(state, headers).await
    } else {
        Ok(MemoryActor::Person)
    }
}

/// Like `actor`, for a request that writes an entry.
async fn writing_actor(
    state: &ApiState,
    context: AgentContext,
    headers: &HeaderMap,
) -> Result<MemoryActor, AppError> {
    if context.is_agent() {
        writing_agent(state, headers).await
    } else {
        Ok(MemoryActor::Person)
    }
}

fn parse_kind(text: Option<&str>) -> Result<Option<MemoryKind>, AppError> {
    text.map(|text| MemoryKind::parse(text).map_err(|error| memory_invalid(&error)))
        .transpose()
}

async fn scope_filter(state: &ApiState, query: &MemoryListQuery) -> Result<ScopeFilter, AppError> {
    scope_filter_of(
        state,
        query.scope.as_deref(),
        query.project.as_deref(),
        query.board.as_deref(),
    )
    .await
}

/// The scope filter of `scope`, `project` and `board` as a list or an export names them.
pub(crate) async fn scope_filter_of(
    state: &ApiState,
    scope: Option<&str>,
    project: Option<&str>,
    board: Option<&str>,
) -> Result<ScopeFilter, AppError> {
    match (scope, project, board) {
        (_, Some(_), Some(_)) => Err(scope_refused(
            "board",
            "filter by a project or by a board, not both",
        )),
        (None | Some("board"), None, Some(board)) => {
            Ok(ScopeFilter::Board(state.memory.board(board).await?.1))
        }
        (None | Some("project"), Some(project), None) => {
            Ok(ScopeFilter::Project(state.memory.project(project).await?))
        }
        (None, None, None) => Ok(ScopeFilter::Any),
        (Some("global"), None, None) => Ok(ScopeFilter::Global),
        (Some("global"), _, _) => Err(scope_refused(
            "scope",
            "the global scope names no project or board",
        )),
        (Some("project"), _, _) => Err(scope_refused(
            "project",
            "a project filter needs the project",
        )),
        (Some("board"), _, _) => Err(scope_refused("board", "a board filter needs the board")),
        (Some(other), _, _) => Err(memory_invalid(&MemoryError::InvalidScope(other.to_owned()))),
    }
}

async fn filter(state: &ApiState, query: &MemoryListQuery) -> Result<MemoryFilter, AppError> {
    let scope = scope_filter(state, query).await?;
    Ok(MemoryFilter {
        query: MemoryQuery::parse(query.q.as_deref().unwrap_or_default())
            .map_err(|error| memory_invalid(&error))?,
        kind: parse_kind(query.kind.as_deref())?,
        kind_not: None,
        state: query
            .state
            .as_deref()
            .map(|text| MemoryState::parse(text).map_err(|error| memory_invalid(&error)))
            .transpose()?,
        origin: query
            .origin
            .as_deref()
            .map(|text| MemoryOrigin::parse(text).map_err(|error| memory_invalid(&error)))
            .transpose()?,
        tag: match query.tag.as_deref() {
            Some(tag) => memory_tags(&[tag])
                .map_err(|error| tag_filter_invalid(&error))?
                .pop(),
            None => None,
        },
        always: query.always,
        scope,
        in_force_at: None,
        limit: query.limit.unwrap_or(MEMORY_PAGE_DEFAULT),
        before: query
            .before
            .as_deref()
            .map(MemoryCursor::parse)
            .transpose()?,
    })
}

#[utoipa::path(
    get,
    path = "/memory",
    tag = "memory",
    params(MemoryListQuery),
    responses(
        (status = 200, description = "Best hits first for a search, else the newest change first; agents see only entries in force", body = MemoryList),
        (status = 401, body = Problem),
        (status = 422, description = "Bad search, filter or scope", body = Problem),
    )
)]
pub(crate) async fn list_memory(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiQuery(query): ApiQuery<MemoryListQuery>,
) -> Result<Json<MemoryList>, ApiError> {
    let filter = filter(&state, &query).await?;
    let page = state
        .memory
        .list(&actor(&state, context, &headers).await?, &filter)
        .await?;
    Ok(Json(page.into()))
}

#[utoipa::path(
    get,
    path = "/memory/counts",
    tag = "memory",
    params(MemoryCountsQuery),
    responses(
        (status = 200, description = "The entries a list shows, counted per area; agents see only entries in force", body = MemoryCounts),
        (status = 401, body = Problem),
        (status = 422, description = "Bad state", body = Problem),
    )
)]
pub(crate) async fn count_memory(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiQuery(query): ApiQuery<MemoryCountsQuery>,
) -> Result<Json<MemoryCounts>, ApiError> {
    let wanted = query
        .state
        .as_deref()
        .map_or(Ok(MemoryState::Active), |text| {
            MemoryState::parse(text).map_err(|error| memory_invalid(&error))
        })?;
    let areas = state
        .memory
        .counts(&actor(&state, context, &headers).await?, wanted)
        .await?;
    Ok(Json(MemoryCounts {
        items: areas.into_iter().map(MemoryAreaCount::from).collect(),
    }))
}

#[utoipa::path(
    get,
    path = "/memory/graph",
    tag = "memory",
    params(MemoryGraphQuery),
    responses(
        (status = 200, description = "The newest entries and the references between them; agents see only entries in force", body = MemoryGraphDto),
        (status = 401, body = Problem),
        (status = 422, description = "Bad filter or scope", body = Problem),
    )
)]
pub(crate) async fn memory_graph(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiQuery(query): ApiQuery<MemoryGraphQuery>,
) -> Result<Json<MemoryGraphDto>, ApiError> {
    let states = match query.state.as_deref() {
        Some(text) => vec![MemoryState::parse(text).map_err(|error| memory_invalid(&error))?],
        None => vec![MemoryState::Active, MemoryState::Proposed],
    };
    let filter = GraphFilter {
        kind: parse_kind(query.kind.as_deref())?,
        kind_not: None,
        states,
        tag: match query.tag.as_deref() {
            Some(tag) => memory_tags(&[tag])
                .map_err(|error| tag_filter_invalid(&error))?
                .pop(),
            None => None,
        },
        scope: scope_filter_of(
            &state,
            query.scope.as_deref(),
            query.project.as_deref(),
            query.board.as_deref(),
        )
        .await?,
        in_force_at: None,
    };
    let graph = state
        .memory
        .graph(&actor(&state, context, &headers).await?, &filter)
        .await?;
    Ok(Json(graph.into()))
}

#[utoipa::path(
    post,
    path = "/memory",
    tag = "memory",
    request_body = CreateMemory,
    responses(
        (status = 201, body = MemoryDto,
            headers(("Location" = String, description = "URL of the entry"))),
        (status = 401, body = Problem),
        (status = 403, description = "`memory-writer-unknown`: an agent names no run, session or Claude Code client", body = Problem),
        (status = 409, description = "`memory-write-limit`: the run, session or Claude Code project wrote too much in the last day", body = Problem),
        (status = 422, description = "Bad field or scope, or `memory-secret`: the title, body, why, how to apply, description or tags seem to hold a key, token, private key or password", body = Problem),
    )
)]
pub(crate) async fn create_memory(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiJson(input): ApiJson<CreateMemory>,
) -> Result<(StatusCode, HeaderMap, Json<MemoryDto>), ApiError> {
    let input = MemoryInput {
        scope: ScopeInput {
            scope: input.scope.unwrap_or_else(|| String::from("global")),
            project: input.project,
            board: input.board,
        },
        kind: input.kind,
        title: input.title,
        body: input.body,
        tags: input.tags,
        always: input.always,
        valid_from: input.valid_from,
        valid_until: input.valid_until,
        why: input.why,
        how_to_apply: input.how_to_apply,
        description: input.description,
    };
    let view = state
        .memory
        .create(&writing_actor(&state, context, &headers).await?, &input)
        .await?;
    let dto = MemoryDto::from(view);
    let mut response = HeaderMap::new();
    if let Ok(value) = HeaderValue::from_str(&format!("{API_PREFIX}/memory/{}", dto.id)) {
        response.insert(header::LOCATION, value);
    }
    Ok((StatusCode::CREATED, response, Json(dto)))
}

#[utoipa::path(
    get,
    path = "/memory/{id}",
    tag = "memory",
    params(MemoryPath),
    responses(
        (status = 200, body = MemoryDto),
        (status = 401, body = Problem),
        (status = 404, description = "No such entry, or one an agent may not read", body = Problem),
    )
)]
pub(crate) async fn get_memory(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiPath(path): ApiPath<MemoryPath>,
) -> Result<Json<MemoryDto>, ApiError> {
    let view = state
        .memory
        .get(&actor(&state, context, &headers).await?, &path.id)
        .await?;
    Ok(Json(view.into()))
}

#[utoipa::path(
    patch,
    path = "/memory/{id}",
    tag = "memory",
    params(MemoryPath),
    request_body = UpdateMemory,
    responses(
        (status = 200, body = MemoryDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Stale version, or `memory-state-conflict` for a rejected entry", body = Problem),
        (status = 422, description = "Bad field or scope, or `memory-secret`: the title, body, why, how to apply, description or tags seem to hold a key, token, private key or password", body = Problem),
    )
)]
pub(crate) async fn update_memory(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiPath(path): ApiPath<MemoryPath>,
    ApiJson(input): ApiJson<UpdateMemory>,
) -> Result<Json<MemoryDto>, ApiError> {
    let scope = match (&input.scope, &input.project, &input.board) {
        (None, None, None) => None,
        (scope, project, board) => Some(ScopeInput {
            scope: scope.clone().unwrap_or_else(|| {
                String::from(match (project, board) {
                    (_, Some(_)) => "board",
                    (Some(_), None) => "project",
                    (None, None) => "global",
                })
            }),
            project: project.clone(),
            board: board.clone(),
        }),
    };
    let changes = MemoryPatch {
        scope,
        kind: input.kind,
        title: input.title,
        body: input.body,
        tags: input.tags,
        always: input.always,
        validity: input
            .validity
            .map(|validity| (validity.from, validity.until)),
        why: input.why,
        how_to_apply: input.how_to_apply,
        description: input.description,
    };
    let view = state
        .memory
        .update(
            &actor(&state, context, &headers).await?,
            &path.id,
            &changes,
            AppError::client_version(input.version)?,
        )
        .await?;
    Ok(Json(view.into()))
}

#[utoipa::path(
    delete,
    path = "/memory/{id}",
    tag = "memory",
    params(MemoryPath, DeleteMemoryQuery),
    responses(
        (status = 204, description = "Deleted"),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Stale version", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn delete_memory(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiPath(path): ApiPath<MemoryPath>,
    ApiQuery(query): ApiQuery<DeleteMemoryQuery>,
) -> Result<StatusCode, ApiError> {
    state
        .memory
        .delete(
            &actor(&state, context, &headers).await?,
            &path.id,
            AppError::client_version(query.version)?,
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = "/memory/{id}/confirm",
    tag = "memory",
    params(MemoryPath),
    request_body = DecideMemory,
    responses(
        (status = 200, description = "The entry is active", body = MemoryDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Stale version, or `memory-state-conflict` when it is no proposal", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn confirm_memory(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiPath(path): ApiPath<MemoryPath>,
    ApiJson(input): ApiJson<DecideMemory>,
) -> Result<Json<MemoryDto>, ApiError> {
    let view = state
        .memory
        .confirm(
            &actor(&state, context, &headers).await?,
            &path.id,
            input.note.as_deref(),
            AppError::client_version(input.version)?,
        )
        .await?;
    Ok(Json(view.into()))
}

#[utoipa::path(
    post,
    path = "/memory/{id}/reject",
    tag = "memory",
    params(MemoryPath),
    request_body = DecideMemory,
    responses(
        (status = 200, description = "The entry is rejected", body = MemoryDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Stale version, or `memory-state-conflict` when it is no proposal", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn reject_memory(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiPath(path): ApiPath<MemoryPath>,
    ApiJson(input): ApiJson<DecideMemory>,
) -> Result<Json<MemoryDto>, ApiError> {
    let view = state
        .memory
        .reject(
            &actor(&state, context, &headers).await?,
            &path.id,
            input.note.as_deref(),
            AppError::client_version(input.version)?,
        )
        .await?;
    Ok(Json(view.into()))
}

#[utoipa::path(
    post,
    path = "/memory/{id}/archive",
    tag = "memory",
    params(MemoryPath),
    request_body = MemoryVersion,
    responses(
        (status = 200, description = "The entry is archived", body = MemoryDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Stale version, or `memory-state-conflict` when it is not active", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn archive_memory(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiPath(path): ApiPath<MemoryPath>,
    ApiJson(input): ApiJson<MemoryVersion>,
) -> Result<Json<MemoryDto>, ApiError> {
    let view = state
        .memory
        .archive(
            &actor(&state, context, &headers).await?,
            &path.id,
            AppError::client_version(input.version)?,
        )
        .await?;
    Ok(Json(view.into()))
}

#[utoipa::path(
    post,
    path = "/memory/{id}/restore",
    tag = "memory",
    params(MemoryPath),
    request_body = MemoryVersion,
    responses(
        (status = 200, description = "The entry is active again", body = MemoryDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person`: the request says it comes from a run or session of an agent", body = Problem),
        (status = 404, body = Problem),
        (status = 409, description = "Stale version, or `memory-state-conflict` when it is not archived", body = Problem),
        (status = 422, body = Problem),
    )
)]
pub(crate) async fn restore_memory(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    headers: HeaderMap,
    ApiPath(path): ApiPath<MemoryPath>,
    ApiJson(input): ApiJson<MemoryVersion>,
) -> Result<Json<MemoryDto>, ApiError> {
    let view = state
        .memory
        .restore(
            &actor(&state, context, &headers).await?,
            &path.id,
            AppError::client_version(input.version)?,
        )
        .await?;
    Ok(Json(view.into()))
}
