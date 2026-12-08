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
                    r#"SELECT created_at, subject_key, account_id AS "account_id: Uuid", model,
                              model_usage, cost_usd, input_tokens, output_tokens,
                              cache_read_tokens, cache_write_tokens
                       FROM runs
                       WHERE subject_key = ?1
                         AND created_at >= ?2 AND created_at < ?3
                         AND kind IS NOT NULL
                         AND (?4 IS NULL OR account_id = ?4)
                         AND (?5 IS NULL OR (subject_key >= ?5 AND subject_key < ?6))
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
                    r#"SELECT created_at, subject_key, account_id AS "account_id: Uuid", model,
                              model_usage, cost_usd, input_tokens, output_tokens,
                              cache_read_tokens, cache_write_tokens
                       FROM runs
                       WHERE created_at >= ?1 AND created_at < ?2
                         AND kind IS NOT NULL
                         AND (?3 IS NULL OR account_id = ?3)
                         AND (?4 IS NULL OR (subject_key >= ?4 AND subject_key < ?5))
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
