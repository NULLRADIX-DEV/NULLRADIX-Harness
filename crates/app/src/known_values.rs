//! Values fields already hold, offered next to free input; the fields still validate their own.

use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::{
    Board, CodexModel, Id, Project, allowed_models, known_tools, label_keywords,
    team_label_keywords,
};

use crate::AppError;
use crate::accounts::AccountRepository;
use crate::codex_catalog::CodexCatalog;
use crate::dispatcher_config::DispatcherConfigRepository;
use crate::projects::{self, ProjectRepository};

/// What the tickets and notes of one board hold, each list sorted and without repeats.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoardValues {
    pub labels: Vec<String>,
    pub assignees: Vec<String>,
    pub target_branches: Vec<String>,
    pub specs: Vec<String>,
    pub note_labels: Vec<String>,
}

/// Ticket and question keys a list holds at most each, the newest ones.
pub const MAX_KNOWN_KEYS: u32 = 1000;

/// A ticket or question by its key, with the title it is known by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Titled {
    pub key: String,
    pub title: String,
}

/// What the tickets and questions of one project hold; keys newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectValues {
    /// Sorted and without repeats.
    pub question_tags: Vec<String>,
    pub tickets: Vec<Titled>,
    pub questions: Vec<Titled>,
}

/// Keys of the tickets and questions of every project, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyValues {
    pub tickets: Vec<Titled>,
    pub questions: Vec<Titled>,
}

/// Values the dispatcher settings read under the stored configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DispatcherValues {
    pub label_keywords: Vec<String>,
    /// Model aliases the configuration takes, Fable only once it is allowed.
    pub models: Vec<String>,
    /// The Codex model list of every Codex account; empty without one.
    pub codex_models: Vec<CodexModel>,
    pub tools: Vec<String>,
}

#[async_trait]
pub trait KnownValueRepository: Send + Sync {
    /// `None` when the project has no such board.
    async fn board_values(
        &self,
        project: Id<Project>,
        board: Id<Board>,
    ) -> Result<Option<BoardValues>, AppError>;
    /// At most `limit` keys of each kind; `None` when there is no such project.
    async fn project_values(
        &self,
        project: Id<Project>,
        limit: u32,
    ) -> Result<Option<ProjectValues>, AppError>;
    /// At most `limit` keys of each kind.
    async fn every_key(&self, limit: u32) -> Result<KeyValues, AppError>;
    /// Labels of the tickets of every board, sorted.
    async fn ticket_labels(&self) -> Result<Vec<String>, AppError>;
    /// Names of the team templates of every scope, sorted and without repeats.
    async fn team_template_names(&self) -> Result<Vec<String>, AppError>;
}

pub struct KnownValueService {
    values: Arc<dyn KnownValueRepository>,
    projects: Arc<dyn ProjectRepository>,
    config: Arc<dyn DispatcherConfigRepository>,
    accounts: Arc<dyn AccountRepository>,
    codex: Option<Arc<CodexCatalog>>,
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
            codex: None,
        }
    }

    /// Lists the Codex models of the accounts next to the Claude aliases.
    #[must_use]
    pub fn with_codex_catalog(mut self, catalog: Arc<CodexCatalog>) -> Self {
        self.codex = Some(catalog);
        self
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

    pub async fn project(&self, project: Id<Project>) -> Result<ProjectValues, AppError> {
        self.values
            .project_values(project, MAX_KNOWN_KEYS)
            .await?
            .ok_or_else(|| projects::not_found(project))
    }

    pub async fn keys(&self) -> Result<KeyValues, AppError> {
        self.values.every_key(MAX_KNOWN_KEYS).await
    }

    pub async fn ticket_labels(&self) -> Result<Vec<String>, AppError> {
        self.values.ticket_labels().await
    }

    /// Keywords, models and tools under the stored configuration and the stored accounts.
    pub async fn dispatcher(&self) -> Result<DispatcherValues, AppError> {
        let config = self.config.load().await?.config;
        let slugs: Vec<_> = self
            .accounts
            .list()
            .await?
            .iter()
            .map(|account| account.slug().clone())
            .collect();
        let codex_models = match &self.codex {
            Some(catalog) => catalog.models().await?,
            None => Vec::new(),
        };
        let codex_slugs: Vec<String> = codex_models
            .iter()
            .map(|model| model.slug.clone())
            .collect();
        let mut keywords = label_keywords(&config, &slugs, &codex_slugs);
        let teams = team_label_keywords(&self.values.team_template_names().await?);
        let fresh: Vec<String> = teams
            .into_iter()
            .filter(|keyword| !keywords.contains(keyword))
            .collect();
        keywords.extend(fresh);
        Ok(DispatcherValues {
            label_keywords: keywords,
            models: allowed_models(config.allow_fable)
                .into_iter()
                .map(str::to_owned)
                .collect(),
            codex_models,
            tools: known_tools(&config),
        })
    }
}
