use std::collections::HashSet;

use async_trait::async_trait;
use nullradix_app::memory::{BACKUP_FEED_ID, BackupSettingsStore};
use nullradix_app::{AppError, Change, ChangeOp, Entity};
use nullradix_domain::Timestamp;

use crate::Store;
use crate::change_feed;
use crate::error::database;

#[async_trait]
impl BackupSettingsStore for Store {
    async fn entry_ids(&self) -> Result<HashSet<String>, AppError> {
        let ids = sqlx::query_scalar!(r#"SELECT id AS "id: uuid::Uuid" FROM memory_entries"#)
            .fetch_all(&self.reader)
            .await
            .map_err(database)?;
        Ok(ids.into_iter().map(|id| id.to_string()).collect())
    }

    async fn read(&self, key: &str) -> Result<Option<String>, AppError> {
        sqlx::query_scalar!("SELECT value FROM settings WHERE key = ?", key)
            .fetch_optional(&self.reader)
            .await
            .map_err(database)
    }

    async fn write(&self, key: &str, value: &str, at: Timestamp) -> Result<Change, AppError> {
        let mut write = self.begin().await?;
        let millis = at.as_millis();
        sqlx::query!(
            "INSERT INTO settings (key, value, version, updated_at) VALUES (?, ?, 1, ?)
             ON CONFLICT (key) DO UPDATE
                 SET value = excluded.value, version = version + 1,
                     updated_at = excluded.updated_at",
            key,
            value,
            millis,
        )
        .execute(&mut *write)
        .await
        .map_err(database)?;
        let change = change_feed::record(
            &mut write,
            Entity::Setting,
            BACKUP_FEED_ID,
            ChangeOp::Update,
            at,
        )
        .await?;
        write.commit().await.map_err(database)?;
        Ok(change)
    }
}
