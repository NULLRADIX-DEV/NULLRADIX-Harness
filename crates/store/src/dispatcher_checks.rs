//! The project checks of the dispatcher configuration, kept as one JSON row in `settings`.

use nullradix_app::AppError;
use nullradix_domain::{CheckStep, Timestamp};
use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;

use crate::StoreError;
use crate::error::database;

pub(crate) const CHECKS_KEY: &str = "dispatcher.checks";

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StepRow {
    cwd: String,
    run: String,
    required: bool,
    timeout_minutes: i64,
}

fn corrupt() -> StoreError {
    StoreError::Corrupt(String::from("invalid dispatcher checks"))
}

/// The rows as steps; a blank field or a limit below one minute means corruption.
fn steps_of(json: &str) -> Result<Vec<CheckStep>, StoreError> {
    let rows: Vec<StepRow> = serde_json::from_str(json).map_err(|_| corrupt())?;
    rows.into_iter()
        .map(|row| {
            let blank = row.cwd.trim().is_empty() || row.run.trim().is_empty();
            if blank || row.timeout_minutes < 1 {
                return Err(corrupt());
            }
            Ok(CheckStep {
                cwd: row.cwd,
                run: row.run,
                required: row.required,
                timeout_minutes: row.timeout_minutes,
            })
        })
        .collect()
}

fn json_of(steps: &[CheckStep]) -> Result<String, StoreError> {
    let rows: Vec<StepRow> = steps
        .iter()
        .map(|step| StepRow {
            cwd: step.cwd.clone(),
            run: step.run.clone(),
            required: step.required,
            timeout_minutes: step.timeout_minutes,
        })
        .collect();
    serde_json::to_string(&rows).map_err(|_| corrupt())
}

/// The stored checks; none before the first save with them.
pub(crate) async fn read_checks(
    connection: &mut SqliteConnection,
) -> Result<Vec<CheckStep>, AppError> {
    let stored = sqlx::query_scalar!("SELECT value FROM settings WHERE key = ?", CHECKS_KEY)
        .fetch_optional(connection)
        .await
        .map_err(database)?;
    Ok(stored.map_or_else(|| Ok(Vec::new()), |json| steps_of(&json))?)
}

/// Replaces the stored checks inside the save of the configuration.
pub(crate) async fn write_checks(
    connection: &mut SqliteConnection,
    steps: &[CheckStep],
    at: Timestamp,
) -> Result<(), AppError> {
    let json = json_of(steps)?;
    let millis = at.as_millis();
    sqlx::query!(
        "INSERT INTO settings (key, value, version, updated_at) VALUES (?, ?, 1, ?)
         ON CONFLICT (key) DO UPDATE
             SET value = excluded.value, version = version + 1,
                 updated_at = excluded.updated_at",
        CHECKS_KEY,
        json,
        millis,
    )
    .execute(connection)
    .await
    .map_err(database)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(required: bool) -> CheckStep {
        CheckStep {
            cwd: String::from("web"),
            run: String::from("npm test"),
            required,
            timeout_minutes: 15,
        }
    }

    #[test]
    fn steps_round_trip_through_their_json() {
        let steps = vec![step(true), step(false)];
        assert_eq!(steps_of(&json_of(&steps).unwrap()).unwrap(), steps);
        assert_eq!(steps_of("[]").unwrap(), Vec::new());
    }

    #[test]
    fn a_row_the_domain_would_refuse_reads_as_corrupt() {
        for json in [
            "not json",
            r#"[{"cwd":"","run":"x","required":true,"timeoutMinutes":1}]"#,
            r#"[{"cwd":".","run":" ","required":true,"timeoutMinutes":1}]"#,
            r#"[{"cwd":".","run":"x","required":true,"timeoutMinutes":0}]"#,
            r#"[{"cwd":".","run":"x","required":true,"timeoutMinutes":1,"extra":1}]"#,
            r#"[{"cwd":".","run":"x","timeoutMinutes":1}]"#,
        ] {
            assert!(steps_of(json).is_err(), "{json}");
        }
    }
}
