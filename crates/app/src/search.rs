//! Global search over tickets, questions, notes with their comments, and runs.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::{
    Board, Id, LogBudget, LogCursor, Project, SearchError, SearchFilter, SearchRequest,
    SearchResults,
};

use crate::boards::BoardRepository;
use crate::projects::ProjectRepository;
use crate::search_logs::{LogRun, RunLogReader};
use crate::{AppError, Clock, FieldProblem};

#[async_trait]
pub trait SearchRepository: Send + Sync {
    /// The hits of every kind the filter reads, best first inside a kind; reads only.
    async fn search(&self, filter: &SearchFilter) -> Result<SearchResults, AppError>;

    /// The runs the filter picks, newest first, from the cursor on, at most `limit`; reads only.
    async fn log_runs(
        &self,
        filter: &SearchFilter,
        from: Option<&LogCursor>,
        limit: u32,
    ) -> Result<Vec<LogRun>, AppError>;

    /// The titles of the tickets and questions the keys name; a key without one is left out.
    async fn subject_titles(&self, keys: &[String]) -> Result<HashMap<String, String>, AppError>;
}

/// A search as the request names it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SearchInput<'a> {
    pub request: SearchRequest<'a>,
    pub project: Option<Id<Project>>,
    pub board: Option<Id<Board>>,
}

pub struct SearchService {
    pub(crate) repository: Arc<dyn SearchRepository>,
    projects: Arc<dyn ProjectRepository>,
    boards: Arc<dyn BoardRepository>,
    pub(crate) logs: Arc<dyn RunLogReader>,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) budget: LogBudget,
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
        SearchError::InvalidLimit(_) | SearchError::InvalidLogLimit(_) => {
            field("search-limit-invalid", "limit", message)
        }
        SearchError::InvalidCursor => field("search-cursor-invalid", "before", message),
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
        logs: Arc<dyn RunLogReader>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            repository,
            projects,
            boards,
            logs,
            clock,
            budget: LogBudget::default(),
        }
    }

    /// Gives log searches another budget than the default.
    #[must_use]
    pub fn with_log_budget(mut self, budget: LogBudget) -> Self {
        self.budget = budget;
        self
    }

    /// Refuses a project or board that is missing, or a board of another project.
    pub(crate) async fn check_scope(
        &self,
        project: Option<Id<Project>>,
        board: Option<Id<Board>>,
    ) -> Result<(), AppError> {
        if let Some(project) = project
            && self.projects.get(project).await?.is_none()
        {
            return Err(scope_invalid(
                "projectId",
                format!("there is no project {project}"),
            ));
        }
        if let Some(board) = board {
            let summary =
                self.boards.get(board).await?.ok_or_else(|| {
                    scope_invalid("boardId", format!("there is no board {board}"))
                })?;
            if project.is_some_and(|project| project != summary.board.project()) {
                return Err(scope_invalid(
                    "boardId",
                    String::from("the board belongs to another project"),
                ));
            }
        }
        Ok(())
    }

    pub async fn search(&self, input: &SearchInput<'_>) -> Result<SearchResults, AppError> {
        let mut filter = SearchFilter::parse(&input.request).map_err(|e| search_invalid(&e))?;
        self.check_scope(input.project, input.board).await?;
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
            (
                SearchError::InvalidLogLimit(51),
                "search-limit-invalid",
                "limit",
            ),
            (
                SearchError::InvalidCursor,
                "search-cursor-invalid",
                "before",
            ),
        ];
        for (error, code, name) in cases {
            assert_eq!(problem(&error), (code.to_owned(), name.to_owned()));
        }
    }
}
