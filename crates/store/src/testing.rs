//! Helpers for tests of the crates above the store.

use std::path::Path;

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

use crate::{MIGRATOR, StoreError};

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
