use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use async_trait::async_trait;
use nullradix_app::dispatch::suggestions::{
    DISMISSED_FEED_ID, RunsMark, SuggestionRepository, WorkRunRow,
};
use nullradix_app::{AppError, Change, ChangeOp, Entity};
use nullradix_domain::{
    AbortCategory, DispatchOutcome, OptimizerRun, TicketKey, Timestamp, dismissed_with,
};
use uuid::Uuid;

use crate::error::database;
use crate::{Store, StoreError, change_feed};

/// Key of the hidden suggestion ids in the settings table.
const DISMISSED_KEY: &str = "dispatcher-suggestions.dismissed";

fn corrupt(what: &str) -> AppError {
    AppError::from(StoreError::Corrupt(format!("invalid {what}")))
}

#[async_trait]
impl SuggestionRepository for Store {
    async fn runs_mark(&self, from: Timestamp, until: Timestamp) -> Result<RunsMark, AppError> {
        let (from, until) = (from.as_millis(), until.as_millis());
        let row = sqlx::query!(
            r#"SELECT COUNT(*) AS "count!: i64", COALESCE(MAX(created_at), 0) AS "newest!: i64",
                      COALESCE(SUM(version), 0) AS "versions!: i64"
               FROM runs
               WHERE kind = 'work' AND subject_key IS NOT NULL
                 AND created_at >= ?1 AND created_at < ?2"#,
            from,
            until,
        )
        .fetch_one(&self.reader)
        .await
        .map_err(database)?;
        Ok(RunsMark {
            count: row.count,
            newest: row.newest,
            versions: row.versions,
        })
    }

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
        let mut subjects: Vec<&str> = rows.iter().map(|row| row.subject_key.as_str()).collect();
        subjects.sort_unstable();
        subjects.dedup();
        let tickets: Vec<serde_json::Value> = subjects
            .iter()
            .filter_map(|subject| TicketKey::parse(subject).ok())
            .map(|key| serde_json::json!({ "p": key.project().as_str(), "n": key.number() }))
            .collect();
        let tickets = serde_json::to_string(&tickets).map_err(|_| corrupt("subject list"))?;
        // through the project key, the ticket number and ix_comments_ticket: none by run
        let notes = sqlx::query!(
            r#"SELECT c.run_id AS "run_id!: Uuid", c.body
               FROM json_each(?1) j
               JOIN projects p ON p.key = json_extract(j.value, '$.p')
               JOIN tickets t ON t.project_id = p.id AND t.number = json_extract(j.value, '$.n')
               JOIN comments c ON c.ticket_id = t.id
               WHERE c.system_marker = 'start' AND c.run_id IS NOT NULL
               ORDER BY c.rid"#,
            tickets,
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

    async fn dismissed(&self) -> Result<Vec<String>, AppError> {
        let value = sqlx::query_scalar!("SELECT value FROM settings WHERE key = ?", DISMISSED_KEY)
            .fetch_optional(&self.reader)
            .await
            .map_err(database)?;
        value.map_or_else(|| Ok(Vec::new()), |text| parse_ids(&text))
    }

    async fn set_dismissed(
        &self,
        id: &str,
        hidden: bool,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        let mut tx = self.begin().await?;
        let stored = sqlx::query_scalar!("SELECT value FROM settings WHERE key = ?", DISMISSED_KEY)
            .fetch_optional(&mut *tx)
            .await
            .map_err(database)?;
        let before = stored.map_or_else(|| Ok(Vec::new()), |text| parse_ids(&text))?;
        let after = dismissed_with(before.clone(), id, hidden);
        if after == before {
            return Ok(None);
        }
        let json = serde_json::to_string(&after).map_err(|_| corrupt("hidden suggestions"))?;
        let millis = at.as_millis();
        sqlx::query!(
            "INSERT INTO settings (key, value, version, updated_at) VALUES (?, ?, 1, ?)
             ON CONFLICT (key) DO UPDATE
                 SET value = excluded.value, version = version + 1,
                     updated_at = excluded.updated_at",
            DISMISSED_KEY,
            json,
            millis,
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        let change = change_feed::record(
            &mut tx,
            Entity::Setting,
            DISMISSED_FEED_ID,
            ChangeOp::Update,
            at,
        )
        .await?;
        tx.commit().await.map_err(database)?;
        Ok(Some(change))
    }
}

fn parse_ids(text: &str) -> Result<Vec<String>, AppError> {
    serde_json::from_str(text).map_err(|_| corrupt("hidden suggestions"))
}
