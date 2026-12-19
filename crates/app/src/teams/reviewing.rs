//! The checks and the reviews of a team: run once per round, read when they ended, then judged.

use std::collections::HashSet;
use std::path::PathBuf;

use nullradix_domain::{
    ChecksFact, Id, MemberStep, ReviewReport, ReviewVerdict, ReviewsFact, RoundVerdict, Run,
    RunKind, RunTrigger, TargetBranch, TeamAction, TeamMember, TeamRole, TeamState, TicketRecord,
    TicketStatus,
};

use super::records::{TeamMemberRecord, TeamRecord, TeamRoundRecord};
use super::report::build_report_of;
use super::review::{finding_line, focus_text, review_report_of};
use super::settle::paused_kind;
use super::snapshot::template_of;
use super::step::TeamStep;
use super::writes::{NewMember, Seating};
use crate::dispatch::checks::Checked;
use crate::dispatch::pass::{PassContext, PassReport};
use crate::dispatch::runs::StartDispatchRun;
use crate::dispatcher_prompts::{DiffBase, ReviewPrompt};
use crate::tickets::{TicketView, WriteOptions};
use crate::{AppError, ErrorKind};

/// Messages of the channel a reviewer gets in its instruction.
const MESSAGES_IN_PROMPT: usize = 20;
/// Longest message in the instruction, in characters.
const MESSAGE_CHARS: usize = 500;

/// What the checks, the reviews and the tree of the round stand at.
#[derive(Debug)]
pub(super) struct Phase {
    pub(super) checks: ChecksFact,
    pub(super) reviews: ReviewsFact,
    pub(super) tree_changed: bool,
    /// Why the tree counts as changed, for the block.
    pub(super) tree_problem: Option<String>,
    /// The checks in one line, once they ran.
    pub(super) check_note: Option<String>,
}

impl Phase {
    pub(super) const fn none() -> Self {
        Self {
            checks: ChecksFact::NotRun,
            reviews: ReviewsFact::NotStarted,
            tree_changed: false,
            tree_problem: None,
            check_note: None,
        }
    }
}

/// Which reviewers a start is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reviewers {
    /// The seats that never started.
    Fresh,
    /// The seats whose runs ended without a valid verdict.
    Missing,
}

/// The reviewer rows of a round, by slot, oldest first.
fn rows_of(members: &[TeamMemberRecord], round: u32, slot: usize) -> Vec<&TeamMemberRecord> {
    members
        .iter()
        .filter(|member| {
            member.role == TeamRole::Reviewer
                && member.step == MemberStep::Review
                && member.round == round
                && member.slot as usize == slot
        })
        .collect()
}

/// The newest valid review of a seat.
fn valid_of(rows: &[&TeamMemberRecord]) -> Option<ReviewReport> {
    rows.iter()
        .rev()
        .find_map(|row| row.report.as_deref().and_then(review_report_of))
}

/// How the reviews of the round stand; a review is read only once no reviewer run is going.
pub(super) fn reviews_fact_of(
    round: u32,
    slots: &[usize],
    members: &[TeamMemberRecord],
    active: &HashSet<Id<Run>>,
    paused: &HashSet<Id<Run>>,
) -> ReviewsFact {
    let reviewers = || {
        members.iter().filter(|member| {
            member.role == TeamRole::Reviewer
                && member.step == MemberStep::Review
                && member.round == round
        })
    };
    if reviewers().any(|member| active.contains(&member.run) || member.settled_at.is_none()) {
        return ReviewsFact::Running;
    }
    let mut changes = false;
    let mut missing = 0;
    let mut restarts = 0_u32;
    for slot in slots {
        let rows = rows_of(members, round, *slot);
        if rows.is_empty() {
            return ReviewsFact::NotStarted;
        }
        if let Some(report) = valid_of(&rows) {
            changes |= report.verdict == ReviewVerdict::Changes;
        } else {
            // a run that ended on the usage limit or a start failure spends no restart
            let tried = rows.iter().filter(|row| !paused.contains(&row.run)).count();
            let spent = u32::try_from(tried.saturating_sub(1)).unwrap_or(u32::MAX);
            restarts = restarts.max(spent);
            missing += 1;
        }
    }
    ReviewsFact::Settled {
        changes,
        missing,
        restarts,
    }
}

