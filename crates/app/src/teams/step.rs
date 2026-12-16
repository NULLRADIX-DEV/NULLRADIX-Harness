//! The pass phase that moves teams on: the split is the only phase it executes so far.

use std::collections::HashSet;
use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::{
    ChecksFact, Id, MemberStep, MergeFact, ReviewsFact, Run, SplitFact, StepPart, TeamAction,
    TeamBudgetCheck, TeamFacts, TeamPart, TeamPartState, TeamRole, TeamState, Timestamp, Version,
    fallback_part, team_step,
};

use super::records::{TeamMemberRecord, TeamPartRecord, TeamRecord};
use super::snapshot::template_of;
use super::split::parts_of_report;
use super::start::TeamService;
use crate::AppError;
use crate::dispatch::log::DispatchLog;
use crate::dispatch::pass::{PassContext, PassReport, PassStep};
use crate::runs::RunService;

/// Builder runs one part may use up; the building phase reads it.
const BUILDER_ATTEMPTS: u32 = 2;

pub struct TeamStep {
    service: Arc<TeamService>,
    runs: Arc<RunService>,
    log: Arc<DispatchLog>,
}

impl std::fmt::Debug for TeamStep {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TeamStep").finish_non_exhaustive()
    }
}

/// What the split of one team stands at, with the parts a valid report holds.
struct Split {
    fact: SplitFact,
    given: Option<Vec<TeamPart>>,
}

fn split_of(
    team: &TeamRecord,
    members: &[TeamMemberRecord],
    parts: &[TeamPartRecord],
    active: &HashSet<Id<Run>>,
) -> Split {
    let splits: Vec<&TeamMemberRecord> = members
        .iter()
        .filter(|member| {
            member.role == TeamRole::Orchestrator
                && member.step == MemberStep::Split
                && member.round == team.round
        })
        .collect();
    // parts at position 0 are a split given already, whoever wrote them
    if parts.iter().any(|part| part.position == 0) {
        return Split {
            fact: SplitFact::Given,
            given: None,
        };
    }
    let valid = splits
        .iter()
        .find_map(|member| member.report.as_deref().and_then(parts_of_report));
    if valid.is_some() {
        return Split {
            fact: SplitFact::Given,
            given: valid,
        };
    }
    if splits.iter().any(|member| active.contains(&member.run)) {
        return Split {
            fact: SplitFact::Running,
            given: None,
        };
    }
    Split {
        fact: SplitFact::Idle {
            failed: u32::try_from(splits.len()).unwrap_or(u32::MAX),
        },
        given: None,
    }
}

fn records_of(team: &TeamRecord, parts: Vec<TeamPart>) -> Vec<TeamPartRecord> {
    parts
        .into_iter()
        .zip(0_u32..)
        .map(|(part, position)| TeamPartRecord {
            team: team.id,
            round: team.round,
            position,
            title: part.title,
            brief: part.brief,
            touches: part.touches,
            state: TeamPartState::Waiting,
            branch: None,
            tip: None,
            attempts: 0,
            version: Version::INITIAL,
        })
        .collect()
}

impl TeamStep {
    #[must_use]
    pub fn new(service: Arc<TeamService>, runs: Arc<RunService>, log: Arc<DispatchLog>) -> Self {
        Self { service, runs, log }
    }

    /// Settles the member runs that ended, so their rows count as over.
    async fn settle_ended(
        &self,
        members: &mut [TeamMemberRecord],
        active: &HashSet<Id<Run>>,
        now: Timestamp,
    ) -> Result<(), AppError> {
        for member in members {
            if member.settled_at.is_some() || active.contains(&member.run) {
                continue;
            }
            let settled = self
                .service
                .parts
                .teams
                .settle_member(member.run, now)
                .await?;
            if let Some(change) = &settled.change {
                self.service.parts.signal.notify(change);
            }
            member.settled_at = Some(now);
        }
        Ok(())
    }

