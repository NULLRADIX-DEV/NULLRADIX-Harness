//! The pass step giving back claims whose agent shows no sign of life.

use std::collections::HashSet;
use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::{Run, TicketStatus};

use super::abort::{AbortAttempts, AbortRequest, Aborted, Standing};
use super::pass::{PassContext, PassReport, PassStep};
use super::start::TicketStarter;
use crate::runs::RunService;
use crate::teams::TeamRepository;
use crate::tickets::{TicketFilter, TicketService, WriteOptions};
use crate::{AppError, ErrorKind};

const MINUTE_MS: i64 = 60_000;
/// A claim on a planned ticket without a run is given back after this long, as in legacy.
pub const PLANNED_CLAIM_STALE_MINUTES: i64 = 5;

pub struct ReleaseStale {
    tickets: Arc<TicketService>,
    aborts: Arc<AbortAttempts>,
    runs: Arc<RunService>,
    starter: Arc<TicketStarter>,
    /// Tickets with an active team are alive whatever their runs show.
    teams: Option<Arc<dyn TeamRepository>>,
}

impl std::fmt::Debug for ReleaseStale {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReleaseStale").finish_non_exhaustive()
    }
}

impl ReleaseStale {
    #[must_use]
    pub fn new(
        tickets: Arc<TicketService>,
        aborts: Arc<AbortAttempts>,
        runs: Arc<RunService>,
        starter: Arc<TicketStarter>,
    ) -> Self {
        Self {
            tickets,
            aborts,
            runs,
            starter,
            teams: None,
        }
    }

    /// Keeps the tickets of active teams, which hold a claim between their member runs.
    #[must_use]
    pub fn with_teams(mut self, teams: Arc<dyn TeamRepository>) -> Self {
        self.teams = Some(teams);
        self
    }
}

/// How long a claim may stay without a run and without news, by the status of its ticket.
#[must_use]
pub const fn stale_limit_ms(status: TicketStatus, stale_minutes: i64) -> Option<i64> {
    match status {
        TicketStatus::Planned => Some(PLANNED_CLAIM_STALE_MINUTES * MINUTE_MS),
        TicketStatus::InProgress => Some(stale_minutes * MINUTE_MS),
        _ => None,
    }
}

#[async_trait]
impl PassStep for ReleaseStale {
    async fn run(&self, context: &PassContext, report: &mut PassReport) -> Result<(), AppError> {
        let config = &context.config;
        let actor = self.starter.actor().await?;
        // read first: a setup ending meanwhile has its run in the list read afterwards
        let launching = self.starter.launching_keys();
        let active = self.runs.active().await?;
        let with_run: HashSet<&str> = active
            .iter()
            .filter_map(Run::dispatch)
            .filter_map(|dispatch| dispatch.subject_key.as_deref())
            .collect();
        let with_team = match &self.teams {
            Some(teams) => teams.active_ticket_keys().await?,
            None => HashSet::new(),
        };
        // a passed team leaves its ticket in progress until it is marked done
        let with_passed = match &self.teams {
            Some(teams) => teams.passed_ticket_keys().await?,
            None => HashSet::new(),
        };
        for view in self.tickets.list(&TicketFilter::default()).await? {
            let record = view.ticket.record();
            let key = record.key.to_string();
            let Some(assignee) = record.assignee.as_deref() else {
                continue;
            };
            if config.agent_prefix.is_empty()
                || !assignee.starts_with(&config.agent_prefix)
                || with_run.contains(key.as_str())
                || launching.contains(&key)
                || with_team.contains(&key)
                || (record.status == TicketStatus::InProgress && with_passed.contains(&key))
            {
                continue;
            }
            let Some(limit) = stale_limit_ms(record.status, config.stale_minutes) else {
                continue;
            };
            let idle = context.now.as_millis() - record.updated_at.as_millis();
            if idle <= limit {
                continue;
            }
            if record.status == TicketStatus::InProgress {
                // a claim without a run counts as an aborted attempt, as in legacy
                let reason = format!(
                    "no sign of life for more than {} min (the worker probably crashed or the machine restarted)",
                    config.stale_minutes
                );
                let request = AbortRequest {
                    key: &record.key,
                    run: None,
                    agent: assignee,
                    reason: &reason,
                    detail: None,
                    standing: Standing::Claimed,
                    expected: Some(record.version),
                    superseded: false,
                };
                match self.aborts.abort(&request, config, actor).await {
                    Ok(Aborted::Counted { .. }) => report.released.push(key.clone()),
                    // someone changed the ticket since the list: it is not stale after all
                    Ok(Aborted::Postponed) => {}
                    Err(error) => report.errors.push(format!("{key}: {}", error.message())),
                }
                continue;
            }
            match self
                .tickets
                .release(
                    &key,
                    Some("planned"),
                    actor,
                    Some(record.version),
                    WriteOptions::default(),
                )
                .await
            {
                Ok(_) => report.released.push(key.clone()),
                // someone changed the ticket since the list: it is not stale after all
                Err(error) if error.kind() == ErrorKind::Conflict => {}
                Err(error) => report.errors.push(format!("{key}: {}", error.message())),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn planned_claims_have_their_own_short_limit() {
        assert_eq!(
            stale_limit_ms(TicketStatus::Planned, 150),
            Some(5 * MINUTE_MS)
        );
        assert_eq!(
            stale_limit_ms(TicketStatus::InProgress, 150),
            Some(150 * MINUTE_MS)
        );
        assert_eq!(stale_limit_ms(TicketStatus::Blocked, 150), None);
    }
}