/// The last member run of the round that is no reviewer: the run the checks are filed under.
pub(super) fn anchor_of(members: &[TeamMemberRecord], round: u32) -> Option<Id<Run>> {
    let of_round = || members.iter().rev().filter(|member| member.round == round);
    of_round()
        .find(|member| member.role != TeamRole::Reviewer)
        .or_else(|| of_round().next())
        .or(members.last())
        .map(|member| member.run)
}

/// The verdict the facts decide, once the round can be judged.
pub(super) fn decided(state: TeamState, phase: &Phase) -> Option<RoundVerdict> {
    match (state, phase.checks, phase.reviews) {
        (TeamState::Checking, ChecksFact::Failed, _) => Some(RoundVerdict::FailedChecks),
        (
            TeamState::Reviewing,
            _,
            ReviewsFact::Settled {
                missing: 0,
                changes,
                ..
            },
        ) if !phase.tree_changed => Some(if changes {
            RoundVerdict::Changes
        } else {
            RoundVerdict::Pass
        }),
        _ => None,
    }
}

impl TeamStep {
    /// The checks, the reviews and the tree of the round as the step reads them.
    pub(super) async fn phase_of(
        &self,
        team: &TeamRecord,
        key: &str,
        members: &[TeamMemberRecord],
        active: &HashSet<Id<Run>>,
        context: &PassContext,
    ) -> Result<Phase, AppError> {
        let teams = &self.service.parts.teams;
        let mut phase = Phase::none();
        match team.state {
            TeamState::Checking => {
                let detail = self.service.parts.tickets.get(key).await?;
                let record = detail.view.ticket.record();
                let nothing = context.config.checks.is_empty()
                    || record.branch.is_none()
                    || record.worktree.is_none();
                if nothing {
                    phase.checks = ChecksFact::Passed;
                    return Ok(phase);
                }
                let rounds = teams.rounds(team.id).await?;
                let anchor = rounds
                    .iter()
                    .find(|row| row.round == team.round)
                    .and_then(|row| row.anchor_run);
                let found = match anchor {
                    Some(anchor) => self.starter.checks_of(anchor).await?,
                    None => None,
                };
                if let Some(found) = found {
                    phase.check_note = Some(found.summary());
                    phase.checks = if found.required_failure().is_some() {
                        ChecksFact::Failed
                    } else {
                        ChecksFact::Passed
                    };
                }
            }
            TeamState::Reviewing => {
                let template = template_of(&team.template)?;
                let slots: Vec<usize> = template
                    .members_of(TeamRole::Reviewer)
                    .iter()
                    .map(|member| member.slot)
                    .collect();
                let paused = self.paused_reviewers(team.round, members, active).await?;
                phase.reviews = reviews_fact_of(team.round, &slots, members, active, &paused);
                if matches!(phase.reviews, ReviewsFact::Settled { .. }) {
                    phase.tree_problem = self.service.tree_problem(team, key).await?;
                    phase.tree_changed = phase.tree_problem.is_some();
                }
            }
            _ => {}
        }
        Ok(phase)
    }

    /// The reviewer runs of the round that ended on the usage limit or a start failure.
    async fn paused_reviewers(
        &self,
        round: u32,
        members: &[TeamMemberRecord],
        active: &HashSet<Id<Run>>,
    ) -> Result<HashSet<Id<Run>>, AppError> {
        let mut paused = HashSet::new();
        for member in members.iter().filter(|member| {
            member.role == TeamRole::Reviewer
                && member.round == round
                && member.report.is_none()
                && !active.contains(&member.run)
        }) {
            match self.runs.get(member.run).await {
                Ok(run) if paused_kind(&run).is_some() => {
                    paused.insert(member.run);
                }
                Ok(_) => {}
                Err(error) if error.code() == "run-not-found" => {}
                Err(error) => return Err(error),
            }
        }
        Ok(paused)
    }

