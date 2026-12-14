#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "integration tests fail loudly"
)]

use std::borrow::Cow;

use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};

const MIGRATION: i64 = 20_261_212_000_000;
// the scripts source kind, which rebuilds memory_sources again
const SCRIPTS_MIGRATION: i64 = 20_261_212_000_200;
const HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

async fn pool() -> SqlitePool {
    let options = SqliteConnectOptions::new()
        .in_memory(true)
        .foreign_keys(true);
    SqlitePoolOptions::new()
        .min_connections(1)
        .max_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect_with(options)
        .await
        .unwrap()
}

fn before_migration() -> Migrator {
    let all = sqlx::migrate!("./migrations");
    let kept = all
        .migrations
        .iter()
        .filter(|migration| migration.version < MIGRATION)
        .cloned()
        .collect::<Vec<_>>();
    Migrator {
        migrations: Cow::Owned(kept),
        ..Migrator::DEFAULT
    }
}

/// The migrations up to the scripts one; later ones change tables these tests compare.
fn through_scripts() -> Migrator {
    let all = sqlx::migrate!("./migrations");
    let kept = all
        .migrations
        .iter()
        .filter(|migration| migration.version <= SCRIPTS_MIGRATION)
        .cloned()
        .collect::<Vec<_>>();
    Migrator {
        migrations: Cow::Owned(kept),
        ..Migrator::DEFAULT
    }
}

/// A 16 byte blob literal of one repeated byte.
fn id(byte: u8) -> String {
    format!("X'{}'", format!("{byte:02x}").repeat(16))
}

async fn run(pool: &SqlitePool, sql: &str) {
    sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
        .execute(pool)
        .await
        .unwrap();
}

async fn refused(pool: &SqlitePool, sql: &str) {
    let result = sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
        .execute(pool)
        .await;
    assert!(result.is_err(), "the schema must refuse: {sql}");
}

async fn strings(pool: &SqlitePool, sql: &str) -> Vec<String> {
    sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
        .fetch_all(pool)
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect()
}

async fn number(pool: &SqlitePool, sql: &str) -> i64 {
    sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
        .fetch_one(pool)
        .await
        .unwrap()
        .get(0)
}

#[allow(clippy::too_many_arguments, reason = "one row of the old schema")]
fn entry_sql(
    seq: i64,
    key: u8,
    scope: &str,
    place: &str,
    kind: &str,
    title: &str,
    body: &str,
    extra: &str,
) -> String {
    format!(
        "INSERT INTO memory_entries (seq, id, scope, project_id, board_id, kind, state, title, \
         body, tags, always, origin, created_at, updated_at, version{}) VALUES ({seq}, {}, \
         '{scope}', {place}, '{kind}', 'active', '{title}', '{body}', 'store sqlite', 1, \
         'person', 100, 200, 3{})",
        if extra.is_empty() {
            ""
        } else {
            ", source_id, source_path, source_hash"
        },
        id(key),
        if extra.is_empty() {
            String::new()
        } else {
            format!(", {extra}")
        },
    )
}

/// The old schema with projects, a board, two sources and four entries, the newest one deleted.
async fn old_database() -> SqlitePool {
    let pool = pool().await;
    fill_old_database(&pool).await;
    pool
}

async fn file_pool(path: &std::path::Path) -> SqlitePool {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .foreign_keys(true);
    SqlitePoolOptions::new()
        .min_connections(1)
        .max_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect_with(options)
        .await
        .unwrap()
}

