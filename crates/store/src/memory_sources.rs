use std::io;
use std::path::Path;

use async_trait::async_trait;
use nullradix_app::memory_sources::{
    FileListing, FileText, MemorySourceRepository, SourceFiles, SourceProblem, SourceView,
    SyncRecord, path_taken, source_missing,
};
use nullradix_app::{AppError, Change, ChangeOp, Entity};
use nullradix_domain::{
    FolderRules, Id, MemorySource, MemorySourceKind, MemorySourceRecord, SOURCE_FILE_BYTES_MAX,
    SOURCE_FILES_MAX, Timestamp, Version,
};
use nullradix_os::{ReadText, WalkError, WalkRules, Walked};
use uuid::Uuid;

use crate::error::{database, missed_guard, unique_violation};
use crate::memory::{corrupt, scope_of};
use crate::{Store, StoreError, change_feed};

/// Directory entries one walk looks at before it stops.
const SOURCE_ENTRIES_MAX: usize = 200_000;

struct Row {
    id: Uuid,
    kind: String,
    path: String,
    scope: String,
    project_id: Option<Uuid>,
    board_id: Option<Uuid>,
    last_synced_at: Option<i64>,
    last_error: Option<String>,
    created_at: i64,
    updated_at: i64,
    version: i64,
    project_key: Option<String>,
}

impl Row {
    fn into_view(self) -> Result<SourceView, StoreError> {
        let source = MemorySource::restore(MemorySourceRecord {
            id: Id::from_uuid(self.id),
            kind: MemorySourceKind::parse(&self.kind).map_err(|_| corrupt("source kind"))?,
            path: self.path,
            scope: scope_of(&self.scope, self.project_id, self.board_id)?,
            last_synced_at: self.last_synced_at.map(Timestamp::from_millis),
            last_error: self.last_error,
            created_at: Timestamp::from_millis(self.created_at),
            updated_at: Timestamp::from_millis(self.updated_at),
            version: Version::from_stored(self.version),
        });
        Ok(SourceView {
            source,
            project_key: self.project_key,
        })
    }
}

#[async_trait]
impl MemorySourceRepository for Store {
    async fn list(&self) -> Result<Vec<SourceView>, AppError> {
        let rows = sqlx::query_as!(
            Row,
            r#"SELECT s.id AS "id: Uuid", s.kind, s.path, s.scope,
                   s.project_id AS "project_id: Uuid", s.board_id AS "board_id: Uuid",
                   s.last_synced_at, s.last_error, s.created_at, s.updated_at, s.version,
                   p.key AS "project_key?"
               FROM memory_sources s
               LEFT JOIN projects p ON p.id = s.project_id
               ORDER BY s.created_at, s.id"#
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        rows.into_iter()
            .map(|row| row.into_view().map_err(AppError::from))
            .collect()
    }

    async fn get(&self, id: Id<MemorySource>) -> Result<Option<SourceView>, AppError> {
        let id = id.as_uuid();
        let row = sqlx::query_as!(
            Row,
            r#"SELECT s.id AS "id: Uuid", s.kind, s.path, s.scope,
                   s.project_id AS "project_id: Uuid", s.board_id AS "board_id: Uuid",
                   s.last_synced_at, s.last_error, s.created_at, s.updated_at, s.version,
                   p.key AS "project_key?"
               FROM memory_sources s
               LEFT JOIN projects p ON p.id = s.project_id
               WHERE s.id = ?"#,
            id,
        )
        .fetch_optional(&self.reader)
        .await
        .map_err(database)?;
        Ok(row.map(Row::into_view).transpose()?)
    }

    async fn insert(&self, source: &MemorySource) -> Result<Change, AppError> {
        let record = source.record();
        let id = record.id.as_uuid();
        let kind = record.kind.as_str();
        let scope = record.scope.name();
        let project = record.scope.project().map(|id| id.as_uuid());
        let board = record.scope.board().map(|id| id.as_uuid());
        let created_at = record.created_at.as_millis();
        let updated_at = record.updated_at.as_millis();
        let version = record.version.value();
        let mut tx = self.begin().await?;
        let result = sqlx::query!(
            "INSERT INTO memory_sources (id, kind, path, scope, project_id, board_id,
                 created_at, updated_at, version)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            id,
            kind,
            record.path,
            scope,
            project,
            board,
            created_at,
            updated_at,
            version,
        )
        .execute(&mut *tx)
        .await;
        if let Err(error) = result {
            return Err(if unique_violation(&error, "memory_sources.path") {
                path_taken(&record.path)
            } else {
                database(error)
            });
        }
        let change = change_feed::record(
            &mut tx,
            Entity::MemorySource,
            id,
            ChangeOp::Insert,
            record.created_at,
        )
        .await?;
        tx.commit().await.map_err(database)?;
        Ok(change)
    }