    /// Runs the checks of the round once, in the ticket folder, under the anchor run.
    pub(super) async fn run_checks(
        &self,
        team: &TeamRecord,
        key: &str,
        members: &[TeamMemberRecord],
        context: &PassContext,
    ) -> Result<(), AppError> {
        let services = &self.service.parts;
        let detail = services.tickets.get(key).await?;
        let record = detail.view.ticket.record();
        let Some(folder) = record.worktree.clone() else {
            return Ok(());
        };
        let Some(anchor) = anchor_of(members, team.round) else {
            return Ok(());
        };
        let rounds = services.teams.rounds(team.id).await?;
        let known = rounds.into_iter().find(|row| row.round == team.round);
        let row = match known {
            Some(row) => row,
            None => TeamRoundRecord {
                tip: self.ticket_tip(record).await?,
                ..Self::empty_round(team)
            },
        };
        // the anchor is chosen once, so a report is always found under the same run
        let anchor = row.anchor_run.unwrap_or(anchor);
        if row.anchor_run.is_none() {
            self.write_round(
                &TeamRoundRecord {
                    anchor_run: Some(anchor),
                    ..row
                },
                context,
            )
            .await?;
        }
        match self
            .starter
            .checked_in(anchor, &folder, record, &context.config)
            .await?
        {
            Checked::Skipped | Checked::Pending | Checked::Report(_) => Ok(()),
        }
    }

    /// The tip of the ticket branch; none when the ticket has no branch to read.
    async fn ticket_tip(&self, record: &TicketRecord) -> Result<Option<String>, AppError> {
        let Some(ticket) = self.ticket_of(record).await? else {
            return Ok(None);
        };
        self.service
            .parts
            .git
            .branch_tip(&ticket.root, &ticket.branch)
            .await
    }

    fn empty_round(team: &TeamRecord) -> TeamRoundRecord {
        TeamRoundRecord {
            team: team.id,
            round: team.round,
            tip: None,
            anchor_run: None,
            verdict: None,
        }
    }

    /// Writes the row of a round, opening it when it is not there yet.
    async fn write_round(
        &self,
        round: &TeamRoundRecord,
        context: &PassContext,
    ) -> Result<(), AppError> {
        let teams = &self.service.parts.teams;
        let opened = teams.insert_round(round, context.now).await?;
        let written = if opened.value {
            opened
        } else {
            teams.update_round(round, context.now).await?
        };
        if let Some(change) = &written.change {
            self.service.parts.signal.notify(change);
        }
        Ok(())
    }

    /// Records the verdict of the round once; a repeat changes nothing.
    pub(super) async fn record_verdict(
        &self,
        team: &TeamRecord,
        verdict: RoundVerdict,
        context: &PassContext,
    ) -> Result<(), AppError> {
        let rounds = self.service.parts.teams.rounds(team.id).await?;
        let row = rounds
            .into_iter()
            .find(|row| row.round == team.round)
            .unwrap_or_else(|| Self::empty_round(team));
        if row.verdict == Some(verdict) {
            return Ok(());
        }
        self.write_round(
            &TeamRoundRecord {
                verdict: Some(verdict),
                ..row
            },
            context,
        )
        .await
    }

