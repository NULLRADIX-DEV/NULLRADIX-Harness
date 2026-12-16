//! Where the templates a team may start from come from.

use async_trait::async_trait;
use nullradix_domain::team::default_template;
use nullradix_domain::{Id, Project, TeamTemplate};
use uuid::Uuid;

use crate::AppError;

#[async_trait]
pub trait TeamTemplateSource: Send + Sync {
    /// The templates a `team:<name>` label of the project may name, the default first.
    async fn templates(&self, project: Id<Project>) -> Result<Vec<TeamTemplate>, AppError>;
    /// Whether tickets of the project get a team without asking for one.
    async fn by_default(&self, project: Id<Project>) -> Result<bool, AppError>;
    /// The stored template the snapshot was taken from, when there is one that still matches.
    async fn template_id(
        &self,
        _project: Id<Project>,
        _template: &TeamTemplate,
    ) -> Result<Option<Uuid>, AppError> {
        Ok(None)
    }
}

/// Whether a team starts without a `team:` label; the label itself always starts one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TeamStartPolicy {
    /// A confirmed team estimate and the by-default switch start teams; T9 turns it on.
    pub automatic: bool,
}

/// The template built into the code, and no team by default; used until templates are stored.
#[derive(Debug, Clone, Copy, Default)]
pub struct CodeTemplates;

#[async_trait]
impl TeamTemplateSource for CodeTemplates {
    async fn templates(&self, _project: Id<Project>) -> Result<Vec<TeamTemplate>, AppError> {
        Ok(vec![default_template()])
    }

    async fn by_default(&self, _project: Id<Project>) -> Result<bool, AppError> {
        Ok(false)
    }
}
