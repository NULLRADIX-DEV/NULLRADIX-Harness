//! Global search over tickets, questions and notes with their comments.

use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::{
    Board, Id, Project, SearchError, SearchFilter, SearchRequest, SearchResults,
};

use crate::boards::BoardRepository;
use crate::projects::ProjectRepository;
use crate::{AppError, FieldProblem};

#[async_trait]
pub trait SearchRepository: Send + Sync {
    /// The hits of every kind the filter reads, best first inside a kind; reads only.
    async fn search(&self, filter: &SearchFilter) -> Result<SearchResults, AppError>;
}

/// A search as the request names it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SearchInput<'a> {
    pub request: SearchRequest<'a>,
    pub project: Option<Id<Project>>,
    pub board: Option<Id<Board>>,
}

pub struct SearchService {
    repository: Arc<dyn SearchRepository>,
    projects: Arc<dyn ProjectRepository>,
    boards: Arc<dyn BoardRepository>,
}

impl std::fmt::Debug for SearchService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SearchService").finish_non_exhaustive()
    }
}

fn field(code: &'static str, name: &str, message: String) -> AppError {
    AppError::invalid(code, message.clone()).with_fields(vec![FieldProblem {
        field: name.to_owned(),
        message,
    }])
}

#[must_use]
pub fn search_invalid(error: &SearchError) -> AppError {
    let message = error.to_string();
    match error {
        SearchError::QueryEmpty => field("search-query-empty", "q", message),
        SearchError::Query(_) => field("search-query-invalid", "q", message),
        SearchError::InvalidKind(_) => field("search-kind-invalid", "kinds", message),
        SearchError::InvalidStatus(_) => field("search-status-invalid", "status", message),
        SearchError::TooManyLabels | SearchError::Label(_) => {
            field("search-label-invalid", "label", message)
        }
        SearchError::FromNegative => field("search-time-invalid", "from", message),
        SearchError::ToNegative | SearchError::RangeReversed => {
            field("search-time-invalid", "to", message)
        }
        SearchError::InvalidLimit(_) => field("search-limit-invalid", "limit", message),
    }
}

fn scope_invalid(name: &str, message: String) -> AppError {
    field("search-scope-invalid", name, message)
}

impl SearchService {
    #[must_use]
    pub fn new(
        repository: Arc<dyn SearchRepository>,
        projects: Arc<dyn ProjectRepository>,
        boards: Arc<dyn BoardRepository>,
    ) -> Self {
        Self {
            repository,
            projects,
            boards,
        }
    }

    pub async fn search(&self, input: &SearchInput<'_>) -> Result<SearchResults, AppError> {
        let mut filter = SearchFilter::parse(&input.request).map_err(|e| search_invalid(&e))?;
        if let Some(project) = input.project
            && self.projects.get(project).await?.is_none()
        {
            return Err(scope_invalid(
                "projectId",
                format!("there is no project {project}"),
            ));
        }
        if let Some(board) = input.board {
            let summary =
                self.boards.get(board).await?.ok_or_else(|| {
                    scope_invalid("boardId", format!("there is no board {board}"))
                })?;
            if input
                .project
                .is_some_and(|project| project != summary.board.project())
            {
                return Err(scope_invalid(
                    "boardId",
                    String::from("the board belongs to another project"),
                ));
            }
        }
        filter.project = input.project;
        filter.board = input.board;
        if filter.kinds_in_play().is_empty() {
            return Ok(SearchResults::default());
        }
        self.repository.search(&filter).await
    }
}

#[cfg(test)]
mod tests {
    use nullradix_domain::{RuleError, SearchQueryError};

    use super::*;

    fn problem(error: &SearchError) -> (String, String) {
        let error = search_invalid(error);
        let fields = error.fields();
        (error.code().to_owned(), fields[0].field.clone())
    }

    #[test]
    fn every_refusal_names_its_code_and_field() {
        let cases = [
            (SearchError::QueryEmpty, "search-query-empty", "q"),
            (
                SearchError::Query(SearchQueryError::TooLong),
                "search-query-invalid",
                "q",
            ),
            (
                SearchError::Query(SearchQueryError::Control),
                "search-query-invalid",
                "q",
            ),
            (
                SearchError::InvalidKind(String::from("x")),
                "search-kind-invalid",
                "kinds",
            ),
            (
                SearchError::InvalidStatus(String::from("x")),
                "search-status-invalid",
                "status",
            ),
            (SearchError::TooManyLabels, "search-label-invalid", "label"),
            (
                SearchError::Label(RuleError::LabelTooLong {
                    label: String::new(),
                    length: 101,
                }),
                "search-label-invalid",
                "label",
            ),
            (SearchError::FromNegative, "search-time-invalid", "from"),
            (SearchError::ToNegative, "search-time-invalid", "to"),
            (SearchError::RangeReversed, "search-time-invalid", "to"),
            (
                SearchError::InvalidLimit(0),
                "search-limit-invalid",
                "limit",
            ),
        ];
        for (error, code, name) in cases {
            assert_eq!(problem(&error), (code.to_owned(), name.to_owned()));
        }
    }
}
