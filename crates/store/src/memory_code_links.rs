//! Code links of memory entries: the rows of `memory_links` that end in the code map.

use nullradix_app::AppError;
use nullradix_app::memory::{CodeTarget, GraphCodeLink, GraphCodeRows};
use nullradix_domain::{
    CodeLink, CodeLinkId, CodeLinkTarget, Id, LinkCheck, MemoryEntry, MemoryLinkKind, NewCodeLink,
    Project, Repository, Timestamp,
};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::error::database;

fn corrupt(what: &str) -> AppError {
    AppError::internal(std::io::Error::other(format!(
        "a stored code link has {what}"
    )))
}

/// How many code links the entry holds.
pub(crate) async fn count(
    connection: &mut SqliteConnection,
    entry: Id<MemoryEntry>,
) -> Result<usize, AppError> {
    let entry = entry.as_uuid();
    let held = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "count!: i64" FROM memory_links
           WHERE from_entry = ? AND kind <> 'supersedes'"#,
        entry,
    )
    .fetch_one(&mut *connection)
    .await
    .map_err(database)?;
    usize::try_from(held).map_err(|_| corrupt("a negative count"))
}

/// The code links of the entry, oldest first.
pub(crate) async fn list(
    connection: &mut SqliteConnection,
    entry: Id<MemoryEntry>,
) -> Result<Vec<CodeLink>, AppError> {
    let entry = entry.as_uuid();
    let rows = sqlx::query!(
        r#"SELECT id AS "id!: i64", repository_id AS "repository!: Uuid", kind,
                  target AS "target!", symbol_name, fingerprint AS "fingerprint!",
                  missing_at, changed_at, created_at
           FROM memory_links WHERE from_entry = ? AND kind <> 'supersedes'
           ORDER BY id"#,
        entry,
    )
    .fetch_all(&mut *connection)
    .await
    .map_err(database)?;
    rows.into_iter()
        .map(|row| {
            link(Row {
                id: row.id,
                repository: row.repository,
                kind: &row.kind,
                target: &row.target,
                symbol: row.symbol_name.as_deref(),
                fingerprint: row.fingerprint,
                missing_at: row.missing_at,
                changed_at: row.changed_at,
                created_at: row.created_at,
            })
        })
        .collect()
}

/// The columns of one stored code link.
struct Row<'a> {
    id: i64,
    repository: Uuid,
    kind: &'a str,
    target: &'a str,
    symbol: Option<&'a str>,
    fingerprint: String,
    missing_at: Option<i64>,
    changed_at: Option<i64>,
    created_at: i64,
}

fn link(row: Row<'_>) -> Result<CodeLink, AppError> {
    let kind = MemoryLinkKind::parse(row.kind).map_err(|_| corrupt("an unknown kind"))?;
    let target = CodeLinkTarget::new(kind, row.target, row.symbol)
        .map_err(|_| corrupt("a target that is not one"))?;
    Ok(CodeLink {
        id: CodeLinkId::new(row.id),
        repository: Id::from_uuid(row.repository),
        target,
        fingerprint: row.fingerprint,
        missing_at: row.missing_at.map(Timestamp::from_millis),
        changed_at: row.changed_at.map(Timestamp::from_millis),
        created_at: Timestamp::from_millis(row.created_at),
    })
}

