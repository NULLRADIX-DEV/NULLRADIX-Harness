//! Starting the builder of a part in a worktree of its own.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use nullradix_domain::{
    DispatcherConfig, Id, MemberStep, Run, RunKind, RunTrigger, SchedulePart, Team, TeamPartState,
    TeamRole, TeamState, TicketRecord, TicketStatus, branch_subject, part_branch, part_label,
    part_launch_key, parts_to_start,
};

use super::records::{TeamMemberRecord, TeamPartRecord, TeamRecord};
use super::report::build_report_of;
use super::snapshot::template_of;
use super::start::{Seat, TeamService};
use super::writes::{NewMember, Seating};
use crate::AppError;
use crate::dispatch::accounts::{AccountPick, AccountRequest, Chosen};
use crate::dispatch::detached::{
    DetachedCreate, DetachedCreated, DetachedPurpose, DetachedRemove, detached_path,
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
    /// Ends the setup when the team is stopped or the daemon shuts down.
    cancel: CancellationToken,
}

/// A part whose worktree is set up in the background.
pub(super) struct Launching {
    pub(super) slot: u32,
    pub(super) cancel: CancellationToken,
}

/// Where the worktree of a part stands.
enum Placed {
    Ready {
        path: String,
        /// The folder of an earlier start was still there, with its setup done.
        kept: bool,
        branch: String,
    },
    /// A folder cannot be replaced or its entry cannot be dropped, and why.
    Busy(String, String),
}

/// How long a stop waits for the setups it cancelled to end.
const SETUP_STOP_WAIT: Duration = Duration::from_secs(3);

/// Folders that cannot be used a new attempt tries before it gives up.
const BUSY_TRIES: usize = 3;

