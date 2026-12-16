use std::str::FromStr;

use async_trait::async_trait;
use nullradix_app::dispatch::estimate_store::{
    BudgetWatch, EstimateRepository, EstimateStart, PlannedEstimate, PlannedState, RunningEstimate,
};
use nullradix_app::{AppError, Change, ChangeOp, Entity};
use nullradix_domain::estimate::PastTicket;
use nullradix_domain::{
    EstimateMode, EstimateSource, EstimateState, EstimateValues, Id, Level, ProjectKey, Run,
    Ticket, TicketEstimate, TicketKey, Timestamp, Version,
};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::error::database;
use crate::{Store, StoreError, change_feed};

struct Row {
    ticket_id: Uuid,
    run_id: Option<Uuid>,
    plan_hash: String,
    state: String,
    minutes: Option<i64>,
    proposed_level: Option<String>,
    level: Option<String>,
    proposed_mode: Option<String>,
    mode: Option<String>,
    reason: Option<String>,
    split: Option<String>,
    similar_count: Option<i64>,
    similar_minutes: Option<i64>,
    budget_minutes: Option<i64>,
    source: Option<String>,
    failure: Option<String>,
    confirmed_by: Option<String>,
    confirmed_at: Option<i64>,
    over_budget_at: Option<i64>,
    actual_minutes: Option<i64>,
    created_at: i64,
    updated_at: i64,
    version: i64,
}

fn parsed<T: FromStr>(text: &str, what: &str) -> Result<T, StoreError> {
    text.parse()
        .map_err(|_| StoreError::Corrupt(format!("invalid estimate {what}")))
}

fn optional<T: FromStr>(text: Option<&str>, what: &str) -> Result<Option<T>, StoreError> {
    text.map(|text| parsed(text, what)).transpose()
}

impl Row {
    fn into_estimate(self) -> Result<TicketEstimate, StoreError> {
        Ok(TicketEstimate {
            ticket: Id::<Ticket>::from_uuid(self.ticket_id),
            run: self.run_id.map(Id::<Run>::from_uuid),
            plan_hash: self.plan_hash,
            state: parsed(&self.state, "state")?,
            values: EstimateValues {
                minutes: self.minutes,
                proposed_level: optional(self.proposed_level.as_deref(), "level")?,
                level: optional(self.level.as_deref(), "level")?,
                proposed_mode: optional(self.proposed_mode.as_deref(), "mode")?,
                mode: optional(self.mode.as_deref(), "mode")?,
                reason: self.reason,
                split: self.split,
                similar_count: self.similar_count,
                similar_minutes: self.similar_minutes,
                budget_minutes: self.budget_minutes,
                source: optional(self.source.as_deref(), "source")?,
                failure: self.failure,
                confirmed_by: self.confirmed_by,
            },
            confirmed_at: self.confirmed_at.map(Timestamp::from_millis),
            over_budget_at: self.over_budget_at.map(Timestamp::from_millis),
            actual_minutes: self.actual_minutes,
            created_at: Timestamp::from_millis(self.created_at),
            updated_at: Timestamp::from_millis(self.updated_at),
            version: Version::from_stored(self.version),
        })
    }
}

/// Records the change of the ticket's entity when a guarded write matched a row.
async fn changed(
    connection: &mut SqliteConnection,
    ticket: Uuid,
    rows: u64,
    at: Timestamp,
) -> Result<Option<Change>, AppError> {
    if rows == 0 {
        return Ok(None);
    }
    let change =
        change_feed::record(connection, Entity::Ticket, ticket, ChangeOp::Update, at).await?;
    Ok(Some(change))
}

/// What a confirmation that matched no row means: no estimate, a stale version or a wrong state.
async fn missed(connection: &mut SqliteConnection, ticket: Uuid, expected: i64) -> AppError {
    let found = sqlx::query_scalar!(
        "SELECT version FROM ticket_estimates WHERE ticket_id = ?",
        ticket
    )
    .fetch_optional(connection)
    .await;
    match found {
        Ok(None) => AppError::not_found("estimate-not-found", "the ticket has no estimate"),
        Ok(Some(version)) if version != expected => AppError::version_conflict("estimate", ticket),
        Ok(Some(_)) => AppError::conflict(
            "estimate-not-ready",
            "the estimate cannot be confirmed in its state",
        ),
        Err(error) => database(error),
    }
}

