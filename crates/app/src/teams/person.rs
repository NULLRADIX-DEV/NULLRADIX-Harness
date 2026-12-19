//! What a person does to a team: stop it with its ticket, or resume a blocked or held one.

use nullradix_domain::{
    CONFLICT_UNRESOLVED_TEXT, NO_VERDICT_TEXT, RoundVerdict, SPLIT_CHANGED_TEXT, TREE_MOVED_TEXT,
    TeamBudget, TeamBudgetCheck, TeamPartState, TeamState, TicketStatus, Version, check_budget,
    hold_text, spend_percent,
};

use super::records::{TeamPartRecord, TeamRecord};
use super::rounds::{findings_of, fix_parts};
use super::start::TeamService;
use crate::AppError;
use crate::tickets::{TicketPatch, WriteOptions};

/// Most rounds a team may reach by resuming, as the tables allow.
pub const RESUME_ROUNDS_MAX: u32 = 10;

/// What a person asks when resuming a team.
#[derive(Debug, Clone, Copy, Default)]
pub struct ResumeRequest {
    /// Raises the limit of rounds by one and starts the next round.
    pub extra_round: bool,
    pub budget_cents: Option<i64>,
    pub budget_tokens: Option<i64>,
}

/// Stopping and resuming a team stay with the person.
#[must_use]
pub fn team_needs_person() -> AppError {
    AppError::forbidden(
        "team-needs-person",
        "a person stops or resumes a team, in the app or in a terminal outside the run",
    )
}

fn not_active() -> AppError {
    AppError::conflict("team-not-active", "the team of this ticket is over")
}

impl TeamService {
    /// The active team of the ticket when the caller read its version.
    async fn team_at(&self, key: &str, version: Version) -> Result<TeamRecord, AppError> {
        let detail = self.parts.tickets.get(key).await?;
        let team = self
            .parts
            .teams
            .active_team(detail.view.ticket.id())
            .await?
            .ok_or_else(not_active)?;
        if team.version != version {
            return Err(AppError::version_conflict("team", team.id));
        }
        Ok(team)
    }

    /// Stops the team of a ticket and puts the ticket back to planned.
    pub async fn stop_by_person(&self, key: &str, version: Version) -> Result<(), AppError> {
        let team = self.team_at(key, version).await?;
        self.stop(&team, "stopped by a person").await?;
        let over = self.parts.teams.team(team.id).await?;
        if over.is_none_or(|over| over.state != TeamState::Stopped) {
            return Err(AppError::version_conflict("team", team.id));
        }
        let detail = self.parts.tickets.get(key).await?;
        let record = detail.view.ticket.record();
        if matches!(
            record.status,
            TicketStatus::InProgress | TicketStatus::Blocked
        ) {
            let actor = self.actor().await?;
            self.parts
                .tickets
                .release(
                    key,
                    Some("planned"),
                    actor,
                    Some(record.version),
                    WriteOptions::default(),
                )
                .await?;
        }
        Ok(())
    }

    /// Resumes a blocked or held team, with one more round when asked.
    pub async fn resume_by_person(
        &self,
        key: &str,
        version: Version,
        request: &ResumeRequest,
    ) -> Result<(), AppError> {
        check_budgets(request)?;
        let team = self.team_at(key, version).await?;
        if !matches!(team.state, TeamState::Blocked | TeamState::Held) {
            return Err(AppError::conflict(
                "team-not-resumable",
                "only a blocked or held team can be resumed",
            ));
        }
        let services = &self.parts;
        self.check_budget_left(&team, request).await?;
        let rounds = services.teams.rounds(team.id).await?;
        let verdict = rounds
            .iter()
            .find(|row| row.round == team.round)
            .and_then(|row| row.verdict);
        let used_up = team.round >= team.max_rounds
            && matches!(
                verdict,
                Some(RoundVerdict::Changes | RoundVerdict::FailedChecks)
            );
        let mut next = team.clone();
        next.hold_reason = None;
        next.budget_cents = request.budget_cents.or(team.budget_cents);
        next.budget_tokens = request.budget_tokens.or(team.budget_tokens);
        let (fixes, resets) = self
            .plan_resume(&team, key, request, verdict, used_up, &mut next)
            .await?;
        // the ticket moves first: a team that is building with a blocked ticket is stopped
        let reason = self.unblock_ticket(key).await?;
        let now = services.clock.now();
        let written = services
            .teams
            .give_parts(&team, &resets, &fixes, &next, now)
            .await;
        let written = match written {
            Ok(Some(written)) => written,
            // the team write was lost: the ticket is held again as it was
            Ok(None) => {
                self.reblock_ticket(&team, key, reason).await;
                return Err(AppError::version_conflict("team", team.id));
            }
            Err(error) => {
                self.reblock_ticket(&team, key, reason).await;
                return Err(error);
            }
        };
        if let Some(change) = &written.change {
            services.signal.notify(change);
        }
        let note = if request.extra_round {
            format!("The team resumes with round {}.", next.round)
        } else {
            String::from("The team resumes.")
        };
        if let Err(error) = services.channel.status(&written.value, &note).await {
            tracing::warn!(team = %team.id, error = %error.message(), "cannot post the resume");
        }
        Ok(())
    }

