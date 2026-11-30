//! Values fields already hold, offered next to free input; the fields still validate their own.

use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::{Board, Id, Project, label_keywords};

use crate::AppError;
use crate::accounts::AccountRepository;
use crate::dispatcher_config::DispatcherConfigRepository;
use crate::projects::{self, ProjectRepository};

/// What the tickets and notes of one board hold, each list sorted and without repeats.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoardValues {
    pub labels: Vec<String>,
    pub assignees: Vec<String>,
    pub target_branches: Vec<String>,
    pub note_labels: Vec<String>,
}

#[async_trait]
pub trait KnownValueRepository: Send + Sync {
    /// `None` when the project has no such board.
    async fn board_values(
        &self,
        project: Id<Project>,
        board: Id<Board>,
    ) -> Result<Option<BoardValues>, AppError>;
    /// Tags of the questions of the project, sorted; `None` when there is no such project.
    async fn question_tags(&self, project: Id<Project>) -> Result<Option<Vec<String>>, AppError>;
    /// Labels of the tickets of every board, sorted.
    async fn ticket_labels(&self) -> Result<Vec<String>, AppError>;
}

pub struct KnownValueService {
    values: Arc<dyn KnownValueRepository>,
    projects: Arc<dyn ProjectRepository>,
    config: Arc<dyn DispatcherConfigRepository>,
    accounts: Arc<dyn AccountRepository>,
}

impl std::fmt::Debug for KnownValueService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KnownValueService").finish_non_exhaustive()
    }
}

impl KnownValueService {
    #[must_use]
    pub fn new(
        values: Arc<dyn KnownValueRepository>,
        projects: Arc<dyn ProjectRepository>,
        config: Arc<dyn DispatcherConfigRepository>,
        accounts: Arc<dyn AccountRepository>,
    ) -> Self {
        Self {
            values,
            projects,
            config,
            accounts,
        }
    }

    pub async fn board(
        &self,
        project: Id<Project>,
        board: Id<Board>,
    ) -> Result<BoardValues, AppError> {
        match self.values.board_values(project, board).await? {
            Some(values) => Ok(values),
            None => Err(crate::boards::missing(self.projects.as_ref(), project, board).await),
        }
    }

    pub async fn question_tags(&self, project: Id<Project>) -> Result<Vec<String>, AppError> {
        self.values
            .question_tags(project)
            .await?
            .ok_or_else(|| projects::not_found(project))
    }

    pub async fn ticket_labels(&self) -> Result<Vec<String>, AppError> {
        self.values.ticket_labels().await
    }

    /// Labels the stored dispatcher configuration reads, with its profiles and the stored accounts.
    pub async fn label_keywords(&self) -> Result<Vec<String>, AppError> {
        let config = self.config.load().await?.config;
        let slugs: Vec<_> = self
            .accounts
            .list()
            .await?
            .iter()
            .map(|account| account.slug().clone())
            .collect();
        Ok(label_keywords(&config, &slugs))
    }
}