#[async_trait]
impl EstimateRepository for Store {
    async fn get(&self, ticket: Id<Ticket>) -> Result<Option<TicketEstimate>, AppError> {
        let ticket = ticket.as_uuid();
        let row = sqlx::query_as!(
            Row,
            r#"SELECT ticket_id AS "ticket_id: Uuid", run_id AS "run_id: Uuid", plan_hash, state,
                      minutes, proposed_level, level, proposed_mode, mode, reason, split,
                      similar_count, similar_minutes, budget_minutes, source, failure,
                      confirmed_by, confirmed_at, over_budget_at, actual_minutes, created_at,
                      updated_at, version
               FROM ticket_estimates WHERE ticket_id = ?"#,
            ticket,
        )
        .fetch_optional(&self.reader)
        .await
        .map_err(database)?;
        Ok(row.map(Row::into_estimate).transpose()?)
    }

    async fn running(&self) -> Result<Vec<RunningEstimate>, AppError> {
        let rows = sqlx::query_as!(
            Row,
            r#"SELECT ticket_id AS "ticket_id: Uuid", run_id AS "run_id: Uuid", plan_hash, state,
                      minutes, proposed_level, level, proposed_mode, mode, reason, split,
                      similar_count, similar_minutes, budget_minutes, source, failure,
                      confirmed_by, confirmed_at, over_budget_at, actual_minutes, created_at,
                      updated_at, version
               FROM ticket_estimates WHERE state = 'running' ORDER BY created_at, ticket_id"#,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        let names = sqlx::query!(
            r#"SELECT e.ticket_id AS "ticket_id: Uuid", p.key AS "project!: String",
                      t.number AS "number!: i64"
               FROM ticket_estimates e
               JOIN tickets t ON t.id = e.ticket_id
               JOIN projects p ON p.id = t.project_id
               WHERE e.state = 'running'"#,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        let corrupt = |what: &str| StoreError::Corrupt(format!("invalid estimate {what}"));
        let mut found = Vec::new();
        for row in rows {
            // a row whose ticket is gone has no names and nothing to settle
            let Some(name) = names.iter().find(|name| name.ticket_id == row.ticket_id) else {
                continue;
            };
            let project = ProjectKey::parse(&name.project).map_err(|_| corrupt("project"))?;
            let number = u32::try_from(name.number).map_err(|_| corrupt("ticket"))?;
            found.push(RunningEstimate {
                key: TicketKey::new(project, number).to_string(),
                project: name.project.clone(),
                estimate: row.into_estimate()?,
            });
        }
        Ok(found)
    }

    async fn planned_states(&self) -> Result<Vec<PlannedState>, AppError> {
        let rows = sqlx::query!(
            r#"SELECT e.ticket_id AS "ticket_id: Uuid", e.state AS "state!: String",
                      e.plan_hash AS "plan_hash!: String",
                      COALESCE(e.level, e.proposed_level) AS "level?: String",
                      e.minutes AS "minutes?: i64", e.budget_minutes AS "budget_minutes?: i64",
                      CASE WHEN e.state = 'confirmed' THEN e.mode END AS "mode?: String"
               FROM ticket_estimates e JOIN tickets t ON t.id = e.ticket_id
               WHERE t.status = 'planned'"#,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        rows.into_iter()
            .map(|row| {
                Ok(PlannedState {
                    ticket: Id::from_uuid(row.ticket_id),
                    state: parsed(&row.state, "state")?,
                    plan_hash: row.plan_hash,
                    level: optional(row.level.as_deref(), "level")?,
                    minutes: row.minutes,
                    budget_minutes: row.budget_minutes,
                    mode: optional(row.mode.as_deref(), "mode")?,
                })
            })
            .collect()
    }

    async fn budget_watch(&self) -> Result<Vec<BudgetWatch>, AppError> {
        let rows = sqlx::query!(
            r#"SELECT e.ticket_id AS "ticket_id: Uuid", p.key AS "project!: String",
                      t.number AS "number!: i64", e.confirmed_at AS "confirmed_at!: i64",
                      e.budget_minutes AS "budget_minutes!: i64"
               FROM ticket_estimates e
               JOIN tickets t ON t.id = e.ticket_id
               JOIN projects p ON p.id = t.project_id
               WHERE e.state = 'confirmed' AND e.over_budget_at IS NULL
                 AND e.confirmed_at IS NOT NULL
                 AND e.budget_minutes IS NOT NULL AND t.status = 'in-progress'
               ORDER BY e.ticket_id"#,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        let corrupt = |what: &str| StoreError::Corrupt(format!("invalid estimate {what}"));
        let mut found = Vec::new();
        for row in rows {
            let project = ProjectKey::parse(&row.project).map_err(|_| corrupt("project"))?;
            let number = u32::try_from(row.number).map_err(|_| corrupt("ticket"))?;
            found.push(BudgetWatch {
                ticket: Id::from_uuid(row.ticket_id),
                key: TicketKey::new(project, number),
                confirmed_at: Timestamp::from_millis(row.confirmed_at),
                budget_minutes: row.budget_minutes,
            });
        }
        Ok(found)
    }

    async fn finished_of_planned(&self) -> Result<Vec<PlannedEstimate>, AppError> {
        let rows = sqlx::query!(
            r#"SELECT e.ticket_id AS "ticket_id: Uuid", e.plan_hash AS "plan_hash!: String",
                      t.plan AS "plan!: String", t.acceptance AS "acceptance!: String",
                      t.title AS "title!: String"
               FROM ticket_estimates e JOIN tickets t ON t.id = e.ticket_id
               WHERE t.status = 'planned' AND e.state IN ('proposed', 'confirmed', 'failed')"#,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        Ok(rows
            .into_iter()
            .map(|row| PlannedEstimate {
                ticket: Id::from_uuid(row.ticket_id),
                plan_hash: row.plan_hash,
                plan: row.plan,
                acceptance: row.acceptance,
                title: row.title,
            })
            .collect())
    }

    async fn fail_runless(
        &self,
        values: &EstimateValues,
        at: Timestamp,
    ) -> Result<Vec<Change>, AppError> {
        let millis = at.as_millis();
        let tickets = sqlx::query_scalar!(
            r#"SELECT ticket_id AS "ticket_id: Uuid" FROM ticket_estimates
               WHERE state = 'running' AND run_id IS NULL"#,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        let mut changes = Vec::new();
        for ticket in tickets {
            let mut tx = self.begin().await?;
            let written = sqlx::query!(
                "UPDATE ticket_estimates SET state = 'failed', failure = ?, source = ?,
                   updated_at = ?, version = version + 1
                 WHERE ticket_id = ? AND state = 'running' AND run_id IS NULL",
                values.failure,
                values.source.map(EstimateSource::as_str),
                millis,
                ticket,
            )
            .execute(&mut *tx)
            .await
            .map_err(database)?;
            let change = changed(&mut tx, ticket, written.rows_affected(), at).await?;
            tx.commit().await.map_err(database)?;
            changes.extend(change);
        }
        Ok(changes)
    }

    async fn similar_minutes(
        &self,
        project: &str,
        level: Level,
        since: Timestamp,
        limit: i64,
    ) -> Result<Vec<i64>, AppError> {
        let level = level.as_str();
        let since = since.as_millis();
        // the partial index holds the finished tickets of one level, newest first
        let rows = sqlx::query_scalar!(
            r#"SELECT e.actual_minutes AS "minutes!: i64"
               FROM ticket_estimates e INDEXED BY ix_estimates_similar
               JOIN tickets t ON t.id = e.ticket_id
               JOIN projects p ON p.id = t.project_id
               WHERE e.level = ?1 AND e.actual_minutes IS NOT NULL AND e.updated_at >= ?2
                 AND p.key = ?3
               ORDER BY e.updated_at DESC
               LIMIT ?4"#,
            level,
            since,
            project,
            limit,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        Ok(rows)
    }

    async fn recent(
        &self,
        project: &str,
        since: Timestamp,
        limit: i64,
    ) -> Result<Vec<PastTicket>, AppError> {
        let since = since.as_millis();
        let rows = sqlx::query!(
            r#"SELECT p.key AS "project!: String", t.number AS "number!: i64",
                      t.title AS "title!: String", e.level AS "level!: String",
                      e.actual_minutes AS "minutes!: i64"
               FROM ticket_estimates e
               JOIN tickets t ON t.id = e.ticket_id
               JOIN projects p ON p.id = t.project_id
               WHERE e.level IS NOT NULL AND e.actual_minutes IS NOT NULL
                 AND e.updated_at >= ?1 AND p.key = ?2
               ORDER BY e.updated_at DESC
               LIMIT ?3"#,
            since,
            project,
            limit,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        let corrupt =
            |what: &str| AppError::from(StoreError::Corrupt(format!("invalid estimate {what}")));
        rows.into_iter()
            .map(|row| {
                let project = ProjectKey::parse(&row.project).map_err(|_| corrupt("project"))?;
                let number = u32::try_from(row.number).map_err(|_| corrupt("ticket"))?;
                Ok(PastTicket {
                    key: TicketKey::new(project, number).to_string(),
                    title: row.title,
                    level: parsed(&row.level, "level")?,
                    minutes: row.minutes,
                })
            })
            .collect()
    }

    async fn start(&self, start: &EstimateStart) -> Result<Option<Change>, AppError> {
        let ticket = start.ticket.as_uuid();
        let run = start.run.as_uuid();
        let at = start.at.as_millis();
        // a restart drops the old result, actual_minutes and over_budget_at too: one row per ticket
        let mut tx = self.begin().await?;
        let written = sqlx::query!(
            "INSERT INTO ticket_estimates
               (ticket_id, run_id, plan_hash, state, created_at, updated_at)
             VALUES (?, ?, ?, 'running', ?, ?)
             ON CONFLICT (ticket_id) DO UPDATE SET
               run_id = excluded.run_id, plan_hash = excluded.plan_hash, state = 'running',
               minutes = NULL, proposed_level = NULL, level = NULL, proposed_mode = NULL,
               mode = NULL, reason = NULL, split = NULL, similar_count = NULL,
               similar_minutes = NULL, budget_minutes = NULL, source = NULL, failure = NULL,
               confirmed_by = NULL, confirmed_at = NULL, over_budget_at = NULL,
               actual_minutes = NULL, updated_at = excluded.updated_at, version = version + 1
             WHERE state <> 'running' OR run_id IS NULL",
            ticket,
            run,
            start.plan_hash,
            at,
            at,
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        let change = changed(&mut tx, ticket, written.rows_affected(), start.at).await?;
        tx.commit().await.map_err(database)?;
        Ok(change)
    }

    async fn settle(
        &self,
        ticket: Id<Ticket>,
        run: Id<Run>,
        state: EstimateState,
        values: &EstimateValues,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        if matches!(state, EstimateState::Running | EstimateState::Stale) {
            return Err(AppError::invalid(
                "estimate-state-invalid",
                "a run settles into proposed, confirmed or failed",
            ));
        }
        let ticket = ticket.as_uuid();
        let run = run.as_uuid();
        let state_name = state.as_str();
        let millis = at.as_millis();
        let confirmed_at = (state == EstimateState::Confirmed).then_some(millis);
        let mut tx = self.begin().await?;
        let written = sqlx::query!(
            "UPDATE ticket_estimates SET
               state = ?, minutes = ?, proposed_level = ?, level = ?, proposed_mode = ?,
               mode = ?, reason = ?, split = ?, similar_count = ?, similar_minutes = ?,
               budget_minutes = ?, source = ?, failure = ?, confirmed_by = ?, confirmed_at = ?,
               updated_at = ?, version = version + 1
             WHERE ticket_id = ? AND state = 'running' AND run_id = ?",
            state_name,
            values.minutes,
            values.proposed_level.map(Level::as_str),
            values.level.map(Level::as_str),
            values.proposed_mode.map(EstimateMode::as_str),
            values.mode.map(EstimateMode::as_str),
            values.reason,
            values.split,
            values.similar_count,
            values.similar_minutes,
            values.budget_minutes,
            values.source.map(EstimateSource::as_str),
            values.failure,
            values.confirmed_by,
            confirmed_at,
            millis,
            ticket,
            run,
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        let change = changed(&mut tx, ticket, written.rows_affected(), at).await?;
        tx.commit().await.map_err(database)?;
        Ok(change)
    }

    async fn confirm(
        &self,
        ticket: Id<Ticket>,
        expected: Version,
        values: &EstimateValues,
        at: Timestamp,
    ) -> Result<Change, AppError> {
        let ticket = ticket.as_uuid();
        let expected = expected.value();
        let millis = at.as_millis();
        let mut tx = self.begin().await?;
        let written = sqlx::query!(
            "UPDATE ticket_estimates SET
               state = 'confirmed', minutes = ?, level = ?, mode = ?, similar_count = ?,
               similar_minutes = ?, budget_minutes = ?, source = ?, confirmed_by = ?,
               confirmed_at = ?, updated_at = ?, version = version + 1
             WHERE ticket_id = ? AND version = ? AND state IN ('proposed', 'failed', 'confirmed')",
            values.minutes,
            values.level.map(Level::as_str),
            values.mode.map(EstimateMode::as_str),
            values.similar_count,
            values.similar_minutes,
            values.budget_minutes,
            values.source.map(EstimateSource::as_str),
            values.confirmed_by,
            millis,
            millis,
            ticket,
            expected,
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        if written.rows_affected() == 0 {
            return Err(missed(&mut tx, ticket, expected).await);
        }
        let change =
            change_feed::record(&mut tx, Entity::Ticket, ticket, ChangeOp::Update, at).await?;
        tx.commit().await.map_err(database)?;
        Ok(change)
    }

    async fn mark_stale(
        &self,
        ticket: Id<Ticket>,
        plan_hash: &str,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        let ticket = ticket.as_uuid();
        let millis = at.as_millis();
        let mut tx = self.begin().await?;
        let written = sqlx::query!(
            "UPDATE ticket_estimates SET state = 'stale', updated_at = ?, version = version + 1
             WHERE ticket_id = ? AND plan_hash <> ?
               AND state IN ('proposed', 'confirmed', 'failed')",
            millis,
            ticket,
            plan_hash,
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        let change = changed(&mut tx, ticket, written.rows_affected(), at).await?;
        tx.commit().await.map_err(database)?;
        Ok(change)
    }

    async fn mark_over_budget(
        &self,
        ticket: Id<Ticket>,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        let ticket = ticket.as_uuid();
        let millis = at.as_millis();
        let mut tx = self.begin().await?;
        let written = sqlx::query!(
            "UPDATE ticket_estimates
             SET over_budget_at = ?, updated_at = ?, version = version + 1
             WHERE ticket_id = ? AND state = 'confirmed' AND over_budget_at IS NULL",
            millis,
            millis,
            ticket,
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        let change = changed(&mut tx, ticket, written.rows_affected(), at).await?;
        tx.commit().await.map_err(database)?;
        Ok(change)
    }

    async fn set_actual_minutes(
        &self,
        ticket: Id<Ticket>,
        minutes: i64,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        let ticket = ticket.as_uuid();
        let millis = at.as_millis();
        let mut tx = self.begin().await?;
        let written = sqlx::query!(
            "UPDATE ticket_estimates
             SET actual_minutes = ?1, updated_at = ?2, version = version + 1
             WHERE ticket_id = ?3 AND state = 'confirmed' AND actual_minutes IS NOT ?1",
            minutes,
            millis,
            ticket,
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        let change = changed(&mut tx, ticket, written.rows_affected(), at).await?;
        tx.commit().await.map_err(database)?;
        Ok(change)
    }
}
