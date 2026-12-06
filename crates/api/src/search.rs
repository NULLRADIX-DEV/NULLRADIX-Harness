//! Global search over tickets, questions and notes.

use axum::Json;
use axum::extract::State;
use nullradix_app::search::SearchInput;
use nullradix_domain::{
    Id, SearchField, SearchHit, SearchKind, SearchRequest, SearchResults, SearchStatus,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{ApiError, ApiQuery, ApiState, Problem};

/// What a search finds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum SearchKindDto {
    Ticket,
    Question,
    Note,
}

impl From<SearchKind> for SearchKindDto {
    fn from(kind: SearchKind) -> Self {
        match kind {
            SearchKind::Ticket => Self::Ticket,
            SearchKind::Question => Self::Question,
            SearchKind::Note => Self::Note,
        }
    }
}

/// The text a hit was found in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum SearchFieldDto {
    Title,
    Description,
    Acceptance,
    Plan,
    Handbook,
    DecisionText,
    DecisionReason,
    Body,
    /// A comment of the ticket or question; `commentId` names it.
    Comment,
}

impl From<SearchField> for SearchFieldDto {
    fn from(field: SearchField) -> Self {
        match field {
            SearchField::Title => Self::Title,
            SearchField::Description => Self::Description,
            SearchField::Acceptance => Self::Acceptance,
            SearchField::Plan => Self::Plan,
            SearchField::Handbook => Self::Handbook,
            SearchField::DecisionText => Self::DecisionText,
            SearchField::DecisionReason => Self::DecisionReason,
            SearchField::Body => Self::Body,
            SearchField::Comment => Self::Comment,
        }
    }
}

/// The status of a ticket, the state of a question or the state of a note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum SearchStatusDto {
    Backlog,
    InPlanning,
    Planned,
    InProgress,
    Blocked,
    Done,
    NotNeeded,
    /// A question or a note not decided yet.
    Open,
    Promoted,
    Dropped,
    Answered,
    Discarded,
}

impl From<SearchStatus> for SearchStatusDto {
    fn from(status: SearchStatus) -> Self {
        match status {
            SearchStatus::Backlog => Self::Backlog,
            SearchStatus::InPlanning => Self::InPlanning,
            SearchStatus::Planned => Self::Planned,
            SearchStatus::InProgress => Self::InProgress,
            SearchStatus::Blocked => Self::Blocked,
            SearchStatus::Done => Self::Done,
            SearchStatus::NotNeeded => Self::NotNeeded,
            SearchStatus::Open => Self::Open,
            SearchStatus::Promoted => Self::Promoted,
            SearchStatus::Dropped => Self::Dropped,
            SearchStatus::Answered => Self::Answered,
            SearchStatus::Discarded => Self::Discarded,
        }
    }
}

/// One item found, once; timestamps are Unix milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SearchHitDto {
    pub kind: SearchKindDto,
    /// Id of the ticket, question or note.
    pub id: Uuid,
    /// `ARC-0042` or `ARC-Q0007`; null for notes.
    pub key: Option<String>,
    /// The number of a note; null for tickets and questions.
    pub number: Option<i64>,
    pub title: String,
    pub field: SearchFieldDto,
    /// The comment the hit was found in, when `field` is `comment`.
    pub comment_id: Option<Uuid>,
    /// Text around the first match, matches between U+0002 and U+0003.
    pub snippet: String,
    pub project_id: Uuid,
    pub project_key: String,
    /// Null for questions, which belong to no board.
    pub board_id: Option<Uuid>,
    pub board_name: Option<String>,
    pub status: SearchStatusDto,
    /// Labels of a ticket or note, tags of a question.
    pub labels: Vec<String>,
    /// When the item changed; when the comment was written for a hit in a comment.
    pub at: i64,
}

impl From<SearchHit> for SearchHitDto {
    fn from(hit: SearchHit) -> Self {
        Self {
            kind: hit.kind.into(),
            id: hit.id,
            key: hit.key,
            number: hit.number,
            title: hit.title,
            field: hit.field.into(),
            comment_id: hit.comment_id,
            snippet: hit.snippet,
            project_id: hit.project_id.as_uuid(),
            project_key: hit.project_key,
            board_id: hit.board_id.map(|board| board.as_uuid()),
            board_name: hit.board_name,
            status: hit.status.into(),
            labels: hit.labels,
            at: hit.at.as_millis(),
        }
    }
}

/// The hits ordered by kind, then best first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SearchAnswer {
    pub items: Vec<SearchHitDto>,
    /// The kinds that had more hits than the limit.
    pub more: Vec<SearchKindDto>,
}

impl From<SearchResults> for SearchAnswer {
    fn from(results: SearchResults) -> Self {
        Self {
            items: results.items.into_iter().map(Into::into).collect(),
            more: results.more.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
pub(crate) struct SearchParams {
    /// Words every hit contains, at most 20 and 500 characters; a missing one is a 422.
    #[param(required = true)]
    q: Option<String>,
    /// Comma list of `ticket`, `question` and `note`; all when left out.
    kinds: Option<String>,
    /// Only this project.
    project_id: Option<Uuid>,
    /// Only this board; leaves out questions; must belong to `projectId` when both are given.
    board_id: Option<Uuid>,
    /// Comma list of statuses and states; each kind keeps hits with a listed value of its own.
    status: Option<String>,
    /// Comma list of labels or tags a hit must have all of.
    label: Option<String>,
    /// Unix milliseconds, inclusive start of the time of a hit.
    from: Option<i64>,
    /// Unix milliseconds, exclusive end of the time of a hit.
    to: Option<i64>,
    /// Hits per kind, 1 to 100, 20 when left out.
    limit: Option<i64>,
}

#[utoipa::path(
    get,
    path = "/search",
    tag = "search",
    params(SearchParams),
    responses(
        (status = 200, description = "One hit per item, by kind and then best first; `more` names the kinds with hits left", body = SearchAnswer),
        (status = 401, body = Problem),
        (status = 422, description = "Empty or bad search, filter or scope", body = Problem),
    )
)]
pub(crate) async fn search(
    State(state): State<ApiState>,
    ApiQuery(params): ApiQuery<SearchParams>,
) -> Result<Json<SearchAnswer>, ApiError> {
    let input = SearchInput {
        request: SearchRequest {
            q: params.q.as_deref().unwrap_or_default(),
            kinds: params.kinds.as_deref(),
            status: params.status.as_deref(),
            label: params.label.as_deref(),
            from: params.from,
            to: params.to,
            limit: params.limit,
        },
        project: params.project_id.map(Id::from_uuid),
        board: params.board_id.map(Id::from_uuid),
    };
    Ok(Json(state.search.search(&input).await?.into()))
}