    async fn team(
        &self,
        team: &TeamRecord,
        context: &PassContext,
        active: &HashSet<Id<Run>>,
        report: &mut PassReport,
    ) -> Result<(), AppError> {
        let teams = &self.service.parts.teams;
        let mut members = teams.members(team.id).await?;
        self.settle_ended(&mut members, active, context.now).await?;
        let parts = teams.parts(team.id, team.round).await?;
        let template = template_of(&team.template)?;
        let split = split_of(team, &members, &parts, active);
        let step_parts: Vec<StepPart<'_>> = parts
            .iter()
            .map(|part| StepPart {
                position: part.position as usize,
                state: part.state,
                attempts: part.attempts,
                touches: &part.touches,
            })
            .collect();
        let facts = TeamFacts {
            state: team.state,
            round: team.round,
            max_rounds: team.max_rounds,
            builders: template.members_of(TeamRole::Builder).len(),
            reviewers: template.members_of(TeamRole::Reviewer).len(),
            max_attempts: BUILDER_ATTEMPTS,
            split: split.fact,
            parts: &step_parts,
            // later phases have no facts yet: they read as nothing started
            merge: MergeFact::Idle,
            checks: ChecksFact::NotRun,
            reviews: ReviewsFact::NotStarted,
            tree_changed: false,
            budget: TeamBudgetCheck::Within,
        };
        let mut fallback = None;
        for action in team_step(&facts) {
            match action {
                TeamAction::StartOrchestrator => {
                    if context.idle.is_none() {
                        self.restart(team, report).await?;
                    }
                }
                TeamAction::FallBackToOnePart => {
                    fallback = Some(self.fallback(team).await?);
                }
                TeamAction::AdvanceTo(TeamState::Building) => {
                    let given = fallback.take().or(split.given.clone()).unwrap_or_default();
                    return self.give(team, given, context.now).await;
                }
                // the phases after the split are the work of later slices
                TeamAction::WarnBudget
                | TeamAction::Hold
                | TeamAction::AdvanceTo(_)
                | TeamAction::StartBuilder { .. }
                | TeamAction::MergePart { .. }
                | TeamAction::ResolveConflict { .. }
                | TeamAction::RunChecks
                | TeamAction::StartReviewers
                | TeamAction::RestartReviewers
                | TeamAction::StartRound(_)
                | TeamAction::Pass
                | TeamAction::Block { .. } => {}
            }
        }
        Ok(())
    }

    async fn restart(&self, team: &TeamRecord, report: &mut PassReport) -> Result<(), AppError> {
        let Some(run) = self.service.restart_orchestrator(team).await? else {
            return Ok(());
        };
        report
            .started
            .push(format!("team orchestrator {}", run.id()));
        Ok(())
    }

    /// The ticket as one part: its own touches, its title and its plan as the brief.
    async fn fallback(&self, team: &TeamRecord) -> Result<Vec<TeamPart>, AppError> {
        let key = self
            .service
            .parts
            .teams
            .ticket_key(team.ticket)
            .await?
            .ok_or_else(|| AppError::not_found("ticket-not-found", "the ticket is gone"))?;
        let detail = self.service.parts.tickets.get(&key.to_string()).await?;
        let record = detail.view.ticket.record();
        Ok(vec![fallback_part(
            record.title.as_str(),
            &record.plan,
            &record.touches,
        )])
    }

    /// Gives the parts and moves the team to building in one write at its version.
    async fn give(
        &self,
        team: &TeamRecord,
        parts: Vec<TeamPart>,
        now: Timestamp,
    ) -> Result<(), AppError> {
        let count = parts.len();
        let records = records_of(team, parts);
        let mut next = team.clone();
        next.state = TeamState::Building;
        let written = self
            .service
            .parts
            .teams
            .give_parts(team, &records, &next, now)
            .await?;
        let Some(written) = written else {
            return Ok(());
        };
        if let Some(change) = &written.change {
            self.service.parts.signal.notify(change);
        }
        let note = if count == 0 {
            String::from("The parts are in; building starts.")
        } else {
            format!("The ticket is split into {count} part(s); building starts.")
        };
        self.service
            .parts
            .channel
            .status(&written.value, &note)
            .await?;
        Ok(())
    }
}

#[async_trait]
impl PassStep for TeamStep {
    async fn run(&self, context: &PassContext, report: &mut PassReport) -> Result<(), AppError> {
        let teams = self.service.parts.teams.active_teams().await?;
        if teams.is_empty() {
            return Ok(());
        }
        let active: HashSet<Id<Run>> = self.runs.active().await?.iter().map(Run::id).collect();
        for team in teams {
            if let Err(error) = self.team(&team, context, &active, report).await {
                let message = format!("team {}: {}", team.id, error.message());
                self.log.error(&message, None).await;
                report.errors.push(message);
            }
        }
        Ok(())
    }
}
