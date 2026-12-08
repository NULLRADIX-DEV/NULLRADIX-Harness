use async_trait::async_trait;
use nullradix_app::AppError;
use nullradix_app::budgets::{BudgetInsert, BudgetRepository, BudgetSpend, BudgetWrite};
use nullradix_domain::{
    Budget, BudgetLimits, BudgetPeriod, BudgetRecord, BudgetScope, Id, Spend, Timestamp, Version,
};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::error::{database, unique_violation};
use crate::{Store, StoreError, change_feed};
use nullradix_app::{ChangeOp, Entity};

fn corrupt(what: &str) -> StoreError {
    StoreError::Corrupt(format!("invalid budget {what}"))
}

struct Row {
    id: Uuid,
    project_id: Option<Uuid>,
    account_id: Option<Uuid>,
    period: String,
    limit_cents: Option<i64>,
    limit_tokens: Option<i64>,
    released_until: Option<i64>,
    created_at: i64,
    updated_at: i64,
    version: i64,
}

impl Row {
    fn into_budget(self) -> Result<Budget, StoreError> {
        let scope = match (self.project_id, self.account_id) {
            (None, None) => BudgetScope::All,
            (Some(project), None) => BudgetScope::Project(Id::from_uuid(project)),
            (None, Some(account)) => BudgetScope::Account(Id::from_uuid(account)),
            (Some(_), Some(_)) => return Err(corrupt("scope")),
        };
        Ok(Budget::restore(BudgetRecord {
            id: Id::from_uuid(self.id),
            scope,
            period: BudgetPeriod::parse(&self.period).ok_or_else(|| corrupt("period"))?,
            limits: BudgetLimits::restore(self.limit_cents, self.limit_tokens)
                .ok_or_else(|| corrupt("limits"))?,
            released_until: self.released_until.map(Timestamp::from_millis),
            created_at: Timestamp::from_millis(self.created_at),
            updated_at: Timestamp::from_millis(self.updated_at),
            version: Version::from_stored(self.version),
        }))
    }
}

/// Whether the budget is still stored: a guarded write that changed nothing found a stale version.
async fn outcome_of_miss(
    connection: &mut SqliteConnection,
    id: Uuid,
) -> Result<BudgetWrite, AppError> {
    let present = sqlx::query_scalar!("SELECT version FROM budgets WHERE id = ?", id)
        .fetch_optional(connection)
        .await
        .map_err(database)?;
    Ok(if present.is_some() {
        BudgetWrite::Stale
    } else {
        BudgetWrite::Missing
    })
}