/// The code links of the entries for the graph, at most `limit`.
pub(crate) async fn of_entries(
    connection: &mut SqliteConnection,
    ids: &[Id<MemoryEntry>],
    limit: usize,
) -> Result<GraphCodeRows, AppError> {
    if ids.is_empty() || limit == 0 {
        return Ok(GraphCodeRows::default());
    }
    // the ids as hex text: a JSON list holds no blobs
    let list = ids
        .iter()
        .map(|id| format!("\"{}\"", id.as_uuid().simple()))
        .collect::<Vec<_>>()
        .join(",");
    let list = format!("[{list}]");
    // one more than asked tells whether the cap cut the list
    let fetch = i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX);
    let rows = sqlx::query!(
        r#"SELECT l.from_entry AS "entry!: Uuid", r.name AS repository, l.kind,
                  l.target AS "target!", l.symbol_name, l.missing_at, l.changed_at
           FROM memory_links l JOIN repositories r ON r.id = l.repository_id
           WHERE l.from_entry IN (SELECT unhex(j.value) FROM json_each(?1) j)
           ORDER BY l.from_entry, l.id LIMIT ?2"#,
        list,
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
            let kind = MemoryLinkKind::parse(&row.kind).map_err(|_| corrupt("an unknown kind"))?;
            Ok(GraphCodeLink {
                entry: Id::from_uuid(row.entry),
                repository: row.repository,
                kind,
                path: row.target,
                symbol: row.symbol_name,
                missing: row.missing_at.is_some(),
                changed_at: row.changed_at.map(Timestamp::from_millis),
            })
        })
        .collect::<Result<_, AppError>>()?;
    Ok(GraphCodeRows { items, more })
}

/// The entries that link into the repository.
pub(crate) async fn entries_into(
    connection: &mut SqliteConnection,
    repository: Id<Repository>,
) -> Result<Vec<Id<MemoryEntry>>, AppError> {
    let repository = repository.as_uuid();
    let entries = sqlx::query_scalar!(
        r#"SELECT DISTINCT from_entry AS "entry!: Uuid" FROM memory_links
           WHERE repository_id = ? ORDER BY 1"#,
        repository,
    )
    .fetch_all(&mut *connection)
    .await
    .map_err(database)?;
    Ok(entries.into_iter().map(Id::from_uuid).collect())
}

/// The links of the entry into the repository, each with what the code map holds for it now.
pub(crate) async fn checks(
    connection: &mut SqliteConnection,
    entry: Id<MemoryEntry>,
    repository: Id<Repository>,
) -> Result<Vec<(CodeLink, CodeTarget)>, AppError> {
    let (from, into) = (entry.as_uuid(), repository.as_uuid());
    let rows = sqlx::query!(
        r#"SELECT id AS "id!: i64", kind, target AS "target!", symbol_name,
                  fingerprint AS "fingerprint!", missing_at, changed_at, created_at
           FROM memory_links WHERE from_entry = ? AND repository_id = ?
           ORDER BY id"#,
        from,
        into,
    )
    .fetch_all(&mut *connection)
    .await
    .map_err(database)?;
    let mut checked = Vec::with_capacity(rows.len());
    for row in rows {
        let stored = link(Row {
            id: row.id,
            repository: into,
            kind: &row.kind,
            target: &row.target,
            symbol: row.symbol_name.as_deref(),
            fingerprint: row.fingerprint,
            missing_at: row.missing_at,
            changed_at: row.changed_at,
            created_at: row.created_at,
        })?;
        let now = current(connection, repository, &stored.target).await?;
        checked.push((stored, now));
    }
    Ok(checked)
}

/// The repositories the boards of the project work in, by name.
pub(crate) async fn project_repositories(
    connection: &mut SqliteConnection,
    project: Id<Project>,
) -> Result<Vec<(Id<Repository>, String)>, AppError> {
    let project = project.as_uuid();
    let rows = sqlx::query!(
        r#"SELECT DISTINCT r.id AS "id!: Uuid", r.name FROM repositories r
           JOIN boards b ON b.repository_id = r.id
           WHERE b.project_id = ? ORDER BY r.name"#,
        project,
    )
    .fetch_all(&mut *connection)
    .await
    .map_err(database)?;
    Ok(rows
        .into_iter()
        .map(|row| (Id::from_uuid(row.id), row.name))
        .collect())
}