async fn fill_old_database(pool: &SqlitePool) {
    let pool = pool.clone();
    before_migration().run(&pool).await.unwrap();
    run(
        &pool,
        &format!(
            "INSERT INTO actors (id, kind, name, created_at) VALUES ({}, 'human', 'anna', 1)",
            id(0xa0)
        ),
    )
    .await;
    run(&pool, &format!("INSERT INTO projects (id, key, name, created_at, updated_at) VALUES ({}, 'ARC', 'Arc', 1, 1)", id(1))).await;
    run(
        &pool,
        &format!(
            "INSERT INTO boards (id, project_id, name, owner_id, created_at, updated_at) \
         VALUES ({}, {}, 'Main', {}, 1, 1)",
            id(2),
            id(1),
            id(0xa0)
        ),
    )
    .await;
    for (key, kind, path, project) in [
        (0x10, "doc-repo", "/docs", id(1)),
        (0x11, "claude-md", "/CLAUDE.md", String::from("NULL")),
    ] {
        let scope = if project == "NULL" {
            "global"
        } else {
            "project"
        };
        run(&pool, &format!(
            "INSERT INTO memory_sources (id, kind, path, scope, project_id, last_synced_at, \
             created_at, updated_at, version) VALUES ({}, '{kind}', '{path}', '{scope}', {project}, 50, 1, 2, 4)",
            id(key)
        )).await;
    }
    run(
        &pool,
        &entry_sql(
            1,
            0x21,
            "global",
            "NULL, NULL",
            "rule",
            "Use WAL mode",
            "The database runs in WAL mode",
            "",
        ),
    )
    .await;
    run(
        &pool,
        &entry_sql(
            2,
            0x22,
            "project",
            &format!("{}, NULL", id(1)),
            "doc",
            "Docs page",
            "Reference text about sources",
            &format!("{}, 'a.md', '{HASH}'", id(0x10)),
        ),
    )
    .await;
    run(
        &pool,
        &entry_sql(
            3,
            0x23,
            "board",
            &format!("{}, {}", id(1), id(2)),
            "experience",
            "Hooks are slow",
            "The hooks wait for a second",
            "",
        ),
    )
    .await;
    run(
        &pool,
        &entry_sql(
            4,
            0x24,
            "global",
            "NULL, NULL",
            "knowledge",
            "Temporary",
            "Deleted before the upgrade",
            "",
        ),
    )
    .await;
    run(&pool, "DELETE FROM memory_entries WHERE seq = 4").await;
}

async fn entry_snapshot(pool: &SqlitePool) -> Vec<String> {
    strings(
        pool,
        "SELECT json_array(seq, hex(id), scope, hex(project_id), hex(board_id), kind, state, \
         title, body, tags, always, origin, proposed_by, hex(source_id), source_path, source_hash, \
         valid_from, valid_until, decided_at, decision_note, created_at, updated_at, version) \
         FROM memory_entries ORDER BY seq",
    )
    .await
}

async fn source_snapshot(pool: &SqlitePool) -> Vec<String> {
    strings(
        pool,
        "SELECT json_array(hex(id), kind, path, scope, hex(project_id), hex(board_id), \
         last_synced_at, last_error, created_at, updated_at, version) \
         FROM memory_sources ORDER BY path",
    )
    .await
}

async fn entry_indexes(pool: &SqlitePool) -> Vec<String> {
    strings(
        pool,
        "SELECT name || ' ' || sql FROM sqlite_master WHERE type = 'index' \
         AND tbl_name = 'memory_entries' AND sql IS NOT NULL ORDER BY name",
    )
    .await
}

async fn hits(pool: &SqlitePool, word: &str) -> Vec<i64> {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT rowid FROM memory_search WHERE memory_search MATCH '\"{word}\"' ORDER BY rowid"
    )))
    .fetch_all(pool)
    .await
    .unwrap()
    .iter()
    .map(|row| row.get(0))
    .collect()
}

