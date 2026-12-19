//! Merging the built parts into the ticket branch, resolving conflicts and moving on.

use std::path::PathBuf;

use nullradix_domain::{
    AbortCategory, DispatchOutcome, Id, MemberStep, MergeFact, MergeStrategy, ResolverRun,
    ResolverState, Run, RunKind, RunTrigger, TeamPartState, TeamRole, TeamState, TicketRecord,
    TicketStatus, branch_subject, merge_fact, part_branch, part_label,
};

use super::records::{TeamMemberRecord, TeamPartRecord, TeamRecord, TeamRoundRecord};
use super::snapshot::template_of;
use super::step::TeamStep;
use super::writes::{MergedPart, NewMember, Seating};
use crate::AppError;
use crate::dispatch::detached::{DetachedPurpose, DetachedRemove, DetachedRemoved, detached_path};
use crate::dispatch::merge::BLOCKING_CODES;
use crate::dispatch::merge_git::{
    BranchDeletion, DeleteBranch, HalfMerge, MergeOutcome, MergeRequest,
};
use crate::dispatch::pass::{PassContext, PassReport};
use crate::dispatch::pause::PauseKind;
use crate::dispatch::runs::StartDispatchRun;
use crate::dispatcher_prompts::MergePartsPrompt;

/// Messages of the channel the conflict resolver gets in its instruction.
const MESSAGES_IN_PROMPT: usize = 20;
/// Longest message in the instruction, in characters.
const MESSAGE_CHARS: usize = 500;

/// Where the ticket stands: its branch, its checkout and its folder.
pub(super) struct Ticket<'a> {
    pub(super) record: &'a TicketRecord,
    pub(super) branch: String,
    pub(super) root: String,
}

/// The sentence of the channel that tells a part conflicts with the ticket.
fn conflict_note(label: &str, files: &[String]) -> String {
    if files.is_empty() {
        return format!("Part {label} conflicts with the ticket; the orchestrator resolves it.");
    }
    format!(
        "Part {label} conflicts with the ticket in {}; the orchestrator resolves it.",
        files.join(", ")
    )
}

/// What came of the folders and the branch of a merged part.
#[derive(Debug, Default)]
struct Cleaned {
    /// Folders and branches that stay, each with its reason.
    kept: Vec<String>,
}

impl TeamStep {
    /// The conflict resolver runs of the team in this round, as the domain reads them.
    pub(super) async fn resolver_runs(
        &self,
        team: &TeamRecord,
        members: &[TeamMemberRecord],
    ) -> Result<Vec<ResolverRun>, AppError> {
        let mut found = Vec::new();
        for member in members {
            let merger = member.role == TeamRole::Orchestrator && member.step == MemberStep::Merge;
            let Some(position) = member.part.filter(|_| merger && member.round == team.round)
            else {
                continue;
            };
            let position = position as usize;
            // an ended run is settled before the facts are read, so what is not settled runs
            if member.settled_at.is_none() {
                found.push(ResolverRun {
                    position,
                    state: ResolverState::Running,
                });
                continue;
            }
            let run = match self.runs.get(member.run).await {
                Ok(run) => Some(run),
                Err(error) if error.code() == "run-not-found" => None,
                Err(error) => return Err(error),
            };
            let paused = run
                .as_ref()
                .and_then(Run::result)
                .and_then(|result| result.abort.as_ref())
                .is_some_and(|abort| {
                    matches!(
                        abort.category,
                        AbortCategory::UsageLimit | AbortCategory::StartFailed
                    )
                });
            found.push(ResolverRun {
                position,
                state: if paused {
                    ResolverState::Paused
                } else {
                    ResolverState::Failed
                },
            });
        }
        Ok(found)
    }

    /// The merge fact of the team: its resolver runs and the part the next merge takes.
    pub(super) async fn merge_fact_of(
        &self,
        team: &TeamRecord,
        members: &[TeamMemberRecord],
        next: Option<usize>,
    ) -> Result<MergeFact, AppError> {
        let runs = self.resolver_runs(team, members).await?;
        Ok(merge_fact(next, &runs))
    }

