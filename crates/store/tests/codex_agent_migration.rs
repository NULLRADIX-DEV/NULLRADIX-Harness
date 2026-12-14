#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

use std::borrow::Cow;

use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};

const MIGRATION: i64 = 20_261_214_100_000;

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

fn migrator(keep: impl Fn(i64) -> bool) -> Migrator {
    let all = sqlx::migrate!("./migrations");
    let kept = all
        .migrations
        .iter()
        .filter(|migration| keep(migration.version))
        .cloned()
        .collect::<Vec<_>>();
    Migrator {
        migrations: Cow::Owned(kept),
        ..Migrator::DEFAULT
    }
}

/// A store as it was before the migration, with a profile and two runs of the old kind.
async fn old_store() -> SqlitePool {
    let pool = pool().await;
    migrator(|version| version < MIGRATION)
        .run(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO dispatch_profiles (id, name, max_turns, timeout_minutes, position)
         VALUES (randomblob(16), 'old', 10, 10, 9)",
    )
    .execute(&pool)
    .await
    .unwrap();
    for (id, label) in [(1_u8, "plain"), (2, "dispatch")] {
        sqlx::query(
            "INSERT INTO runs (id, label, status, created_at, profile_name, kind)
             VALUES (?, ?, 'succeeded', 1, ?, ?)",
        )
        .bind(vec![id; 16])
        .bind(label)
        .bind((id == 2).then_some("medium"))
        .bind((id == 2).then_some("work"))
        .execute(&pool)
        .await
        .unwrap();
    }
    pool
}

async fn migrated() -> SqlitePool {
    let pool = old_store().await;
    migrator(|version| version <= MIGRATION)
        .run(&pool)
        .await
        .unwrap();
    pool
}

async fn refused(pool: &SqlitePool, sql: &str) -> bool {
    sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
        .execute(pool)
        .await
        .is_err()
}

#[tokio::test]
async fn old_profiles_and_runs_read_as_claude_without_a_fallback() {
    let pool = migrated().await;
    let profiles = sqlx::query("SELECT agent, fallback_profile_id FROM dispatch_profiles")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert!(profiles.len() >= 4);
    for row in profiles {
        assert_eq!(row.get::<String, _>(0), "claude");
        assert_eq!(row.get::<Option<Vec<u8>>, _>(1), None);
    }
    let runs = sqlx::query("SELECT agent_kind, fallback_from FROM runs")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(runs.len(), 2);
    for row in runs {
        assert_eq!(row.get::<String, _>(0), "claude");
        assert_eq!(row.get::<Option<String>, _>(1), None);
    }
}

#[tokio::test]
async fn the_settings_row_gets_the_codex_defaults() {
    let pool = migrated().await;
    let row = sqlx::query(
        "SELECT codex_command, codex_model, codex_effort, codex_extra_args FROM dispatcher_settings",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(row.get::<String, _>(0), "codex");
    assert_eq!(row.get::<Option<String>, _>(1).as_deref(), Some("default"));
    assert_eq!(row.get::<Option<String>, _>(2), None);
    assert_eq!(row.get::<String, _>(3), "[]");
}

#[tokio::test]
async fn the_checks_refuse_other_agents_and_unbounded_values() {
    let pool = migrated().await;
    for sql in [
        "UPDATE dispatch_profiles SET agent = 'opencode'",
        "UPDATE dispatch_profiles SET agent = 'Codex'",
        "UPDATE dispatch_profiles SET fallback_profile_id = id",
        "UPDATE dispatch_profiles SET fallback_profile_id = x'01'",
        "UPDATE runs SET agent_kind = 'opencode'",
        "UPDATE runs SET agent_kind = NULL",
        "UPDATE runs SET fallback_from = ''",
        "UPDATE dispatcher_settings SET codex_command = ''",
        "UPDATE dispatcher_settings SET codex_model = ''",
        "UPDATE dispatcher_settings SET codex_effort = ''",
        "UPDATE dispatcher_settings SET codex_extra_args = 'not json'",
        "UPDATE dispatcher_settings SET codex_extra_args = '{}'",
        "UPDATE dispatcher_settings SET codex_extra_args = NULL",
    ] {
        assert!(refused(&pool, sql).await, "{sql}");
    }
    let long = |len: usize| "x".repeat(len);
    for sql in [
        format!(
            "UPDATE runs SET fallback_from = '{}' WHERE label = 'plain'",
            long(61)
        ),
        format!(
            "UPDATE dispatcher_settings SET codex_command = '{}'",
            long(401)
        ),
        format!(
            "UPDATE dispatcher_settings SET codex_model = '{}'",
            long(101)
        ),
        format!(
            "UPDATE dispatcher_settings SET codex_extra_args = json_array({})",
            vec!["'-x'"; 51].join(", ")
        ),
    ] {
        assert!(refused(&pool, &sql).await, "{sql}");
    }
}

#[tokio::test]
async fn the_checks_take_codex_and_the_limits_themselves() {
    let pool = migrated().await;
    let long = |len: usize| "x".repeat(len);
    for sql in [
        "UPDATE dispatch_profiles SET agent = 'codex'".to_owned(),
        "UPDATE runs SET agent_kind = 'codex', fallback_from = 'medium'".to_owned(),
        format!(
            "UPDATE runs SET fallback_from = '{}' WHERE label = 'plain'",
            long(60)
        ),
        format!(
            "UPDATE dispatcher_settings SET codex_command = '{}', codex_model = '{}'",
            long(400),
            long(100)
        ),
        format!(
            "UPDATE dispatcher_settings SET codex_extra_args = json_array({})",
            vec!["'-x'"; 50].join(", ")
        ),
    ] {
        assert!(!refused(&pool, &sql).await, "{sql}");
    }
}

#[tokio::test]
async fn deleting_a_fallback_profile_clears_the_link() {
    let pool = migrated().await;
    sqlx::query(
        "INSERT INTO dispatch_profiles (id, name, max_turns, timeout_minutes, position)
         VALUES (randomblob(16), 'spare', 10, 10, 10)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE dispatch_profiles
         SET fallback_profile_id = (SELECT id FROM dispatch_profiles WHERE name = 'spare')
         WHERE name = 'old'",
    )
    .execute(&pool)
    .await
    .unwrap();
    let linked: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT fallback_profile_id FROM dispatch_profiles WHERE name = 'old'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(linked.is_some());
    sqlx::query("DELETE FROM dispatch_profiles WHERE name = 'spare'")
        .execute(&pool)
        .await
        .unwrap();
    let linked: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT fallback_profile_id FROM dispatch_profiles WHERE name = 'old'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(linked, None);
}