#[tokio::test]
async fn the_rebuild_loses_no_entry_source_or_search_hit_and_keeps_every_reference() {
    let pool = old_database().await;
    let entries = entry_snapshot(&pool).await;
    let sources = source_snapshot(&pool).await;
    assert_eq!(entries.len(), 3);
    let old_indexes = entry_indexes(&pool).await;
    let old_triggers = strings(
        &pool,
        "SELECT name FROM sqlite_master WHERE type = 'trigger' ORDER BY name",
    )
    .await;
    assert_eq!(hits(&pool, "wal").await, [1]);
    assert_eq!(hits(&pool, "hooks").await, [3]);
    refused(&pool, "UPDATE memory_sources SET kind = 'skills'").await;
    refused(
        &pool,
        &entry_sql(9, 0x29, "global", "NULL, NULL", "journal", "Day", "Log", ""),
    )
    .await;

    sqlx::migrate!("./migrations").run(&pool).await.unwrap();

    assert_eq!(
        entry_snapshot(&pool).await,
        entries,
        "entries are copied as they were"
    );
    assert_eq!(
        source_snapshot(&pool).await,
        sources,
        "sources are copied as they were"
    );
    assert_eq!(
        hits(&pool, "wal").await,
        [1],
        "the search still finds old entries"
    );
    assert_eq!(hits(&pool, "hooks").await, [3]);
    run(
        &pool,
        "INSERT INTO memory_search (memory_search) VALUES ('integrity-check')",
    )
    .await;
    assert_eq!(
        number(&pool, "SELECT count(*) FROM pragma_foreign_key_check").await,
        0
    );
    assert_eq!(number(&pool, "PRAGMA foreign_keys").await, 1);
    assert_eq!(entry_indexes(&pool).await, old_indexes);
    assert_eq!(
        strings(
            &pool,
            "SELECT name FROM sqlite_master WHERE type = 'trigger' ORDER BY name"
        )
        .await,
        old_triggers
    );
    assert_eq!(
        strings(
            &pool,
            "SELECT name FROM pragma_table_info('memory_entries') WHERE cid >= 23 ORDER BY cid"
        )
        .await,
        [
            "why",
            "how_to_apply",
            "description",
            "review_at",
            "origin_ref"
        ]
    );
}

#[tokio::test]
async fn the_references_between_entries_sources_boards_and_projects_still_act() {
    let pool = old_database().await;
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();

    run(
        &pool,
        &format!("DELETE FROM memory_sources WHERE id = {}", id(0x10)),
    )
    .await;
    let detached: (Option<Vec<u8>>, Option<String>) =
        sqlx::query_as("SELECT source_id, source_path FROM memory_entries WHERE seq = 2")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(detached.0, None, "a deleted source detaches its entries");
    assert_eq!(detached.1.as_deref(), Some("a.md"));

    run(&pool, &format!("DELETE FROM boards WHERE id = {}", id(2))).await;
    assert_eq!(
        number(&pool, "SELECT count(*) FROM memory_entries WHERE seq = 3").await,
        0
    );
    assert!(
        hits(&pool, "hooks").await.is_empty(),
        "the delete trigger keeps the index in step"
    );
    refused(
        &pool,
        &format!(
            "UPDATE memory_entries SET board_id = {}, scope = 'board' WHERE seq = 1",
            id(9)
        ),
    )
    .await;
    refused(
        &pool,
        &format!(
            "UPDATE memory_entries SET project_id = {} WHERE seq = 2",
            id(9)
        ),
    )
    .await;
}

#[tokio::test]
async fn seqs_stay_unused_and_the_triggers_keep_the_search_index_current() {
    let pool = old_database().await;
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();

    run(
        &pool,
        "INSERT INTO memory_entries (id, scope, kind, state, title, body, origin, \
         created_at, updated_at) VALUES (X'30303030303030303030303030303030', 'global', 'rule', \
         'active', 'Fresh', 'Brand new lesson', 'person', 1, 1)",
    )
    .await;
    assert_eq!(
        number(&pool, "SELECT max(seq) FROM memory_entries").await,
        5,
        "seq 4 is not reused"
    );
    assert_eq!(hits(&pool, "lesson").await, [5]);
    run(
        &pool,
        "UPDATE memory_entries SET body = 'Changed words' WHERE seq = 5",
    )
    .await;
    assert_eq!(hits(&pool, "lesson").await, Vec::<i64>::new());
    assert_eq!(hits(&pool, "words").await, [5]);
    run(&pool, "DELETE FROM memory_entries WHERE seq = 5").await;
    assert_eq!(hits(&pool, "words").await, Vec::<i64>::new());
    run(
        &pool,
        "INSERT INTO memory_search (memory_search) VALUES ('integrity-check')",
    )
    .await;
}

