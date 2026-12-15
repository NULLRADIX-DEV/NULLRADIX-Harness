#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

use std::borrow::Cow;

use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};

const MIGRATION: i64 = 20_261_215_000_000;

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

/// A store as it was before the migration, with one project.
async fn old_store() -> SqlitePool {
    let pool = pool().await;
    migrator(|version| version < MIGRATION)
        .run(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO projects (id, key, name, created_at, updated_at)
         VALUES (randomblob(16), 'OLD', 'Old', 1, 1)",
    )
    .execute(&pool)
    .await
    .unwrap();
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
async fn existing_projects_keep_asking_for_a_confirmation() {
    let pool = migrated().await;
    let row = sqlx::query("SELECT estimate_confirm FROM projects WHERE key = 'OLD'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(row.get::<i64, _>(0), 1);
}

#[tokio::test]
async fn profiles_start_with_default_thinking_and_the_settings_with_the_estimator_defaults() {
    let pool = migrated().await;
    let thinking: Vec<String> = sqlx::query_scalar("SELECT thinking FROM dispatch_profiles")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(thinking.len(), 3);
    assert!(thinking.iter().all(|thinking| thinking == "default"));

    let row = sqlx::query(
        "SELECT estimator_enabled, estimator_agent, estimator_model, estimator_effort,
                estimator_timeout_min, estimator_wip, estimator_buffer_pct, estimator_similar_min
         FROM dispatcher_settings",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(row.get::<i64, _>(0), 1);
    assert_eq!(row.get::<String, _>(1), "claude");
    assert_eq!(row.get::<Option<String>, _>(2).as_deref(), Some("haiku"));
    assert_eq!(row.get::<Option<String>, _>(3), None);
    assert_eq!(row.get::<i64, _>(4), 3);
    assert_eq!(row.get::<i64, _>(5), 2);
    assert_eq!(row.get::<i64, _>(6), 150);
    assert_eq!(row.get::<i64, _>(7), 5);
}

#[tokio::test]
async fn each_level_starts_with_the_profile_of_the_usual_name() {
    let pool = migrated().await;
    let names: Vec<Option<String>> = sqlx::query_scalar(
        "SELECT (SELECT name FROM dispatch_profiles WHERE id = s.light_profile_id)
         FROM dispatcher_settings s
         UNION ALL
         SELECT (SELECT name FROM dispatch_profiles WHERE id = s.medium_profile_id)
         FROM dispatcher_settings s
         UNION ALL
         SELECT (SELECT name FROM dispatch_profiles WHERE id = s.strong_profile_id)
         FROM dispatcher_settings s",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        names,
        [
            Some(String::from("small")),
            Some(String::from("medium")),
            Some(String::from("large"))
        ]
    );
}

#[tokio::test]
async fn the_checks_refuse_unknown_words_and_values_out_of_range() {
    let pool = migrated().await;
    for sql in [
        "UPDATE projects SET estimate_confirm = 2",
        "UPDATE projects SET estimate_confirm = NULL",
        "UPDATE dispatch_profiles SET thinking = 'on'",
        "UPDATE dispatch_profiles SET thinking = NULL",
        "UPDATE dispatcher_settings SET estimator_agent = 'openrouter'",
        "UPDATE dispatcher_settings SET estimator_model = ''",
        "UPDATE dispatcher_settings SET estimator_effort = ''",
        "UPDATE dispatcher_settings SET estimator_timeout_min = 0",
        "UPDATE dispatcher_settings SET estimator_timeout_min = 31",
        "UPDATE dispatcher_settings SET estimator_wip = 0",
        "UPDATE dispatcher_settings SET estimator_wip = 6",
        "UPDATE dispatcher_settings SET estimator_buffer_pct = 99",
        "UPDATE dispatcher_settings SET estimator_buffer_pct = 401",
        "UPDATE dispatcher_settings SET estimator_similar_min = 0",
        "UPDATE dispatcher_settings SET estimator_similar_min = 51",
        "UPDATE dispatcher_settings SET light_profile_id = x'01'",
    ] {
        assert!(refused(&pool, sql).await, "{sql}");
    }
    for sql in [
        "UPDATE projects SET estimate_confirm = 0",
        "UPDATE dispatch_profiles SET thinking = 'off'",
        "UPDATE dispatcher_settings SET estimator_agent = 'codex', estimator_model = NULL",
        "UPDATE dispatcher_settings SET estimator_buffer_pct = 400, estimator_similar_min = 50",
        "UPDATE dispatcher_settings SET light_profile_id = NULL",
    ] {
        assert!(!refused(&pool, sql).await, "{sql}");
    }
}

#[tokio::test]
async fn deleting_a_level_profile_leaves_the_level_without_one() {
    let pool = migrated().await;
    sqlx::query("DELETE FROM dispatch_escalation_steps")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM dispatch_rules")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM dispatch_profiles WHERE name = 'small'")
        .execute(&pool)
        .await
        .unwrap();
    let light: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT light_profile_id FROM dispatcher_settings")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(light, None);
}

#[tokio::test]
async fn estimates_refuse_unknown_words_and_values_out_of_range() {
    let pool = migrated().await;
    // the checks, not the ticket reference, are under test
    sqlx::query("PRAGMA foreign_keys = OFF")
        .execute(&pool)
        .await
        .unwrap();
    let insert = |plan_hash: &str, state: &str, set: &str| {
        format!(
            "INSERT INTO ticket_estimates (ticket_id, plan_hash, state, created_at, updated_at)
             VALUES (randomblob(16), '{plan_hash}', '{state}', 1, 1);
             UPDATE ticket_estimates SET {set} WHERE rowid = last_insert_rowid()"
        )
    };
    let good = "0123456789abcdef";
    assert!(!refused(&pool, &insert(good, "running", "minutes = 480")).await);
    for (plan_hash, state, set) in [
        ("short", "running", "minutes = 1"),
        (good, "waiting", "minutes = 1"),
        (good, "proposed", "minutes = 0"),
        (good, "proposed", "minutes = 481"),
        (good, "proposed", "level = 'huge'"),
        (good, "proposed", "proposed_level = 'huge'"),
        (good, "proposed", "mode = 'pair'"),
        (good, "proposed", "proposed_mode = 'pair'"),
        (good, "proposed", "source = 'guess'"),
        (good, "proposed", "split = 'not json'"),
        (good, "proposed", "budget_minutes = 0"),
        (good, "proposed", "version = 0"),
    ] {
        let sql = insert(plan_hash, state, set);
        assert!(refused(&pool, &sql).await, "{sql}");
    }
}

#[tokio::test]
async fn a_renamed_small_profile_leaves_the_light_level_empty_and_the_hash_unchanged() {
    use nullradix_app::dispatcher_config::DispatcherConfigRepository;
    use nullradix_domain::{DispatcherConfig, Level, LevelProfiles};

    let dir = nullradix_testkit::tempdir();
    let path = dir.path().join("nullradix.db");
    let options = SqliteConnectOptions::new()
        .filename(&path)
        .create_if_missing(true)
        .foreign_keys(true);
    let old = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap();
    migrator(|version| version < MIGRATION)
        .run(&old)
        .await
        .unwrap();
    // the configuration as the old code saw it, without a profile of the name `small`
    let mut config = DispatcherConfig::default();
    config.profiles[0].name = String::from("tiny");
    config.ladder[0] = String::from("tiny");
    config.rules[0].profile = String::from("tiny");
    config.levels = LevelProfiles::for_profiles(config.profiles.iter().map(|p| p.name.as_str()));
    sqlx::query("UPDATE dispatch_profiles SET name = 'tiny' WHERE name = 'small'")
        .execute(&old)
        .await
        .unwrap();
    sqlx::query("UPDATE dispatcher_settings SET config_hash = ?")
        .bind(config.fingerprint().hash)
        .execute(&old)
        .await
        .unwrap();
    old.close().await;

    let store = nullradix_store::Store::open(&path).await.unwrap();
    let stored = store.load().await.unwrap();
    assert_eq!(stored.config.levels.get(Level::Light), None);
    assert_eq!(stored.config.levels.get(Level::Medium), Some("medium"));
    assert_eq!(stored.config.levels.get(Level::Strong), Some("large"));
    assert_eq!(stored.config.fingerprint().hash, stored.hash);
    store.close().await;
}
