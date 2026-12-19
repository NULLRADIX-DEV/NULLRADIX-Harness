//! The pass phase that moves teams on: the split, the parts, the checks and the reviews.

use std::collections::HashSet;
use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::{
    DispatcherConfig, Id, IdleReason, MemberStep, Run, SPLIT_CHANGED_TEXT, SplitFact, StepPart,
    TeamAction, TeamBudget, TeamBudgetCheck, TeamFacts, TeamPart, TeamPartState, TeamRole,
    TeamState, TicketStatus, Timestamp, Version, check_budget, fallback_part, hold_text,
    next_merge_of, part_label, part_launch_key, spend_percent, team_step, warning_text,
};

use super::build::{BUILDER_ATTEMPTS, PartStart};
use super::records::{TeamMemberRecord, TeamPartRecord, TeamRecord};
use super::settle::paused_kind;
use super::snapshot::template_of;
use super::split::parts_of_report;
use super::start::TeamService;
use crate::AppError;
use crate::budgets::{BudgetHolds, BudgetService};
use crate::dispatch::estimates::EstimateService;
use crate::dispatch::evaluate::EvaluateRuns;
use crate::dispatch::log::DispatchLog;
use crate::dispatch::pass::{PassContext, PassReport, PassStep};
use crate::dispatch::pause::{NoPauseHook, PauseHook};
use crate::dispatch::start::TicketStarter;
use crate::notifier::{NoNotifier, Notice, NoticeKind, Notifier};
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
    /// Tells which project budgets are reached; without it only the global hold stops starts.
    budgets: Option<Arc<BudgetService>>,
    /// Takes the real minutes of a passed team into its estimate.
    pub(super) estimates: Option<Arc<EstimateService>>,
}

impl std::fmt::Debug for TeamStep {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TeamStep").finish_non_exhaustive()
    }
}

const WAIT_BODY: &str = "The team waits for a budget hold to lift.";
const LIFT_BODY: &str = "The budget hold is lifted: the team goes on.";

/// Whether a step starts a member run.
fn starts_member(actions: &[TeamAction]) -> bool {
    actions.iter().any(|action| {
        matches!(
            action,
            TeamAction::StartOrchestrator
                | TeamAction::StartBuilder { .. }
                | TeamAction::StartReviewers
                | TeamAction::RestartReviewers
                | TeamAction::ResolveConflict { .. }
        )
    })
}

/// What the spend of a team means; without limits nothing does.
struct TeamBudgetState {
    check: TeamBudgetCheck,
    percent: u32,
}

