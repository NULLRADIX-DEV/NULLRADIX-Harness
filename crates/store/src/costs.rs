use async_trait::async_trait;
use nullradix_app::AppError;
use nullradix_app::costs::{CostsQuery, CostsRepository};
use nullradix_domain::{CostRun, Id, Timestamp};
use uuid::Uuid;

use crate::Store;
use crate::error::database;
use crate::runs::models_from;

struct Row {
    created_at: i64,
    subject_key: Option<String>,
    team_id: Option<Uuid>,
    account_id: Option<Uuid>,
    model: Option<String>,
    model_usage: Option<String>,
    cost_usd: Option<f64>,
    input_tokens: Option<i64>,
    output_tokens: Option<i64>,
    cache_read_tokens: Option<i64>,
    cache_write_tokens: Option<i64>,
}

fn run_of(row: Row) -> Result<CostRun, AppError> {
    Ok(CostRun {
        created_at: Timestamp::from_millis(row.created_at),
        offset_minutes: 0,
        subject_key: row.subject_key,
        team: row.team_id.map(|team| team.to_string()),
        account_id: row.account_id.map(Id::from_uuid),
        model: row.model,
        model_usage: models_from(row.model_usage.as_deref())?,
        cost_usd: row.cost_usd,
        input_tokens: row.input_tokens,
        output_tokens: row.output_tokens,
        cache_read_tokens: row.cache_read_tokens,
        cache_write_tokens: row.cache_write_tokens,
    })
}

#[async_trait]
impl CostsRepository for Store {
    async fn runs(&self, query: &CostsQuery) -> Result<Vec<CostRun>, AppError> {
        let (from, until) = (query.from.as_millis(), query.until.as_millis());
        let account = query.account.map(|account| account.as_uuid());
        // `KEY-` up to `KEY.` holds every subject of the project and nothing of `KEYS-`
        let (prefix, prefix_end) = query.project.as_ref().map_or((None, None), |key| {
            (Some(format!("{key}-")), Some(format!("{key}.")))
        });
        let rows = match &query.ticket {
            // a ticket is read through its own subject index, not through the creation time
            Some(ticket) => {
                let ticket = ticket.to_string();
                sqlx::query_as!(
                    Row,
                    r#"SELECT r.created_at, r.subject_key, m.team_id AS "team_id: Uuid",
                              r.account_id AS "account_id: Uuid", r.model, r.model_usage,
                              r.cost_usd, r.input_tokens, r.output_tokens,
                              r.cache_read_tokens, r.cache_write_tokens
                       FROM runs r LEFT JOIN team_members m ON m.run_id = r.id
                       WHERE r.subject_key = ?1
                         AND r.created_at >= ?2 AND r.created_at < ?3
                         AND r.kind IS NOT NULL
                         AND (?4 IS NULL OR r.account_id = ?4)
                         AND (?5 IS NULL OR (r.subject_key >= ?5 AND r.subject_key < ?6))
                       LIMIT ?7"#,
                    ticket,
                    from,
                    until,
                    account as Option<Uuid>,
                    prefix,
                    prefix_end,
                    query.limit,
                )
                .fetch_all(&self.reader)
                .await
            }
            None => {
                sqlx::query_as!(
                    Row,
                    r#"SELECT r.created_at, r.subject_key, m.team_id AS "team_id: Uuid",
                              r.account_id AS "account_id: Uuid", r.model, r.model_usage,
                              r.cost_usd, r.input_tokens, r.output_tokens,
                              r.cache_read_tokens, r.cache_write_tokens
                       FROM runs r LEFT JOIN team_members m ON m.run_id = r.id
                       WHERE r.created_at >= ?1 AND r.created_at < ?2
                         AND r.kind IS NOT NULL
                         AND (?3 IS NULL OR r.account_id = ?3)
                         AND (?4 IS NULL OR (r.subject_key >= ?4 AND r.subject_key < ?5))
                       LIMIT ?6"#,
                    from,
                    until,
                    account as Option<Uuid>,
                    prefix,
                    prefix_end,
                    query.limit,
                )
                .fetch_all(&self.reader)
                .await
            }
        }
        .map_err(database)?;
        rows.into_iter().map(run_of).collect()
    }
}