    /// Does the checks and reviews action of the step; true when the step of the team is done.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn review_action(
        &self,
        action: &TeamAction,
        team: &TeamRecord,
        key: &str,
        members: &[TeamMemberRecord],
        active: &HashSet<Id<Run>>,
        phase: &Phase,
        context: &PassContext,
        report: &mut PassReport,
    ) -> Result<bool, AppError> {
        match action {
            TeamAction::RunChecks => self.run_checks(team, key, members, context).await?,
            TeamAction::StartReviewers | TeamAction::RestartReviewers => {
                let which = if *action == TeamAction::StartReviewers {
                    Reviewers::Fresh
                } else {
                    Reviewers::Missing
                };
                if context.idle.is_none() {
                    self.start_reviewers(team, key, members, active, which, context, report)
                        .await?;
                }
            }
            TeamAction::StartRound(next) => {
                if let Some(verdict) = decided(team.state, phase) {
                    self.start_round(team, *next, verdict, phase, members, context)
                        .await?;
                    return Ok(true);
                }
            }
            TeamAction::Pass => {
                self.pass_team(team, key, members, context).await?;
                return Ok(true);
            }
            TeamAction::Block { reason } => {
                self.block_round(team, reason, phase, key, context).await?;
                return Ok(true);
            }
            _ => {}
        }
        Ok(false)
    }

    /// Blocks the team at the end of a round, keeping the verdict and naming a moved tree.
    pub(super) async fn block_round(
        &self,
        team: &TeamRecord,
        reason: &str,
        phase: &Phase,
        key: &str,
        context: &PassContext,
    ) -> Result<(), AppError> {
        if let Some(verdict) = decided(team.state, phase) {
            self.record_verdict(team, verdict, context).await?;
        }
        let reason = match &phase.tree_problem {
            Some(problem) if phase.tree_changed => format!("{reason}: {problem}"),
            _ => reason.to_owned(),
        };
        self.block(team, &reason, key, context).await
    }

    /// Passes the team: the verdict is kept, the team ends and its ticket is done.
    pub(super) async fn pass_team(
        &self,
        team: &TeamRecord,
        key: &str,
        members: &[TeamMemberRecord],
        context: &PassContext,
    ) -> Result<(), AppError> {
        self.record_verdict(team, RoundVerdict::Pass, context)
            .await?;
        let services = &self.service.parts;
        let mut next = team.clone();
        next.state = TeamState::Passed;
        next.finished_at = Some(services.clock.now());
        let Some(written) = services.teams.update_team(&next, context.now).await? else {
            return Ok(());
        };
        if let Some(change) = &written.change {
            services.signal.notify(change);
        }
        let note = format!("The team passed in round {}.", team.round);
        if let Err(error) = services.channel.status(&written.value, &note).await {
            tracing::warn!(team = %team.id, error = %error.message(), "cannot post the pass");
        }
        self.finish_ticket(&written.value, key, members, context)
            .await
    }

    /// Marks the ticket of a passed team done as the team, then hands it to the done gate.
    pub(super) async fn finish_ticket(
        &self,
        team: &TeamRecord,
        key: &str,
        members: &[TeamMemberRecord],
        context: &PassContext,
    ) -> Result<(), AppError> {
        let services = &self.service.parts;
        // a crash after the pass write is made good here; the write is idempotent
        if let Some(estimates) = &self.estimates
            && let Err(error) = estimates.record_team_actual(key).await
        {
            tracing::warn!(team = %team.id, error = %error.message(), "cannot store the minutes");
        }
        let detail = services.tickets.get(key).await?;
        let record = detail.view.ticket.record();
        let agent = context.config.team_agent(key);
        let ours = record.assignee.as_deref() == Some(agent.as_str());
        let was_done = record.status == TicketStatus::Done;
        let view = match record.status {
            TicketStatus::InProgress if ours => {
                let Some(view) = self.move_done(team, key, record, context).await? else {
                    return Ok(());
                };
                view
            }
            // done but never given to the gate: the gate step is tried again
            TicketStatus::Done => detail.view,
            _ => return Ok(()),
        };
        let stored = services
            .teams
            .rounds(team.id)
            .await?
            .iter()
            .find(|row| row.round == team.round)
            .and_then(|row| row.anchor_run);
        let (Some(evaluate), Some(anchor)) = (
            &self.evaluate,
            stored.or_else(|| anchor_of(members, team.round)),
        ) else {
            return Ok(());
        };
        let run = services.runs.get(anchor).await?;
        // a gate that took this run already is not asked again on every pass
        if was_done && evaluate.gate().taken(view.ticket.record(), &run).await? {
            return Ok(());
        }
        evaluate
            .gate()
            .finished(view.ticket.record(), &run, &context.config)
            .await?;
        Ok(())
    }

    /// Moves the ticket to done; a refused move blocks the ticket once and gives none.
    async fn move_done(
        &self,
        team: &TeamRecord,
        key: &str,
        record: &TicketRecord,
        context: &PassContext,
    ) -> Result<Option<TicketView>, AppError> {
        let acceptance = record
            .acceptance
            .trim()
            .is_empty()
            .then(|| format!("The team passed its review in round {}.", team.round));
        let actor = self.service.actor().await?;
        let moved = self
            .service
            .parts
            .tickets
            .move_to(
                key,
                Some("done"),
                acceptance.as_deref(),
                actor,
                Some(record.version),
                WriteOptions::default(),
            )
            .await;
        match moved {
            Ok(view) => Ok(Some(view)),
            Err(error)
                if error.kind() == ErrorKind::Invalid
                    && matches!(
                        error.code(),
                        "dependency-open" | "question-open" | "acceptance-missing"
                    ) =>
            {
                let reason = format!("Team passed, ticket cannot be done: {}", error.message());
                let since = team.finished_at.unwrap_or(context.now);
                self.hold_ticket(&reason, key, since, context).await?;
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    /// Passed teams whose ticket was left in progress, or done without the gate: tried again.
    pub(super) async fn finish_passed(&self, context: &PassContext, report: &mut PassReport) {
        let services = &self.service.parts;
        let (left, ungated) = tokio::join!(
            services.teams.passed_teams(),
            services.teams.passed_teams_without_merge()
        );
        let mut teams = Vec::new();
        for found in [left, ungated] {
            match found {
                Ok(found) => teams.extend(found),
                Err(error) => report
                    .errors
                    .push(format!("passed teams: {}", error.message())),
            }
        }
        for team in teams {
            if let Err(error) = self.finish_one(&team, context).await {
                let message = format!("finish team {}: {}", team.id, error.message());
                self.log.error(&message, None).await;
                report.errors.push(message);
            }
        }
    }

    /// One passed team of the recovery; a failure is for the caller to note.
    async fn finish_one(&self, team: &TeamRecord, context: &PassContext) -> Result<(), AppError> {
        let services = &self.service.parts;
        let Some(key) = services.teams.ticket_key(team.ticket).await? else {
            return Ok(());
        };
        let members = services.teams.members(team.id).await?;
        self.finish_ticket(team, &key.to_string(), &members, context)
            .await
    }

    /// The reviewers a start is for: the seats of the template without a run, or without a verdict.
    fn seats_to_start(
        slots: &[usize],
        members: &[TeamMemberRecord],
        round: u32,
        which: Reviewers,
    ) -> Vec<usize> {
        slots
            .iter()
            .copied()
            .filter(|slot| {
                let rows = rows_of(members, round, *slot);
                match which {
                    Reviewers::Fresh => rows.is_empty(),
                    Reviewers::Missing => !rows.is_empty() && valid_of(&rows).is_none(),
                }
            })
            .collect()
    }

    /// Starts the reviewers of the round in the ticket folder, each with its focus.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn start_reviewers(
        &self,
        team: &TeamRecord,
        key: &str,
        members: &[TeamMemberRecord],
        active: &HashSet<Id<Run>>,
        which: Reviewers,
        context: &PassContext,
        report: &mut PassReport,
    ) -> Result<(), AppError> {
        // builders and reviewers never run together
        let busy = members.iter().any(|member| {
            member.role != TeamRole::Reviewer
                && (member.settled_at.is_none() || active.contains(&member.run))
        });
        if busy {
            tracing::warn!(team = %team.id, "reviewers wait: a builder or merge run is not over");
            return Ok(());
        }
        let services = &self.service.parts;
        let template = template_of(&team.template)?;
        let seats = template.members_of(TeamRole::Reviewer);
        let slots: Vec<usize> = seats.iter().map(|seat| seat.slot).collect();
        let wanted = Self::seats_to_start(&slots, members, team.round, which);
        if wanted.is_empty() {
            return Ok(());
        }
        let detail = services.tickets.get(key).await?;
        let record = detail.view.ticket.record();
        let agent = context.config.team_agent(key);
        if record.status != TicketStatus::InProgress
            || record.assignee.as_deref() != Some(agent.as_str())
        {
            return Ok(());
        }
        let (Some(cwd), Some(branch)) = (record.worktree.clone(), record.branch.clone()) else {
            return Ok(());
        };
        let rounds = services.teams.rounds(team.id).await?;
        let row = rounds.into_iter().find(|row| row.round == team.round);
        let material = self.prompt_material(team, members, row.as_ref()).await?;
        let place = Place {
            key,
            branch: &branch,
            cwd: &cwd,
            agent: &agent,
        };
        for seat in seats.iter().filter(|seat| wanted.contains(&seat.slot)) {
            let started = self
                .start_reviewer(team, seat, record, &place, &material, context)
                .await?;
            match started {
                Some(run) => report.started.push(format!("team reviewer {run}")),
                None => return Ok(()),
            }
        }
        Ok(())
    }

    /// Starts the reviewer of one seat; none when the team moved on or no account is free.
    async fn start_reviewer(
        &self,
        team: &TeamRecord,
        seat: &TeamMember,
        record: &TicketRecord,
        place: &Place<'_>,
        material: &Material,
        context: &PassContext,
    ) -> Result<Option<Id<Run>>, AppError> {
        let services = &self.service.parts;
        // each start moves the team on, so it is read again for its version
        let Some(fresh) = services
            .teams
            .team(team.id)
            .await?
            .filter(|fresh| fresh.state == TeamState::Reviewing)
        else {
            return Ok(None);
        };
        let (picked, chosen) = match self
            .service
            .pick(&context.config, record, Some(seat))
            .await?
        {
            Ok(picked) => picked,
            Err(reason) => {
                tracing::info!(%reason, "a reviewer waits for an account");
                return Ok(None);
            }
        };
        let slot = u32::try_from(seat.slot).unwrap_or(u32::MAX);
        let base = self.diff_base_of(&fresh, record).await;
        let prompt = services
            .prompts
            .review_prompt(&ReviewPrompt {
                key: place.key,
                branch: place.branch,
                diff_base: base
                    .as_ref()
                    .map_or(DiffBase::Unknown, |found| found.as_base()),
                round: team.round,
                max_rounds: team.max_rounds,
                focus: seat.focus.map_or("", focus_text),
                parts: material.parts.clone(),
                checks: material.checks.clone(),
                outcomes: material.outcomes.clone(),
                findings: material.findings.clone(),
                messages: self.reviewer_lines(&fresh, slot).await?,
                own: seat.prompt.as_deref(),
            })
            .await?;
        let seating = Seating {
            member: NewMember {
                team: team.id,
                role: TeamRole::Reviewer,
                slot,
                part: None,
                round: team.round,
                step: MemberStep::Review,
            },
            part: None,
            expected: Some(fresh.version),
            new_team: None,
            part_state: None,
        };
        let started = services
            .dispatch
            .start_seated(
                StartDispatchRun {
                    kind: RunKind::Review,
                    trigger: RunTrigger::Dispatcher,
                    subject: place.key.to_owned(),
                    prompt,
                    cwd: PathBuf::from(place.cwd),
                    profile: Some(picked.choice.profile.clone()),
                    account: Some(chosen.account),
                    extra_tools: Vec::new(),
                    agent: Some(place.agent.to_owned()),
                    overrides: picked.overrides.clone(),
                    resolved: Some(picked.resolved.clone()),
                    fallback_from: picked.fallback_from.clone(),
                },
                Some(&seating),
            )
            .await;
        let run = match started {
            Ok(run) => run,
            // the team moved on or no account is free: the next pass reads it all again
            Err(error) if ["version-conflict", "dispatch-no-account"].contains(&error.code()) => {
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        services.accounts.record_start(run.id(), &chosen).await;
        Ok(Some(run.id()))
    }

    /// Where the diff of the round starts: the commit the team began at, else the base branch.
    async fn diff_base_of(&self, team: &TeamRecord, record: &TicketRecord) -> Option<Found> {
        if let Some(commit) = &team.base_commit {
            return Some(Found::Commit(commit.clone()));
        }
        let root = self.service.root_of(record).await.ok().flatten()?;
        let target = record.target_branch.as_ref().map(TargetBranch::as_str);
        match self.service.parts.git.target_tip(&root, target).await {
            Ok(tip) => tip.map(|tip| Found::BaseTip(tip.tip)),
            Err(error) => {
                tracing::warn!(error = %error.message(), "a review base branch was not read");
                None
            }
        }
    }

    /// The newest messages of the channel meant for a reviewer as `author: text` lines.
    async fn reviewer_lines(&self, team: &TeamRecord, slot: u32) -> Result<Vec<String>, AppError> {
        let found = self
            .service
            .parts
            .channel
            .recent_for(team.ticket, TeamRole::Reviewer, slot, MESSAGES_IN_PROMPT)
            .await?;
        Ok(found
            .iter()
            .map(|message| {
                let who = message
                    .role
                    .map_or_else(|| String::from("person"), |role| role.as_str().to_owned());
                let text: String = message.body.chars().take(MESSAGE_CHARS).collect();
                format!("{who}: {}", text.replace('\n', " "))
            })
            .collect())
    }

    /// What every reviewer of the round reads besides its focus.
    async fn prompt_material(
        &self,
        team: &TeamRecord,
        members: &[TeamMemberRecord],
        row: Option<&TeamRoundRecord>,
    ) -> Result<Material, AppError> {
        let services = &self.service.parts;
        let parts = services
            .teams
            .parts(team.id, team.round)
            .await?
            .iter()
            .map(|part| format!("- {}: {}", part.title, part.brief))
            .collect();
        let checks = match row.and_then(|row| row.anchor_run) {
            Some(anchor) => services
                .dispatch
                .checks(anchor)
                .await?
                .map_or_else(String::new, |found| found.summary()),
            None => String::new(),
        };
        let outcomes = members
            .iter()
            .filter(|member| member.round == team.round && member.role == TeamRole::Builder)
            .filter_map(|member| member.report.as_deref().and_then(build_report_of))
            .map(|built| built.summary.replace('\n', " "))
            .collect();
        let replies = members
            .iter()
            .filter(|member| member.round < team.round && member.role == TeamRole::Builder)
            .filter_map(|member| member.report.as_deref().and_then(build_report_of))
            .map(|built| format!("builder reply: {}", built.summary.replace('\n', " ")));
        let findings = members
            .iter()
            .filter(|member| member.round < team.round && member.role == TeamRole::Reviewer)
            .filter_map(|member| member.report.as_deref().and_then(review_report_of))
            .flat_map(|review| review.findings.iter().map(finding_line).collect::<Vec<_>>())
            .chain(replies)
            .collect();
        Ok(Material {
            parts,
            checks,
            outcomes,
            findings,
        })
    }
}

/// Where the reviewers of a ticket work.
struct Place<'a> {
    key: &'a str,
    branch: &'a str,
    cwd: &'a str,
    agent: &'a str,
}

/// A resolved start of the diff of a round.
enum Found {
    Commit(String),
    BaseTip(String),
}

impl Found {
    fn as_base(&self) -> DiffBase<'_> {
        match self {
            Self::Commit(commit) => DiffBase::Commit(commit),
            Self::BaseTip(tip) => DiffBase::BaseTip(tip),
        }
    }
}

/// The texts of a round that every reviewer prompt holds.
struct Material {
    parts: Vec<String>,
    checks: String,
    outcomes: Vec<String>,
    findings: Vec<String>,
}

#[cfg(test)]
mod tests {
    use nullradix_domain::Timestamp;
    use uuid::Uuid;

    use super::*;

    const PASS: &str = r#"{"verdict":"pass","findings":[]}"#;
    const CHANGES: &str = r#"{"verdict":"changes","findings":[{"severity":"must","text":"x"}]}"#;

    fn row(n: u128, slot: u32, report: Option<&str>, settled: bool) -> TeamMemberRecord {
        TeamMemberRecord {
            run: Id::from_uuid(Uuid::from_u128(n)),
            team: Id::from_uuid(Uuid::from_u128(1)),
            role: TeamRole::Reviewer,
            slot,
            part: None,
            round: 1,
            step: MemberStep::Review,
            report: report.map(str::to_owned),
            reported_at: None,
            settled_at: settled.then(|| Timestamp::from_millis(2)),
        }
    }

    fn fact(members: &[TeamMemberRecord], active: &[u128]) -> ReviewsFact {
        let active = active
            .iter()
            .map(|n| Id::from_uuid(Uuid::from_u128(*n)))
            .collect();
        reviews_fact_of(1, &[0, 1], members, &active, &HashSet::new())
    }

    #[test]
    fn no_row_for_a_seat_reads_as_not_started() {
        assert_eq!(fact(&[], &[]), ReviewsFact::NotStarted);
        let one = [row(10, 0, Some(PASS), true)];
        assert_eq!(fact(&one, &[]), ReviewsFact::NotStarted);
    }

    #[test]
    fn a_running_reviewer_holds_back_every_verdict_already_in() {
        let rows = [
            row(10, 0, Some(CHANGES), true),
            row(11, 1, Some(PASS), false),
        ];
        assert_eq!(fact(&rows, &[11]), ReviewsFact::Running);
        // an ended run that is not settled yet is read next pass
        assert_eq!(fact(&rows, &[]), ReviewsFact::Running);
    }

    #[test]
    fn settled_reviews_count_changes_misses_and_restarts() {
        let rows = [
            row(10, 0, Some(PASS), true),
            row(11, 1, Some(CHANGES), true),
        ];
        assert_eq!(
            fact(&rows, &[]),
            ReviewsFact::Settled {
                changes: true,
                missing: 0,
                restarts: 0
            }
        );
        let rows = [
            row(10, 0, Some(PASS), true),
            row(11, 1, None, true),
            row(12, 1, Some("not a review"), true),
        ];
        assert_eq!(
            fact(&rows, &[]),
            ReviewsFact::Settled {
                changes: false,
                missing: 1,
                restarts: 1
            }
        );
        // the restart that gave a verdict closes the miss and spends nothing more
        let rows = [
            row(10, 0, Some(PASS), true),
            row(11, 1, None, true),
            row(12, 1, Some(PASS), true),
        ];
        assert_eq!(
            fact(&rows, &[]),
            ReviewsFact::Settled {
                changes: false,
                missing: 0,
                restarts: 0
            }
        );
    }

    #[test]
    fn a_restart_of_another_seat_does_not_use_up_the_restart_of_a_seat_that_missed() {
        let rows = [
            row(10, 0, None, true),
            row(11, 0, Some(PASS), true),
            row(12, 1, None, true),
        ];
        assert_eq!(
            fact(&rows, &[]),
            ReviewsFact::Settled {
                changes: false,
                missing: 1,
                restarts: 0
            }
        );
    }

    #[test]
    fn a_run_ended_on_the_usage_limit_spends_no_restart() {
        let rows = [row(10, 0, Some(PASS), true), row(11, 1, None, true)];
        let paused: HashSet<Id<Run>> = [Id::from_uuid(Uuid::from_u128(11))].into();
        let none = HashSet::new();
        assert_eq!(
            reviews_fact_of(1, &[0, 1], &rows, &none, &paused),
            ReviewsFact::Settled {
                changes: false,
                missing: 1,
                restarts: 0
            }
        );
        // a second run of the seat that ends without a verdict is the first real miss
        let rows = [
            row(10, 0, Some(PASS), true),
            row(11, 1, None, true),
            row(12, 1, None, true),
        ];
        assert_eq!(
            reviews_fact_of(1, &[0, 1], &rows, &none, &paused),
            ReviewsFact::Settled {
                changes: false,
                missing: 1,
                restarts: 0
            }
        );
        // without the pause both runs are misses
        assert_eq!(
            reviews_fact_of(1, &[0, 1], &rows, &none, &none),
            ReviewsFact::Settled {
                changes: false,
                missing: 1,
                restarts: 1
            }
        );
    }

    #[test]
    fn the_anchor_is_the_last_run_that_is_no_reviewer() {
        let mut builder = row(5, 0, None, true);
        builder.role = TeamRole::Builder;
        builder.step = MemberStep::Build;
        let rows = [builder, row(6, 0, None, true)];
        assert_eq!(anchor_of(&rows, 1), Some(Id::from_uuid(Uuid::from_u128(5))));
        assert_eq!(anchor_of(&[], 1), None);
    }

    #[test]
    fn a_verdict_is_decided_only_for_a_round_that_can_be_judged() {
        let mut phase = Phase::none();
        phase.checks = ChecksFact::Failed;
        assert_eq!(
            decided(TeamState::Checking, &phase),
            Some(RoundVerdict::FailedChecks)
        );
        phase.reviews = ReviewsFact::Settled {
            changes: true,
            missing: 0,
            restarts: 0,
        };
        assert_eq!(
            decided(TeamState::Reviewing, &phase),
            Some(RoundVerdict::Changes)
        );
        phase.tree_changed = true;
        assert_eq!(decided(TeamState::Reviewing, &phase), None);
        phase.tree_changed = false;
        phase.reviews = ReviewsFact::Settled {
            changes: false,
            missing: 1,
            restarts: 1,
        };
        assert_eq!(decided(TeamState::Reviewing, &phase), None);
    }
}