    /// Refuses a resume while the budget the team would have is spent: it would hold at once.
    async fn check_budget_left(
        &self,
        team: &TeamRecord,
        request: &ResumeRequest,
    ) -> Result<(), AppError> {
        let limits = TeamBudget {
            cents: request.budget_cents.or(team.budget_cents),
            tokens: request.budget_tokens.or(team.budget_tokens),
        };
        if limits.cents.is_none() && limits.tokens.is_none() {
            return Ok(());
        }
        let spend = self.parts.teams.spend(team.id).await?;
        if check_budget(limits, spend, true) != TeamBudgetCheck::Hold {
            return Ok(());
        }
        let percent = spend_percent(limits, spend).unwrap_or(100);
        Err(AppError::conflict(
            "team-budget-reached",
            format!("{}: raise the budget to resume", hold_text(percent)),
        ))
    }

    /// The fix parts and the parts to reset of a resume; `next` gets the round and the state.
    async fn plan_resume(
        &self,
        team: &TeamRecord,
        key: &str,
        request: &ResumeRequest,
        verdict: Option<RoundVerdict>,
        used_up: bool,
        next: &mut TeamRecord,
    ) -> Result<(Vec<TeamPartRecord>, Vec<TeamPartRecord>), AppError> {
        let services = &self.parts;
        let mut fixes = Vec::new();
        let mut resets = Vec::new();
        if request.extra_round {
            if team.max_rounds >= RESUME_ROUNDS_MAX {
                return Err(AppError::invalid(
                    "team-rounds-max",
                    format!("a team has at most {RESUME_ROUNDS_MAX} rounds"),
                ));
            }
            let Some(verdict) = verdict.filter(|found| *found != RoundVerdict::Pass) else {
                return Err(AppError::conflict(
                    "team-no-round-to-start",
                    "no round ended with findings to send back",
                ));
            };
            next.max_rounds = team.max_rounds + 1;
            next.round = team.round + 1;
            next.state = TeamState::Building;
            let first = services.teams.parts(team.id, 1).await?;
            let members = services.teams.members(team.id).await?;
            fixes = fix_parts(
                team,
                &first,
                &findings_of(&members, team.round),
                verdict == RoundVerdict::FailedChecks,
                None,
                next.round,
            );
        } else if used_up {
            return Err(AppError::conflict(
                "team-rounds-used-up",
                "the rounds are used up: resume with an extra round",
            ));
        } else {
            self.check_cause(team, key).await?;
            let parts = services.teams.parts(team.id, team.round).await?;
            resets = parts
                .iter()
                .filter(|part| {
                    part.state == TeamPartState::Failed && team.state == TeamState::Blocked
                })
                .map(|part| {
                    let mut again = part.clone();
                    again.state = TeamPartState::Waiting;
                    again.attempts = 0;
                    again
                })
                .collect();
            let open = parts.iter().any(|part| part.state != TeamPartState::Merged);
            next.state = if parts.is_empty() {
                TeamState::Splitting
            } else if open {
                TeamState::Building
            } else {
                TeamState::Checking
            };
        }
        Ok((fixes, resets))
    }

