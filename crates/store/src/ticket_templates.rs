use async_trait::async_trait;
use nullradix_app::ticket_templates::{TicketTemplateRepository, WriteOutcome};
use nullradix_app::{AppError, ChangeOp, Entity};
use nullradix_domain::{Id, Project, Timestamp, Version};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::Store;
use crate::change_feed;
use crate::error::database;

/// Key of a project's row in the settings table.
pub(crate) fn key_of(project: Uuid) -> String {
    format!("ticket-templates.{project}")
}

async fn project_exists(
    connection: &mut SqliteConnection,
    project: Uuid,
) -> Result<bool, sqlx::Error> {
    Ok(
        sqlx::query_scalar!("SELECT 1 FROM projects WHERE id = ?", project)
            .fetch_optional(connection)
            .await?
            .is_some(),
    )
}

#[async_trait]
impl TicketTemplateRepository for Store {
    async fn read(&self, project: Id<Project>) -> Result<Option<(String, Version)>, AppError> {
        let key = key_of(project.as_uuid());
        let row = sqlx::query!("SELECT value, version FROM settings WHERE key = ?", key)
            .fetch_optional(&self.reader)
            .await
            .map_err(database)?;
        Ok(row.map(|row| (row.value, Version::from_stored(row.version))))
    }

    async fn write(
        &self,
        project: Id<Project>,
        text: &str,
        expected: Option<Version>,
        at: Timestamp,
    ) -> Result<WriteOutcome, AppError> {
        let uuid = project.as_uuid();
        let key = key_of(uuid);
        let millis = at.as_millis();
        let mut write = self.begin().await?;
        if !project_exists(&mut write, uuid).await.map_err(database)? {
            return Ok(WriteOutcome::NoProject);
        }
        let stored = sqlx::query_scalar!("SELECT version FROM settings WHERE key = ?", key)
            .fetch_optional(&mut *write)
            .await
            .map_err(database)?;
        let (version, op) = match (stored, expected) {
            (None, None) => {
                sqlx::query!(
                    "INSERT INTO settings (key, value, version, updated_at) VALUES (?, ?, 1, ?)",
                    key,
                    text,
                    millis,
                )
                .execute(&mut *write)
                .await
                .map_err(database)?;
                (Version::INITIAL, ChangeOp::Insert)
            }
            (Some(stored), Some(expected)) if stored == expected.value() => {
                sqlx::query!(
                    "UPDATE settings SET value = ?, version = version + 1, updated_at = ?
                     WHERE key = ?",
                    text,
                    millis,
                    key,
                )
                .execute(&mut *write)
                .await
                .map_err(database)?;
                (expected.next(), ChangeOp::Update)
            }
            _ => return Ok(WriteOutcome::Stale),
        };
        let change = change_feed::record(&mut write, Entity::Setting, uuid, op, at).await?;
        write.commit().await.map_err(database)?;
        Ok(WriteOutcome::Applied(change, version))
    }

    async fn clear(
        &self,
        project: Id<Project>,
        expected: Version,
        at: Timestamp,
    ) -> Result<WriteOutcome, AppError> {
        let uuid = project.as_uuid();
        let key = key_of(uuid);
        let version = expected.value();
        let mut write = self.begin().await?;
        let deleted = sqlx::query!(
            "DELETE FROM settings WHERE key = ? AND version = ?",
            key,
            version
        )
        .execute(&mut *write)
        .await
        .map_err(database)?;
        if deleted.rows_affected() == 0 {
            return Ok(
                if project_exists(&mut write, uuid).await.map_err(database)? {
                    WriteOutcome::Stale
                } else {
                    WriteOutcome::NoProject
                },
            );
        }
        let change =
            change_feed::record(&mut write, Entity::Setting, uuid, ChangeOp::Delete, at).await?;
        write.commit().await.map_err(database)?;
        Ok(WriteOutcome::Applied(change, expected))
    }
}
