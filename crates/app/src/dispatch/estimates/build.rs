//! The build of a confirmed estimate: the real minutes and the notice of a passed budget.

use nullradix_domain::{EstimateState, Id, Run, RunKind, TicketKey, Timestamp};

use super::EstimateService;
use crate::AppError;
use crate::dispatch::estimate_store::BudgetWatch;
use crate::runs::RunFilter;

/// Work runs of one ticket read to add their minutes up.
const RUNS_MAX: u32 = 200;
const MINUTE_MILLIS: i64 = 60_000;

/// A build that passed its budget and is noted for the first time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverBudget {
    pub key: TicketKey,
    /// The run that carries the note.
    pub run: Id<Run>,
    pub spent_minutes: i64,
    pub budget_minutes: i64,
}

/// What a look at the budgets found: the first-time notices and the tickets that failed.
#[derive(Debug, Default)]
pub struct BudgetScan {
    pub notices: Vec<OverBudget>,
    pub errors: Vec<AppError>,
}

/// Whole minutes, rounded up.
fn minutes_up(millis: i64) -> i64 {
    millis.max(0).saturating_add(MINUTE_MILLIS - 1) / MINUTE_MILLIS
}

/// Milliseconds the work runs took since the confirmation; a running run counts up to `now`.
fn spent_millis(runs: &[Run], confirmed_at: Timestamp, now: Timestamp) -> i64 {
    runs.iter()
        .filter(|run| run.finished_at().is_none_or(|end| end >= confirmed_at))
        .filter_map(|run| {
            let start = run.started_at()?;
            let end = run.finished_at().unwrap_or(now);
            Some(end.as_millis().saturating_sub(start.as_millis()).max(0))
        })
        .fold(0, i64::saturating_add)
}

impl EstimateService {
    /// The work runs of a ticket, newest first.
    async fn work_runs(&self, key: &str) -> Result<Vec<Run>, AppError> {
        let filter = RunFilter {
            subject_key: Some(key.to_owned()),
            kind: Some(RunKind::Work),
            ..RunFilter::default()
        };
        self.parts.runs.find(&filter, RUNS_MAX).await
    }

    /// Whether the process of the run still exists; a run the daemon lost count of is not one.
    async fn is_alive(&self, run: Id<Run>) -> Result<bool, AppError> {
        let (_, progress) = self.parts.runs.output(run, i64::MAX, 0).await?;
        Ok(progress.alive && progress.report.is_none())
    }

    /// Notes the builds that passed their budget, once each; the caller writes the comment.
    pub async fn over_budget(&self, active: &[Run]) -> Result<BudgetScan, AppError> {
        let live: Vec<(&Run, &str)> = active
            .iter()
            .filter_map(|run| {
                let dispatch = run.dispatch().filter(|d| d.kind == RunKind::Work)?;
                Some((run, dispatch.subject_key.as_deref()?))
            })
            .collect();
        if live.is_empty() {
            return Ok(BudgetScan::default());
        }
        // one read of every watched budget, then only the tickets with a live run are looked at
        let watch = self.parts.repository.budget_watch().await?;
        let now = self.parts.clock.now();
        let mut scan = BudgetScan::default();
        for entry in watch {
            let text = entry.key.to_string();
            let Some((run, _)) = live.iter().find(|(_, key)| *key == text) else {
                continue;
            };
            match self.note_one(&entry, run.id(), now).await {
                Ok(Some(notice)) => scan.notices.push(notice),
                Ok(None) => {}
                Err(error) => scan.errors.push(error),
            }
        }
        Ok(scan)
    }

    /// One watched build: noted when its live run took more than the budget.
    async fn note_one(
        &self,
        entry: &BudgetWatch,
        run: Id<Run>,
        now: Timestamp,
    ) -> Result<Option<OverBudget>, AppError> {
        let runs = self.work_runs(&entry.key.to_string()).await?;
        let spent = spent_millis(&runs, entry.confirmed_at, now);
        if spent <= entry.budget_minutes.saturating_mul(MINUTE_MILLIS) {
            return Ok(None);
        }
        // after a restart a run that ended while the daemon was down looks live until it is settled
        if !self.is_alive(run).await? {
            return Ok(None);
        }
        let Some(change) = self
            .parts
            .repository
            .mark_over_budget(entry.ticket, now)
            .await?
        else {
            return Ok(None);
        };
        self.parts.signal.notify(&change);
        Ok(Some(OverBudget {
            key: entry.key.clone(),
            run,
            spent_minutes: minutes_up(spent),
            budget_minutes: entry.budget_minutes,
        }))
    }

    /// A work run settled: stores the real minutes (when `minutes`), notes a passed budget.
    pub async fn record_actual(
        &self,
        key: &str,
        run: Id<Run>,
        minutes: bool,
    ) -> Result<Option<OverBudget>, AppError> {
        let detail = self.parts.tickets.get(key).await?;
        let record = detail.view.ticket.record();
        let Some(current) = self.parts.repository.get(record.id).await? else {
            return Ok(None);
        };
        let Some(confirmed_at) = current
            .confirmed_at
            .filter(|_| current.state == EstimateState::Confirmed)
        else {
            return Ok(None);
        };
        let now = self.parts.clock.now();
        let runs = self.work_runs(key).await?;
        let spent = spent_millis(&runs, confirmed_at, now);
        let real = minutes_up(spent).max(1);
        if minutes
            && let Some(change) = self
                .parts
                .repository
                .set_actual_minutes(record.id, real, now)
                .await?
        {
            self.parts.signal.notify(&change);
        }
        // the run may have passed the budget between two passes
        let Some(budget) = current.values.budget_minutes else {
            return Ok(None);
        };
        if current.over_budget_at.is_some() || spent <= budget.saturating_mul(MINUTE_MILLIS) {
            return Ok(None);
        }
        let Some(change) = self
            .parts
            .repository
            .mark_over_budget(record.id, now)
            .await?
        else {
            return Ok(None);
        };
        self.parts.signal.notify(&change);
        Ok(Some(OverBudget {
            key: record.key.clone(),
            run,
            spent_minutes: real,
            budget_minutes: budget,
        }))
    }
}

/// What a build over its budget is told; a notice only, the run goes on.
#[must_use]
pub fn over_budget_text(notice: &OverBudget) -> String {
    format!(
        "{} min spent, over the budget of {} min. A notice only; the time limit of the profile stays.",
        notice.spent_minutes, notice.budget_minutes
    )
}

/// The comment of a build over its budget.
#[must_use]
pub fn over_budget_comment(notice: &OverBudget) -> String {
    format!("[dispatch] estimate: {}", over_budget_text(notice))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minutes_round_up_and_never_go_below_zero() {
        assert_eq!(minutes_up(0), 0);
        assert_eq!(minutes_up(1), 1);
        assert_eq!(minutes_up(60_000), 1);
        assert_eq!(minutes_up(60_001), 2);
        assert_eq!(minutes_up(-5), 0);
        assert_eq!(minutes_up(i64::MAX), i64::MAX / MINUTE_MILLIS);
    }
}