    /// Refuses a plain resume of a block that would come back at once, and says why.
    async fn check_cause(&self, team: &TeamRecord, key: &str) -> Result<(), AppError> {
        let Some(reason) = team.hold_reason.as_deref() else {
            return Ok(());
        };
        let refuse = |why: &str| {
            Err(AppError::conflict(
                "team-resume-refused",
                format!("{why}: stop the team and plan the ticket again"),
            ))
        };
        if reason.starts_with(NO_VERDICT_TEXT) {
            return refuse("a reviewer of the round gave no valid verdict");
        }
        if reason.starts_with("Team: merge conflict of part")
            && reason.contains(CONFLICT_UNRESOLVED_TEXT)
        {
            return refuse("the merge conflict of a part is still not resolved");
        }
        // the tree must be as the round left it: a person may have put it back
        let tree = if reason.starts_with(TREE_MOVED_TEXT) {
            let mut reviewing = team.clone();
            reviewing.state = TeamState::Reviewing;
            self.tree_problem(&reviewing, key).await?
        } else if reason.starts_with(SPLIT_CHANGED_TEXT) {
            self.tree_problem(team, key).await?
        } else {
            None
        };
        match tree {
            Some(problem) => refuse(&format!("the ticket is still not as it was: {problem}")),
            None => Ok(()),
        }
    }

    /// Moves a blocked ticket of the team back to in progress; the reason it was blocked for.
    async fn unblock_ticket(&self, key: &str) -> Result<Option<String>, AppError> {
        let detail = self.parts.tickets.get(key).await?;
        let record = detail.view.ticket.record();
        if record.status != TicketStatus::Blocked {
            return Ok(None);
        }
        let reason = record.blocked_reason.clone();
        let actor = self.actor().await?;
        self.parts
            .tickets
            .move_to(
                key,
                Some("in-progress"),
                None,
                actor,
                Some(record.version),
                WriteOptions::default(),
            )
            .await?;
        Ok(Some(reason.unwrap_or_default()))
    }

    /// Blocks the ticket again after a resume that did not happen; a failure is only logged.
    async fn reblock_ticket(&self, team: &TeamRecord, key: &str, reason: Option<String>) {
        let Some(reason) = reason else {
            return;
        };
        let reason = if reason.trim().is_empty() {
            String::from("Team resume failed")
        } else {
            reason
        };
        let undone = async {
            // another resume that won the team write owns the ticket now
            let still = self.parts.teams.team(team.id).await?;
            let waiting =
                still.is_some_and(|now| matches!(now.state, TeamState::Blocked | TeamState::Held));
            if !waiting {
                return Ok(());
            }
            let detail = self.parts.tickets.get(key).await?;
            let record = detail.view.ticket.record();
            let patch = TicketPatch {
                status: Some(String::from("blocked")),
                blocked_reason: Some(Some(reason)),
                ..TicketPatch::default()
            };
            let actor = self.actor().await?;
            self.parts
                .tickets
                .update(key, &patch, actor, record.version, WriteOptions::default())
                .await
                .map(drop)
        };
        if let Err(error) = undone.await {
            tracing::warn!(error = %error.message(), "cannot block the ticket again");
        }
    }

    /// Why the ticket branch or its folder is not as the round left it; none when it is.
    pub(super) async fn tree_problem(
        &self,
        team: &TeamRecord,
        key: &str,
    ) -> Result<Option<String>, AppError> {
        let services = &self.parts;
        let detail = services.tickets.get(key).await?;
        let record = detail.view.ticket.record();
        let expected = if team.state == TeamState::Reviewing {
            let rounds = services.teams.rounds(team.id).await?;
            rounds
                .iter()
                .find(|row| row.round == team.round)
                .and_then(|row| row.tip.clone())
        } else {
            team.base_commit.clone()
        };
        if let (Some(branch), Some(expected), Some(root)) = (
            record.branch.as_deref(),
            expected.as_deref(),
            self.root_of(record).await?,
        ) {
            let tip = services.git.branch_tip(&root, branch).await?;
            if tip.as_deref() != Some(expected) {
                let now = tip.as_deref().unwrap_or("none");
                return Ok(Some(format!(
                    "the branch {branch} moved from {expected} to {now}"
                )));
            }
        }
        if let Some(folder) = record.worktree.as_deref()
            && !services.git.clean(folder).await?
        {
            return Ok(Some(format!(
                "the ticket folder {folder} has changes that are not committed"
            )));
        }
        Ok(None)
    }
}

/// A budget a person sets is a positive amount, as the tables require.
fn check_budgets(request: &ResumeRequest) -> Result<(), AppError> {
    for value in [request.budget_cents, request.budget_tokens]
        .into_iter()
        .flatten()
    {
        if value <= 0 {
            return Err(AppError::invalid(
                "team-budget-invalid",
                "a budget is more than zero",
            ));
        }
    }
    Ok(())
}
