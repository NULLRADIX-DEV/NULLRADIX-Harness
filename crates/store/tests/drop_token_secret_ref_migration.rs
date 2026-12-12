#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "integration tests fail loudly"
)]

use std::borrow::Cow;

use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};

const MIGRATION: i64 = 20_261_211_000_000;
const DEFAULT_ID: [u8; 16] = [
    0x01, 0x9a, 0x00, 0x00, 0x00, 0x00, 0x70, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
];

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

/// The migrations up to and including the one under test, so later ones change nothing it checks.
fn through_migration() -> Migrator {
    let all = sqlx::migrate!("./migrations");
    let kept = all
        .migrations
        .iter()
        .filter(|migration| migration.version <= MIGRATION)
        .cloned()
        .collect::<Vec<_>>();
    Migrator {
        migrations: Cow::Owned(kept),
        ..Migrator::DEFAULT
    }
}

async fn columns(pool: &SqlitePool) -> Vec<String> {
    sqlx::query(
        "SELECT name || ':' || type || ':' || \"notnull\" || ':' || ifnull(dflt_value, '-') || ':' || pk \
         FROM pragma_table_info('claude_accounts')",
    )
    .fetch_all(pool)
    .await
    .unwrap()
    .iter()
    .map(|row| row.get(0))
    .collect()
}

async fn schema_objects(pool: &SqlitePool) -> Vec<String> {
    sqlx::query("SELECT type || ':' || name || ':' || tbl_name FROM sqlite_master ORDER BY 1")
        .fetch_all(pool)
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect()
}

