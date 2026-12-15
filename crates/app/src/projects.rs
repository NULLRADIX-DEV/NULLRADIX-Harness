//! Projects group boards and number tickets and questions.

use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::{Id, Project, ProjectError, ProjectKey, ProjectName, Timestamp, Version};

use crate::{AppError, Change, ChangeSignal, Clock, IdGenerator};

#[async_trait]
pub trait ProjectRepository: Send + Sync {
    /// Fails with [`key_taken`] when another project uses the key.
    async fn insert(&self, project: &Project) -> Result<Change, AppError>;
    async fn list(&self) -> Result<Vec<Project>, AppError>;
    async fn get(&self, id: Id<Project>) -> Result<Option<Project>, AppError>;
    /// Stores `project` if the stored row still has version `expected`.
    async fn update(&self, project: &Project, expected: Version) -> Result<Change, AppError>;
    /// Keeps the normalized git remote without a new version; none when the row has it already.
    async fn set_remote_url(
        &self,
        id: Id<Project>,
        remote_url: &str,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError>;
    async fn delete(
        &self,
        id: Id<Project>,
        expected: Version,
        at: Timestamp,
    ) -> Result<Change, AppError>;
}

fn invalid(error: &ProjectError) -> AppError {
    match error {
        ProjectError::InvalidKey => AppError::invalid("project-key-invalid", error.to_string()),
        ProjectError::Name(text) => AppError::text(*text, "project-name-empty", error.to_string()),
    }
}

#[must_use]
pub fn not_found(id: Id<Project>) -> AppError {
    AppError::not_found("project-not-found", format!("project {id} does not exist"))
}

#[must_use]
pub fn has_boards(id: Id<Project>) -> AppError {
    AppError::conflict(
        "project-has-boards",
        format!("project {id} still has boards; delete them first"),
    )
}

#[must_use]
pub fn key_taken(key: &ProjectKey) -> AppError {
    AppError::conflict(
        "project-exists",
        format!("another project already uses the key {key}"),
    )
}

pub struct ProjectService {
    repository: Arc<dyn ProjectRepository>,
    clock: Arc<dyn Clock>,
    ids: Arc<dyn IdGenerator>,
    signal: ChangeSignal,
}

impl std::fmt::Debug for ProjectService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProjectService").finish_non_exhaustive()
    }
}

impl ProjectService {
    #[must_use]
    pub fn new(
        repository: Arc<dyn ProjectRepository>,
        clock: Arc<dyn Clock>,
        ids: Arc<dyn IdGenerator>,
        signal: ChangeSignal,
    ) -> Self {
        Self {
            repository,
            clock,
            ids,
            signal,
        }
    }

    pub async fn create(&self, key: &str, name: &str) -> Result<Project, AppError> {
        let key = ProjectKey::normalize(key).map_err(|error| invalid(&error))?;
        let name = ProjectName::parse(name).map_err(|error| invalid(&error))?;
        let project = Project::new(self.ids.as_ref().next(), key, name, self.clock.now());
        let change = self.repository.insert(&project).await?;
        self.signal.notify(&change);
        Ok(project)
    }

    pub async fn list(&self) -> Result<Vec<Project>, AppError> {
        self.repository.list().await
    }

    pub async fn get(&self, id: Id<Project>) -> Result<Project, AppError> {
        self.repository.get(id).await?.ok_or_else(|| not_found(id))
    }

    /// Renames the project and switches the estimate confirmation; no change returns it as it is.
    pub async fn update(
        &self,
        id: Id<Project>,
        name: Option<&str>,
        estimate_confirm: Option<bool>,
        expected: Version,
    ) -> Result<Project, AppError> {
        let name = name
            .map(ProjectName::parse)
            .transpose()
            .map_err(|error| invalid(&error))?;
        let current = self.get(id).await?;
        if current.version() != expected {
            return Err(AppError::version_conflict("project", id));
        }
        let Some(changed) = current.changed(name, estimate_confirm, self.clock.now()) else {
            return Ok(current);
        };
        let change = self.repository.update(&changed, expected).await?;
        self.signal.notify(&change);
        Ok(changed)
    }

    /// Keeps the git remote of the project's checkout; a gone project is left alone.
    pub async fn record_remote(&self, id: Id<Project>, remote_url: &str) -> Result<(), AppError> {
        let stored = self
            .repository
            .set_remote_url(id, remote_url, self.clock.now())
            .await?;
        if let Some(change) = stored {
            self.signal.notify(&change);
        }
        Ok(())
    }

    pub async fn delete(&self, id: Id<Project>, expected: Version) -> Result<(), AppError> {
        let change = self
            .repository
            .delete(id, expected, self.clock.now())
            .await?;
        self.signal.notify(&change);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use nullradix_domain::TextError;

    use super::*;

    #[test]
    fn maps_validation_errors_to_stable_codes() {
        assert_eq!(
            invalid(&ProjectError::InvalidKey).code(),
            "project-key-invalid"
        );
        assert_eq!(
            invalid(&ProjectError::Name(TextError::Empty)).code(),
            "project-name-empty"
        );
        assert_eq!(
            invalid(&ProjectError::Name(TextError::TooLong(200))).code(),
            "value-too-long"
        );
        assert_eq!(
            key_taken(&ProjectKey::parse("ARC").unwrap()).code(),
            "project-exists"
        );
    }
}
