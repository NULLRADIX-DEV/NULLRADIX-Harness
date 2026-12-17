//! Starting the builder of a part in a worktree of its own.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use nullradix_domain::{
    DispatcherConfig, Id, MemberStep, Run, RunKind, RunTrigger, Team, TeamPartState, TeamRole,
    TeamState, TicketRecord, TicketStatus, part_branch, part_label, part_launch_key, part_subject,
};

use super::records::{TeamMemberRecord, TeamPartRecord, TeamRecord};
use super::snapshot::template_of;
use super::start::{Seat, TeamService};
use super::writes::{NewMember, Seating};
use crate::AppError;
use crate::dispatch::accounts::{AccountPick, AccountRequest, Chosen};
use crate::dispatch::detached::{
    DetachedCreate, DetachedCreated, DetachedPurpose, DetachedRemove, detached_busy, detached_path,
    detached_subject,
};
use crate::dispatch::research::board_roots;
use crate::dispatch::runs::StartDispatchRun;
use crate::dispatch::setup::{SetupOutcome, SetupRequest};
use crate::dispatcher_prompts::BuildPrompt;

/// Builder runs one part may use up; the building phase reads it.
pub const BUILDER_ATTEMPTS: u32 = 2;

/// Messages of the channel a builder gets in its instruction.
const MESSAGES_IN_PROMPT: usize = 20;
/// Longest message in the instruction, in characters.
const MESSAGE_CHARS: usize = 500;

/// How starting the builder of a part ended.
#[derive(Debug)]
pub enum PartStart {
    Started(Box<Run>),
    /// The setup of the worktree runs in the background; the builder starts after it.
    SettingUp,
    /// No account or place is free now; the text says why.
    Waits(String),
    /// The part, team or ticket is not in a state to start; nothing was written.
    Skipped,
}

/// Everything a builder needs once its worktree is ready.
struct PartLaunch {
    team: Id<Team>,
    position: u32,
    label: String,
    branch: String,
    cwd: String,
    slot: u32,
    seat: Seat,
    chosen: Chosen,
    request: AccountRequest,
    key: String,
}

impl TeamService {
    /// The launch keys `<KEY>#<n>` of the parts whose worktree is being set up.
    #[must_use]
    pub fn launching_parts(&self) -> HashSet<String> {
        self.launching.lock().keys().cloned().collect()
    }