impl TeamBudgetState {
    const fn none() -> Self {
        Self {
            check: TeamBudgetCheck::Within,
            percent: 0,
        }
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
            budgets: None,
            estimates: None,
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

    /// Reads the project budgets, so a reached one stops the starts of a team too.
    #[must_use]
    pub fn with_budgets(mut self, budgets: Arc<BudgetService>) -> Self {
        self.budgets = Some(budgets);
        self
    }

    /// Writes the wall clock of a passed team into its confirmed estimate.
    #[must_use]
    pub fn with_estimates(mut self, estimates: Arc<EstimateService>) -> Self {
        self.estimates = Some(estimates);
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
        let held = matches!(team.state, TeamState::Blocked | TeamState::Held)
            && record.status == TicketStatus::Blocked;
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
        holds: &BudgetHolds,
        context: &PassContext,
        report: &mut PassReport,
    ) -> Result<(), AppError> {
        let teams = &self.service.parts.teams;
        let Some(ticket) = teams.ticket_key(team.ticket).await? else {
            return Ok(());
        };
        let key = ticket.to_string();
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
        if matches!(team.state, TeamState::Blocked | TeamState::Held) {
            return self.hold_pending(&team, &key, context).await;
        }
        // a reached budget of the project stops the starts like the global one
        let project_hold = holds.projects.get(ticket.project().as_str());
        let stopped;
        let context = match project_hold {
            Some(reason) if context.idle.is_none() => {
                stopped = PassContext {
                    idle: Some(IdleReason::Budget(reason.clone())),
                    ..context.clone()
                };
                &stopped
            }
            _ => context,
        };
        self.step_team(team, &members, &active, &key, context, report)
            .await
    }

    /// One step of a team that is neither blocked nor held: the facts, then the actions.
    async fn step_team(
        &self,
        team: TeamRecord,
        members: &[TeamMemberRecord],
        active: &HashSet<Id<Run>>,
        key: &str,
        context: &PassContext,
        report: &mut PassReport,
    ) -> Result<(), AppError> {
        let teams = &self.service.parts.teams;
        let parts = teams.parts(team.id, team.round).await?;
        let template = template_of(&team.template)?;
        let split = split_of(&team, members, &parts, active);
        let launching = self.service.launching_parts();
        let step_parts = step_parts_of(&team, &parts, key, &launching);
        let merge = self
            .merge_fact_of(&team, members, next_merge_of(&step_parts))
            .await?;
        let phase = self.phase_of(&team, key, members, active, context).await?;
        // the spend is read once per step: a run that ends meanwhile counts at the next one
        let budget = self.budget_of(&team).await?;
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
            budget: budget.check,
        };
        let actions = team_step(&facts);
        let starts = starts_member(&actions);
        let merging = actions
            .iter()
            .any(|action| matches!(action, TeamAction::MergePart { .. }));
        self.note_wait(&team, starts, merging, context).await;
        let mut fallback = None;
        // a warning writes the team: the actions after it go on from the written one
        let mut current = team;
        for action in actions {
            let team = &current;
            match action {
                TeamAction::WarnBudget => {
                    if let Some(written) = self.warn_budget(team, &budget, key, context).await? {
                        current = written;
                    }
                }
                TeamAction::Hold => {
                    // running members finish first, and a clean merge needs no run
                    let running = members.iter().any(|member| member.settled_at.is_none());
                    if !running && !merging {
                        let reason = hold_text(budget.percent);
                        return self.hold_budget(team, &reason, key, context).await;
                    }
                }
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
                    return self.give_split(team, given, key, context).await;
                }
                TeamAction::StartBuilder { position } if context.idle.is_none() => {
                    self.start_builder(team, position, context, report).await?;
                }
                TeamAction::AdvanceTo(next) => {
                    return self.advance(team, next, key, context).await;
                }
                TeamAction::MergePart { position } | TeamAction::ResolveConflict { position } => {
                    let held = facts.budget == TeamBudgetCheck::Hold;
                    let stood_back = self
                        .integrate(team, position, key, held, context, report)
                        .await?;
                    // a conflict that no budget lets a run resolve is the hold itself
                    let running = members.iter().any(|member| member.settled_at.is_none());
                    if stood_back && held && !running {
                        let reason = hold_text(budget.percent);
                        return self.hold_budget(team, &reason, key, context).await;
                    }
                }
                TeamAction::RunChecks
                | TeamAction::StartReviewers
                | TeamAction::RestartReviewers
                | TeamAction::StartRound(_)
                | TeamAction::Block { .. }
                | TeamAction::Pass => {
                    let done = self
                        .review_action(&action, team, key, members, active, &phase, context, report)
                        .await?;
                    if done {
                        return Ok(());
                    }
                }
                TeamAction::StartOrchestrator | TeamAction::StartBuilder { .. } => {}
            }
        }
        Ok(())
    }

    /// The limits, the spend and what they mean for the next member run.
    async fn budget_of(&self, team: &TeamRecord) -> Result<TeamBudgetState, AppError> {
        let limits = TeamBudget {
            cents: team.budget_cents,
            tokens: team.budget_tokens,
        };
        if limits.cents.is_none() && limits.tokens.is_none() {
            return Ok(TeamBudgetState::none());
        }
        let spend = self.service.parts.teams.spend(team.id).await?;
        let check = check_budget(limits, spend, team.budget_warned_at.is_some());
        let percent = spend_percent(limits, spend).unwrap_or(0);
        Ok(TeamBudgetState { check, percent })
    }

    /// The one warning of the team: written first, so a restart never says it twice.
    async fn warn_budget(
        &self,
        team: &TeamRecord,
        budget: &TeamBudgetState,
        key: &str,
        context: &PassContext,
    ) -> Result<Option<TeamRecord>, AppError> {
        let services = &self.service.parts;
        let mut next = team.clone();
        next.budget_warned_at = Some(context.now);
        let Some(written) = services.teams.update_team(&next, context.now).await? else {
            return Ok(None);
        };
        if let Some(change) = &written.change {
            services.signal.notify(change);
        }
        let text = warning_text(budget.percent);
        if let Err(error) = services.channel.status(&written.value, &text).await {
            tracing::warn!(team = %team.id, error = %error.message(), "cannot post the warning");
        }
        let title = match services.tickets.get(key).await {
            Ok(detail) => detail.view.ticket.record().title.as_str().to_owned(),
            Err(_) => key.to_owned(),
        };
        let notice = Notice::team_budget(NoticeKind::BudgetWarning, key, &title, &text);
        if let Err(error) = self.notifier.notify(&notice).await {
            let text = format!("cannot show a notice: {}", error.message());
            self.log.error(&text, Some(key)).await;
        }
        Ok(Some(written.value))
    }

    /// Says once that a global or project budget keeps the starts back, and once that it lifted.
    pub(super) async fn note_wait(
        &self,
        team: &TeamRecord,
        starting: bool,
        merging: bool,
        context: &PassContext,
    ) {
        let waiting = matches!(context.idle, Some(IdleReason::Budget(_)));
        if !(starting || merging && !waiting) {
            return;
        }
        let channel = &self.service.parts.channel;
        let newest = match channel
            .newest_status_of(team, &[WAIT_BODY, LIFT_BODY])
            .await
        {
            Ok(newest) => newest,
            Err(error) => {
                tracing::warn!(team = %team.id, error = %error.message(), "cannot read the wait");
                return;
            }
        };
        let body = match (waiting, newest) {
            (true, Some(0)) | (false, None | Some(1)) => return,
            (true, _) => WAIT_BODY,
            (false, Some(_)) => LIFT_BODY,
        };
        if let Err(error) = channel.status(team, body).await {
            tracing::warn!(team = %team.id, error = %error.message(), "cannot post the wait");
        }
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
        if let Some(problem) = self.service.tree_problem(team, key).await? {
            let reason = format!("{SPLIT_CHANGED_TEXT}: {problem}");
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
            .give_parts(team, &[], &records, &next, now)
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
        let holds = match &self.budgets {
            Some(budgets) if !teams.is_empty() => {
                budgets.holds(context.now).await.unwrap_or_else(|error| {
                    tracing::warn!(error = %error.message(), "cannot read the budget holds");
                    BudgetHolds::default()
                })
            }
            _ => BudgetHolds::default(),
        };
        for team in teams {
            if let Err(error) = self.team(&team, &holds, context, report).await {
                let message = format!("team {}: {}", team.id, error.message());
                self.log.error(&message, None).await;
                report.errors.push(message);
            }
        }
        self.finish_passed(context, report).await;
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
