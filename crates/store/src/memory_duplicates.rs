//! What the duplicate scan reads, the pairs marked as not duplicates and `supersedes` links.

use nullradix_app::AppError;
use nullradix_app::memory::{DuplicateCandidate, DuplicateCandidates};
use nullradix_domain::{Id, MemoryEntry, MemoryKind, Timestamp, Version};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::error::database;
use crate::memory::scope_of;

fn corrupt(what: &str) -> AppError {
    AppError::internal(std::io::Error::other(format!(
        "a stored memory entry holds a damaged {what}"
    )))
}

/// The newest `limit` active entries that are not journal days or imported skills and scripts.
pub(crate) async fn candidates(
    connection: &mut SqliteConnection,
    limit: usize,
    text_max: usize,
) -> Result<DuplicateCandidates, AppError> {
    let text_max = i64::try_from(text_max).unwrap_or(i64::MAX);
    // one more than asked for tells whether there are more
    let fetch = i64::try_from(limit).unwrap_or(i64::MAX).saturating_add(1);
    let rows = sqlx::query!(
        r#"SELECT m.id AS "id: Uuid", m.scope, m.project_id AS "project_id: Uuid",
               m.board_id AS "board_id: Uuid", m.kind, m.title,
               substr(m.body, 1, ?1) AS "text!: String", m.origin = 'file' AS "from_file!: bool",
               m.version, p.key AS "project_key?"
           FROM memory_entries m
           LEFT JOIN projects p ON p.id = m.project_id
           WHERE m.state = 'active' AND m.kind <> 'journal'
             AND NOT EXISTS (SELECT 1 FROM memory_sources s
                 WHERE s.id = m.source_id AND s.kind IN ('skills', 'scripts'))
           ORDER BY m.seq DESC LIMIT ?2"#,
        text_max,
        fetch,
    )
    .fetch_all(&mut *connection)
    .await
    .map_err(database)?;
    let more = rows.len() > limit;
    let items = rows
        .into_iter()
        .take(limit)
        .map(|row| {
            Ok(DuplicateCandidate {
                id: Id::from_uuid(row.id),
                scope: scope_of(&row.scope, row.project_id, row.board_id)
                    .map_err(|_| corrupt("scope"))?,
                project_key: row.project_key,
                kind: MemoryKind::parse(&row.kind).map_err(|_| corrupt("kind"))?,
                title: row.title,
                text: row.text,
                from_file: row.from_file,
                version: Version::from_stored(row.version),
            })
        })
        .collect::<Result<Vec<_>, AppError>>()?;
    Ok(DuplicateCandidates { items, more })
}

/// A text that changes with any entry a scan reads and with every dismissed pair.
pub(crate) async fn stamp(connection: &mut SqliteConnection) -> Result<String, AppError> {
    let entries = sqlx::query!(
        r#"SELECT COUNT(*) AS "count!: i64", COALESCE(MAX(updated_at), 0) AS "newest!: i64",
               COALESCE(SUM(version), 0) AS "versions!: i64"
           FROM memory_entries
           WHERE state = 'active' AND kind <> 'journal'
             AND NOT EXISTS (SELECT 1 FROM memory_sources s
                 WHERE s.id = memory_entries.source_id AND s.kind IN ('skills', 'scripts'))"#
    )
    .fetch_one(&mut *connection)
    .await
    .map_err(database)?;
    let dismissed =
        sqlx::query_scalar!(r#"SELECT COUNT(*) AS "count!: i64" FROM memory_duplicate_dismissals"#)
            .fetch_one(&mut *connection)
            .await
            .map_err(database)?;
    Ok(format!(
        "{}:{}:{}:{dismissed}",
        entries.count, entries.newest, entries.versions
    ))
}

pub(crate) async fn dismissals(
    connection: &mut SqliteConnection,
) -> Result<Vec<(Id<MemoryEntry>, Id<MemoryEntry>)>, AppError> {
    let rows = sqlx::query!(
        r#"SELECT entry_a AS "a: Uuid", entry_b AS "b: Uuid" FROM memory_duplicate_dismissals"#
    )
    .fetch_all(&mut *connection)
    .await
    .map_err(database)?;
    Ok(rows
        .into_iter()
        .map(|row| (Id::from_uuid(row.a), Id::from_uuid(row.b)))
        .collect())
}

pub(crate) async fn dismiss(
    connection: &mut SqliteConnection,
    pairs: &[(Id<MemoryEntry>, Id<MemoryEntry>)],
    at: Timestamp,
) -> Result<(), AppError> {
    let at = at.as_millis();
    for (a, b) in pairs {
        let (a, b) = (a.as_uuid(), b.as_uuid());
        sqlx::query!(
            "INSERT OR IGNORE INTO memory_duplicate_dismissals (entry_a, entry_b, created_at)
             VALUES (?, ?, ?)",
            a,
            b,
            at,
        )
        .execute(&mut *connection)
        .await
        .map_err(database)?;
    }
    Ok(())
}

/// Links `keeper` to `replaced`, unless `replaced` already leads back to `keeper`.
pub(crate) async fn supersede(
    connection: &mut SqliteConnection,
    keeper: Id<MemoryEntry>,
    replaced: Id<MemoryEntry>,
    at: Timestamp,
) -> Result<(), AppError> {
    let (from, to, at) = (keeper.as_uuid(), replaced.as_uuid(), at.as_millis());
    // the entries the replaced one replaces, and theirs in turn; the union ends on a cycle
    let loops = sqlx::query_scalar!(
        r#"WITH RECURSIVE reach (id) AS (
             SELECT ?2
             UNION
             SELECT l.to_entry FROM memory_links l JOIN reach r ON l.from_entry = r.id
             WHERE l.kind = 'supersedes')
           SELECT COUNT(*) AS "count!: i64" FROM reach WHERE id = ?1"#,
        from,
        to,
    )
    .fetch_one(&mut *connection)
    .await
    .map_err(database)?;
    if loops > 0 {
        return Err(AppError::conflict(
            "memory-link-loop",
            "the other entry already replaces this one, so it cannot be replaced by it",
        ));
    }
    sqlx::query!(
        "INSERT OR IGNORE INTO memory_links (from_entry, kind, to_entry, created_at)
         VALUES (?, 'supersedes', ?, ?)",
        from,
        to,
        at,
    )
    .execute(&mut *connection)
    .await
    .map_err(database)?;
    Ok(())
}