    /// Stops the setups that run in the background and waits for them for `limit`.
    pub async fn shutdown(&self, limit: Duration) {
        self.cancel.cancel();
        let idle = async {
            while !self.launching.lock().is_empty() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        if tokio::time::timeout(limit, idle).await.is_err() {
            tracing::warn!("the setups of team worktrees did not stop in time");
        }
    }

    /// Waits until no setup of a team worktree runs in the background any more.
    pub async fn wait_idle(&self) {
        while !self.launching.lock().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// The checkout of the ticket's repository on this machine.
    pub(super) async fn root_of(&self, record: &TicketRecord) -> Result<Option<String>, AppError> {
        let roots = board_roots(self.parts.boards.as_ref(), &self.parts.runners).await?;
        Ok(roots
            .into_iter()
            .find(|found| found.board == record.board)
            .map(|found| found.root))
    }

    /// The lowest builder slot of the template no running builder or setup holds.
    fn free_slot(&self, seats: &[u32], members: &[TeamMemberRecord], key: &str) -> Option<u32> {
        let mut used: HashSet<u32> = members
            .iter()
            .filter(|member| member.role == TeamRole::Builder && member.settled_at.is_none())
            .map(|member| member.slot)
            .collect();
        let prefix = format!("{key}#");
        used.extend(
            self.launching
                .lock()
                .iter()
                .filter(|(launch, _)| launch.starts_with(&prefix))
                .map(|(_, slot)| *slot),
        );
        seats.iter().copied().find(|slot| !used.contains(slot))
    }

    /// Starts the builder of a waiting part: account, worktree, setup, then the run.
    pub async fn start_part(
        self: &Arc<Self>,
        team_id: Id<Team>,
        position: u32,
        config: &DispatcherConfig,
    ) -> Result<PartStart, AppError> {
        let teams = &self.parts.teams;
        let Some(team) = teams.team(team_id).await? else {
            return Ok(PartStart::Skipped);
        };
        if team.state != TeamState::Building {
            return Ok(PartStart::Skipped);
        }
        let parts = teams.parts(team.id, team.round).await?;
        let Some(part) = parts.iter().find(|part| part.position == position) else {
            return Ok(PartStart::Skipped);
        };
        if !matches!(part.state, TeamPartState::Waiting | TeamPartState::Failed) {
            return Ok(PartStart::Skipped);
        }
        let Some(ticket) = teams.ticket_key(team.ticket).await? else {
            return Ok(PartStart::Skipped);
        };
        let key = ticket.to_string();
        let label = part_label(position, team.round);
        if self
            .launching
            .lock()
            .contains_key(&part_launch_key(&key, &label))
        {
            return Ok(PartStart::Skipped);
        }
        let detail = self.parts.tickets.get(&key).await?;
        let record = detail.view.ticket.record();
        let Some(ticket_branch) = record.branch.clone() else {
            return Ok(PartStart::Skipped);
        };
        let Some(root) = self.root_of(record).await? else {
            return Ok(PartStart::Skipped);
        };
        let template = template_of(&team.template)?;
        let builders = template.members_of(TeamRole::Builder);
        let slots: Vec<u32> = builders
            .iter()
            .map(|member| u32::try_from(member.slot).unwrap_or(u32::MAX))
            .collect();
        let members = teams.members(team.id).await?;
        // builders and reviewers never run together
        if members
            .iter()
            .any(|member| member.role == TeamRole::Reviewer && member.settled_at.is_none())
        {
            return Ok(PartStart::Skipped);
        }
        let Some(slot) = self.free_slot(&slots, &members, &key) else {
            return Ok(PartStart::Skipped);
        };
        let member = builders
            .iter()
            .find(|member| u32::try_from(member.slot).ok() == Some(slot))
            .copied();
        let (seat, chosen) = match self.pick(config, record, member).await? {
            Ok(picked) => picked,
            Err(reason) => return Ok(PartStart::Waits(reason)),
        };
        let branch = part_branch(&key, &label);
        let (cwd, kept) = self
            .place_worktree(
                &root,
                &ticket_branch,
                &part_subject(&key, &label),
                &branch,
                part.branch.is_some(),
            )
            .await?;
        let request = seat.request(config, record);
        let launch = PartLaunch {
            team: team.id,
            position,
            label,
            branch,
            cwd,
            slot,
            seat,
            chosen,
            request,
            key,
        };
        if !kept && !config.worktree_setup.is_empty() {
            return Ok(if self.defer(config.clone(), launch) {
                PartStart::SettingUp
            } else {
                PartStart::Skipped
            });
        }
        Ok(match self.seat_builder(&launch, config).await? {
            Some(run) => PartStart::Started(Box::new(run)),
            None => PartStart::Skipped,
        })
    }

    /// The folder of a part and whether it was kept from an earlier start.
    async fn place_worktree(
        &self,
        root: &str,
        ticket_branch: &str,
        subject: &str,
        branch: &str,
        had_folder: bool,
    ) -> Result<(String, bool), AppError> {
        let folder = detached_path(root, DetachedPurpose::Build, subject);
        let kept = had_folder
            && self
                .parts
                .detached
                .list(root, DetachedPurpose::Build)
                .await?
                .contains(&folder);
        if kept {
            return Ok((folder, true));
        }
        let Some(tip) = self.parts.git.branch_tip(root, ticket_branch).await? else {
            return Err(AppError::not_found(
                "team-branch-missing",
                format!("the branch {ticket_branch} of the ticket is not in the repository"),
            ));
        };
        let created = self
            .parts
            .detached
            .create(&DetachedCreate {
                root: root.to_owned(),
                purpose: DetachedPurpose::Build,
                subject: subject.to_owned(),
                at: tip,
                branch: Some(branch.to_owned()),
            })
            .await?;
        match created {
            DetachedCreated::Created { path, .. } => Ok((path, false)),
            DetachedCreated::Busy { path } => Err(detached_busy(DetachedPurpose::Build, &path)),
        }
    }

    /// Runs the setup of the worktree apart from the pass, then seats the builder.
    fn defer(self: &Arc<Self>, config: DispatcherConfig, launch: PartLaunch) -> bool {
        let text = part_launch_key(&launch.key, &launch.label);
        {
            // checked under the lock the wait reads; no setup starts after a shutdown
            let mut launching = self.launching.lock();
            if self.cancel.is_cancelled() {
                return false;
            }
            launching.insert(text.clone(), launch.slot);
            self.parts
                .accounts
                .hold(&text, &launch.chosen, &launch.request);
        }
        let this = Arc::clone(self);
        tokio::spawn(async move {
            // gives the hold and the entry back when the setup ends or panics
            let _guard = LaunchGuard {
                service: Arc::clone(&this),
                text: text.clone(),
            };
            if let Err(error) = this.set_up(&config, &launch).await {
                tracing::warn!(part = %text, error = %error.message(), "a team part did not start");
            }
        });
        true
    }

    async fn set_up(&self, config: &DispatcherConfig, launch: &PartLaunch) -> Result<(), AppError> {
        let minutes = u64::try_from(config.worktree_setup_timeout_minutes)
            .unwrap_or(1)
            .max(1);
        let outcome = self
            .parts
            .setup
            .run(
                &SetupRequest {
                    root: launch.cwd.clone(),
                    steps: config.worktree_setup.clone(),
                    timeout: Duration::from_secs(minutes * 60),
                    git_bash: config.claude.git_bash_path.clone(),
                },
                &self.cancel,
            )
            .await?;
        match outcome {
            SetupOutcome::Done => {
                self.seat_builder(launch, config).await?;
                Ok(())
            }
            SetupOutcome::Cancelled => Ok(()),
            SetupOutcome::Failed(failure) => {
                let reason = format!("setup {} failed ({})", failure.step(), failure.cause());
                self.fail_part(launch, &reason).await
            }
        }
    }

    /// Counts a failed attempt of a part whose builder never started.
    async fn fail_part(&self, launch: &PartLaunch, reason: &str) -> Result<(), AppError> {
        let teams = &self.parts.teams;
        let Some(team) = teams.team(launch.team).await? else {
            return Ok(());
        };
        let parts = teams.parts(team.id, team.round).await?;
        let Some(part) = parts
            .into_iter()
            .find(|part| part.position == launch.position)
        else {
            return Ok(());
        };
        let mut next = part.clone();
        next.attempts = part.attempts.saturating_add(1);
        next.branch = None;
        next.state = if next.attempts >= BUILDER_ATTEMPTS {
            TeamPartState::Failed
        } else {
            TeamPartState::Waiting
        };
        if let Some(written) = teams.update_part(&next, self.parts.clock.now()).await?
            && let Some(change) = &written.change
        {
            self.parts.signal.notify(change);
        }
        let note = format!("Part {} did not start: {reason}.", launch.label);
        self.parts.channel.status(&team, &note).await?;
        Ok(())
    }

    /// The run of the builder, the member row and the part state in one write.
    async fn seat_builder(
        &self,
        launch: &PartLaunch,
        config: &DispatcherConfig,
    ) -> Result<Option<Run>, AppError> {
        let teams = &self.parts.teams;
        // a setup may have taken minutes: the team, the part and the ticket are read again
        let Some(team) = teams.team(launch.team).await? else {
            return Ok(None);
        };
        if team.state != TeamState::Building {
            return Ok(None);
        }
        let parts = teams.parts(team.id, team.round).await?;
        let Some(part) = parts
            .iter()
            .find(|part| part.position == launch.position)
            .filter(|part| matches!(part.state, TeamPartState::Waiting | TeamPartState::Failed))
        else {
            return Ok(None);
        };
        let detail = self.parts.tickets.get(&launch.key).await?;
        let record = detail.view.ticket.record();
        let agent = config.team_agent(&launch.key);
        if record.status != TicketStatus::InProgress
            || record.assignee.as_deref() != Some(agent.as_str())
        {
            return Ok(None);
        }
        let chosen = self.confirmed(launch, config).await?;
        let Some(chosen) = chosen else {
            return Ok(None);
        };
        let template = template_of(&team.template)?;
        let own = template
            .members_of(TeamRole::Builder)
            .into_iter()
            .find(|member| u32::try_from(member.slot).ok() == Some(launch.slot))
            .and_then(|member| member.prompt.clone());
        let messages = self.messages_for(&team, launch.slot).await?;
        let prompt = self
            .parts
            .prompts
            .build_prompt(&BuildPrompt {
                key: &launch.key,
                branch: &launch.branch,
                part: &launch.label,
                title: &part.title,
                brief: &part.brief,
                touches: &part.touches,
                round: team.round,
                max_rounds: team.max_rounds,
                messages,
                own: own.as_deref(),
            })
            .await?;
        let mut building = part.clone();
        building.state = TeamPartState::Building;
        building.branch = Some(launch.branch.clone());
        let seating = Seating {
            member: NewMember {
                team: team.id,
                role: TeamRole::Builder,
                slot: launch.slot,
                part: Some(launch.position),
                round: team.round,
                step: MemberStep::Build,
            },
            part: Some(launch.label.clone()),
            expected: Some(team.version),
            new_team: None,
            part_state: Some(building),
        };
        let run = self
            .parts
            .dispatch
            .start_seated(
                StartDispatchRun {
                    kind: RunKind::Work,
                    trigger: RunTrigger::Dispatcher,
                    subject: launch.key.clone(),
                    prompt,
                    cwd: PathBuf::from(&launch.cwd),
                    profile: Some(launch.seat.choice.profile.clone()),
                    account: Some(chosen.account),
                    extra_tools: Vec::new(),
                    agent: Some(agent),
                    overrides: launch.seat.overrides.clone(),
                    resolved: Some(launch.seat.resolved.clone()),
                    fallback_from: launch.seat.fallback_from.clone(),
                },
                Some(&seating),
            )
            .await?;
        self.parts.accounts.record_start(run.id(), &chosen).await;
        let note = format!(
            "Part {} starts on builder {}.",
            launch.label,
            launch.slot + 1
        );
        if let Some(fresh) = teams.team(team.id).await? {
            self.parts.channel.status(&fresh, &note).await?;
        }
        Ok(Some(run))
    }

    /// The account chosen before the setup, or a new one when it was paused since.
    async fn confirmed(
        &self,
        launch: &PartLaunch,
        config: &DispatcherConfig,
    ) -> Result<Option<Chosen>, AppError> {
        match self
            .parts
            .accounts
            .confirm(&launch.chosen, &launch.request, config)
            .await?
        {
            AccountPick::Picked(chosen) => Ok(Some(chosen)),
            AccountPick::Waiting { reason, .. } => {
                tracing::info!(part = %launch.label, %reason, "a builder waits for an account");
                Ok(None)
            }
        }
    }

    /// The newest chat messages meant for the builder, as `author: text` lines.
    async fn messages_for(&self, team: &TeamRecord, slot: u32) -> Result<Vec<String>, AppError> {
        let found = self
            .parts
            .channel
            .recent_for(team.ticket, TeamRole::Builder, slot, MESSAGES_IN_PROMPT)
            .await?;
        Ok(found
            .iter()
            .map(|message| {
                let who = match message.role {
                    Some(role) => role.as_str().to_owned(),
                    None => String::from("person"),
                };
                let text: String = message.body.chars().take(MESSAGE_CHARS).collect();
                format!("{who}: {}", text.replace('\n', " "))
            })
            .collect())
    }

    /// Removes the builder folders of a ticket; the folders that stay are named in the result.
    pub(super) async fn remove_builder_folders(
        &self,
        root: &str,
        key: &str,
    ) -> Result<Vec<String>, AppError> {
        let own = format!("{key}-");
        let mut kept = Vec::new();
        for path in self
            .parts
            .detached
            .list(root, DetachedPurpose::Build)
            .await?
        {
            let ours = detached_subject(DetachedPurpose::Build, &path)
                .is_some_and(|subject| subject.starts_with(&own));
            if !ours {
                continue;
            }
            let removed = self
                .parts
                .detached
                .remove(&DetachedRemove {
                    root: root.to_owned(),
                    purpose: DetachedPurpose::Build,
                    path: path.clone(),
                })
                .await?;
            if let crate::dispatch::detached::DetachedRemoved::Kept(reason) = removed {
                kept.push(format!("{path} ({reason})"));
            }
        }
        Ok(kept)
    }

    /// The branches of parts that were built but not merged, in part order.
    pub(super) fn unmerged_branches(parts: &[TeamPartRecord]) -> Vec<String> {
        parts
            .iter()
            .filter(|part| part.state != TeamPartState::Merged)
            .filter_map(|part| part.branch.clone())
            .collect()
    }
}

/// Gives the account hold and the launching entry of a part back when its task ends.
struct LaunchGuard {
    service: Arc<TeamService>,
    text: String,
}

impl Drop for LaunchGuard {
    fn drop(&mut self) {
        self.service.parts.accounts.release(&self.text);
        self.service.launching.lock().remove(&self.text);
    }
}
