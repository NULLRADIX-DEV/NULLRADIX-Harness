//! SQLite persistence of the daemon.

mod accounts;
mod auth;
mod auto_runs;
pub mod backups;
mod boards;
mod budgets;
mod change_feed;
mod claude_theme;
mod code_map;
mod code_view;
mod comments;
mod costs;
mod customizations;
mod dependency_graph;
mod dispatch_accounts;
mod dispatch_stats;
mod dispatch_suggestions;
mod dispatch_titles;
mod dispatcher_checks;
mod dispatcher_config;
mod dispatcher_state;
mod doc_files;
mod error;
mod estimates;
mod favorites;
mod hooks;
mod images;
mod inbox;
mod interface_settings;
mod known_values;
mod memory;
mod memory_backup;
mod memory_code_links;
mod memory_duplicates;
mod memory_history;
mod memory_sources;
mod memory_upkeep;
mod memory_usage;
mod merge_jobs;
mod notes;
mod notification_settings;
mod projects;
mod questions;
mod repositories;
mod reviews;
mod runs;
mod search;
mod search_runs;
mod secrets;
mod sessions;
mod snippets;
mod spec_progress;
pub mod swap;
mod team_channel;
pub mod team_messages;
mod team_templates;
pub mod teams;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
mod theme_catalog;
mod themes;
mod ticket_templates;
mod tickets;
mod worktrees;

use std::path::Path;
use std::time::Duration;

use sqlx::migrate::Migrator;
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions, SqliteSynchronous,
};
use sqlx::{Sqlite, Transaction};

pub use error::StoreError;
pub use search_runs::RUN_SCAN_MAX;

/// Row ids as a JSON list for `json_each`; printing a JSON value cannot fail.
pub(crate) fn id_list(ids: &[i64]) -> String {
    serde_json::Value::from(ids.to_vec()).to_string()
}

/// Text keys as a JSON list for `json_each`.
pub(crate) fn text_list<S: AsRef<str>>(keys: &[S]) -> String {
    serde_json::Value::from(keys.iter().map(AsRef::as_ref).collect::<Vec<&str>>()).to_string()
}

static MIGRATOR: Migrator = sqlx::migrate!();

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
const READERS: u32 = 8;

/// Handle to the database; cheap to clone.
#[derive(Debug, Clone)]
pub struct Store {
    writer: SqlitePool,
    reader: SqlitePool,
    /// A held connection that keeps a shared in-memory database alive; none for a file.
    anchor: Option<SqlitePool>,
}

impl Store {
    /// Opens or creates the database file and applies pending migrations.
    pub async fn open(path: &Path) -> Result<Self, StoreError> {
        let base = SqliteConnectOptions::new()
            .filename(path)
            .foreign_keys(true)
            .busy_timeout(BUSY_TIMEOUT);
        let writer_options = base
            .clone()
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal);
        // one writer connection queues writes in order instead of racing on the busy timeout
        let writer = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(writer_options)
            .await?;
        match Self::readers_after_migrating(&writer, base).await {
            Ok(reader) => Ok(Self {
                writer,
                reader,
                anchor: None,
            }),
            Err(error) => {
                // a pool left open holds the file, and Windows then refuses to move or remove it
                writer.close().await;
                Err(error)
            }
        }
    }

    /// Migrates through `writer`, then opens the read pool; any failure lets the caller close.
    async fn readers_after_migrating(
        writer: &SqlitePool,
        base: SqliteConnectOptions,
    ) -> Result<SqlitePool, StoreError> {
        MIGRATOR.run(writer).await?;
        tickets::backfill_folded_titles(writer).await?;
        Ok(SqlitePoolOptions::new()
            .max_connections(READERS)
            .connect_with(base.read_only(true))
            .await?)
    }

    /// In-memory database of its own for tests, which survives a closed connection.
    pub async fn in_memory() -> Result<Self, StoreError> {
        // a named shared-cache database lives while one connection to it is open
        let name = format!(
            "file:nullradix-{}?mode=memory&cache=shared",
            uuid::Uuid::now_v7().simple()
        );
        let options = SqliteConnectOptions::new()
            .filename(name)
            .foreign_keys(true)
            .busy_timeout(BUSY_TIMEOUT);
        // the connection that only holds the database; the pool below may lose and reopen its own
        let anchor = SqlitePoolOptions::new()
            .min_connections(1)
            .max_connections(1)
            .idle_timeout(None)
            .max_lifetime(None)
            .connect_with(options.clone())
            .await?;
        // the one connection is shared; a stalled machine must not turn waiting into failing
        let pool = SqlitePoolOptions::new()
            .min_connections(1)
            .max_connections(1)
            .acquire_timeout(Duration::from_mins(2))
            .idle_timeout(None)
            .max_lifetime(None)
            .connect_with(options)
            .await?;
        MIGRATOR.run(&pool).await?;
        Ok(Self {
            writer: pool.clone(),
            reader: pool,
            anchor: Some(anchor),
        })
    }

    pub async fn close(&self) {
        self.reader.close().await;
        self.writer.close().await;
        if let Some(anchor) = &self.anchor {
            anchor.close().await;
        }
    }

    /// Write transaction taking the lock up front instead of failing on upgrade.
    pub(crate) async fn begin(&self) -> Result<Transaction<'static, Sqlite>, StoreError> {
        Ok(self.writer.begin_with("BEGIN IMMEDIATE").await?)
    }
}