    /// The ticket of the team where the merges go; none when it is not placed.
    pub(super) async fn ticket_of<'a>(
        &self,
        record: &'a TicketRecord,
    ) -> Result<Option<Ticket<'a>>, AppError> {
        let Some(branch) = record.branch.clone() else {
            return Ok(None);
        };
        let Some(root) = self.service.root_of(record).await? else {
            return Ok(None);
        };
        Ok(Some(Ticket {
            record,
            branch,
            root,
        }))
    }

    /// Merges a built part or starts its conflict run; true if a budget stops that run.
    pub(super) async fn integrate(
        &self,
        team: &TeamRecord,
        position: usize,
        key: &str,
        held: bool,
        context: &PassContext,
        report: &mut PassReport,
    ) -> Result<bool, AppError> {
        let services = &self.service.parts;
        let position = u32::try_from(position).unwrap_or(u32::MAX);
        let parts = services.teams.parts(team.id, team.round).await?;
        let Some(part) = parts
            .into_iter()
            .find(|part| part.position == position && part.state == TeamPartState::Built)
        else {
            return Ok(false);
        };
        let detail = services.tickets.get(key).await?;
        let Some(ticket) = self.ticket_of(detail.view.ticket.record()).await? else {
            return Ok(false);
        };
        let label = part_label(position, team.round);
        let Some(branch) = part.branch.clone() else {
            let reason = format!("Team: part {label} has no branch to merge");
            self.block(team, &reason, key, context).await?;
            return Ok(false);
        };
        let git = &services.git;
        let known = git.branch_tip(&ticket.root, &branch).await?;
        let Some(tip) = known.or_else(|| part.tip.clone()) else {
            let reason = format!("Team: part {label} lost its branch {branch}");
            self.block(team, &reason, key, context).await?;
            return Ok(false);
        };
        // a merge a crash cut off from its write, or a conflict resolved by hand
        if git
            .branch_contains(&ticket.root, &ticket.branch, &tip)
            .await?
        {
            let note = format!("Part {label} is in {} already.", ticket.branch);
            self.merged(team, &part, &tip, None, &note, &ticket, key)
                .await?;
            return Ok(false);
        }
        let request = MergeRequest {
            root: ticket.root.clone(),
            branch: branch.clone(),
            target: Some(ticket.branch.clone()),
            message: format!("Merge part {label} of {key} ({branch})"),
            strategy: MergeStrategy::Merge,
        };
        let outcome = match git.merge(&request).await {
            Ok(outcome) => outcome,
            Err(error) if BLOCKING_CODES.contains(&error.code()) => {
                let reason = format!("Team: part {label} cannot be merged: {}", error.message());
                self.block(team, &reason, key, context).await?;
                return Ok(false);
            }
            Err(error) => return Err(error),
        };
        match outcome {
            MergeOutcome::Merged { tip, .. } => {
                let note = format!("Part {label} is merged into {}.", ticket.branch);
                self.merged(team, &part, &tip, None, &note, &ticket, key)
                    .await?;
                Ok(false)
            }
            MergeOutcome::Conflict { files } => {
                // a held budget starts no run, and a merge alone is no start
                if context.idle.is_some() || held {
                    self.note_wait(team, true, false, context).await;
                    return Ok(true);
                }
                self.start_resolver(team, &part, &files, &ticket, key, context, report)
                    .await?;
                Ok(false)
            }
            // the folder takes the merge once it is clean; no attempt is counted meanwhile
            MergeOutcome::Held { kind, place, text } => {
                tracing::info!(part = %label, ?kind, %place, %text, "the merge of a part waits");
                let body = format!("Part {label} waits to merge; {place}: {text}.");
                if let Err(error) = services.channel.status_once(team, &body).await {
                    tracing::warn!(team = %team.id, error = %error.message(), "cannot post hold");
                }
                Ok(false)
            }
            MergeOutcome::Refused { reason } => {
                let reason = format!("Team: part {label} cannot be merged: {reason}");
                self.block(team, &reason, key, context).await?;
                Ok(false)
            }
        }
    }

    /// Writes the part as merged, then clears its folder and branch.
    #[allow(clippy::too_many_arguments)]
    async fn merged(
        &self,
        team: &TeamRecord,
        part: &TeamPartRecord,
        tip: &str,
        resolver: Option<Id<Run>>,
        note: &str,
        ticket: &Ticket<'_>,
        key: &str,
    ) -> Result<bool, AppError> {
        let services = &self.service.parts;
        let mut next = part.clone();
        next.state = TeamPartState::Merged;
        next.tip = Some(tip.to_owned());
        let Some(fresh) = services.teams.team(team.id).await? else {
            return Ok(false);
        };
        let message = services.channel.status_message(&fresh, note);
        let written = services
            .teams
            .merge_part(&MergedPart {
                part: &next,
                resolver,
                message: Some(&message),
                at: services.clock.now(),
            })
            .await?;
        let Some(written) = written else {
            return Ok(false);
        };
        if let Some(change) = &written.team {
            services.signal.notify(change);
        }
        if let Some(message) = &written.message {
            services.signal.notify(&message.change);
        }
        let cleaned = self.clear_part(&written.part, ticket, key).await;
        self.say_kept(&fresh, &written.part, &cleaned).await;
        Ok(true)
    }

    /// Removes the folder of a merged part and deletes its branch where it still stands.
    async fn clear_part(&self, part: &TeamPartRecord, ticket: &Ticket<'_>, key: &str) -> Cleaned {
        let mut cleaned = Cleaned::default();
        if let Err(error) = self.clear_in(part, ticket, key, &mut cleaned).await {
            tracing::warn!(error = %error.message(), "merged part folders not cleared");
            cleaned
                .kept
                .push(format!("cleanup stopped: {}", error.message()));
        }
        cleaned
    }

    async fn clear_in(
        &self,
        part: &TeamPartRecord,
        ticket: &Ticket<'_>,
        key: &str,
        cleaned: &mut Cleaned,
    ) -> Result<(), AppError> {
        if let (Some(branch), Some(tip)) = (part.branch.as_deref(), part.tip.as_deref()) {
            self.clear_branch(ticket, branch, tip, cleaned).await?;
        }
        // earlier attempts of the part keep their own branch names: `<base>-2`, `<base>-3`
        let label = part_label(part.position, part.round);
        let base = part_branch(key, &label);
        let prefix = format!("{base}-");
        let git = &self.service.parts.git;
        for name in git
            .branches_under(&ticket.root, &format!("team/{key}/"))
            .await?
        {
            let attempt = name
                .strip_prefix(&prefix)
                .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()));
            if (name != base && !attempt) || part.branch.as_deref() == Some(name.as_str()) {
                continue;
            }
            let Some(tip) = git.branch_tip(&ticket.root, &name).await? else {
                continue;
            };
            // a branch with work the ticket lacks stays whole, folder and commits
            if !git
                .integrated(&ticket.root, &name, Some(&ticket.branch))
                .await?
            {
                cleaned
                    .kept
                    .push(format!("{name} (an earlier attempt, not merged)"));
                continue;
            }
            self.clear_branch(ticket, &name, &tip, cleaned).await?;
        }
        Ok(())
    }

    /// The folder first, as git keeps a branch that is checked out; then the branch at its tip.
    async fn clear_branch(
        &self,
        ticket: &Ticket<'_>,
        branch: &str,
        tip: &str,
        cleaned: &mut Cleaned,
    ) -> Result<(), AppError> {
        let services = &self.service.parts;
        let folder = detached_path(
            &ticket.root,
            DetachedPurpose::Build,
            &branch_subject(branch),
        );
        let removed = services
            .detached
            .remove(&DetachedRemove {
                root: ticket.root.clone(),
                purpose: DetachedPurpose::Build,
                path: folder.clone(),
            })
            .await?;
        if let DetachedRemoved::Kept(reason) = removed {
            cleaned.kept.push(format!("{folder} ({reason})"));
        }
        let deleted = services
            .git
            .delete_merged(&DeleteBranch {
                root: ticket.root.clone(),
                branch: branch.to_owned(),
                tip: tip.to_owned(),
                into: ticket.branch.clone(),
            })
            .await?;
        if let BranchDeletion::Kept(reason) = deleted {
            cleaned.kept.push(format!("{branch} ({reason})"));
        }
        Ok(())
    }

    /// Names in the channel what the cleanup of a merged part left standing.
    async fn say_kept(&self, team: &TeamRecord, part: &TeamPartRecord, cleaned: &Cleaned) {
        if cleaned.kept.is_empty() {
            return;
        }
        let label = part_label(part.position, part.round);
        let note = format!(
            "Part {label} is merged; these stay: {}.",
            cleaned.kept.join("; ")
        );
        if let Err(error) = self.service.parts.channel.status(team, &note).await {
            tracing::warn!(team = %team.id, error = %error.message(), "cannot post what stays");
        }
    }

    /// The newest messages of the channel as `author: text` lines, oldest first.
    async fn channel_lines(&self, team: &TeamRecord) -> Result<Vec<String>, AppError> {
        let found = self
            .service
            .parts
            .channel
            .recent_for(team.ticket, TeamRole::Orchestrator, 0, MESSAGES_IN_PROMPT)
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

    /// Starts the orchestrator run that resolves the conflict of a part in the ticket folder.
    #[allow(clippy::too_many_arguments)]
    async fn start_resolver(
        &self,
        team: &TeamRecord,
        part: &TeamPartRecord,
        files: &[String],
        ticket: &Ticket<'_>,
        key: &str,
        context: &PassContext,
        report: &mut PassReport,
    ) -> Result<(), AppError> {
        let services = &self.service.parts;
        let record = ticket.record;
        let agent = context.config.team_agent(key);
        if record.status != TicketStatus::InProgress
            || record.assignee.as_deref() != Some(agent.as_str())
        {
            return Ok(());
        }
        let Some(cwd) = record.worktree.clone() else {
            return Ok(());
        };
        let Some(branch) = part.branch.as_deref() else {
            return Ok(());
        };
        let template = template_of(&team.template)?;
        let seat_member = template.members_of(TeamRole::Orchestrator).first().copied();
        let (seat, chosen) = match self
            .service
            .pick(&context.config, record, seat_member)
            .await?
        {
            Ok(picked) => picked,
            Err(reason) => {
                tracing::info!(%reason, "the conflict resolver waits for an account");
                return Ok(());
            }
        };
        let label = part_label(part.position, team.round);
        let messages = self.channel_lines(team).await?;
        let own = seat_member.and_then(|member| member.prompt.clone());
        let prompt = services
            .prompts
            .merge_parts_prompt(&MergePartsPrompt {
                key,
                branch: &ticket.branch,
                part_branch: branch,
                part: &label,
                title: &part.title,
                brief: &part.brief,
                touches: &part.touches,
                files,
                messages,
                own: own.as_deref(),
            })
            .await?;
        let seating = Seating {
            member: NewMember {
                team: team.id,
                role: TeamRole::Orchestrator,
                slot: 0,
                part: Some(part.position),
                round: team.round,
                step: MemberStep::Merge,
            },
            part: Some(label.clone()),
            expected: Some(team.version),
            new_team: None,
            part_state: None,
        };
        let started = services
            .dispatch
            .start_seated(
                StartDispatchRun {
                    kind: RunKind::Merge,
                    trigger: RunTrigger::Dispatcher,
                    subject: key.to_owned(),
                    prompt,
                    cwd: PathBuf::from(cwd),
                    profile: Some(seat.choice.profile.clone()),
                    account: Some(chosen.account),
                    extra_tools: Vec::new(),
                    agent: Some(agent),
                    overrides: seat.overrides.clone(),
                    resolved: Some(seat.resolved.clone()),
                    fallback_from: seat.fallback_from.clone(),
                },
                Some(&seating),
            )
            .await;
        let run = match started {
            Ok(run) => run,
            // the team moved on or no account is free: the next pass reads it all again
            Err(error) if ["version-conflict", "dispatch-no-account"].contains(&error.code()) => {
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        services.accounts.record_start(run.id(), &chosen).await;
        report.started.push(format!("team merge run {}", run.id()));
        let note = conflict_note(&label, files);
        if let Ok(Some(fresh)) = services.teams.team(team.id).await
            && let Err(error) = services.channel.status(&fresh, &note).await
        {
            tracing::warn!(part = %label, error = %error.message(), "cannot post the conflict");
        }
        Ok(())
    }

    /// Settles an ended conflict resolver; the part is merged when its commits are in the ticket.
    pub(super) async fn settle_merger(
        &self,
        team: &TeamRecord,
        member: &TeamMemberRecord,
        run: Option<Run>,
        key: &str,
        context: &PassContext,
    ) -> Result<bool, AppError> {
        let services = &self.service.parts;
        let teams = &services.teams;
        let Some(team) = teams.team(team.id).await? else {
            return Ok(false);
        };
        let detail = services.tickets.get(key).await?;
        let record = detail.view.ticket.record();
        if !team.state.is_active() {
            return self
                .settle_stopped(&team, member, run, record, context)
                .await;
        }
        let part = match member.part {
            Some(position) => teams
                .parts(team.id, member.round)
                .await?
                .into_iter()
                .find(|part| part.position == position),
            None => None,
        };
        let ticket = self.ticket_of(record).await?;
        let abort = run
            .as_ref()
            .and_then(Run::result)
            .and_then(|result| result.abort.as_ref());
        let paused = match abort.map(|abort| abort.category) {
            Some(AbortCategory::UsageLimit) => Some(PauseKind::UsageLimit),
            Some(AbortCategory::StartFailed) => Some(PauseKind::ClaudeMissing),
            _ => None,
        };
        if let (Some(kind), Some(run)) = (paused, &run) {
            // the account is paused first: a retry after a crash only pauses it once more
            self.pause_hook()
                .paused_member(run, record, kind, &context.config)
                .await?;
        }
        let open = part
            .as_ref()
            .filter(|part| part.state == TeamPartState::Built);
        if let (Some(part), Some(ticket)) = (open, &ticket)
            && let Some(tip) = self.part_tip(part, ticket).await?
            && self
                .service
                .parts
                .git
                .branch_contains(&ticket.root, &ticket.branch, &tip)
                .await?
        {
            let label = part_label(part.position, member.round);
            let note = format!("The conflict of part {label} is resolved; it is merged.");
            let written = self
                .merged(&team, part, &tip, Some(member.run), &note, ticket, key)
                .await?;
            if written {
                self.close_resolver(run.as_ref(), DispatchOutcome::MergeSession)
                    .await;
            }
            return Ok(written);
        }
        // a failed undo settles nothing, so the next pass asks again before an attempt counts
        self.undo_half_merge(&team, member, record).await?;
        let settled = teams.settle_member(member.run, context.now).await?;
        if let Some(change) = &settled.change {
            services.signal.notify(change);
        }
        if !settled.value {
            return Ok(true);
        }
        let outcome = match paused {
            Some(PauseKind::UsageLimit) => DispatchOutcome::PauseLimit,
            Some(PauseKind::ClaudeMissing) => DispatchOutcome::PauseClaudeMissing,
            None => DispatchOutcome::Abort,
        };
        self.close_resolver(run.as_ref(), outcome).await;
        if let Some(part) = open {
            let label = part_label(part.position, member.round);
            let note = if paused.is_some() {
                format!(
                    "The resolver of part {label} waits for a free account; no attempt is counted."
                )
            } else {
                format!("The conflict of part {label} is not resolved.")
            };
            if let Err(error) = services.channel.status(&team, &note).await {
                tracing::warn!(team = %team.id, error = %error.message(), "cannot post the miss");
            }
        }
        Ok(true)
    }

    /// Settles the resolver of a stopped team once its run is over: undo, settle, close.
    pub(super) async fn settle_stopped(
        &self,
        team: &TeamRecord,
        member: &TeamMemberRecord,
        run: Option<Run>,
        record: &TicketRecord,
        context: &PassContext,
    ) -> Result<bool, AppError> {
        self.undo_half_merge(team, member, record).await?;
        let services = &self.service.parts;
        let settled = services
            .teams
            .settle_member(member.run, context.now)
            .await?;
        if let Some(change) = &settled.change {
            services.signal.notify(change);
        }
        if settled.value {
            self.close_resolver(run.as_ref(), DispatchOutcome::Abort)
                .await;
        }
        Ok(true)
    }

    /// Undoes the merge of its part a resolver left half done; another merge stays and is named.
    async fn undo_half_merge(
        &self,
        team: &TeamRecord,
        member: &TeamMemberRecord,
        record: &TicketRecord,
    ) -> Result<(), AppError> {
        let services = &self.service.parts;
        let (Some(cwd), Some(position), Some(ticket)) = (
            record.worktree.as_deref(),
            member.part,
            self.ticket_of(record).await?,
        ) else {
            return Ok(());
        };
        let part = services
            .teams
            .parts(team.id, member.round)
            .await?
            .into_iter()
            .find(|part| part.position == position);
        let Some(part) = part else {
            return Ok(());
        };
        let Some(head) = self.part_tip(&part, &ticket).await? else {
            return Ok(());
        };
        if let HalfMerge::Foreign(found) = services.git.abort_merge(cwd, &head).await? {
            let note = format!(
                "A merge of {found} is under way in {cwd}; it is not the resolver's and stays."
            );
            if let Err(error) = services.channel.status_once(team, &note).await {
                tracing::warn!(team = %team.id, error = %error.message(), "cannot name the merge");
            }
        }
        Ok(())
    }

    /// The tip of the part branch now, else the one the part recorded.
    async fn part_tip(
        &self,
        part: &TeamPartRecord,
        ticket: &Ticket<'_>,
    ) -> Result<Option<String>, AppError> {
        let Some(branch) = part.branch.as_deref() else {
            return Ok(part.tip.clone());
        };
        let found = self
            .service
            .parts
            .git
            .branch_tip(&ticket.root, branch)
            .await?;
        Ok(found.or_else(|| part.tip.clone()))
    }

    /// The outcome of the settled resolver run and the usage at its end.
    async fn close_resolver(&self, run: Option<&Run>, outcome: DispatchOutcome) {
        let Some(run) = run else {
            return;
        };
        if let Err(error) = self.runs.settle_outcome(run.id(), outcome).await
            && error.kind() != crate::ErrorKind::Conflict
        {
            tracing::warn!(run = %run.id(), error = %error.message(), "outcome of a resolver");
        }
        let account = run.dispatch().and_then(|dispatch| dispatch.account);
        if let Some(account) = account {
            self.service
                .parts
                .accounts
                .record_end(run.id(), Id::from_uuid(account))
                .await;
        }
    }

    /// Moves the team to the state its parts call for; the round tip is recorded at the checks.
    pub(super) async fn advance(
        &self,
        team: &TeamRecord,
        next: TeamState,
        key: &str,
        context: &PassContext,
    ) -> Result<(), AppError> {
        let services = &self.service.parts;
        let parts = services.teams.parts(team.id, team.round).await?;
        let note = match next {
            TeamState::Integrating => String::from("All parts are built; the rest is merged."),
            TeamState::Building => String::from("A part builds again; merging goes on later."),
            TeamState::Checking => {
                format!(
                    "All {} part(s) are merged; the checks come next.",
                    parts.len()
                )
            }
            TeamState::Reviewing => String::from("The checks passed; the reviewers start."),
            _ => return Ok(()),
        };
        if next == TeamState::Checking {
            self.open_round(team, key, context).await?;
        }
        let mut moved = team.clone();
        moved.state = next;
        let Some(written) = services.teams.update_team(&moved, context.now).await? else {
            return Ok(());
        };
        if let Some(change) = &written.change {
            services.signal.notify(change);
        }
        if let Err(error) = services.channel.status(&written.value, &note).await {
            tracing::warn!(team = %team.id, error = %error.message(), "cannot post the advance");
        }
        if next == TeamState::Checking {
            self.sweep(team, &parts, key).await;
        }
        Ok(())
    }

    /// Records the tip of the ticket branch as the tip of the round; a repeat changes nothing.
    async fn open_round(
        &self,
        team: &TeamRecord,
        key: &str,
        context: &PassContext,
    ) -> Result<(), AppError> {
        let services = &self.service.parts;
        let detail = services.tickets.get(key).await?;
        let Some(ticket) = self.ticket_of(detail.view.ticket.record()).await? else {
            return Ok(());
        };
        let tip = services
            .git
            .branch_tip(&ticket.root, &ticket.branch)
            .await?;
        let round = TeamRoundRecord {
            team: team.id,
            round: team.round,
            tip,
            anchor_run: None,
            verdict: None,
        };
        let opened = services.teams.insert_round(&round, context.now).await?;
        if let Some(change) = &opened.change {
            services.signal.notify(change);
        }
        Ok(())
    }

    /// Clears what a crash after a merge left: folders and branches of the merged parts.
    async fn sweep(&self, team: &TeamRecord, parts: &[TeamPartRecord], key: &str) {
        let detail = match self.service.parts.tickets.get(key).await {
            Ok(detail) => detail,
            Err(error) => {
                tracing::warn!(error = %error.message(), "ticket unread, parts not cleared");
                return;
            }
        };
        let Ok(Some(ticket)) = self.ticket_of(detail.view.ticket.record()).await else {
            return;
        };
        for part in parts
            .iter()
            .filter(|part| part.state == TeamPartState::Merged)
        {
            // a branch that is gone was cleared with its folder
            let Some(branch) = part.branch.as_deref() else {
                continue;
            };
            let standing = self
                .service
                .parts
                .git
                .branch_tip(&ticket.root, branch)
                .await;
            if !matches!(standing, Ok(Some(_))) {
                continue;
            }
            let cleaned = self.clear_part(part, &ticket, key).await;
            // what stays was named when the part was merged
            tracing::debug!(team = %team.id, kept = cleaned.kept.len(), "parts cleared");
        }
    }
}
