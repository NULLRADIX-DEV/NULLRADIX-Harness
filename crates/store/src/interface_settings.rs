use std::collections::BTreeSet;

use async_trait::async_trait;
use nullradix_app::interface_settings::{
    Edit, INTERFACE_FEED_ID, InterfaceSettingsRepository, StoredInterface,
};
use nullradix_app::{AppError, Change, ChangeOp, Entity};
use nullradix_domain::{Id, Timestamp};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::error::database;
use crate::{Store, StoreError, change_feed};

/// Key of the row in the settings table.
const KEY: &str = "interface";

async fn stored(connection: &mut SqliteConnection) -> Result<StoredInterface, StoreError> {
    let text = sqlx::query_scalar!("SELECT value FROM settings WHERE key = ?", KEY)
        .fetch_optional(&mut *connection)
        .await?;
    let boards = sqlx::query_scalar!(r#"SELECT id AS "id: Uuid" FROM boards"#)
        .fetch_all(connection)
        .await?;
    Ok(StoredInterface {
        text,
        boards: boards
            .into_iter()
            .map(Id::from_uuid)
            .collect::<BTreeSet<_>>(),
    })
}

#[async_trait]
impl InterfaceSettingsRepository for Store {
    async fn read(&self) -> Result<StoredInterface, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let stored = stored(&mut read).await?;
        read.commit().await.map_err(database)?;
        Ok(stored)
    }

    async fn edit(
        &self,
        edit: &Edit<'_>,
        at: Timestamp,
    ) -> Result<(StoredInterface, Option<Change>), AppError> {
        let mut write = self.begin().await?;
        let before = stored(&mut write).await?;
        let text = edit(before.text.as_deref(), &before.boards)?;
        if before.text.as_deref() == Some(text.as_str()) {
            return Ok((before, None));
        }
        let millis = at.as_millis();
        sqlx::query!(
            "INSERT INTO settings (key, value, version, updated_at) VALUES (?, ?, 1, ?)
             ON CONFLICT (key) DO UPDATE
                 SET value = excluded.value, version = version + 1,
                     updated_at = excluded.updated_at",
            KEY,
            text,
            millis,
        )
        .execute(&mut *write)
        .await
        .map_err(database)?;
        let change = change_feed::record(
            &mut write,
            Entity::Setting,
            INTERFACE_FEED_ID,
            ChangeOp::Update,
            at,
        )
        .await?;
        write.commit().await.map_err(database)?;
        Ok((
            StoredInterface {
                text: Some(text),
                boards: before.boards,
            },
            Some(change),
        ))
    }
}
