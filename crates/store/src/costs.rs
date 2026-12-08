use async_trait::async_trait;
use nullradix_app::AppError;
use nullradix_app::costs::{CostsQuery, CostsRepository};
use nullradix_domain::{CostRun, Id, Timestamp};
use uuid::Uuid;

use crate::Store;
use crate::error::database;
use crate::runs::models_from;

#[async_trait]
impl CostsRepository for Store {
    async fn runs(&self, query: &CostsQuery) -> Result<Vec<CostRun>, AppError> {
        let (from, until) = (query.from.as_millis(), query.until.as_millis());
        let account = query.account.map(|account| account.as_uuid());
        // `KEY-` up to `KEY.` holds every subject of the project and nothing of `KEYS-`
        let (prefix, prefix_end) = query.project.as_ref().map_or((None, None), |key| {
            (Some(format!("{key}-")), Some(format!("{key}.")))
        });
        let ticket = query.ticket.as_ref().map(ToString::to_string);
        let rows = sqlx::query!(
            r#"SELECT created_at, subject_key, account_id AS "account_id: Uuid", model,
                      model_usage, cost_usd, input_tokens, output_tokens, cache_read_tokens,
                      cache_write_tokens
               FROM runs
               WHERE kind IS NOT NULL
                 AND created_at >= ?1 AND created_at < ?2
                 AND (?3 IS NULL OR account_id = ?3)
                 AND (?4 IS NULL OR (subject_key >= ?4 AND subject_key < ?5))
                 AND (?6 IS NULL OR subject_key = ?6)
               ORDER BY created_at, id
               LIMIT ?7"#,
            from,
            until,
            account as Option<Uuid>,
            prefix,
            prefix_end,
            ticket,
            query.limit,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        rows.into_iter()
            .map(|row| {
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
            })
            .collect()
    }
}
