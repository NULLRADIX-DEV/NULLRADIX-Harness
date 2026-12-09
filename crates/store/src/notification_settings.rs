use async_trait::async_trait;
use nullradix_app::notification_settings::{
    Edit, NOTIFICATIONS_FEED_ID, NOTIFICATIONS_KEY, NotificationSettingsRepository,
    StoredNotifications,
};
use nullradix_app::{AppError, Change, ChangeOp, Entity};
use nullradix_domain::{RemoteChannel, Timestamp, Version};
use sqlx::SqliteConnection;

use crate::error::database;
use crate::{Store, StoreError, change_feed};

async fn stored(
    connection: &mut SqliteConnection,
) -> Result<Option<StoredNotifications>, StoreError> {
    let row = sqlx::query!(
        "SELECT value, version FROM settings WHERE key = ?",
        NOTIFICATIONS_KEY
    )
    .fetch_optional(connection)
    .await?;
    Ok(row.map(|row| StoredNotifications {
        text: row.value,
        version: Version::from_stored(row.version),
    }))
}

#[async_trait]
impl NotificationSettingsRepository for Store {
    async fn read(&self) -> Result<Option<StoredNotifications>, AppError> {
        let mut read = self.reader.acquire().await.map_err(database)?;
        Ok(stored(&mut read).await?)
    }

    async fn edit(
        &self,
        edit: &Edit<'_>,
        at: Timestamp,
    ) -> Result<(StoredNotifications, Option<Change>), AppError> {
        let mut write = self.begin().await?;
        let before = stored(&mut write).await?;
        let edited = edit(before.as_ref().map(|row| row.text.as_str()))?;
        if let Some(row) = before
            .as_ref()
            .filter(|row| row.text == edited.text && !edited.drop_ntfy_token)
        {
            return Ok((row.clone(), None));
        }
        let millis = at.as_millis();
        sqlx::query!(
            "INSERT INTO settings (key, value, version, updated_at) VALUES (?, ?, 1, ?)
             ON CONFLICT (key) DO UPDATE
                 SET value = excluded.value, version = version + 1,
                     updated_at = excluded.updated_at",
            NOTIFICATIONS_KEY,
            edited.text,
            millis,
        )
        .execute(&mut *write)
        .await
        .map_err(database)?;
        if edited.drop_ntfy_token {
            let ntfy = RemoteChannel::Ntfy.as_str();
            sqlx::query!("DELETE FROM notification_secrets WHERE channel = ?", ntfy)
                .execute(&mut *write)
                .await
                .map_err(database)?;
        }
        let change = change_feed::record(
            &mut write,
            Entity::Setting,
            NOTIFICATIONS_FEED_ID,
            ChangeOp::Update,
            at,
        )
        .await?;
        write.commit().await.map_err(database)?;
        let version = before.map_or(Version::INITIAL, |row| row.version.next());
        Ok((
            StoredNotifications {
                text: edited.text,
                version,
            },
            Some(change),
        ))
    }
}
