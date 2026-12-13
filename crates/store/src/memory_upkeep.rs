//! What the daily consolidation reads: stale and unused entries, entries without a description.

use nullradix_app::memory::{CONSOLIDATION_FEED_ID, CONSOLIDATION_KEY, Undescribed};
use nullradix_app::memory::{UpkeepEntry, UpkeepList};
use nullradix_app::{AppError, Change, ChangeOp, Entity};
use nullradix_domain::{Id, MemoryKind, Timestamp};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::change_feed;
use crate::error::database;

fn corrupt() -> AppError {
    AppError::internal(std::io::Error::other(
        "a stored memory entry holds a damaged kind",
    ))
}

fn count(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

fn rows_limit(limit: usize) -> i64 {
    i64::try_from(limit).unwrap_or(i64::MAX)
}

pub(crate) async fn state(connection: &mut SqliteConnection) -> Result<Option<String>, AppError> {
    sqlx::query_scalar!(
        "SELECT value FROM settings WHERE key = ?",
        CONSOLIDATION_KEY
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)
}

pub(crate) async fn set_state(
    connection: &mut SqliteConnection,
    text: &str,
    at: Timestamp,
) -> Result<Option<Change>, AppError> {
    let millis = at.as_millis();
    sqlx::query!(
        "INSERT INTO settings (key, value, version, updated_at) VALUES (?, ?, 1, ?)
         ON CONFLICT (key) DO UPDATE
             SET value = excluded.value, version = version + 1,
                 updated_at = excluded.updated_at",
        CONSOLIDATION_KEY,
        text,
        millis,
    )
    .execute(&mut *connection)
    .await
    .map_err(database)?;
    let change = change_feed::record(
        connection,
        Entity::Setting,
        CONSOLIDATION_FEED_ID,
        ChangeOp::Update,
        at,
    )
    .await?;
    Ok(Some(change))
}

pub(crate) async fn stale(
    connection: &mut SqliteConnection,
    now: Timestamp,
    limit: usize,
) -> Result<UpkeepList, AppError> {
    let (now, limit) = (now.as_millis(), rows_limit(limit));
    let total = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "total!: i64" FROM memory_entries
           WHERE state = 'active' AND kind <> 'journal'
             AND review_at IS NOT NULL AND review_at <= ?1"#,
        now,
    )
    .fetch_one(&mut *connection)
    .await
    .map_err(database)?;
    let rows = sqlx::query!(
        r#"SELECT m.id AS "id: Uuid", m.title, m.kind, m.review_at AS "at!: i64",
               p.key AS "project_key?",
               EXISTS (SELECT 1 FROM memory_links l WHERE l.from_entry = m.id
                         AND l.changed_at >= m.review_at) AS "code_changed!: bool",
               EXISTS (SELECT 1 FROM memory_links l WHERE l.from_entry = m.id
                         AND l.missing_at IS NOT NULL) AS "code_gone!: bool"
           FROM memory_entries m
           LEFT JOIN projects p ON p.id = m.project_id
           WHERE m.state = 'active' AND m.kind <> 'journal'
             AND m.review_at IS NOT NULL AND m.review_at <= ?1
           ORDER BY m.review_at, m.id LIMIT ?2"#,
        now,
        limit,
    )
    .fetch_all(&mut *connection)
    .await
    .map_err(database)?;
    let items = rows
        .into_iter()
        .map(|row| {
            Ok(UpkeepEntry {
                id: Id::from_uuid(row.id),
                title: row.title,
                kind: MemoryKind::parse(&row.kind).map_err(|_| corrupt())?,
                project_key: row.project_key,
                at: Timestamp::from_millis(row.at),
                code_changed: row.code_changed,
                code_gone: row.code_gone,
            })
        })
        .collect::<Result<_, AppError>>()?;
    Ok(UpkeepList {
        total: count(total),
        items,
    })
}

pub(crate) async fn unused(
    connection: &mut SqliteConnection,
    before: Timestamp,
    limit: usize,
) -> Result<UpkeepList, AppError> {
    let (before, limit) = (before.as_millis(), rows_limit(limit));
    let total = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "total!: i64" FROM memory_entries m
           WHERE m.state = 'active' AND m.kind <> 'journal' AND m.created_at < ?1
             AND NOT EXISTS (SELECT 1 FROM memory_usage u WHERE u.entry_id = m.id)
             AND NOT EXISTS (SELECT 1 FROM memory_sources s
                 WHERE s.id = m.source_id AND s.kind IN ('skills', 'scripts'))"#,
        before,
    )
    .fetch_one(&mut *connection)
    .await
    .map_err(database)?;
    let rows = sqlx::query!(
        r#"SELECT m.id AS "id: Uuid", m.title, m.kind, m.created_at AS "at!: i64",
               p.key AS "project_key?"
           FROM memory_entries m
           LEFT JOIN projects p ON p.id = m.project_id
           WHERE m.state = 'active' AND m.kind <> 'journal' AND m.created_at < ?1
             AND NOT EXISTS (SELECT 1 FROM memory_usage u WHERE u.entry_id = m.id)
             AND NOT EXISTS (SELECT 1 FROM memory_sources s
                 WHERE s.id = m.source_id AND s.kind IN ('skills', 'scripts'))
           ORDER BY m.created_at, m.id LIMIT ?2"#,
        before,
        limit,
    )
    .fetch_all(&mut *connection)
    .await
    .map_err(database)?;
    let items = rows
        .into_iter()
        .map(|row| {
            Ok(UpkeepEntry {
                id: Id::from_uuid(row.id),
                title: row.title,
                kind: MemoryKind::parse(&row.kind).map_err(|_| corrupt())?,
                project_key: row.project_key,
                at: Timestamp::from_millis(row.at),
                code_changed: false,
                code_gone: false,
            })
        })
        .collect::<Result<_, AppError>>()?;
    Ok(UpkeepList {
        total: count(total),
        items,
    })
}

pub(crate) async fn undescribed(
    connection: &mut SqliteConnection,
    after: i64,
    limit: usize,
) -> Result<Vec<Undescribed>, AppError> {
    let limit = rows_limit(limit);
    let rows = sqlx::query!(
        r#"SELECT m.id AS "id: Uuid", m.seq
           FROM memory_entries m
           WHERE m.state = 'active' AND m.kind <> 'journal' AND m.description IS NULL
             AND m.origin <> 'file' AND m.seq > ?1
             AND NOT EXISTS (SELECT 1 FROM memory_sources s
                 WHERE s.id = m.source_id AND s.kind IN ('skills', 'scripts'))
           ORDER BY m.seq LIMIT ?2"#,
        after,
        limit,
    )
    .fetch_all(&mut *connection)
    .await
    .map_err(database)?;
    Ok(rows
        .into_iter()
        .map(|row| Undescribed {
            id: Id::from_uuid(row.id),
            seq: row.seq,
        })
        .collect())
}