#[tokio::test]
async fn the_new_kinds_and_fields_are_accepted_and_their_limits_hold() {
    let pool = old_database().await;
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();

    run(
        &pool,
        &entry_sql(
            10,
            0x31,
            "project",
            &format!("{}, NULL", id(1)),
            "journal",
            "2026-12-12",
            "Day log",
            "",
        ),
    )
    .await;
    run(
        &pool,
        &format!(
            "INSERT INTO memory_sources (id, kind, path, scope, created_at, updated_at) \
         VALUES ({}, 'skills', '/skills', 'global', 1, 1)",
            id(0x12)
        ),
    )
    .await;
    refused(
        &pool,
        &entry_sql(11, 0x32, "global", "NULL, NULL", "diary", "Day", "Log", ""),
    )
    .await;
    refused(
        &pool,
        &format!(
            "INSERT INTO memory_sources (id, kind, path, scope, created_at, updated_at) \
         VALUES ({}, 'zip', '/zip', 'global', 1, 1)",
            id(0x13)
        ),
    )
    .await;
    run(
        &pool,
        &format!(
            "INSERT INTO memory_sources (id, kind, path, scope, created_at, updated_at) \
         VALUES ({}, 'scripts', '/scripts', 'global', 1, 1)",
            id(0x14)
        ),
    )
    .await;

    let set = |column: &str, value: &str| {
        format!("UPDATE memory_entries SET {column} = {value} WHERE seq = 1")
    };
    let text = |units: usize| format!("'{}'", "x".repeat(units));
    for column in ["why", "how_to_apply"] {
        run(&pool, &set(column, &text(4096))).await;
        refused(&pool, &set(column, &text(4097))).await;
        refused(&pool, &set(column, "''")).await;
    }
    run(&pool, &set("description", &text(300))).await;
    refused(&pool, &set("description", &text(301))).await;
    refused(&pool, &set("description", "''")).await;
    run(&pool, &set("origin_ref", "'run:abc'")).await;
    refused(&pool, &set("origin_ref", &text(201))).await;
    run(&pool, &set("review_at", "12345")).await;
    let row: (i64, i64, String) = sqlx::query_as(
        "SELECT length(why), review_at, origin_ref FROM memory_entries WHERE seq = 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(row, (4096, 12345, String::from("run:abc")));
}

#[tokio::test]
async fn versions_usage_and_search_gaps_hold_their_rules() {
    let pool = old_database().await;
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    let (a, b) = (id(0x21), id(0x22));

    run(&pool, &format!(
        "INSERT INTO memory_versions (entry_id, version, state_json, by_kind, by_id, created_at) \
         VALUES ({a}, 1, '{{\"title\":\"old\"}}', 'agent', 'run:r1', 10)"
    )).await;
    run(
        &pool,
        &format!(
            "INSERT INTO memory_versions (entry_id, version, state_json, by_kind, created_at) \
         VALUES ({a}, 2, '{{}}', 'person', 11)"
        ),
    )
    .await;
    for bad in [
        format!("({a}, 1, '{{}}', 'agent', 'x', 12)"),
        format!("({a}, 3, 'not json', 'agent', 'x', 12)"),
        format!("({a}, 3, '{{}}', 'person', 'anna', 12)"),
        format!("({a}, 3, '{{}}', 'session', NULL, 12)"),
        format!("({a}, 3, '{{}}', 'robot', 'x', 12)"),
        format!("({a}, 0, '{{}}', 'agent', 'x', 12)"),
        format!("({}, 1, '{{}}', 'agent', 'x', 12)", id(0x77)),
    ] {
        refused(&pool, &format!(
            "INSERT INTO memory_versions (entry_id, version, state_json, by_kind, by_id, created_at) VALUES {bad}"
        )).await;
    }

    run(
        &pool,
        &format!("INSERT INTO memory_usage (entry_id, count, last_used_at) VALUES ({a}, 3, 9)"),
    )
    .await;
    refused(
        &pool,
        &format!("INSERT INTO memory_usage (entry_id, count, last_used_at) VALUES ({a}, 1, 9)"),
    )
    .await;
    refused(
        &pool,
        &format!("INSERT INTO memory_usage (entry_id, count, last_used_at) VALUES ({b}, -1, 9)"),
    )
    .await;

    run(&pool, "INSERT INTO memory_search_gaps (query, scope, count, last_seen_at) VALUES ('wal', 'global', 2, 9)").await;
    run(&pool, "INSERT INTO memory_search_gaps (query, scope, last_seen_at) VALUES ('wal', 'project:ARC', 9)").await;
    refused(
        &pool,
        "INSERT INTO memory_search_gaps (query, scope, last_seen_at) VALUES ('wal', 'global', 9)",
    )
    .await;
    refused(&pool, "INSERT INTO memory_search_gaps (query, scope, count, last_seen_at) VALUES ('x', 'global', 0, 9)").await;
    refused(
        &pool,
        "INSERT INTO memory_search_gaps (query, scope, last_seen_at) VALUES ('', 'global', 9)",
    )
    .await;

    run(&pool, &format!("DELETE FROM memory_entries WHERE id = {a}")).await;
    for table in ["memory_versions", "memory_usage"] {
        assert_eq!(
            number(&pool, &format!("SELECT count(*) FROM {table}")).await,
            0,
            "{table} go with their entry"
        );
    }
}

#[tokio::test]
async fn links_hold_their_rules_and_go_with_their_entries() {
    let pool = old_database().await;
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    let (a, b) = (id(0x21), id(0x22));

    let link = |from: &str, kind: &str, to: &str, target: &str| {
        format!(
            "INSERT INTO memory_links (from_entry, kind, to_entry, target, created_at) \
             VALUES ({from}, '{kind}', {to}, {target}, 5)"
        )
    };
    run(&pool, &link(&b, "supersedes", &a, "NULL")).await;
    run(&pool, &link(&a, "supersedes", &b, "NULL")).await;
    for bad in [
        link(&b, "supersedes", &a, "NULL"),
        link(&a, "supersedes", &a, "NULL"),
        link(&a, "supersedes", &id(0x23), "'x'"),
        link(&a, "supersedes", "NULL", "NULL"),
        // a code link names its repository, which the rules of the later migration check
        link(&a, "symbol", "NULL", "'store::Store'"),
        link(&a, "file", "NULL", "'crates/store/src/lib.rs'"),
        link(&a, "symbol", &b, "'other'"),
        link(&a, "symbol", "NULL", "NULL"),
        link(&a, "symbol", "NULL", "''"),
        link(&a, "mentions", &b, "NULL"),
        link(&id(0x77), "file", "NULL", "'x'"),
        link(&a, "supersedes", &id(0x77), "NULL"),
    ] {
        refused(&pool, &bad).await;
    }

    run(&pool, &format!("DELETE FROM memory_entries WHERE id = {b}")).await;
    assert_eq!(
        number(
            &pool,
            "SELECT count(*) FROM memory_links WHERE to_entry IS NOT NULL"
        )
        .await,
        0
    );
    run(&pool, &format!("DELETE FROM memory_entries WHERE id = {a}")).await;
    assert_eq!(number(&pool, "SELECT count(*) FROM memory_links").await, 0);
    assert_eq!(
        number(&pool, "SELECT count(*) FROM pragma_foreign_key_check").await,
        0
    );
}

#[tokio::test]
async fn pruning_reads_versions_through_indexes() {
    let pool = old_database().await;
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();

    let plan = |sql: &str| {
        let sql = format!("EXPLAIN QUERY PLAN {sql}");
        let pool = pool.clone();
        async move {
            sqlx::query(sqlx::AssertSqlSafe(sql))
                .fetch_all(&pool)
                .await
                .unwrap()
                .iter()
                .map(|row| row.get::<String, _>("detail"))
                .collect::<Vec<_>>()
                .join("; ")
        }
    };
    let age = plan("SELECT entry_id, version FROM memory_versions WHERE created_at < 5").await;
    assert!(age.contains("ix_memory_versions_created"), "{age}");
    let count = plan(&format!(
        "SELECT version FROM memory_versions WHERE entry_id = {} ORDER BY version DESC LIMIT 1 OFFSET 50",
        id(0x21)
    ))
    .await;
    assert!(
        count.contains("sqlite_autoindex_memory_versions_1"),
        "{count}"
    );
    assert!(!count.contains("TEMP B-TREE"), "{count}");
}

#[tokio::test]
async fn a_project_may_hold_its_normalized_remote_and_the_remote_is_indexed() {
    let pool = old_database().await;
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();

    assert_eq!(
        number(
            &pool,
            "SELECT count(*) FROM projects WHERE remote_url IS NULL"
        )
        .await,
        1,
        "existing projects start without a remote"
    );
    run(
        &pool,
        &format!(
            "UPDATE projects SET remote_url = 'github.com/acme/arc' WHERE id = {}",
            id(1)
        ),
    )
    .await;
    refused(
        &pool,
        &format!("UPDATE projects SET remote_url = '' WHERE id = {}", id(1)),
    )
    .await;
    let detail: String = sqlx::query(
        "EXPLAIN QUERY PLAN SELECT id FROM projects WHERE remote_url = 'github.com/acme/arc'",
    )
    .fetch_one(&pool)
    .await
    .unwrap()
    .get("detail");
    assert!(detail.contains("ix_projects_remote_url"), "{detail}");
}

const SCRIPT: &str = include_str!("../migrations/20261212000000_memory_v2.sql");

async fn schema_snapshot(pool: &SqlitePool) -> Vec<String> {
    strings(
        pool,
        "SELECT type || ':' || name || ':' || tbl_name || ':' || ifnull(sql, '') \
         FROM sqlite_master ORDER BY 1",
    )
    .await
}

async fn new_table_rows(pool: &SqlitePool) -> Vec<String> {
    let mut rows = Vec::new();
    for sql in [
        "SELECT json_array(hex(entry_id), version, state_json, by_kind, by_id, created_at) \
         FROM memory_versions ORDER BY 1",
        "SELECT json_array(hex(entry_id), count, last_used_at) FROM memory_usage ORDER BY 1",
        "SELECT json_array(query, scope, count, last_seen_at) FROM memory_search_gaps ORDER BY 1",
        "SELECT json_array(id, hex(from_entry), kind, hex(to_entry), target, created_at) \
         FROM memory_links ORDER BY 1",
        "SELECT name || ':' || seq FROM sqlite_sequence ORDER BY 1",
    ] {
        rows.extend(strings(pool, sql).await);
    }
    rows
}

#[tokio::test]
async fn a_crash_before_sqlx_records_the_migration_makes_a_rerun_that_loses_nothing() {
    let pool = old_database().await;
    through_scripts().run(&pool).await.unwrap();
    let (a, b) = (id(0x21), id(0x22));
    run(
        &pool,
        &format!(
            "INSERT INTO memory_versions (entry_id, version, state_json, by_kind, created_at) \
             VALUES ({a}, 1, '{{}}', 'person', 10)"
        ),
    )
    .await;
    run(
        &pool,
        &format!("INSERT INTO memory_usage (entry_id, count, last_used_at) VALUES ({a}, 3, 9)"),
    )
    .await;
    run(
        &pool,
        "INSERT INTO memory_search_gaps (query, scope, last_seen_at) VALUES ('wal', 'global', 9)",
    )
    .await;
    run(
        &pool,
        &format!(
            "INSERT INTO memory_links (from_entry, kind, to_entry, created_at) \
             VALUES ({b}, 'supersedes', {a}, 5)"
        ),
    )
    .await;
    let entries = entry_snapshot(&pool).await;
    let sources = source_snapshot(&pool).await;
    let schema = schema_snapshot(&pool).await;
    let rows = new_table_rows(&pool).await;

    for _ in 0..2 {
        // the script ran and committed, but the record of it never reached the table
        run(
            &pool,
            &format!(
                "DELETE FROM _sqlx_migrations WHERE version IN ({MIGRATION}, {SCRIPTS_MIGRATION})"
            ),
        )
        .await;
        through_scripts().run(&pool).await.unwrap();

        assert_eq!(entry_snapshot(&pool).await, entries);
        assert_eq!(source_snapshot(&pool).await, sources);
        assert_eq!(new_table_rows(&pool).await, rows);
        assert_eq!(schema_snapshot(&pool).await, schema);
        assert_eq!(hits(&pool, "wal").await, [1]);
        assert_eq!(hits(&pool, "hooks").await, [3]);
        run(
            &pool,
            "INSERT INTO memory_search (memory_search) VALUES ('integrity-check')",
        )
        .await;
        assert_eq!(
            number(&pool, "SELECT count(*) FROM pragma_foreign_key_check").await,
            0
        );
        assert_eq!(number(&pool, "PRAGMA foreign_keys").await, 1);
        assert_eq!(
            number(
                &pool,
                &format!("SELECT count(*) FROM _sqlx_migrations WHERE version = {MIGRATION} AND success = 1")
            )
            .await,
            1
        );
    }
}

#[tokio::test]
async fn the_script_alone_runs_twice_on_an_upgraded_database() {
    let pool = old_database().await;
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    let entries = entry_snapshot(&pool).await;
    for _ in 0..2 {
        sqlx::raw_sql(sqlx::AssertSqlSafe(SCRIPT.to_owned()))
            .execute(&pool)
            .await
            .unwrap();
    }
    assert_eq!(entry_snapshot(&pool).await, entries);
    assert_eq!(hits(&pool, "wal").await, [1]);
}

#[tokio::test]
async fn tables_left_by_an_earlier_attempt_do_not_block_the_upgrade() {
    let pool = old_database().await;
    run(&pool, "CREATE TABLE memory_entries_new (x INTEGER)").await;
    run(&pool, "CREATE TABLE memory_sources_new (y INTEGER)").await;
    let entries = entry_snapshot(&pool).await;
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    assert_eq!(entry_snapshot(&pool).await, entries);
    assert_eq!(
        number(
            &pool,
            "SELECT count(*) FROM sqlite_master WHERE name IN ('memory_entries_new', 'memory_sources_new')"
        )
        .await,
        0
    );
}

#[tokio::test]
async fn a_dangling_row_of_another_table_does_not_block_the_upgrade() {
    let pool = old_database().await;
    run(&pool, "PRAGMA foreign_keys = OFF").await;
    run(
        &pool,
        &format!(
            "INSERT INTO boards (id, project_id, name, owner_id, created_at, updated_at) \
             VALUES ({}, {}, 'Orphan', {}, 1, 1)",
            id(0x50),
            id(0x77),
            id(0xa0)
        ),
    )
    .await;
    run(&pool, "PRAGMA foreign_keys = ON").await;
    let entries = entry_snapshot(&pool).await;

    sqlx::migrate!("./migrations").run(&pool).await.unwrap();

    assert_eq!(entry_snapshot(&pool).await, entries);
    assert_eq!(
        number(
            &pool,
            "SELECT count(*) FROM pragma_foreign_key_check('boards')"
        )
        .await,
        1,
        "the unrelated row is left as it was"
    );
}

#[tokio::test]
async fn a_dangling_source_reference_stops_the_upgrade_and_a_retry_after_the_fix_works() {
    let dir = nullradix_testkit::tempdir();
    let path = dir.path().join("nullradix.db");
    let pool = file_pool(&path).await;
    fill_old_database(&pool).await;
    run(&pool, "PRAGMA foreign_keys = OFF").await;
    run(
        &pool,
        &format!(
            "UPDATE memory_entries SET source_id = {} WHERE seq = 1",
            id(0x66)
        ),
    )
    .await;
    run(&pool, "PRAGMA foreign_keys = ON").await;
    let entries = entry_snapshot(&pool).await;
    let sources = source_snapshot(&pool).await;
    let schema = schema_snapshot(&pool).await;
    let applied = number(&pool, "SELECT count(*) FROM _sqlx_migrations").await;

    let failed = sqlx::migrate!("./migrations").run(&pool).await;
    assert!(
        failed.is_err(),
        "a dangling reference must stop the upgrade"
    );
    // the daemon exits on this error; closing the connection ends the open transaction
    pool.close().await;

    let pool = file_pool(&path).await;
    assert_eq!(
        schema_snapshot(&pool).await,
        schema,
        "the database is unchanged"
    );
    assert_eq!(entry_snapshot(&pool).await, entries);
    assert_eq!(source_snapshot(&pool).await, sources);
    assert_eq!(
        number(&pool, "SELECT count(*) FROM _sqlx_migrations").await,
        applied
    );
    assert_eq!(
        number(
            &pool,
            &format!("SELECT count(*) FROM _sqlx_migrations WHERE version = {MIGRATION}")
        )
        .await,
        0,
        "nothing records the failed migration"
    );
    assert_eq!(number(&pool, "PRAGMA foreign_keys").await, 1);

    run(
        &pool,
        "UPDATE memory_entries SET source_id = NULL WHERE seq = 1",
    )
    .await;
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();

    assert_eq!(
        number(&pool, "SELECT count(*) FROM memory_entries").await,
        3
    );
    assert_eq!(hits(&pool, "wal").await, [1]);
    assert_eq!(
        number(
            &pool,
            &format!(
                "SELECT count(*) FROM _sqlx_migrations WHERE version = {MIGRATION} AND success = 1"
            )
        )
        .await,
        1
    );
    run(
        &pool,
        &format!(
            "INSERT INTO memory_sources (id, kind, path, scope, created_at, updated_at) \
             VALUES ({}, 'skills', '/skills', 'global', 1, 1)",
            id(0x12)
        ),
    )
    .await;
}

#[tokio::test]
async fn the_scripts_migration_reruns_without_losing_a_source_or_the_link_of_its_entry() {
    let pool = old_database().await;
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    run(
        &pool,
        &format!(
            "INSERT INTO memory_sources (id, kind, path, scope, created_at, updated_at) \
             VALUES ({}, 'scripts', '/scripts', 'global', 1, 1)",
            id(0x41)
        ),
    )
    .await;
    run(
        &pool,
        &format!(
            "UPDATE memory_entries SET source_id = {}, source_path = 'a.sh', source_hash = '{HASH}' \
             WHERE seq = 1",
            id(0x41)
        ),
    )
    .await;
    let sources = source_snapshot(&pool).await;
    let linked = number(
        &pool,
        "SELECT count(*) FROM memory_entries WHERE source_id IS NOT NULL",
    )
    .await;
    for _ in 0..2 {
        run(
            &pool,
            &format!("DELETE FROM _sqlx_migrations WHERE version = {SCRIPTS_MIGRATION}"),
        )
        .await;
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        assert_eq!(source_snapshot(&pool).await, sources);
        assert_eq!(
            number(
                &pool,
                "SELECT count(*) FROM memory_entries WHERE source_id IS NOT NULL"
            )
            .await,
            linked
        );
        assert_eq!(
            number(&pool, "SELECT count(*) FROM pragma_foreign_key_check").await,
            0
        );
        assert_eq!(number(&pool, "PRAGMA foreign_keys").await, 1);
    }
    refused(
        &pool,
        &format!(
            "INSERT INTO memory_sources (id, kind, path, scope, created_at, updated_at) \
             VALUES ({}, 'zip', '/zip', 'global', 1, 1)",
            id(0x42)
        ),
    )
    .await;
}