    async fn update(&self, source: &MemorySource, previous: Version) -> Result<Change, AppError> {
        let record = source.record();
        let id = record.id.as_uuid();
        let kind = record.kind.as_str();
        let scope = record.scope.name();
        let project = record.scope.project().map(|id| id.as_uuid());
        let board = record.scope.board().map(|id| id.as_uuid());
        let updated_at = record.updated_at.as_millis();
        let version = record.version.value();
        let previous = previous.value();
        let mut tx = self.begin().await?;
        let updated = sqlx::query!(
            "UPDATE memory_sources
             SET kind = ?, path = ?, scope = ?, project_id = ?, board_id = ?, updated_at = ?,
                 version = ?
             WHERE id = ? AND version = ?",
            kind,
            record.path,
            scope,
            project,
            board,
            updated_at,
            version,
            id,
            previous,
        )
        .execute(&mut *tx)
        .await;
        let updated = match updated {
            Ok(updated) => updated,
            Err(error) if unique_violation(&error, "memory_sources.path") => {
                return Err(path_taken(&record.path));
            }
            Err(error) => return Err(database(error)),
        };
        if updated.rows_affected() == 0 {
            let present =
                sqlx::query_scalar!("SELECT version FROM memory_sources WHERE id = ?", id)
                    .fetch_optional(&mut *tx)
                    .await;
            return Err(missed_guard(
                present,
                AppError::version_conflict("memory source", record.id),
                source_missing(record.id),
            ));
        }
        let change = change_feed::record(
            &mut tx,
            Entity::MemorySource,
            id,
            ChangeOp::Update,
            record.updated_at,
        )
        .await?;
        tx.commit().await.map_err(database)?;
        Ok(change)
    }