async fn foreign_keys_to_accounts(pool: &SqlitePool) -> Vec<String> {
    let tables: Vec<String> =
        sqlx::query("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
            .fetch_all(pool)
            .await
            .unwrap()
            .iter()
            .map(|row| row.get(0))
            .collect();
    let mut found = Vec::new();
    for table in tables {
        let rows = sqlx::query(
            "SELECT \"from\" || '>' || \"table\" || '.' || \"to\" || ' ' || on_delete \
             FROM pragma_foreign_key_list(?)",
        )
        .bind(&table)
        .fetch_all(pool)
        .await
        .unwrap();
        for row in rows {
            let key: String = row.get(0);
            if key.contains(">claude_accounts.") {
                found.push(format!("{table}: {key}"));
            }
        }
    }
    found
}

async fn insert_account(pool: &SqlitePool, id: u8, slug: &str, reference: Option<&str>) {
    sqlx::query(
        "INSERT INTO claude_accounts (id, slug, name, config_dir, position, token_secret_ref, \
         created_at, updated_at, version) VALUES (?, ?, ?, ?, ?, ?, 10, 20, 3)",
    )
    .bind(vec![id; 16])
    .bind(slug)
    .bind(format!("Name {id}"))
    .bind(format!("/accounts/{slug}"))
    .bind(i64::from(id))
    .bind(reference)
    .execute(pool)
    .await
    .unwrap();
}

async fn insert_secret(pool: &SqlitePool, account: &[u8], purpose: &str, version: i64, fill: u8) {
    sqlx::query(
        "INSERT INTO account_secrets (account_id, purpose, key_version, nonce, ciphertext, \
         created_at, updated_at) VALUES (?, ?, ?, ?, ?, 11, 12)",
    )
    .bind(account)
    .bind(purpose)
    .bind(version)
    .bind(vec![fill; 24])
    .bind(vec![fill; 40])
    .execute(pool)
    .await
    .unwrap();
}

async fn secret_rows(pool: &SqlitePool) -> i64 {
    sqlx::query("SELECT count(*) FROM account_secrets")
        .fetch_one(pool)
        .await
        .unwrap()
        .get(0)
}

async fn vault_rows(pool: &SqlitePool) -> i64 {
    sqlx::query("SELECT count(*) FROM secret_vault")
        .fetch_one(pool)
        .await
        .unwrap()
        .get(0)
}

async fn old_database() -> SqlitePool {
    let pool = pool().await;
    before_migration().run(&pool).await.unwrap();
    insert_account(&pool, 1, "max", Some("account-token/old")).await;
    insert_account(&pool, 2, "pro", None).await;
    sqlx::query(
        "INSERT INTO secret_vault (id, vault_id, key_version, canary_nonce, canary, created_at) \
         VALUES (1, ?, 2, ?, ?, 9)",
    )
    .bind(vec![7_u8; 16])
    .bind(vec![8_u8; 24])
    .bind(vec![9_u8; 33])
    .execute(&pool)
    .await
    .unwrap();
    insert_secret(&pool, &[1; 16], "run-token", 2, 0xA1).await;
    insert_secret(&pool, &[2; 16], "run-token", 2, 0xB2).await;
    insert_secret(&pool, &[2; 16], "api-key", 2, 0xC3).await;
    pool
}

#[tokio::test]
async fn the_column_is_gone_and_every_other_column_stays_as_it_was() {
    let pool = old_database().await;
    let before = columns(&pool).await;
    assert!(
        before
            .iter()
            .any(|column| column.starts_with("token_secret_ref:"))
    );
    let objects = schema_objects(&pool).await;
    let references = foreign_keys_to_accounts(&pool).await;
    assert!(
        references
            .iter()
            .any(|key| key.starts_with("account_secrets:"))
    );

    through_migration().run(&pool).await.unwrap();

    let after = columns(&pool).await;
    let expected: Vec<String> = before
        .into_iter()
        .filter(|column| !column.starts_with("token_secret_ref:"))
        .collect();
    assert_eq!(after, expected);
    assert_eq!(schema_objects(&pool).await, objects);
    assert_eq!(foreign_keys_to_accounts(&pool).await, references);
    let broken = sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert!(broken.is_empty());
    let integrity: String = sqlx::query("PRAGMA integrity_check")
        .fetch_one(&pool)
        .await
        .unwrap()
        .get(0);
    assert_eq!(integrity, "ok");
}

#[tokio::test]
async fn accounts_vault_and_secrets_survive_with_kinds_versions_and_ciphertext() {
    let pool = old_database().await;
    through_migration().run(&pool).await.unwrap();

    let accounts = sqlx::query(
        "SELECT id, slug, kind, name, config_dir, enabled, is_fallback, position, \
         limit_five_hour_pct, limit_week_pct, created_at, updated_at, version \
         FROM claude_accounts ORDER BY position",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(accounts.len(), 3);
    let slugs: Vec<String> = accounts.iter().map(|row| row.get("slug")).collect();
    assert_eq!(slugs, ["default", "max", "pro"]);
    let max = &accounts[1];
    assert_eq!(max.get::<Vec<u8>, _>("id"), vec![1_u8; 16]);
    assert_eq!(max.get::<String, _>("kind"), "claude");
    assert_eq!(max.get::<String, _>("name"), "Name 1");
    assert_eq!(max.get::<String, _>("config_dir"), "/accounts/max");
    assert_eq!(max.get::<i64, _>("version"), 3);
    assert_eq!(max.get::<i64, _>("created_at"), 10);
    assert_eq!(max.get::<i64, _>("updated_at"), 20);

    let vault = sqlx::query("SELECT vault_id, key_version, canary_nonce, canary FROM secret_vault")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(vault.get::<Vec<u8>, _>("vault_id"), vec![7_u8; 16]);
    assert_eq!(vault.get::<i64, _>("key_version"), 2);
    assert_eq!(vault.get::<Vec<u8>, _>("canary"), vec![9_u8; 33]);

    let secrets = sqlx::query(
        "SELECT account_id, purpose, key_version, nonce, ciphertext, created_at, updated_at \
         FROM account_secrets ORDER BY account_id, purpose",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(secrets.len(), 3);
    let found: Vec<(Vec<u8>, String, i64, u8)> = secrets
        .iter()
        .map(|row| {
            let ciphertext: Vec<u8> = row.get("ciphertext");
            assert_eq!(ciphertext.len(), 40);
            assert_eq!(row.get::<Vec<u8>, _>("nonce").len(), 24);
            (
                row.get("account_id"),
                row.get("purpose"),
                row.get("key_version"),
                ciphertext[0],
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            (vec![1_u8; 16], String::from("run-token"), 2, 0xA1),
            (vec![2_u8; 16], String::from("api-key"), 2, 0xC3),
            (vec![2_u8; 16], String::from("run-token"), 2, 0xB2),
        ]
    );
}

#[tokio::test]
async fn the_default_account_survives_and_the_constraints_still_hold() {
    let pool = old_database().await;
    through_migration().run(&pool).await.unwrap();

    let default = sqlx::query(
        "SELECT slug, name, config_dir, enabled, is_fallback, position, kind, version \
         FROM claude_accounts WHERE id = ?",
    )
    .bind(DEFAULT_ID.to_vec())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(default.get::<String, _>("slug"), "default");
    assert_eq!(default.get::<String, _>("name"), "Default");
    assert_eq!(default.get::<Option<String>, _>("config_dir"), None);
    assert_eq!(default.get::<i64, _>("enabled"), 1);
    assert_eq!(default.get::<i64, _>("is_fallback"), 0);
    assert_eq!(default.get::<i64, _>("position"), 0);
    assert_eq!(default.get::<String, _>("kind"), "claude");
    assert_eq!(default.get::<i64, _>("version"), 1);

    let insert = |slug: &'static str, kind: &'static str, dir: Option<&'static str>| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "INSERT INTO claude_accounts (id, slug, kind, name, config_dir, position, \
                 created_at, updated_at) VALUES (?, ?, ?, 'N', ?, 9, 1, 1)",
            )
            .bind(vec![0x55_u8; 16])
            .bind(slug)
            .bind(kind)
            .bind(dir)
            .execute(&pool)
            .await
        }
    };
    assert!(insert("Upper", "claude", Some("/a")).await.is_err(), "slug");
    assert!(insert("max", "claude", Some("/a")).await.is_err(), "unique");
    assert!(insert("ok", "gemini", Some("/a")).await.is_err(), "kind");
    assert!(
        insert("default", "claude", Some("/a")).await.is_err(),
        "default has no folder"
    );
    assert!(insert("ok", "codex", Some("/a")).await.is_ok());
}

#[tokio::test]
async fn deleting_an_account_still_cascades_its_secrets_and_the_key_still_binds() {
    let pool = old_database().await;
    through_migration().run(&pool).await.unwrap();
    assert_eq!(secret_rows(&pool).await, 3);

    sqlx::query("DELETE FROM claude_accounts WHERE id = ?")
        .bind(vec![2_u8; 16])
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(secret_rows(&pool).await, 1);
    let left = sqlx::query("SELECT account_id FROM account_secrets")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(left.get::<Vec<u8>, _>("account_id"), vec![1_u8; 16]);
    assert_eq!(vault_rows(&pool).await, 1);

    let orphan = sqlx::query(
        "INSERT INTO account_secrets (account_id, purpose, key_version, nonce, ciphertext, \
         created_at, updated_at) VALUES (?, 'run-token', 1, ?, ?, 1, 1)",
    )
    .bind(vec![0x77_u8; 16])
    .bind(vec![1_u8; 24])
    .bind(vec![1_u8; 20])
    .execute(&pool)
    .await;
    assert!(orphan.is_err(), "foreign keys stay enforced");
}