/// Stores what an index run made of the link.
pub(crate) async fn settle(
    connection: &mut SqliteConnection,
    link: CodeLinkId,
    check: &LinkCheck,
    now: Timestamp,
) -> Result<(), AppError> {
    let (id, now) = (link.value(), now.as_millis());
    match check {
        LinkCheck::Same => return Ok(()),
        LinkCheck::Back => {
            sqlx::query!("UPDATE memory_links SET missing_at = NULL WHERE id = ?", id)
                .execute(&mut *connection)
                .await
                .map_err(database)?
        }
        LinkCheck::Changed(fingerprint) => sqlx::query!(
            "UPDATE memory_links SET fingerprint = ?, missing_at = NULL, changed_at = ?
             WHERE id = ?",
            fingerprint,
            now,
            id,
        )
        .execute(&mut *connection)
        .await
        .map_err(database)?,
        LinkCheck::Gone => sqlx::query!(
            "UPDATE memory_links SET missing_at = ? WHERE id = ? AND missing_at IS NULL",
            now,
            id,
        )
        .execute(&mut *connection)
        .await
        .map_err(database)?,
    };
    Ok(())
}

/// What the code map holds for the target, and whether a board of the project uses the repository.
pub(crate) async fn target(
    connection: &mut SqliteConnection,
    project: Id<Project>,
    repository: Id<Repository>,
    target: &CodeLinkTarget,
) -> Result<CodeTarget, AppError> {
    let (project, repository) = (project.as_uuid(), repository.as_uuid());
    let used = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "count!: i64" FROM boards
           WHERE project_id = ? AND repository_id = ?"#,
        project,
        repository,
    )
    .fetch_one(&mut *connection)
    .await
    .map_err(database)?;
    if used == 0 {
        return Ok(CodeTarget::NotInProject);
    }
    current(connection, Id::from_uuid(repository), target).await
}

/// What the code map of the repository holds for the target now.
async fn current(
    connection: &mut SqliteConnection,
    repository: Id<Repository>,
    target: &CodeLinkTarget,
) -> Result<CodeTarget, AppError> {
    let repository = repository.as_uuid();
    let path = target.path();
    let Some(name) = target.symbol() else {
        let hash = sqlx::query_scalar!(
            r#"SELECT f.hash AS "hash!" FROM code_files f
               JOIN code_indexes i ON i.id = f.index_id
               WHERE i.repository_id = ? AND f.path = ?"#,
            repository,
            path,
        )
        .fetch_optional(&mut *connection)
        .await
        .map_err(database)?;
        return Ok(
            hash.map_or(CodeTarget::Missing, |fingerprint| CodeTarget::Found {
                fingerprint,
            }),
        );
    };
    // names repeat in a file; the first definition by line is the one a link follows
    let found = sqlx::query!(
        r#"SELECT s.body_hash FROM code_symbols s
           JOIN code_files f ON f.id = s.file_id
           JOIN code_indexes i ON i.id = f.index_id
           WHERE i.repository_id = ? AND f.path = ? AND s.qualified_name = ?
           ORDER BY s.start_line, s.id LIMIT 1"#,
        repository,
        path,
        name,
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)?;
    Ok(match found {
        None => CodeTarget::Missing,
        Some(row) => match row.body_hash {
            Some(fingerprint) => CodeTarget::Found { fingerprint },
            None => CodeTarget::NotHashed,
        },
    })
}

/// Stores the link; none when the entry links to that target already.
pub(crate) async fn insert(
    connection: &mut SqliteConnection,
    entry: Id<MemoryEntry>,
    link: &NewCodeLink,
) -> Result<Option<CodeLink>, AppError> {
    let (from, repository) = (entry.as_uuid(), link.repository.as_uuid());
    let kind = link.target.kind().as_str();
    let (path, symbol) = (link.target.path(), link.target.symbol());
    let created = link.created_at.as_millis();
    let present = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "count!: i64" FROM memory_links
           WHERE from_entry = ? AND kind = ? AND repository_id = ? AND target = ?
             AND coalesce(symbol_name, '') = coalesce(?, '')"#,
        from,
        kind,
        repository,
        path,
        symbol,
    )
    .fetch_one(&mut *connection)
    .await
    .map_err(database)?;
    if present > 0 {
        return Ok(None);
    }
    let id = sqlx::query!(
        "INSERT INTO memory_links (from_entry, kind, target, created_at, repository_id,
                                   symbol_name, fingerprint)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
        from,
        kind,
        path,
        created,
        repository,
        symbol,
        link.fingerprint,
    )
    .execute(&mut *connection)
    .await
    .map_err(database)?
    .last_insert_rowid();
    Ok(Some(CodeLink {
        id: CodeLinkId::new(id),
        repository: link.repository,
        target: link.target.clone(),
        fingerprint: link.fingerprint.clone(),
        missing_at: None,
        changed_at: None,
        created_at: link.created_at,
    }))
}

