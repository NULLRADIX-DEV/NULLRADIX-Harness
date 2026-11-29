use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use async_trait::async_trait;
use nullradix_app::AppError;
use nullradix_app::dispatch::suggestions::{StoredDismissals, SuggestionRepository, WorkRunRow};
use nullradix_domain::{AbortCategory, DispatchOutcome, OptimizerRun, Timestamp};
use uuid::Uuid;

use crate::error::database;
use crate::{Store, StoreError};

/// Key of the hidden suggestion ids in the settings table.
const DISMISSED_KEY: &str = "dispatcher-suggestions.dismissed";

fn corrupt(what: &str) -> AppError {
    AppError::from(StoreError::Corrupt(format!("invalid {what}")))
}

#[async_trait]
impl SuggestionRepository for Store {
    async fn work_runs(
        &self,
        from: Timestamp,
        until: Timestamp,
        limit: u32,
    ) -> Result<Vec<WorkRunRow>, AppError> {
        let (from, until, limit) = (from.as_millis(), until.as_millis(), i64::from(limit));
        let rows = sqlx::query!(
            r#"SELECT r.id AS "id: Uuid", r.created_at, r.subject_key AS "subject_key!",
                      r.profile_name, r.max_turns, r.timeout_minutes, r.outcome,
                      r.abort_category, r.num_turns, r.config_hash
               FROM runs r
               WHERE r.kind = 'work' AND r.subject_key IS NOT NULL
                 AND r.created_at >= ?1 AND r.created_at < ?2
               ORDER BY r.created_at DESC, r.id DESC
               LIMIT ?3"#,
            from,
            until,
            limit,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        let ids: HashSet<Uuid> = rows.iter().map(|row| row.id).collect();
        // one scan of the start comments: comments have no index by run
        let notes = sqlx::query!(
            r#"SELECT run_id AS "run_id!: Uuid", body FROM comments
               WHERE system_marker = 'start' AND run_id IS NOT NULL AND created_at >= ?1
               ORDER BY rid"#,
            from,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        let mut start_comments: HashMap<Uuid, String> = HashMap::new();
        for note in notes {
            if ids.contains(&note.run_id) {
                start_comments.entry(note.run_id).or_insert(note.body);
            }
        }
        let mut subjects: Vec<&str> = rows.iter().map(|row| row.subject_key.as_str()).collect();
        subjects.sort_unstable();
        subjects.dedup();
        let earlier = self.earlier_runs(&subjects, until).await?;
        let mut out = rows
            .iter()
            .map(|row| {
                let run = OptimizerRun {
                    subject: row.subject_key.clone(),
                    profile: row.profile_name.clone().unwrap_or_default(),
                    max_turns: row.max_turns.unwrap_or(0),
                    timeout_minutes: row.timeout_minutes.unwrap_or(0),
                    outcome: row
                        .outcome
                        .as_deref()
                        .map(DispatchOutcome::from_str)
                        .transpose()
                        .map_err(|_| corrupt("run outcome"))?,
                    abort_category: row
                        .abort_category
                        .as_deref()
                        .map(AbortCategory::from_str)
                        .transpose()
                        .map_err(|_| corrupt("abort category"))?,
                    num_turns: row.num_turns,
                    started_at: Timestamp::from_millis(row.created_at),
                    config_hash: row.config_hash.clone(),
                    retried: earlier.retried(
                        &row.subject_key,
                        nullradix_domain::RunKind::Work,
                        row.created_at,
                    ),
                    note: None,
                };
                Ok(WorkRunRow {
                    run,
                    start_comment: start_comments.remove(&row.id),
                })
            })
            .collect::<Result<Vec<_>, AppError>>()?;
        out.reverse();
        Ok(out)
    }

    async fn dismissed(&self) -> Result<StoredDismissals, AppError> {
        let row = sqlx::query!(
            "SELECT value, version FROM settings WHERE key = ?",
            DISMISSED_KEY
        )
        .fetch_optional(&self.reader)
        .await
        .map_err(database)?;
        let Some(row) = row else {
            return Ok(StoredDismissals::default());
        };
        let ids: Vec<String> =
            serde_json::from_str(&row.value).map_err(|_| corrupt("hidden suggestions"))?;
        Ok(StoredDismissals {
            ids,
            version: Some(row.version),
        })
    }

    async fn save_dismissed(
        &self,
        ids: &[String],
        expected: Option<i64>,
        at: Timestamp,
    ) -> Result<bool, AppError> {
        let json = serde_json::to_string(ids).map_err(|_| corrupt("hidden suggestions"))?;
        let millis = at.as_millis();
        let mut tx = self.begin().await?;
        let written = match expected {
            None => sqlx::query!(
                "INSERT INTO settings (key, value, version, updated_at) VALUES (?, ?, 1, ?)
                 ON CONFLICT (key) DO NOTHING",
                DISMISSED_KEY,
                json,
                millis,
            )
            .execute(&mut *tx)
            .await
            .map_err(database)?,
            Some(version) => sqlx::query!(
                "UPDATE settings SET value = ?, version = version + 1, updated_at = ?
                 WHERE key = ? AND version = ?",
                json,
                millis,
                DISMISSED_KEY,
                version,
            )
            .execute(&mut *tx)
            .await
            .map_err(database)?,
        };
        tx.commit().await.map_err(database)?;
        Ok(written.rows_affected() == 1)
    }
}
