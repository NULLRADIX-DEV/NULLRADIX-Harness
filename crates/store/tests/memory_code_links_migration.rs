#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

use std::borrow::Cow;

use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};

const MIGRATION: i64 = 20_261_213_000_100;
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

fn before() -> Migrator {
    let kept = sqlx::migrate!("./migrations")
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

async fn number(pool: &SqlitePool, sql: &str) -> i64 {
    sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
        .fetch_one(pool)
        .await
        .unwrap()
        .get(0)
}

async fn names(pool: &SqlitePool, sql: &str) -> Vec<String> {
    sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
        .fetch_all(pool)
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect()
}

fn entry(seq: i64, key: u8) -> String {
    format!(
        "INSERT INTO memory_entries (seq, id, scope, kind, state, title, body, tags, always, \
         origin, created_at, updated_at, version) VALUES ({seq}, {}, 'global', 'knowledge', \
         'active', 'Entry {seq}', 'Body', '', 0, 'person', 100, 200, 1)",
        id(key)
    )
}

/// The schema before the migration, with entries, links of both old shapes and a symbol.
async fn old_database() -> SqlitePool {
    let pool = pool().await;
    before().run(&pool).await.unwrap();
    run(&pool, &entry(1, 0x21)).await;
    run(&pool, &entry(2, 0x22)).await;
    run(
        &pool,
        &format!(
            "INSERT INTO memory_links (id, from_entry, kind, to_entry, created_at) \
             VALUES (7, {}, 'supersedes', {}, 11)",
            id(0x21),
            id(0x22)
        ),
    )
    .await;
    // the old table took code links without a repository; nothing wrote them
    for (kind, target) in [("symbol", "store::Store"), ("file", "src/lib.rs")] {
        run(
            &pool,
            &format!(
                "INSERT INTO memory_links (from_entry, kind, target, created_at) \
                 VALUES ({}, '{kind}', '{target}', 12)",
                id(0x21)
            ),
        )
        .await;
    }
    run(
        &pool,
        &format!(
            "INSERT INTO repositories (id, name, created_at, updated_at) \
             VALUES ({}, 'arches', 1, 1)",
            id(0x31)
        ),
    )
    .await;
    run(
        &pool,
        &format!(
            "INSERT INTO code_indexes (id, repository_id, root, state, created_at, updated_at) \
             VALUES (1, {}, '/work/arches', 'idle', 1, 1)",
            id(0x31)
        ),
    )
    .await;
    run(
        &pool,
        &format!(
            "INSERT INTO code_files (id, index_id, path, language, hash, size) \
             VALUES (1, 1, 'src/lib.rs', 'rust', '{HASH}', 10)"
        ),
    )
    .await;
    run(
        &pool,
        "INSERT INTO code_symbols (file_id, kind, name, qualified_name, start_line, end_line, \
         signature, doc) VALUES (1, 'function', 'a', 'arches::a', 1, 3, 'fn a()', '')",
    )
    .await;
    pool
}

#[tokio::test]
async fn supersedes_links_survive_and_old_code_links_are_dropped() {
    let pool = old_database().await;
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    assert_eq!(
        names(
            &pool,
            "SELECT json_array(id, hex(from_entry), kind, hex(to_entry), created_at) \
             FROM memory_links"
        )
        .await,
        vec![format!(
            "[7,\"{}\",\"supersedes\",\"{}\",11]",
            "21".repeat(16).to_uppercase(),
            "22".repeat(16).to_uppercase()
        )]
    );
    assert_eq!(
        number(&pool, "SELECT count(*) FROM pragma_foreign_key_check").await,
        0
    );
}

#[tokio::test]
async fn symbols_read_before_have_no_body_hash_and_new_ones_need_a_sha256() {
    let pool = old_database().await;
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    assert_eq!(
        number(
            &pool,
            "SELECT count(*) FROM code_symbols WHERE body_hash IS NULL"
        )
        .await,
        1
    );
    let insert = |hash: &str| {
        format!(
            "INSERT INTO code_symbols (file_id, kind, name, qualified_name, start_line, \
             end_line, signature, doc, body_hash) VALUES (1, 'function', 'b', 'arches::b', 5, 6, \
             'fn b()', '', {hash})"
        )
    };
    run(&pool, &insert(&format!("'{HASH}'"))).await;
    run(&pool, &insert("NULL")).await;
    refused(&pool, &insert("'abc'")).await;
    refused(&pool, &insert("''")).await;
}

#[tokio::test]
async fn the_rebuilt_table_keeps_its_indexes_and_the_links_go_with_their_repository() {
    let pool = old_database().await;
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    assert_eq!(
        names(
            &pool,
            "SELECT name FROM pragma_index_list('memory_links') WHERE name LIKE 'ux_%' \
             OR name LIKE 'ix_%' ORDER BY name"
        )
        .await,
        vec![
            "ix_memory_links_code_target",
            "ix_memory_links_to",
            "ux_memory_links_code",
            "ux_memory_links_entry",
        ]
    );
    let link = |target: &str, repository: &str| {
        format!(
            "INSERT INTO memory_links (from_entry, kind, target, created_at, repository_id, \
             fingerprint) VALUES ({}, 'file', '{target}', 5, {repository}, '{HASH}')",
            id(0x21)
        )
    };
    run(&pool, &link("src/lib.rs", &id(0x31))).await;
    refused(&pool, &link("src/lib.rs", &id(0x31))).await;
    refused(&pool, &link("src/lib.rs", &id(0x99))).await;
    run(
        &pool,
        &format!(
            "UPDATE memory_links SET missing_at = 77 WHERE repository_id = {}",
            id(0x31)
        ),
    )
    .await;
    run(
        &pool,
        &format!("DELETE FROM repositories WHERE id = {}", id(0x31)),
    )
    .await;
    assert_eq!(
        number(
            &pool,
            "SELECT count(*) FROM memory_links WHERE kind <> 'supersedes'"
        )
        .await,
        0
    );
    assert_eq!(number(&pool, "SELECT count(*) FROM memory_links").await, 1);
}

#[tokio::test]
async fn code_links_hold_their_rules() {
    let pool = old_database().await;
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    let (a, b, repository) = (id(0x21), id(0x22), id(0x31));
    let code = |kind: &str, target: &str, symbol: &str, repo: &str, hash: &str| {
        format!(
            "INSERT INTO memory_links (from_entry, kind, target, created_at, repository_id, \
             symbol_name, fingerprint) VALUES ({a}, '{kind}', {target}, 5, {repo}, {symbol}, {hash})"
        )
    };
    let hash = format!("'{HASH}'");
    run(
        &pool,
        &code(
            "symbol",
            "'src/lib.rs'",
            "'store::Store'",
            &repository,
            &hash,
        ),
    )
    .await;
    run(
        &pool,
        &code("file", "'src/lib.rs'", "NULL", &repository, &hash),
    )
    .await;
    for bad in [
        // the same target twice
        code(
            "symbol",
            "'src/lib.rs'",
            "'store::Store'",
            &repository,
            &hash,
        ),
        code("file", "'src/lib.rs'", "NULL", &repository, &hash),
        // a symbol link names the symbol, a file link none
        code("symbol", "'src/other.rs'", "NULL", &repository, &hash),
        code(
            "file",
            "'src/other.rs'",
            "'store::Store'",
            &repository,
            &hash,
        ),
        // a repository that exists, a fingerprint that is a hash, a name that fits
        code("file", "'src/other.rs'", "NULL", &id(0x78), &hash),
        code("file", "'src/other.rs'", "NULL", "NULL", &hash),
        code("file", "'src/other.rs'", "NULL", &repository, "NULL"),
        code("file", "'src/other.rs'", "NULL", &repository, "'abc'"),
        code("symbol", "'src/other.rs'", "''", &repository, &hash),
        code(
            "symbol",
            "'src/other.rs'",
            &format!("'{}'", "s".repeat(1001)),
            &repository,
            &hash,
        ),
        code("file", "NULL", "NULL", &repository, &hash),
        // a link to an entry that is no code link, and an unknown kind
        format!(
            "INSERT INTO memory_links (from_entry, kind, to_entry, created_at, repository_id, \
             fingerprint) VALUES ({a}, 'file', {b}, 5, {repository}, {hash})"
        ),
        code("mentions", "'src/other.rs'", "NULL", &repository, &hash),
        // a supersedes link names no repository, target or fingerprint
        format!(
            "INSERT INTO memory_links (from_entry, kind, to_entry, created_at, repository_id) \
             VALUES ({b}, 'supersedes', {a}, 5, {repository})"
        ),
        format!(
            "INSERT INTO memory_links (from_entry, kind, to_entry, created_at, fingerprint) \
             VALUES ({b}, 'supersedes', {a}, 5, {hash})"
        ),
        format!(
            "INSERT INTO memory_links (from_entry, kind, to_entry, created_at, missing_at) \
             VALUES ({b}, 'supersedes', {a}, 5, 9)"
        ),
    ] {
        refused(&pool, &bad).await;
    }
    // the same path in another repository is another target
    run(
        &pool,
        &format!(
            "INSERT INTO repositories (id, name, created_at, updated_at) VALUES ({}, 'o', 1, 1)",
            id(0x32)
        ),
    )
    .await;
    run(
        &pool,
        &code("file", "'src/lib.rs'", "NULL", &id(0x32), &hash),
    )
    .await;
    run(&pool, &format!("DELETE FROM memory_entries WHERE id = {a}")).await;
    assert_eq!(number(&pool, "SELECT count(*) FROM memory_links").await, 0);
}