#[cfg(test)]
mod tests {
    use sqlx::Connection;

    use super::*;

    #[tokio::test]
    async fn opens_a_file_database_in_wal_mode_with_foreign_keys() {
        let dir = nullradix_testkit::tempdir();
        let store = Store::open(&dir.path().join("nullradix.db")).await.unwrap();
        let mode: String = sqlx::query_scalar("PRAGMA journal_mode")
            .fetch_one(&store.reader)
            .await
            .unwrap();
        let foreign_keys: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&store.reader)
            .await
            .unwrap();
        assert_eq!(mode, "wal");
        assert_eq!(foreign_keys, 1);
        store.close().await;
    }

    async fn table_count(pool: &SqlitePool) -> Result<i64, sqlx::Error> {
        sqlx::query_scalar("SELECT count(*) FROM sqlite_master WHERE type = 'table'")
            .fetch_one(pool)
            .await
    }

    #[tokio::test]
    async fn an_in_memory_store_keeps_its_tables_when_its_connection_closes() {
        let store = Store::in_memory().await.unwrap();
        let before = table_count(&store.writer).await.unwrap();
        assert!(before > 0);
        // the pool opens a new connection for the next query, as after a dropped query
        let connection = store.writer.acquire().await.unwrap();
        connection.detach().close().await.unwrap();
        assert_eq!(table_count(&store.writer).await.unwrap(), before);
        store.close().await;
    }

    #[tokio::test]
    async fn an_in_memory_store_keeps_its_tables_when_queries_are_dropped_midway() {
        let store = Store::in_memory().await.unwrap();
        let before = table_count(&store.writer).await.unwrap();
        for step in 0..300u64 {
            let wait = Duration::from_micros(step * 5);
            let scan = async {
                for _ in 0..5 {
                    let _ = sqlx::query("SELECT * FROM sqlite_master")
                        .fetch_all(&store.writer)
                        .await;
                }
            };
            let _ = tokio::time::timeout(wait, scan).await;
        }
        assert_eq!(table_count(&store.writer).await.unwrap(), before);
        store.close().await;
    }

    #[tokio::test]
    async fn in_memory_stores_do_not_see_each_other() {
        let first = Store::in_memory().await.unwrap();
        let second = Store::in_memory().await.unwrap();
        sqlx::query("CREATE TABLE only_in_the_first (id INTEGER)")
            .execute(&first.writer)
            .await
            .unwrap();
        let seen: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM sqlite_master WHERE name = 'only_in_the_first'",
        )
        .fetch_one(&second.writer)
        .await
        .unwrap();
        assert_eq!(seen, 0);
        first.close().await;
        second.close().await;
    }

    #[tokio::test]
    async fn an_in_memory_store_is_in_memory_with_foreign_keys_and_the_busy_timeout() {
        let store = Store::in_memory().await.unwrap();
        let file: String =
            sqlx::query_scalar("SELECT file FROM pragma_database_list WHERE name = 'main'")
                .fetch_one(&store.reader)
                .await
                .unwrap();
        assert_eq!(file, "");
        let foreign_keys: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&store.reader)
            .await
            .unwrap();
        let busy: i64 = sqlx::query_scalar("PRAGMA busy_timeout")
            .fetch_one(&store.reader)
            .await
            .unwrap();
        assert_eq!(foreign_keys, 1);
        assert_eq!(busy, i64::try_from(BUSY_TIMEOUT.as_millis()).unwrap());
        store.close().await;
    }

    #[tokio::test]
    async fn reopening_keeps_applied_migrations() {
        let dir = nullradix_testkit::tempdir();
        let path = dir.path().join("nullradix.db");
        Store::open(&path).await.unwrap().close().await;
        let store = Store::open(&path).await.unwrap();
        let applied: i64 = sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations")
            .fetch_one(&store.reader)
            .await
            .unwrap();
        assert_eq!(applied, i64::try_from(MIGRATOR.iter().count()).unwrap());
        store.close().await;
    }

    /// Opens a 0.6.0 database in `dir` holding ARC-1 twice; the ticket as read after each open.
    async fn reopened_0_6_0_ticket(dir: &Path, title: &str) -> [(String, String, i64, i64); 2] {
        let path = dir.join("nullradix.db");
        let options = SqliteConnectOptions::new()
            .filename(&path)
            .create_if_missing(true)
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap();
        MIGRATOR.run_to(20_261_130_000_000, &pool).await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO actors (id, kind, name, created_at)
                 VALUES (x'01010101010101010101010101010101', 'human', 'Anna', 1);
             INSERT INTO projects (id, key, name, created_at, updated_at)
                 VALUES (x'02020202020202020202020202020202', 'ARC', 'Arches', 1, 1);
             INSERT INTO boards (id, project_id, name, owner_id, created_at, updated_at)
                 SELECT x'03030303030303030303030303030303', projects.id, 'Main', actors.id, 1, 1
                 FROM projects CROSS JOIN actors
                 WHERE projects.key = 'ARC' AND actors.name = 'Anna';",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO tickets (id, project_id, board_id, number, title, description,
                                  acceptance, plan, handbook, diagram, status, priority,
                                  needs_planning, created_by, created_at, updated_at, version)
                 SELECT x'04040404040404040404040404040404', project_id, id, 1, ?, '',
                        '', '', '', '', 'done', 'normal', 0, owner_id, 1, 2, 3 FROM boards
                 WHERE id = x'03030303030303030303030303030303'",
        )
        .bind(title)
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;

        let mut seen: Vec<(String, String, i64, i64)> = Vec::new();
        for _ in 0..2 {
            let store = Store::open(&path).await.unwrap();
            seen.push(
                sqlx::query_as("SELECT title, title_folded, updated_at, version FROM tickets")
                    .fetch_one(&store.reader)
                    .await
                    .unwrap(),
            );
            store.close().await;
        }
        [seen[0].clone(), seen[1].clone()]
    }

    #[tokio::test]
    async fn opening_a_database_from_0_6_0_folds_existing_unicode_titles() {
        let dir = nullradix_testkit::tempdir();
        let folded = ("\u{d6}FFNEN".to_owned(), "\u{f6}ffnen".to_owned(), 2, 3);
        assert_eq!(
            reopened_0_6_0_ticket(dir.path(), "\u{d6}FFNEN").await,
            [folded.clone(), folded]
        );
    }

    #[tokio::test]
    async fn a_stored_title_that_no_longer_parses_does_not_stop_the_start() {
        use nullradix_app::tickets::TicketRepository;
        use std::error::Error as _;

        let dir = nullradix_testkit::tempdir();
        let blank = ("  ".to_owned(), "  ".to_owned(), 2, 3);
        assert_eq!(
            reopened_0_6_0_ticket(dir.path(), "  ").await,
            [blank.clone(), blank]
        );
        let store = Store::open(&dir.path().join("nullradix.db")).await.unwrap();
        let key = nullradix_domain::TicketKey::parse("ARC-1").unwrap();
        let error = TicketRepository::get(&store, &key).await.err().unwrap();
        assert_eq!(
            error.source().map(ToString::to_string).as_deref(),
            Some("stored value is invalid: invalid ticket title")
        );
        store.close().await;
    }

    #[tokio::test]
    async fn the_macos_migration_keeps_every_row_that_points_at_a_runner() {
        const BEFORE: i64 = 20_261_125_050_000;
        let dir = nullradix_testkit::tempdir();
        let options = SqliteConnectOptions::new()
            .filename(dir.path().join("nullradix.db"))
            .create_if_missing(true)
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap();
        MIGRATOR.run_to(BEFORE, &pool).await.unwrap();
        for sql in [
            "INSERT INTO runners (id, name, os, created_at, updated_at) VALUES (x'01010101010101010101010101010101', 'local', 'linux', 1, 1)",
            "INSERT INTO repositories (id, name, created_at, updated_at) VALUES (x'02020202020202020202020202020202', 'arches', 1, 1)",
            "INSERT INTO checkouts (id, repository_id, runner_id, path, path_key, created_at, updated_at) VALUES (x'03030303030303030303030303030303', x'02020202020202020202020202020202', x'01010101010101010101010101010101', '/work/arches', '/work/arches', 1, 1)",
            "INSERT INTO worktrees (id, repository_id, runner_id, branch, path, desired_state, actual_state, created_at, updated_at) VALUES (x'04040404040404040404040404040404', x'02020202020202020202020202020202', x'01010101010101010101010101010101', 'ARC-1', '/work/arches-wt', 'present', 'present', 1, 1)",
            "INSERT INTO claude_sessions (id, feed_id, repository_id, runner_id, cwd, state, started_at, last_event_at, touched) VALUES ('s-1', x'05050505050505050505050505050505', x'02020202020202020202020202020202', x'01010101010101010101010101010101', '/work/arches', 'idle', 1, 1, 1)",
        ] {
            sqlx::query(sql).execute(&pool).await.unwrap();
        }
        MIGRATOR.run(&pool).await.unwrap();

        let kept_rows: (i64, i64, i64) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM checkouts WHERE runner_id = x'01010101010101010101010101010101'),
                    (SELECT count(*) FROM worktrees WHERE runner_id = x'01010101010101010101010101010101'),
                    (SELECT count(*) FROM claude_sessions WHERE runner_id = x'01010101010101010101010101010101')",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(kept_rows, (1, 1, 1));
        let kept: (String, String, i64) = sqlx::query_as("SELECT name, os, version FROM runners")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(kept, ("local".to_owned(), "linux".to_owned(), 1));
        let dangling = sqlx::query("PRAGMA foreign_key_check")
            .fetch_all(&pool)
            .await
            .unwrap();
        assert!(dangling.is_empty());
        let foreign_keys: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(foreign_keys, 1);

        let add = |id: &str, os: &str| {
            sqlx::query(
                "INSERT INTO runners (id, name, os, created_at, updated_at) VALUES (?1, ?2, ?2, 1, 1)",
            )
            .bind(id.as_bytes().to_vec())
            .bind(os.to_owned())
            .execute(&pool)
        };
        assert!(add("0123456789abcdef", "macos").await.is_ok());
        assert!(add("fedcba9876543210", "plan9").await.is_err());
        let referenced = sqlx::query("DELETE FROM runners WHERE name = 'local'")
            .execute(&pool)
            .await;
        assert!(referenced.is_err());
        pool.close().await;
    }

    #[tokio::test]
    async fn concurrent_writers_commit_one_after_another() {
        let dir = nullradix_testkit::tempdir();
        let store = Store::open(&dir.path().join("nullradix.db")).await.unwrap();
        let write = |store: Store, id: u128| async move {
            let mut tx = store.begin().await.unwrap();
            let at = nullradix_domain::Timestamp::from_millis(1);
            let change = change_feed::record(
                &mut tx,
                nullradix_app::Entity::Project,
                uuid::Uuid::from_u128(id),
                nullradix_app::ChangeOp::Insert,
                at,
            )
            .await
            .unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await;
            tx.commit().await.unwrap();
            change.seq
        };
        let first = tokio::spawn(write(store.clone(), 1));
        let second = tokio::spawn(write(store.clone(), 2));
        let mut seqs = vec![first.await.unwrap(), second.await.unwrap()];
        seqs.sort_unstable();
        assert_eq!(seqs, vec![1, 2]);
        store.close().await;
    }
}