/// Drops the link of the entry; false when it has none with that id.
pub(crate) async fn remove(
    connection: &mut SqliteConnection,
    entry: Id<MemoryEntry>,
    link: CodeLinkId,
) -> Result<bool, AppError> {
    let (entry, link) = (entry.as_uuid(), link.value());
    let removed = sqlx::query!(
        "DELETE FROM memory_links WHERE id = ? AND from_entry = ? AND kind <> 'supersedes'",
        link,
        entry,
    )
    .execute(&mut *connection)
    .await
    .map_err(database)?;
    Ok(removed.rows_affected() > 0)
}

#[cfg(test)]
mod tests {
    use nullradix_domain::MemoryLinkKind;

    use super::*;
    use crate::Store;

    async fn store_with_symbol() -> (Store, Id<Project>, Id<Repository>) {
        let store = Store::in_memory().await.unwrap();
        let (project, repository) = (Uuid::from_u128(1), Uuid::from_u128(2));
        for sql in [
            "INSERT INTO projects (id, key, name, created_at, updated_at) VALUES (?1, 'ARC', 'Arc', 1, 1)",
            "INSERT INTO repositories (id, name, created_at, updated_at) VALUES (?2, 'arches', 1, 1)",
            "INSERT INTO actors (id, kind, name, created_at) VALUES (X'04040404040404040404040404040404', 'human', 'anna', 1)",
            "INSERT INTO boards (id, project_id, name, owner_id, repository_id, created_at, updated_at) \
             VALUES (X'03030303030303030303030303030303', ?1, 'Main', X'04040404040404040404040404040404', ?2, 1, 1)",
            "INSERT INTO code_indexes (id, repository_id, root, state, created_at, updated_at) \
             VALUES (1, ?2, '/work/arches', 'idle', 1, 1)",
            "INSERT INTO code_files (id, index_id, path, language, hash, size) \
             VALUES (1, 1, 'src/lib.rs', 'rust', '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef', 1)",
            "INSERT INTO code_symbols (file_id, kind, name, qualified_name, start_line, end_line, \
             signature, doc) VALUES (1, 'function', 'a', 'arches::a', 1, 2, 'fn a()', '')",
        ] {
            sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
                .bind(project)
                .bind(repository)
                .execute(&store.writer)
                .await
                .unwrap();
        }
        (store, Id::from_uuid(project), Id::from_uuid(repository))
    }

    #[tokio::test]
    async fn a_symbol_read_before_body_hashes_cannot_be_linked_yet() {
        let (store, project, repository) = store_with_symbol().await;
        let mut connection = store.writer.acquire().await.unwrap();
        let symbol =
            CodeLinkTarget::new(MemoryLinkKind::Symbol, "src/lib.rs", Some("arches::a")).unwrap();
        assert_eq!(
            target(&mut connection, project, repository, &symbol)
                .await
                .unwrap(),
            CodeTarget::NotHashed
        );
        // its file has a hash, so a file link works
        let file = CodeLinkTarget::new(MemoryLinkKind::File, "src/lib.rs", None).unwrap();
        assert!(matches!(
            target(&mut connection, project, repository, &file)
                .await
                .unwrap(),
            CodeTarget::Found { .. }
        ));
    }
}
