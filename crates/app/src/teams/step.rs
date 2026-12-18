//! The pass phase that moves teams on: the split, the parts, the checks and the reviews.

use std::collections::HashSet;
use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::{
    DispatcherConfig, Id, MemberStep, Run, SplitFact, StepPart, TeamAction, TeamBudgetCheck,
    TeamFacts, TeamPart, TeamPartState, TeamRole, TeamState, TicketStatus, Timestamp, Version,
    fallback_part, next_merge_of, part_label, part_launch_key, team_step,
};

use super::build::{BUILDER_ATTEMPTS, PartStart};
use super::records::{TeamMemberRecord, TeamPartRecord, TeamRecord};
use super::settle::paused_kind;
use super::snapshot::template_of;
use super::split::parts_of_report;
use super::start::TeamService;
use crate::AppError;
use crate::dispatch::evaluate::EvaluateRuns;
use crate::dispatch::log::DispatchLog;
use crate::dispatch::pass::{PassContext, PassReport, PassStep};
use crate::dispatch::pause::{NoPauseHook, PauseHook};
use crate::dispatch::start::TicketStarter;
use crate::notifier::{NoNotifier, Notifier};
use crate::runs::RunService;

pub struct TeamStep {
    pub(super) service: Arc<TeamService>,
    pub(super) runs: Arc<RunService>,
    /// Tells which tickets a start is still working on; their teams are left alone.
    pub(super) starter: Arc<TicketStarter>,
    pub(super) log: Arc<DispatchLog>,
    /// Holds the pause hook that takes builders ended on the usage limit.
    pub(super) evaluate: Option<Arc<EvaluateRuns>>,
    pub(super) notifier: Arc<dyn Notifier>,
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

/// The parts as the step sees them; a part whose worktree is being set up holds its place.
fn step_parts_of<'a>(
    team: &TeamRecord,
    parts: &'a [TeamPartRecord],
    key: &str,
    launching: &HashSet<String>,
) -> Vec<StepPart<'a>> {
    parts
        .iter()
        .map(|part| {
            let label = part_label(part.position, team.round);
            let setting_up = launching.contains(&part_launch_key(key, &label));
            StepPart {
                position: part.position as usize,
                state: if setting_up && part.state == TeamPartState::Waiting {
                    TeamPartState::Building
                } else {
                    part.state
                },
                attempts: part.attempts,
                touches: &part.touches,
            }
        })
        .collect()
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
    pub fn new(
        service: Arc<TeamService>,
        runs: Arc<RunService>,
        starter: Arc<TicketStarter>,
        log: Arc<DispatchLog>,
    ) -> Self {
        Self {
            service,
            runs,
            starter,
            log,
            evaluate: None,
            notifier: Arc::new(NoNotifier),
        }
    }

    /// Takes the pause hook of the evaluation, so a builder ended on the usage limit pauses.
    #[must_use]
    pub fn with_pauses(mut self, evaluate: Arc<EvaluateRuns>) -> Self {
        self.evaluate = Some(evaluate);
        self
    }

    /// Shows the notice of a blocked team.
    #[must_use]
    pub fn with_notifier(mut self, notifier: Arc<dyn Notifier>) -> Self {
        self.notifier = notifier;
        self
    }

    pub(super) fn pause_hook(&self) -> Arc<dyn PauseHook> {
        self.evaluate.as_ref().map_or_else(
            || Arc::new(NoPauseHook) as Arc<dyn PauseHook>,
            |found| found.pause_hook(),
        )
    }

    /// Stops the team of a ticket that left in progress or lost the team agent; true if so.
    async fn stop_if_left(
        &self,
        team: &TeamRecord,
        key: &str,
        config: &DispatcherConfig,
    ) -> Result<bool, AppError> {
        let detail = self.service.parts.tickets.get(key).await?;
        let record = detail.view.ticket.record();
        let agent = config.team_agent(key);
        let ours = record.assignee.as_deref() == Some(agent.as_str());
        // a blocked team holds its ticket blocked, still with the team agent
        let held = team.state == TeamState::Blocked && record.status == TicketStatus::Blocked;
        if ours && (record.status == TicketStatus::InProgress || held) {
            return Ok(false);
        }
        // the version may have moved while the members settled; the stop is made at the read one
        let Some(fresh) = self.service.parts.teams.team(team.id).await? else {
            return Ok(true);
        };
        self.service
            .stop(&fresh, "the ticket is no longer in progress with its team")
            .await?;
        Ok(true)
    }

    /// Settles the member runs that ended; a builder settles with its part in one write.
    async fn settle_ended(
        &self,
        team: &TeamRecord,
        members: &mut [TeamMemberRecord],
        active: &HashSet<Id<Run>>,
        key: &str,
        context: &PassContext,
    ) -> Result<(), AppError> {
        for member in members {
            if member.settled_at.is_some() || active.contains(&member.run) {
                continue;
            }
            // a run seated after the snapshot may be live; only a missing one is gone
            let run = match self.runs.get(member.run).await {
                Ok(run) => Some(run),
                Err(error) if error.code() == "run-not-found" => None,
                Err(error) => return Err(error),
            };
            if run.as_ref().is_some_and(|run| run.status().is_active()) {
                continue;
            }
            if member.role == TeamRole::Builder {
                if !self.settle_builder(team, member, run, key, context).await? {
                    continue;
                }
            } else if member.role == TeamRole::Orchestrator && member.step == MemberStep::Merge {
                if !self.settle_merger(team, member, run, key, context).await? {
                    continue;
                }
            } else {
                if let (TeamRole::Reviewer, Some(run)) = (member.role, &run)
                    && let Some(kind) = paused_kind(run)
                {
                    let detail = self.service.parts.tickets.get(key).await?;
                    self.pause_hook()
                        .paused_member(run, detail.view.ticket.record(), kind, &context.config)
                        .await?;
                }
                let settled = self
                    .service
                    .parts
                    .teams
                    .settle_member(member.run, context.now)
                    .await?;
                if let Some(change) = &settled.change {
                    self.service.parts.signal.notify(change);
                }
            }
            member.settled_at = Some(context.now);
        }
        Ok(())
    }

    /// Settles a resolver of a stopped team once its run has ended; a live one is left to end.
    async fn settle_stopped_merger(
        &self,
        member: &TeamMemberRecord,
        context: &PassContext,
    ) -> Result<(), AppError> {
        let teams = &self.service.parts.teams;
        let run = match self.runs.get(member.run).await {
            Ok(run) => Some(run),
            Err(error) if error.code() == "run-not-found" => None,
            Err(error) => return Err(error),
        };
        if run.as_ref().is_some_and(|run| run.status().is_active()) {
            return Ok(());
        }
        let Some(team) = teams.team(member.team).await? else {
            return Ok(());
        };
        let Some(key) = teams.ticket_key(team.ticket).await? else {
            return Ok(());
        };
        let detail = self.service.parts.tickets.get(&key.to_string()).await?;
        let record = detail.view.ticket.record();
        self.settle_stopped(&team, member, run, record, context)
            .await?;
        Ok(())
    }

    /// Takes a team waiting for answers back to building once no question is open.
    async fn resume_waiting(
        &self,
        team: TeamRecord,
        key: &str,
        context: &PassContext,
    ) -> Result<TeamRecord, AppError> {
        if team.state != TeamState::Waiting {
            return Ok(team);
        }
        let detail = self.service.parts.tickets.get(key).await?;
        if !detail.view.open_questions.is_empty() {
            return Ok(team);
        }
        let mut next = team.clone();
        next.state = TeamState::Building;
        let Some(written) = self
            .service
            .parts
            .teams
            .update_team(&next, context.now)
            .await?
        else {
            return Ok(team);
        };
        if let Some(change) = &written.change {
            self.service.parts.signal.notify(change);
        }
        self.service
            .parts
            .channel
            .status(
                &written.value,
                "The questions are answered; building goes on.",
            )
            .await?;
        Ok(written.value)
    }

    /// Settles the ended members and reads the team again; none when it is over.
    async fn settled_team(
        &self,
        team: &TeamRecord,
        members: &mut [TeamMemberRecord],
        active: &HashSet<Id<Run>>,
        key: &str,
        context: &PassContext,
    ) -> Result<Option<TeamRecord>, AppError> {
        self.settle_ended(team, members, active, key, context)
            .await?;
        // the settling may have moved the team and its parts on
        let Some(team) = self.service.parts.teams.team(team.id).await? else {
            return Ok(None);
        };
        if !team.state.is_active() {
            return Ok(None);
        }
        Ok(Some(self.resume_waiting(team, key, context).await?))
    }

    async fn team(
        &self,
        team: &TeamRecord,
        context: &PassContext,
        report: &mut PassReport,
    ) -> Result<(), AppError> {
        let teams = &self.service.parts.teams;
        let key = teams.ticket_key(team.ticket).await?;
        let Some(key) = key.map(|key| key.to_string()) else {
            return Ok(());
        };
        // a start that is still setting up the ticket seats the orchestrator itself
        if self.starter.launching_keys().contains(&key) {
            return Ok(());
        }
        if self.stop_if_left(team, &key, &context.config).await? {
            return Ok(());
        }
        let mut members = teams.members(team.id).await?;
        // read after the members: a run seated since is in the rows and so in the list
        let active: HashSet<Id<Run>> = self.runs.active().await?.iter().map(Run::id).collect();
        let Some(team) = self
            .settled_team(team, &mut members, &active, &key, context)
            .await?
        else {
            return Ok(());
        };
        // the hold is made once; a person's move back after it is left alone
        if team.state == TeamState::Blocked {
            return self.hold_pending(&team, &key, context).await;
        }
        let team = &team;
        let parts = teams.parts(team.id, team.round).await?;
        let template = template_of(&team.template)?;
        let split = split_of(team, &members, &parts, &active);
        let launching = self.service.launching_parts();
        let step_parts = step_parts_of(team, &parts, &key, &launching);
        let merge = self
            .merge_fact_of(team, &members, next_merge_of(&step_parts))
            .await?;
        let phase = self
            .phase_of(team, &key, &members, &active, context)
            .await?;
        let facts = TeamFacts {
            state: team.state,
            round: team.round,
            max_rounds: team.max_rounds,
            builders: template.members_of(TeamRole::Builder).len(),
            reviewers: template.members_of(TeamRole::Reviewer).len(),
            max_attempts: BUILDER_ATTEMPTS,
            split: split.fact,
            parts: &step_parts,
            merge,
            checks: phase.checks,
            reviews: phase.reviews,
            tree_changed: phase.tree_changed,
            budget: TeamBudgetCheck::Within,
        };
        let mut fallback = None;
        for action in team_step(&facts) {
            match action {
                TeamAction::StartOrchestrator if context.idle.is_none() => {
                    self.restart(team, report).await?;
                }
                TeamAction::FallBackToOnePart => {
                    fallback = Some(self.fallback(team).await?);
                }
                TeamAction::AdvanceTo(TeamState::Building)
                    if team.state == TeamState::Splitting =>
                {
                    let given = fallback.take().or(split.given.clone()).unwrap_or_default();
                    return self.give_split(team, given, &key, context).await;
                }
                TeamAction::StartBuilder { position } if context.idle.is_none() => {
                    self.start_builder(team, position, context, report).await?;
                }
                TeamAction::AdvanceTo(next) => {
                    return self.advance(team, next, &key, context).await;
                }
                TeamAction::MergePart { position } | TeamAction::ResolveConflict { position } => {
                    let held = facts.budget == TeamBudgetCheck::Hold;
                    self.integrate(team, position, &key, held, context, report)
                        .await?;
                }
                TeamAction::RunChecks
                | TeamAction::StartReviewers
                | TeamAction::RestartReviewers
                | TeamAction::StartRound(_)
                | TeamAction::Block { .. }
                | TeamAction::Pass => {
                    let done = self
                        .review_action(
                            &action, team, &key, &members, &active, &phase, context, report,
                        )
                        .await?;
                    if done {
                        return Ok(());
                    }
                }
                TeamAction::StartOrchestrator
                | TeamAction::StartBuilder { .. }
                | TeamAction::WarnBudget
                | TeamAction::Hold => {}
            }
        }
        Ok(())
    }

    async fn start_builder(
        &self,
        team: &TeamRecord,
        position: usize,
        context: &PassContext,
        report: &mut PassReport,
    ) -> Result<(), AppError> {
        let position = u32::try_from(position).unwrap_or(u32::MAX);
        let started = self
            .service
            .start_part(team.id, position, &context.config)
            .await?;
        match started {
            PartStart::Started(run) => {
                report.started.push(format!("team builder {}", run.id()));
            }
            PartStart::SettingUp => report
                .started
                .push(format!("team part {} sets up", position + 1)),
            PartStart::Waits(_) | PartStart::Skipped => {}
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

    /// Gives the parts of a split unless the orchestrator changed the branch or its folder.
    async fn give_split(
        &self,
        team: &TeamRecord,
        parts: Vec<TeamPart>,
        key: &str,
        context: &PassContext,
    ) -> Result<(), AppError> {
        // the orchestrator reads only: the branch and its folder must be as they were
        if let Some(problem) = self.tree_problem(team, key).await? {
            let reason = format!("Team: the split changed the ticket: {problem}");
            return self.block(team, &reason, key, context).await;
        }
        self.give(team, parts, context.now).await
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
        for team in teams {
            if let Err(error) = self.team(&team, context, report).await {
                let message = format!("team {}: {}", team.id, error.message());
                self.log.error(&message, None).await;
                report.errors.push(message);
            }
        }
        if let Err(error) = self.finish_passed(context).await {
            let message = format!("passed team: {}", error.message());
            self.log.error(&message, None).await;
            report.errors.push(message);
        }
        for member in self.service.parts.teams.open_mergers().await? {
            if let Err(error) = self.settle_stopped_merger(&member, context).await {
                let message = format!("resolver {}: {}", member.run, error.message());
                self.log.error(&message, None).await;
                report.errors.push(message);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use nullradix_domain::TeamOrigin;
    use uuid::Uuid;

    use super::*;

    fn team() -> TeamRecord {
        TeamRecord {
            id: Id::from_uuid(Uuid::from_u128(1)),
            ticket: Id::from_uuid(Uuid::from_u128(2)),
            template_id: None,
            template: String::from("{}"),
            origin: TeamOrigin::Dispatcher,
            state: TeamState::Splitting,
            round: 1,
            max_rounds: 3,
            base_commit: None,
            hold_reason: None,
            budget_cents: None,
            budget_tokens: None,
            budget_warned_at: None,
            created_at: Timestamp::from_millis(1),
            updated_at: Timestamp::from_millis(1),
            finished_at: None,
            version: Version::INITIAL,
        }
    }

    fn part(position: u32) -> TeamPartRecord {
        records_of(
            &team(),
            vec![TeamPart {
                title: String::from("Part"),
                brief: String::from("Build."),
                touches: vec![String::from("src/")],
            }],
        )
        .remove(0)
        .at(position)
    }

    impl TeamPartRecord {
        fn at(mut self, position: u32) -> Self {
            self.position = position;
            self
        }
    }

    fn orchestrator(n: u128, report: Option<&str>) -> TeamMemberRecord {
        TeamMemberRecord {
            run: Id::from_uuid(Uuid::from_u128(n)),
            team: team().id,
            role: TeamRole::Orchestrator,
            slot: 0,
            part: None,
            round: 1,
            step: MemberStep::Split,
            report: report.map(str::to_owned),
            reported_at: None,
            settled_at: None,
        }
    }

    const VALID: &str = r#"{"parts":[{"title":"A","brief":"B","touches":["src/"]}]}"#;

    #[test]
    fn a_part_at_position_0_is_a_split_given_whoever_wrote_it() {
        let members = [orchestrator(1, None)];
        let split = split_of(&team(), &members, &[part(0)], &HashSet::new());
        assert!(matches!(split.fact, SplitFact::Given));
        assert!(split.given.is_none());
        // parts that start later are no split
        let split = split_of(&team(), &members, &[part(1)], &HashSet::new());
        assert!(matches!(split.fact, SplitFact::Idle { failed: 1 }));
    }

    #[test]
    fn a_valid_report_is_given_a_running_orchestrator_waits_and_misses_count() {
        let given = [orchestrator(1, Some(VALID))];
        let split = split_of(&team(), &given, &[], &HashSet::new());
        assert!(matches!(split.fact, SplitFact::Given));
        assert_eq!(split.given.unwrap().len(), 1);
        let running = [orchestrator(1, Some("not a split")), orchestrator(2, None)];
        let active = HashSet::from([running[1].run]);
        let split = split_of(&team(), &running, &[], &active);
        assert!(matches!(split.fact, SplitFact::Running));
        let split = split_of(&team(), &running, &[], &HashSet::new());
        assert!(matches!(split.fact, SplitFact::Idle { failed: 2 }));
        let none = split_of(&team(), &[], &[], &HashSet::new());
        assert!(matches!(none.fact, SplitFact::Idle { failed: 0 }));
    }
}