/// Branch names tried for a part before it gives up.
const BRANCH_TRIES: u32 = 99;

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

    /// Ends the setups under way for the parts of a ticket and waits for them a moment.
    pub(super) async fn cancel_setups(&self, key: &str) {
        let prefix = format!("{key}#");
        for (launch, entry) in self.launching.lock().iter() {
            if launch.starts_with(&prefix) {
                entry.cancel.cancel();
            }
        }
        let ended = async {
            while self
                .launching
                .lock()
                .keys()
                .any(|launch| launch.starts_with(&prefix))
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        let _ = tokio::time::timeout(SETUP_STOP_WAIT, ended).await;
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
                .map(|(_, entry)| entry.slot),
        );
        seats.iter().copied().find(|slot| !used.contains(slot))
    }

    /// Whether the scheduler lets the part start: a free place and no clash with a busy area.
    fn may_start(
        parts: &[TeamPartRecord],
        launching: &HashSet<String>,
        (key, round): (&str, u32),
        position: u32,
        builders: usize,
    ) -> bool {
        // the parts were read again: no area or place may have been taken meanwhile
        let seen: Vec<SchedulePart<'_>> = parts
            .iter()
            .map(|other| {
                let setting_up =
                    launching.contains(&part_launch_key(key, &part_label(other.position, round)));
                SchedulePart {
                    position: other.position as usize,
                    state: if setting_up && other.state == TeamPartState::Waiting {
                        TeamPartState::Building
                    } else {
                        other.state
                    },
                    touches: &other.touches,
                }
            })
            .collect();
        parts_to_start(&seen, builders).contains(&(position as usize))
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
        let Some(ticket) = teams.ticket_key(team.ticket).await? else {
            return Ok(PartStart::Skipped);
        };
        let key = ticket.to_string();
        let label = part_label(position, team.round);
        // read before the parts: a launch that ends in between shows in the parts
        let launching = self.launching_parts();
        if launching.contains(&part_launch_key(&key, &label)) {
            return Ok(PartStart::Skipped);
        }
        let parts = teams.parts(team.id, team.round).await?;
        let Some(part) = parts.iter().find(|part| part.position == position) else {
            return Ok(PartStart::Skipped);
        };
        if !matches!(part.state, TeamPartState::Waiting | TeamPartState::Failed) {
            return Ok(PartStart::Skipped);
        }
        let template = template_of(&team.template)?;
        let builders = template.members_of(TeamRole::Builder);
        if !Self::may_start(
            &parts,
            &launching,
            (&key, team.round),
            position,
            builders.len(),
        ) {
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
        let placed = self
            .place_worktree(&root, &ticket_branch, &key, &label, part.branch.as_deref())
            .await;
        let Some((cwd, kept, branch)) = self
            .placed_or_fail(placed, team.id, position, &label)
            .await?
        else {
            return Ok(PartStart::Skipped);
        };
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
            cancel: self.cancel.child_token(),
        };
        if !kept && !config.worktree_setup.is_empty() {
            return Ok(if self.defer(config.clone(), launch) {
                PartStart::SettingUp
            } else {
                PartStart::Skipped
            });
        }
        Ok(match self.seat_or_fail(&launch, config).await? {
            Some(run) => PartStart::Started(Box::new(run)),
            None => PartStart::Skipped,
        })
    }

    /// The folder, whether it was kept and the branch; a placing that failed counts an attempt.
    async fn placed_or_fail(
        &self,
        placed: Result<Placed, AppError>,
        team: Id<Team>,
        position: u32,
        label: &str,
    ) -> Result<Option<(String, bool, String)>, AppError> {
        let reason = match placed {
            Ok(Placed::Ready { path, kept, branch }) => return Ok(Some((path, kept, branch))),
            Ok(Placed::Busy(path, why)) => format!("the folder {path} cannot be used: {why}"),
            Err(error) => error.message().to_owned(),
        };
        self.fail_attempt(team, position, label, &reason).await?;
        Ok(None)
    }

    /// The branch a fresh part builds on: the next name not `tried`, never a reset.
    async fn free_branch(
        &self,
        root: &str,
        ticket_branch: &str,
        key: &str,
        label: &str,
        tried: &[String],
    ) -> Result<String, AppError> {
        let base = part_branch(key, label);
        // a folder of an earlier attempt that stays, dirty or not, is never given to a new one
        let folders = self
            .parts
            .detached
            .list(root, DetachedPurpose::Build)
            .await?;
        for k in 1..=BRANCH_TRIES {
            let name = if k == 1 {
                base.clone()
            } else {
                format!("{base}-{k}")
            };
            let folder = detached_path(root, DetachedPurpose::Build, &branch_subject(&name));
            if folders.contains(&folder) || tried.contains(&name) {
                continue;
            }
            if self.parts.git.branch_tip(root, &name).await?.is_none()
                || self
                    .parts
                    .git
                    .integrated(root, &name, Some(ticket_branch))
                    .await?
            {
                return Ok(name);
            }
        }
        Err(AppError::conflict(
            "team-branch-taken",
            format!("no free branch name is left for {base}"),
        ))
    }

    /// The folder of a part: kept from an earlier start, or new on a branch.
    async fn place_worktree(
        &self,
        root: &str,
        ticket_branch: &str,
        key: &str,
        label: &str,
        known: Option<&str>,
    ) -> Result<Placed, AppError> {
        let git = &self.parts.git;
        if let Some(branch) = known {
            let subject = branch_subject(branch);
            let folder = detached_path(root, DetachedPurpose::Build, &subject);
            let listed = self
                .parts
                .detached
                .list(root, DetachedPurpose::Build)
                .await?;
            if listed.contains(&folder) {
                return Ok(Placed::Ready {
                    path: folder,
                    kept: true,
                    branch: branch.to_owned(),
                });
            }
            // the folder is gone, the commits of the part are not: it goes on from them
            if let Some(tip) = git.branch_tip(root, branch).await? {
                let created = self
                    .create_folder(root, &subject, tip, branch, true)
                    .await?;
                return Ok(match created {
                    DetachedCreated::Created { path, .. } => Placed::Ready {
                        path,
                        kept: false,
                        branch: branch.to_owned(),
                    },
                    DetachedCreated::Busy { path, reason } => Placed::Busy(path, reason),
                });
            }
        }
        let Some(tip) = git.branch_tip(root, ticket_branch).await? else {
            return Err(AppError::not_found(
                "team-branch-missing",
                format!("the branch {ticket_branch} of the ticket is not in the repository"),
            ));
        };
        let mut tried: Vec<String> = Vec::new();
        let mut paths: Vec<String> = Vec::new();
        loop {
            let branch = self
                .free_branch(root, ticket_branch, key, label, &tried)
                .await?;
            let subject = branch_subject(&branch);
            let created = self
                .create_folder(root, &subject, tip.clone(), &branch, false)
                .await?;
            match created {
                DetachedCreated::Created { path, .. } => {
                    return Ok(Placed::Ready {
                        path,
                        kept: false,
                        branch,
                    });
                }
                // a folder git does not list, held by something: the next name gets its own
                DetachedCreated::Busy { path, reason } => {
                    tried.push(branch);
                    paths.push(path.clone());
                    if tried.len() >= BUSY_TRIES {
                        let reason = format!("{reason}; the folders tried: {}", paths.join(", "));
                        return Ok(Placed::Busy(path, reason));
                    }
                }
            }
        }
    }

    async fn create_folder(
        &self,
        root: &str,
        subject: &str,
        at: String,
        branch: &str,
        existing: bool,
    ) -> Result<DetachedCreated, AppError> {
        self.parts
            .detached
            .create(&DetachedCreate {
                root: root.to_owned(),
                purpose: DetachedPurpose::Build,
                subject: subject.to_owned(),
                at,
                branch: Some(branch.to_owned()),
                existing,
            })
            .await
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
            launching.insert(
                text.clone(),
                Launching {
                    slot: launch.slot,
                    cancel: launch.cancel.clone(),
                },
            );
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
            // set_up counts its own misses once; what is left to log is not counted again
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
        let request = SetupRequest {
            root: launch.cwd.clone(),
            steps: config.worktree_setup.clone(),
            timeout: Duration::from_secs(minutes * 60),
            git_bash: config.claude.git_bash_path.clone(),
        };
        let outcome = match self.parts.setup.run(&request, &launch.cancel).await {
            Ok(outcome) => outcome,
            Err(error) => return self.fail_part(launch, error.message()).await,
        };
        match outcome {
            SetupOutcome::Done => {
                self.seat_or_fail(launch, config).await?;
                Ok(())
            }
            SetupOutcome::Cancelled => Ok(()),
            SetupOutcome::Failed(failure) => {
                let reason = format!("setup {} failed ({})", failure.step(), failure.cause());
                self.fail_part(launch, &reason).await
            }
        }
    }

    /// Seats the builder; a stale team is read once more, a lasting error counts an attempt.
    async fn seat_or_fail(
        &self,
        launch: &PartLaunch,
        config: &DispatcherConfig,
    ) -> Result<Option<Run>, AppError> {
        let mut stale = false;
        loop {
            match self.seat_builder(launch, config).await {
                Ok(Some(run)) => return Ok(Some(run)),
                Ok(None) => {
                    self.keep_placed(launch).await;
                    return Ok(None);
                }
                Err(error) if error.code() == "version-conflict" => {
                    if stale {
                        self.keep_placed(launch).await;
                        return Ok(None);
                    }
                    stale = true;
                }
                // no free account is no failure of the part
                Err(error) if error.code() == "dispatch-no-account" => {
                    self.keep_placed(launch).await;
                    return Ok(None);
                }
                Err(error) => {
                    tracing::warn!(part = %launch.label, error = %error.message(), "no builder");
                    self.fail_part(launch, error.message()).await?;
                    return Ok(None);
                }
            }
        }
    }

    /// Stores the branch on a part that was not seated, so its folder and setup are kept.
    async fn keep_placed(&self, launch: &PartLaunch) {
        let teams = &self.parts.teams;
        let kept = async {
            let Some(team) = teams
                .team(launch.team)
                .await?
                .filter(|team| team.state == TeamState::Building)
            else {
                return Ok(());
            };
            let parts = teams.parts(team.id, team.round).await?;
            let Some(part) = parts
                .into_iter()
                .find(|part| part.position == launch.position)
                .filter(|part| part.branch.is_none())
                .filter(|part| {
                    matches!(part.state, TeamPartState::Waiting | TeamPartState::Failed)
                })
            else {
                return Ok(());
            };
            let mut next = part;
            next.branch = Some(launch.branch.clone());
            if let Some(written) = teams.update_part(&next, self.parts.clock.now()).await?
                && let Some(change) = &written.change
            {
                self.parts.signal.notify(change);
            }
            Ok::<(), AppError>(())
        };
        if let Err(error) = kept.await {
            tracing::warn!(part = %launch.label, error = %error.message(), "cannot keep the folder");
        }
    }

    /// Counts a failed attempt of a part whose builder never started.
    async fn fail_part(&self, launch: &PartLaunch, reason: &str) -> Result<(), AppError> {
        self.fail_attempt(launch.team, launch.position, &launch.label, reason)
            .await
    }

    /// Counts a failed attempt of a waiting part of a building team; the part starts afresh.
    async fn fail_attempt(
        &self,
        team: Id<Team>,
        position: u32,
        label: &str,
        reason: &str,
    ) -> Result<(), AppError> {
        let teams = &self.parts.teams;
        // a team that was stopped or moved on is left as it is
        let Some(team) = teams
            .team(team)
            .await?
            .filter(|team| team.state == TeamState::Building)
        else {
            return Ok(());
        };
        let parts = teams.parts(team.id, team.round).await?;
        let Some(part) = parts
            .into_iter()
            .find(|part| part.position == position)
            .filter(|part| matches!(part.state, TeamPartState::Waiting | TeamPartState::Failed))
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
        let Some(written) = teams.update_part(&next, self.parts.clock.now()).await? else {
            return Ok(());
        };
        if let Some(change) = &written.change {
            self.parts.signal.notify(change);
        }
        // the attempt is counted: a message that fails must not make a caller count it again
        let note = format!("Part {label} did not start: {reason}.");
        if let Err(error) = self
            .parts
            .channel
            .failure(&team, &note, position, reason)
            .await
        {
            tracing::warn!(part = %label, error = %error.message(), "cannot post the miss");
        }
        Ok(())
    }

    /// What the builders of the rounds before this one reported, one line each.
    async fn earlier_replies(&self, team: &TeamRecord) -> Result<Vec<String>, AppError> {
        let members = self.parts.teams.members(team.id).await?;
        Ok(members
            .iter()
            .filter(|member| member.round < team.round && member.role == TeamRole::Builder)
            .filter_map(|member| member.report.as_deref().and_then(build_report_of))
            .map(|built| built.summary.replace('\n', " "))
            .collect())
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
        let replies = self.earlier_replies(&team).await?;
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
                replies,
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
                step: if team.round > 1 {
                    MemberStep::Fix
                } else {
                    MemberStep::Build
                },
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
        self.announce_start(launch).await;
        Ok(Some(run))
    }

    /// Says in the channel that the builder runs; a message that fails counts no attempt.
    async fn announce_start(&self, launch: &PartLaunch) {
        let note = format!(
            "Part {} starts on builder {}.",
            launch.label,
            launch.slot + 1
        );
        if let Ok(Some(fresh)) = self.parts.teams.team(launch.team).await
            && let Err(error) = self.parts.channel.status(&fresh, &note).await
        {
            tracing::warn!(part = %launch.label, error = %error.message(), "cannot post the start");
        }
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
        let detached = &self.parts.detached;
        let mut paths = detached.list(root, DetachedPurpose::Build).await?;
        // entries of folders deleted by hand still hold their branches
        paths.extend(detached.list_missing(root, DetachedPurpose::Build).await?);
        for path in paths {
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

    /// The branches of the team not merged: the parts' ones and the cleared ones of failed tries.
    pub(super) async fn unmerged_branches(
        &self,
        root: &str,
        key: &str,
        record: &TicketRecord,
        parts: &[TeamPartRecord],
    ) -> Vec<String> {
        let mut names: Vec<String> = parts
            .iter()
            .filter(|part| part.state != TeamPartState::Merged)
            .filter_map(|part| part.branch.clone())
            .collect();
        let merged: HashSet<&str> = parts
            .iter()
            .filter(|part| part.state == TeamPartState::Merged)
            .filter_map(|part| part.branch.as_deref())
            .collect();
        let prefix = format!("team/{key}/");
        let Ok(found) = self.parts.git.branches_under(root, &prefix).await else {
            return names;
        };
        for name in found {
            if names.contains(&name) || merged.contains(name.as_str()) {
                continue;
            }
            // a branch the ticket has already holds nothing that would be lost
            let target = record.branch.as_deref();
            if let Ok(true) = self.parts.git.integrated(root, &name, target).await {
                continue;
            }
            names.push(name);
        }
        names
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
