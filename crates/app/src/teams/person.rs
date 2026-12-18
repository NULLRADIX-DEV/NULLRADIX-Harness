//! What a person does to a team: stop it with its ticket, or resume a blocked or held one.

use nullradix_domain::{RoundVerdict, TeamPartState, TeamState, TicketStatus, Version};

use super::records::TeamRecord;
use super::rounds::{findings_of, fix_parts};
use super::start::TeamService;
use crate::AppError;
use crate::tickets::WriteOptions;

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
        let team = self.team_at(key, version).await?;
        if !matches!(team.state, TeamState::Blocked | TeamState::Held) {
            return Err(AppError::conflict(
                "team-not-resumable",
                "only a blocked or held team can be resumed",
            ));
        }
        let services = &self.parts;
        let now = services.clock.now();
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
        let mut fixes = Vec::new();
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
                &team,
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
            let parts = services.teams.parts(team.id, team.round).await?;
            for part in parts
                .iter()
                .filter(|part| part.state == TeamPartState::Failed)
            {
                let mut again = part.clone();
                again.state = TeamPartState::Waiting;
                again.attempts = 0;
                services.teams.update_part(&again, now).await?;
            }
            let open = parts.iter().any(|part| part.state != TeamPartState::Merged);
            next.state = if parts.is_empty() {
                TeamState::Splitting
            } else if open {
                TeamState::Building
            } else {
                TeamState::Checking
            };
        }
        // the ticket moves first: a team that is building with a blocked ticket is stopped
        self.unblock_ticket(key).await?;
        let Some(written) = services.teams.give_parts(&team, &fixes, &next, now).await? else {
            return Err(AppError::version_conflict("team", team.id));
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

    /// Moves a blocked ticket of the team back to in progress.
    async fn unblock_ticket(&self, key: &str) -> Result<(), AppError> {
        let detail = self.parts.tickets.get(key).await?;
        let record = detail.view.ticket.record();
        if record.status != TicketStatus::Blocked {
            return Ok(());
        }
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
        Ok(())
    }
}