    async fn delete(
        &self,
        id: Id<MemorySource>,
        expected: Version,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        let uuid = id.as_uuid();
        let expected = expected.value();
        let mut tx = self.begin().await?;
        let deleted = sqlx::query!(
            "DELETE FROM memory_sources WHERE id = ? AND version = ?",
            uuid,
            expected,
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        if deleted.rows_affected() == 0 {
            let present =
                sqlx::query_scalar!("SELECT version FROM memory_sources WHERE id = ?", uuid)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(database)?;
            return match present {
                Some(_) => Err(AppError::version_conflict("memory source", id)),
                None => Ok(None),
            };
        }
        let change =
            change_feed::record(&mut tx, Entity::MemorySource, uuid, ChangeOp::Delete, at).await?;
        tx.commit().await.map_err(database)?;
        Ok(Some(change))
    }

    async fn record_sync(
        &self,
        id: Id<MemorySource>,
        outcome: &SyncRecord,
    ) -> Result<Option<Change>, AppError> {
        let uuid = id.as_uuid();
        let at = outcome.at.as_millis();
        let synced = outcome.synced.then_some(at);
        let mut tx = self.begin().await?;
        let updated = sqlx::query!(
            "UPDATE memory_sources
             SET last_synced_at = COALESCE(?, last_synced_at), last_error = ?
             WHERE id = ?",
            synced,
            outcome.error,
            uuid,
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        if updated.rows_affected() == 0 {
            return Ok(None);
        }
        let change = change_feed::record(
            &mut tx,
            Entity::MemorySource,
            uuid,
            ChangeOp::Update,
            outcome.at,
        )
        .await?;
        tx.commit().await.map_err(database)?;
        Ok(Some(change))
    }
}

fn rules_of(rules: &FolderRules) -> WalkRules<'_> {
    WalkRules {
        skip_dirs: rules.skip_dirs,
        skip_files: rules.skip_files,
        only_in_dir: rules.only_in_dir,
        max_files: SOURCE_FILES_MAX,
        max_bytes: SOURCE_FILE_BYTES_MAX as u64,
        max_entries: SOURCE_ENTRIES_MAX,
    }
}

fn io_text(error: &io::Error) -> String {
    error.to_string()
}

/// Why the one file of a source cannot be read.
fn file_problem(path: &Path) -> SourceProblem {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => SourceProblem::Link,
        Ok(meta) if !meta.is_file() => SourceProblem::NotAFile,
        Ok(_) => SourceProblem::Unreadable(String::from("the file is not readable")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => SourceProblem::Missing,
        Err(error) => SourceProblem::Unreadable(io_text(&error)),
    }
}

fn listed(path: &Path, rules: Option<FolderRules>) -> Result<FileListing, SourceProblem> {
    let Some(rules) = rules else {
        return match nullradix_os::read_file(path, SOURCE_FILE_BYTES_MAX as u64) {
            Ok(ReadText::Gone) => match file_problem(path) {
                // its folder is there: the file itself is gone, which archives its entry
                SourceProblem::Missing if path.parent().is_some_and(Path::is_dir) => {
                    Ok(FileListing::default())
                }
                problem => Err(problem),
            },
            Ok(ReadText::Skipped | ReadText::TooLarge) => Ok(FileListing {
                files: Vec::new(),
                skipped: vec![file_name(path)],
                unnamed: 0,
                problems: 0,
                truncated: false,
            }),
            Ok(ReadText::Text(_)) => Ok(FileListing {
                files: vec![file_name(path)],
                skipped: Vec::new(),
                unnamed: 0,
                problems: 0,
                truncated: false,
            }),
            Err(error) => Err(SourceProblem::Unreadable(io_text(&error))),
        };
    };
    match nullradix_os::walk_markdown(path, &rules_of(&rules)) {
        Ok(Walked {
            files,
            skipped,
            unnamed,
            problems,
            truncated,
        }) => Ok(FileListing {
            files,
            skipped,
            unnamed,
            problems,
            truncated,
        }),
        Err(WalkError::Missing) => Err(SourceProblem::Missing),
        Err(WalkError::NotFolder) => Err(SourceProblem::NotAFolder),
        Err(WalkError::Link) => Err(SourceProblem::Link),
        Err(WalkError::Io(error)) => Err(SourceProblem::Unreadable(io_text(&error))),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
}

#[async_trait]
impl SourceFiles for Store {
    async fn list(
        &self,
        path: &str,
        rules: Option<FolderRules>,
    ) -> Result<FileListing, SourceProblem> {
        let path = path.to_owned();
        tokio::task::spawn_blocking(move || listed(Path::new(&path), rules))
            .await
            .map_err(|error| SourceProblem::Unreadable(error.to_string()))?
    }

    async fn read(
        &self,
        path: &str,
        rules: Option<FolderRules>,
        relative: &str,
    ) -> Result<FileText, AppError> {
        let (path, relative) = (path.to_owned(), relative.to_owned());
        let read = tokio::task::spawn_blocking(move || match rules {
            Some(_) => nullradix_os::read_markdown(
                Path::new(&path),
                &relative,
                SOURCE_FILE_BYTES_MAX as u64,
            ),
            None => nullradix_os::read_file(Path::new(&path), SOURCE_FILE_BYTES_MAX as u64),
        })
        .await
        .map_err(AppError::internal)?;
        Ok(match read {
            Ok(ReadText::Text(text)) => FileText::Text(text),
            // a file that cannot be opened right now is skipped, not fatal for the sync
            Ok(ReadText::Skipped | ReadText::TooLarge) | Err(_) => FileText::Skipped,
            Ok(ReadText::Gone) => FileText::Gone,
        })
    }
}