#[async_trait]
impl BudgetRepository for Store {
    async fn list(&self) -> Result<Vec<Budget>, AppError> {
        let rows = sqlx::query_as!(
            Row,
            r#"SELECT id AS "id: Uuid", project_id AS "project_id: Uuid",
                      account_id AS "account_id: Uuid", period, limit_cents, limit_tokens,
                      released_until, created_at, updated_at, version
               FROM budgets
               ORDER BY created_at, id"#
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        Ok(rows
            .into_iter()
            .map(Row::into_budget)
            .collect::<Result<_, _>>()?)
    }

    async fn get(&self, id: Id<Budget>) -> Result<Option<Budget>, AppError> {
        let uuid = id.as_uuid();
        let row = sqlx::query_as!(
            Row,
            r#"SELECT id AS "id: Uuid", project_id AS "project_id: Uuid",
                      account_id AS "account_id: Uuid", period, limit_cents, limit_tokens,
                      released_until, created_at, updated_at, version
               FROM budgets
               WHERE id = ?"#,
            uuid,
        )
        .fetch_optional(&self.reader)
        .await
        .map_err(database)?;
        Ok(row.map(Row::into_budget).transpose()?)
    }

    async fn insert(&self, budget: &Budget, max: usize) -> Result<BudgetInsert, AppError> {
        let record = budget.record();
        let id = record.id.as_uuid();
        let (project_id, account_id) = match record.scope {
            BudgetScope::All => (None, None),
            BudgetScope::Project(project) => (Some(project.as_uuid()), None),
            BudgetScope::Account(account) => (None, Some(account.as_uuid())),
        };
        let period = record.period.as_str();
        let limit_cents = record.limits.cents();
        let limit_tokens = record.limits.tokens();
        let released_until = record.released_until.map(Timestamp::as_millis);
        let created_at = record.created_at.as_millis();
        let updated_at = record.updated_at.as_millis();
        let version = record.version.value();
        let mut tx = self.begin().await?;
        let stored = sqlx::query_scalar!(r#"SELECT COUNT(*) AS "count!: i64" FROM budgets"#)
            .fetch_one(&mut *tx)
            .await
            .map_err(database)?;
        if stored >= i64::try_from(max).unwrap_or(i64::MAX) {
            return Ok(BudgetInsert::TooMany);
        }
        let inserted = sqlx::query!(
            "INSERT INTO budgets (id, project_id, account_id, period, limit_cents, limit_tokens,
                 released_until, created_at, updated_at, version)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            id,
            project_id,
            account_id,
            period,
            limit_cents,
            limit_tokens,
            released_until,
            created_at,
            updated_at,
            version,
        )
        .execute(&mut *tx)
        .await;
        match inserted {
            Err(error) if unique_violation(&error, "ux_budgets_scope") => {
                return Ok(BudgetInsert::Duplicate);
            }
            other => other.map_err(database)?,
        };
        let change = change_feed::record(
            &mut tx,
            Entity::Budget,
            id,
            ChangeOp::Insert,
            record.created_at,
        )
        .await?;
        tx.commit().await.map_err(database)?;
        Ok(BudgetInsert::Inserted(change))
    }

    async fn update(&self, next: &Budget, expected: Version) -> Result<BudgetWrite, AppError> {
        let record = next.record();
        let id = record.id.as_uuid();
        let limit_cents = record.limits.cents();
        let limit_tokens = record.limits.tokens();
        let released_until = record.released_until.map(Timestamp::as_millis);
        let updated_at = record.updated_at.as_millis();
        let version = record.version.value();
        let expected = expected.value();
        let mut tx = self.begin().await?;
        let updated = sqlx::query!(
            "UPDATE budgets
             SET limit_cents = ?, limit_tokens = ?, released_until = ?, updated_at = ?, version = ?
             WHERE id = ? AND version = ?",
            limit_cents,
            limit_tokens,
            released_until,
            updated_at,
            version,
            id,
            expected,
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        if updated.rows_affected() == 0 {
            return outcome_of_miss(&mut tx, id).await;
        }
        let change = change_feed::record(
            &mut tx,
            Entity::Budget,
            id,
            ChangeOp::Update,
            record.updated_at,
        )
        .await?;
        tx.commit().await.map_err(database)?;
        Ok(BudgetWrite::Written(change))
    }

    async fn delete(
        &self,
        id: Id<Budget>,
        expected: Version,
        at: Timestamp,
    ) -> Result<BudgetWrite, AppError> {
        let uuid = id.as_uuid();
        let expected = expected.value();
        let mut tx = self.begin().await?;
        let deleted = sqlx::query!(
            "DELETE FROM budgets WHERE id = ? AND version = ?",
            uuid,
            expected
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        if deleted.rows_affected() == 0 {
            return outcome_of_miss(&mut tx, uuid).await;
        }
        let change =
            change_feed::record(&mut tx, Entity::Budget, uuid, ChangeOp::Delete, at).await?;
        tx.commit().await.map_err(database)?;
        Ok(BudgetWrite::Written(change))
    }
}

#[async_trait]
impl BudgetSpend for Store {
    async fn spend(
        &self,
        scope: BudgetScope,
        from: Timestamp,
        until: Timestamp,
    ) -> Result<Spend, AppError> {
        let (from, until) = (from.as_millis(), until.as_millis());
        match scope {
            BudgetScope::All => sqlx::query!(
                r#"SELECT total(cost_usd) AS "cost_usd!: f64",
                          COALESCE(SUM(ifnull(input_tokens, 0) + ifnull(output_tokens, 0)
                                       + ifnull(cache_write_tokens, 0)), 0) AS "tokens!: i64"
                   FROM runs
                   WHERE created_at >= ? AND created_at < ?"#,
                from,
                until,
            )
            .fetch_one(&self.reader)
            .await
            .map(|row| Spend {
                cost_usd: row.cost_usd,
                tokens: row.tokens,
            }),
            BudgetScope::Account(account) => {
                let account = account.as_uuid();
                sqlx::query!(
                    r#"SELECT total(cost_usd) AS "cost_usd!: f64",
                              COALESCE(SUM(ifnull(input_tokens, 0) + ifnull(output_tokens, 0)
                                           + ifnull(cache_write_tokens, 0)), 0) AS "tokens!: i64"
                       FROM runs
                       WHERE account_id = ? AND created_at >= ? AND created_at < ?"#,
                    account,
                    from,
                    until,
                )
                .fetch_one(&self.reader)
                .await
                .map(|row| Spend {
                    cost_usd: row.cost_usd,
                    tokens: row.tokens,
                })
            }
            BudgetScope::Project(project) => {
                let project = project.as_uuid();
                let key = sqlx::query_scalar!("SELECT key FROM projects WHERE id = ?", project)
                    .fetch_optional(&self.reader)
                    .await
                    .map_err(database)?;
                let Some(key) = key else {
                    return Ok(Spend {
                        cost_usd: 0.0,
                        tokens: 0,
                    });
                };
                // `KEY.` is the first text after every `KEY-...`, so `AR` never reaches `ARC-`
                let first = format!("{key}-");
                let after = format!("{key}.");
                sqlx::query!(
                    r#"SELECT total(cost_usd) AS "cost_usd!: f64",
                              COALESCE(SUM(ifnull(input_tokens, 0) + ifnull(output_tokens, 0)
                                           + ifnull(cache_write_tokens, 0)), 0) AS "tokens!: i64"
                       FROM runs
                       WHERE subject_key >= ? AND subject_key < ?
                         AND created_at >= ? AND created_at < ?"#,
                    first,
                    after,
                    from,
                    until,
                )
                .fetch_one(&self.reader)
                .await
                .map(|row| Spend {
                    cost_usd: row.cost_usd,
                    tokens: row.tokens,
                })
            }
        }
        .map_err(database)
    }
}
