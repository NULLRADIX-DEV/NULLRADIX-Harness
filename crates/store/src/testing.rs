//! Helpers for tests of the crates above the store.

use std::path::Path;

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Connection, SqliteConnection};

use crate::{MIGRATOR, StoreError};

/// A reader holding a snapshot; a checkpoint cannot empty the log past it.
pub struct ReaderInLog(SqliteConnection);

impl ReaderInLog {
    pub async fn open(path: &Path) -> Result<Self, StoreError> {
        let options = SqliteConnectOptions::new().filename(path).read_only(true);
        let mut connection = SqliteConnection::connect_with(&options).await?;
        sqlx::query("BEGIN").execute(&mut connection).await?;
        sqlx::query("SELECT count(*) FROM sqlite_master")
            .execute(&mut connection)
            .await?;
        Ok(Self(connection))
    }

    pub async fn release(mut self) -> Result<(), StoreError> {
        sqlx::query("ROLLBACK").execute(&mut self.0).await?;
        Ok(self.0.close().await?)
    }
}

/// Writes a database at `path` with every migration but the newest, as an older release left it.
pub async fn database_behind(path: &Path) -> Result<(), StoreError> {
    let newest = MIGRATOR
        .iter()
        .map(|migration| migration.version)
        .max()
        .unwrap_or_default();
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(path)
                .create_if_missing(true)
                .foreign_keys(true),
        )
        .await?;
    let migrated = MIGRATOR.run_to(newest - 1, &pool).await;
    pool.close().await;
    Ok(migrated?)
}
