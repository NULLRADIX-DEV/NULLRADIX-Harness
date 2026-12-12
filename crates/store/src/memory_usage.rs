//! The counted use of memory entries in `memory_usage` and the searches in `memory_search_gaps`.

use nullradix_app::AppError;
use nullradix_app::memory::{GapRow, UsageRow};
use nullradix_domain::{Id, Timestamp};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::error::database;

fn stored(count: u64) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}

fn counted(count: i64) -> u64 {
    u64::try_from(count).unwrap_or(0)
}

pub(crate) async fn add_usage(
    connection: &mut SqliteConnection,
    rows: &[UsageRow],
) -> Result<(), AppError> {
    for row in rows {
        let entry = row.entry.as_uuid();
        let (count, at) = (stored(row.count), row.last_used_at.as_millis());
        // the select leaves out an entry deleted since it was counted
        sqlx::query!(
            "INSERT INTO memory_usage (entry_id, count, last_used_at)
             SELECT id, ?2, ?3 FROM memory_entries WHERE id = ?1
             ON CONFLICT (entry_id) DO UPDATE SET
               count = count + excluded.count,
               last_used_at = max(last_used_at, excluded.last_used_at)",
            entry,
            count,
            at,
        )
        .execute(&mut *connection)
        .await
        .map_err(database)?;
    }
    Ok(())
}

pub(crate) async fn usage(connection: &mut SqliteConnection) -> Result<Vec<UsageRow>, AppError> {
    let rows = sqlx::query!(
        r#"SELECT entry_id AS "entry_id!: Uuid", count, last_used_at
           FROM memory_usage ORDER BY entry_id"#
    )
    .fetch_all(&mut *connection)
    .await
    .map_err(database)?;
    Ok(rows
        .into_iter()
        .map(|row| UsageRow {
            entry: Id::from_uuid(row.entry_id),
            count: counted(row.count),
            last_used_at: Timestamp::from_millis(row.last_used_at),
        })
        .collect())
}

/// Keeps the newest `cap` gaps.
pub(crate) async fn cap_gaps(connection: &mut SqliteConnection, cap: u32) -> Result<u64, AppError> {
    let cap = i64::from(cap);
    let dropped = sqlx::query!(
        "DELETE FROM memory_search_gaps WHERE rowid IN (
           SELECT rowid FROM memory_search_gaps
           ORDER BY last_seen_at DESC, rowid DESC LIMIT -1 OFFSET ?1)",
        cap,
    )
    .execute(&mut *connection)
    .await
    .map_err(database)?;
    Ok(dropped.rows_affected())
}

pub(crate) async fn add_gaps(
    connection: &mut SqliteConnection,
    rows: &[GapRow],
    cap: u32,
) -> Result<(), AppError> {
    for row in rows {
        let (count, at) = (stored(row.count), row.last_seen_at.as_millis());
        sqlx::query!(
            "INSERT INTO memory_search_gaps (query, scope, count, last_seen_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (query, scope) DO UPDATE SET
               count = count + excluded.count,
               last_seen_at = max(last_seen_at, excluded.last_seen_at)",
            row.query,
            row.scope,
            count,
            at,
        )
        .execute(&mut *connection)
        .await
        .map_err(database)?;
    }
    cap_gaps(connection, cap).await?;
    Ok(())
}

pub(crate) async fn gaps(
    connection: &mut SqliteConnection,
    limit: u32,
) -> Result<Vec<GapRow>, AppError> {
    let limit = i64::from(limit);
    let rows = sqlx::query!(
        "SELECT query, scope, count, last_seen_at FROM memory_search_gaps
         ORDER BY last_seen_at DESC, query, scope LIMIT ?",
        limit,
    )
    .fetch_all(&mut *connection)
    .await
    .map_err(database)?;
    Ok(rows
        .into_iter()
        .map(|row| GapRow {
            query: row.query,
            scope: row.scope,
            count: counted(row.count),
            last_seen_at: Timestamp::from_millis(row.last_seen_at),
        })
        .collect())
}

pub(crate) async fn delete_gap(
    connection: &mut SqliteConnection,
    query: &str,
    scope: &str,
) -> Result<bool, AppError> {
    let gone = sqlx::query!(
        "DELETE FROM memory_search_gaps WHERE query = ? AND scope = ?",
        query,
        scope,
    )
    .execute(&mut *connection)
    .await
    .map_err(database)?;
    Ok(gone.rows_affected() > 0)
}

pub(crate) async fn clear_gaps(connection: &mut SqliteConnection) -> Result<u64, AppError> {
    let gone = sqlx::query!("DELETE FROM memory_search_gaps")
        .execute(&mut *connection)
        .await
        .map_err(database)?;
    Ok(gone.rows_affected())
}

pub(crate) async fn prune_gaps(
    connection: &mut SqliteConnection,
    older_than: Timestamp,
    cap: u32,
) -> Result<u64, AppError> {
    let before = older_than.as_millis();
    let old = sqlx::query!(
        "DELETE FROM memory_search_gaps WHERE last_seen_at < ?",
        before
    )
    .execute(&mut *connection)
    .await
    .map_err(database)?;
    Ok(old.rows_affected() + cap_gaps(connection, cap).await?)
}
