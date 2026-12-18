//! Starting a team for a ticket and starting its orchestrator runs.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;

use nullradix_domain::{
    Actor, ActorKind, ActorName, Id, LabelOverrides, MemberStep, ProfileChoice, Run, RunAgent,
    RunKind, RunTrigger, Team, TeamMember, TeamOrigin, TeamRole, TeamState, TeamTemplate,
    TicketKey, TicketRecord, Timestamp, Version, choose_profile, label_overrides, run_agent,
};
use parking_lot::Mutex;
use tokio::sync::OnceCell;
use tokio_util::sync::CancellationToken;

use super::channel::TeamChannel;
use super::records::TeamRecord;
use super::repository::TeamRepository;
use super::snapshot::{template_json, template_of};
use super::source::TeamTemplateSource;
use super::writes::{NewMember, NewTeam, Seating};
use crate::boards::{ActorRepository, BoardRepository};
use crate::comments::CommentService;
use crate::dispatch::accounts::{AccountPick, AccountPicker, AccountRequest, Chosen, PickMode};
use crate::dispatch::detached::DetachedWorktreePort;
use crate::dispatch::merge_git::MergeGit;
use crate::dispatch::runs::{DispatchRuns, StartDispatchRun};
use crate::dispatch::setup::WorktreeSetupPort;
use crate::dispatch::start::DISPATCHER_NAME;
use crate::dispatcher_config::DispatcherConfigService;
use crate::dispatcher_prompts::DispatcherPromptService;
use crate::repositories::RunnerService;
use crate::runs::RunService;
use crate::tickets::TicketService;
use crate::{AppError, ChangeSignal, Clock, IdGenerator};

/// What a team starts from.
#[derive(Debug, Clone)]
pub struct TeamRequest {
    pub ticket: TicketKey,
    pub template: TeamTemplate,
    pub origin: TeamOrigin,
    pub trigger: RunTrigger,
    /// Main checkout of the repository, where the ticket branch is read.
    pub root: String,
    /// The account and profile the caller settled on; the team picks its own when none.
    pub account: Option<TeamAccount>,
}

/// An account and profile confirmed for the orchestrator before the team starts.
#[derive(Debug, Clone)]
pub struct TeamAccount {
    pub chosen: Chosen,
    pub choice: ProfileChoice,
    pub resolved: RunAgent,
    pub overrides: LabelOverrides,
    /// The profile the run replaced when every account of its agent was out.
    pub fallback_from: Option<String>,
}

/// How starting a team ended.
#[derive(Debug, Clone)]
pub enum TeamStarted {
    Started {
        team: Box<TeamRecord>,
        run: Box<Run>,
    },
    /// No account is free for the orchestrator; no team was written.
    WaitsForAccount(String),
}

/// Everything a team service works with.
pub struct TeamParts {
    pub teams: Arc<dyn TeamRepository>,
    pub channel: Arc<TeamChannel>,
    pub tickets: Arc<TicketService>,
    pub config: Arc<DispatcherConfigService>,
    pub accounts: Arc<AccountPicker>,
    pub dispatch: Arc<DispatchRuns>,
    pub runs: Arc<RunService>,
    pub templates: Arc<dyn TeamTemplateSource>,
    pub prompts: Arc<DispatcherPromptService>,
    pub git: Arc<dyn MergeGit>,
    /// Runs the setup steps in a new builder worktree.
    pub setup: Arc<dyn WorktreeSetupPort>,
    /// Adds and removes the builder worktrees.
    pub detached: Arc<dyn DetachedWorktreePort>,
    pub comments: Arc<CommentService>,
    pub actors: Arc<dyn ActorRepository>,
    pub boards: Arc<dyn BoardRepository>,
    pub runners: Arc<RunnerService>,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
    pub signal: ChangeSignal,
}

pub struct TeamService {
    pub(super) parts: TeamParts,
    /// Parts whose worktree is being set up, by launch key, with the builder slot they hold.
    pub(super) launching: Mutex<HashMap<String, super::build::Launching>>,
    pub(super) cancel: CancellationToken,
    actor: OnceCell<Actor>,
}

impl std::fmt::Debug for TeamService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TeamService").finish_non_exhaustive()
    }
}

/// The profile a member of a template runs on: its own, else the one the ticket gets.
fn member_choice(
    config: &nullradix_domain::DispatcherConfig,
    record: &TicketRecord,
    member: Option<&TeamMember>,
) -> ProfileChoice {
    let mut choice = choose_profile(config, &record.labels, record.priority, &record.plan, None);
    if let Some(name) = member.and_then(|member| member.profile.as_deref())
        && config.profile(name).is_some()
    {
        name.clone_into(&mut choice.profile);
        choice.why = format!("team profile {name}");
    }
    choice
}

impl TeamService {
    #[must_use]
    pub fn new(parts: TeamParts) -> Self {
        Self {
            parts,
            launching: Mutex::new(HashMap::new()),
            cancel: CancellationToken::new(),
            actor: OnceCell::new(),
        }
    }

    /// The actor the team writes its ticket comments as.
    pub(super) async fn actor(&self) -> Result<&Actor, AppError> {
        self.actor
            .get_or_try_init(|| async {
                let name = ActorName::parse(DISPATCHER_NAME)
                    .map_err(|error| crate::authors::author_invalid(&error))?;
                let candidate = Actor::new(
                    self.parts.ids.next(),
                    ActorKind::Dispatcher,
                    name,
                    self.parts.clock.now(),
                );
                self.parts.actors.ensure(&candidate).await
            })
            .await
    }

    /// Starts the team of a placed ticket; no pass is involved, so a manager may call it too.
    pub async fn start(&self, request: &TeamRequest) -> Result<TeamStarted, AppError> {
        request
            .template
            .validate()
            .map_err(|problem| AppError::invalid("team-template-invalid", problem.to_string()))?;
        let text = request.ticket.to_string();
        let detail = self.parts.tickets.get(&text).await?;
        let record = detail.view.ticket.record();
        let branch = record.branch.clone().ok_or_else(unplaced)?;
        let config = self.parts.config.get().await?.config;
        let orchestrator = request.template.members_of(TeamRole::Orchestrator);
        let member = orchestrator.first().copied();
        let (seat, chosen) = match &request.account {
            Some(given) => (Seat::given(given), given.chosen.clone()),
            None => match self.pick(&config, record, member).await? {
                Ok(picked) => picked,
                Err(reason) => return Ok(TeamStarted::WaitsForAccount(reason)),
            },
        };
        let tip = self.parts.git.branch_tip(&request.root, &branch).await?;
        // the snapshot is what counts; a template that cannot be found leaves the id empty
        let template_id = self
            .parts
            .templates
            .template_id(record.project, &request.template)
            .await
            .unwrap_or_else(|error| {
                tracing::warn!(error = %error.message(), "the stored template of a team was not looked up");
                None
            });
        let new = NewTeam {
            id: self.parts.ids.next::<Team>(),
            ticket: record.id,
            template_id,
            template: template_json(&request.template),
            origin: request.origin,
            max_rounds: request.template.max_rounds,
            base_commit: tip,
            budget_cents: request.template.budget_cents,
            budget_tokens: request.template.budget_tokens,
            at: self.parts.clock.now(),
        };
        // the team and its orchestrator are one write: no team ever waits without its run
        let launched = self
            .launch(
                Target::New(&new),
                &request.template,
                record,
                request.trigger,
                &seat,
                chosen,
            )
            .await;
        let run = match launched {
            Ok(run) => run,
            Err(error) => {
                self.give_up(new.id).await;
                return Err(error);
            }
        };
        let Some(team) = self.parts.teams.team(new.id).await? else {
            return Err(AppError::not_found("team-not-found", "the team is gone"));
        };
        let note = format!(
            "Team {} started on {text}; the orchestrator splits the ticket.",
            request.template.name
        );
        if let Err(error) = self.parts.channel.status(&team, &note).await {
            tracing::warn!(team = %team.id, error = %error.message(), "cannot post the start");
        }
        Ok(TeamStarted::Started {
            team: Box::new(team),
            run: Box::new(run),
        })
    }

    /// Starts the orchestrator of the split again; none when no account is free right now.
    pub(super) async fn restart_orchestrator(
        &self,
        team: &TeamRecord,
    ) -> Result<Option<Run>, AppError> {
        let Some(key) = self.parts.teams.ticket_key(team.ticket).await? else {
            return Ok(None);
        };
        let template = template_of(&team.template)?;
        let detail = self.parts.tickets.get(&key.to_string()).await?;
        let record = detail.view.ticket.record();
        let config = self.parts.config.get().await?.config;
        let orchestrator = template.members_of(TeamRole::Orchestrator);
        let Ok((seat, chosen)) = self
            .pick(&config, record, orchestrator.first().copied())
            .await?
        else {
            return Ok(None);
        };
        self.launch(
            Target::Existing(team),
            &template,
            record,
            RunTrigger::Dispatcher,
            &seat,
            chosen,
        )
        .await
        .map(Some)
    }

    /// The seat and account of an orchestrator; the reason when no account is free.
    pub(super) async fn pick(
        &self,
        config: &nullradix_domain::DispatcherConfig,
        record: &TicketRecord,
        member: Option<&TeamMember>,
    ) -> Result<Result<(Seat, Chosen), String>, AppError> {
        let mut seat = Seat::of(config, record, member);
        let request = seat.request(config, record).with_fallback(
            config,
            &seat.choice.profile,
            &record.labels,
        );
        let mut chosen = match self
            .parts
            .accounts
            .pick(&request, config, PickMode::Start)
            .await?
        {
            AccountPick::Picked(chosen) => chosen,
            AccountPick::Waiting { .. } => {
                let reason = match self
                    .parts
                    .accounts
                    .pick(&request, config, PickMode::Preview)
                    .await
                {
                    Ok(AccountPick::Waiting { reason, .. }) => reason,
                    _ => String::from("no account is free for the team member"),
                };
                return Ok(Err(reason));
            }
        };
        if let Some(used) = chosen.fallback.take() {
            let switched = crate::dispatch::start::switch_to_fallback(
                config,
                &record.labels,
                &seat.choice,
                &seat.choice.why,
                &request,
                &used,
            )?;
            seat = Seat {
                choice: switched.choice,
                resolved: switched.resolved,
                overrides: if member.is_some_and(|member| member.role == TeamRole::Builder) {
                    switched.overrides
                } else {
                    nullradix_domain::LabelOverrides::default()
                },
                fallback_from: switched.fallback_from,
            };
        }
        Ok(Ok((seat, chosen)))
    }

    async fn launch(
        &self,
        target: Target<'_>,
        template: &TeamTemplate,
        record: &TicketRecord,
        trigger: RunTrigger,
        seat: &Seat,
        chosen: crate::dispatch::accounts::Chosen,
    ) -> Result<Run, AppError> {
        let config = self.parts.config.get().await?.config;
        let branch = record.branch.clone().ok_or_else(unplaced)?;
        let cwd = record.worktree.clone().ok_or_else(unplaced)?;
        let key = record.key.to_string();
        let builders = template.members_of(TeamRole::Builder).len();
        let own = template
            .members_of(TeamRole::Orchestrator)
            .first()
            .and_then(|member| member.prompt.clone());
        let prompt = self
            .parts
            .prompts
            .orchestrate_prompt(&key, &branch, builders, own.as_deref())
            .await?;
        let (team, round, expected, new_team) = match target {
            Target::New(new) => (new.id, 1, None, Some(new.clone())),
            Target::Existing(team) => (team.id, team.round, Some(team.version), None),
        };
        let seating = Seating {
            member: NewMember {
                team,
                role: TeamRole::Orchestrator,
                slot: 0,
                part: None,
                round,
                step: MemberStep::Split,
            },
            part: None,
            expected,
            new_team,
            part_state: None,
        };
        let run = self
            .parts
            .dispatch
            .start_seated(
                StartDispatchRun {
                    kind: RunKind::Orchestrate,
                    trigger,
                    subject: key,
                    prompt,
                    cwd: PathBuf::from(cwd),
                    profile: Some(seat.choice.profile.clone()),
                    account: Some(chosen.account),
                    extra_tools: Vec::new(),
                    agent: Some(config.team_agent(&record.key.to_string())),
                    overrides: seat.overrides.clone(),
                    resolved: Some(seat.resolved.clone()),
                    fallback_from: seat.fallback_from.clone(),
                },
                Some(&seating),
            )
            .await?;
        self.parts.accounts.record_start(run.id(), &chosen).await;
        Ok(run)
    }

    /// Stops a team whose first run cannot start, unless someone else seated it meanwhile.
    async fn give_up(&self, id: Id<Team>) {
        let Ok(Some(fresh)) = self.parts.teams.team(id).await else {
            return;
        };
        if fresh.version != Version::INITIAL {
            return;
        }
        let now = self.parts.clock.now();
        match self.finish(&fresh, now).await {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => {
                tracing::warn!(team = %id, error = %error.message(), "cannot stop team");
                return;
            }
        }
        // the run of a failed start is over, so its member row counts as over too
        if let Err(error) = self.settle_members(&fresh, now, false).await {
            tracing::warn!(team = %id, error = %error.message(), "cannot settle the members");
        }
    }

    /// Settles the member rows of a team, first cancelling their runs when `cancel` is set.
    async fn settle_members(
        &self,
        team: &TeamRecord,
        now: Timestamp,
        cancel: bool,
    ) -> Result<(), AppError> {
        for member in self.parts.teams.members(team.id).await? {
            if member.settled_at.is_some() {
                continue;
            }
            if cancel {
                match self.parts.runs.cancel(member.run).await {
                    Ok(_) => {}
                    // a run that ended already needs no stop
                    Err(error) if error.kind() == crate::ErrorKind::Conflict => {}
                    Err(error) => return Err(error),
                }
            }
            // a resolver is settled by the pass once its run is over, after its merge is undone
            if cancel && member.step == MemberStep::Merge {
                continue;
            }
            let settled = self.parts.teams.settle_member(member.run, now).await?;
            if let Some(change) = &settled.change {
                self.parts.signal.notify(change);
            }
        }
        Ok(())
    }

    /// Stops a team, cancels its members and keeps its branches; a team that is over stays.
    pub async fn stop(&self, team: &TeamRecord, reason: &str) -> Result<(), AppError> {
        if !team.state.is_active() {
            return Ok(());
        }
        let now = self.parts.clock.now();
        // a team that changed since it was read makes this write fail, so no run is cancelled
        if !self.finish(team, now).await? {
            return Ok(());
        }
        if let Ok(Some(ticket)) = self.parts.teams.ticket_key(team.ticket).await {
            self.cancel_setups(&ticket.to_string()).await;
        }
        self.settle_members(team, now, true).await?;
        let note = format!("The team is stopped: {reason}.");
        if let Err(error) = self.parts.channel.status(team, &note).await {
            tracing::warn!(team = %team.id, error = %error.message(), "cannot post the stop");
        }
        if let Err(error) = self.clean_up(team).await {
            tracing::warn!(team = %team.id, error = %error.message(), "cannot clean up the builders");
        }
        Ok(())
    }

    /// Removes the builder folders of a stopped team and names the branches that stay.
    async fn clean_up(&self, team: &TeamRecord) -> Result<(), AppError> {
        let Some(ticket) = self.parts.teams.ticket_key(team.ticket).await? else {
            return Ok(());
        };
        let key = ticket.to_string();
        let detail = self.parts.tickets.get(&key).await?;
        let record = detail.view.ticket.record();
        let Some(root) = self.root_of(record).await? else {
            return Ok(());
        };
        let kept = self.remove_builder_folders(&root, &key).await?;
        let parts = self.parts.teams.parts(team.id, team.round).await?;
        let branches = self.unmerged_branches(&root, &key, record, &parts).await;
        if branches.is_empty() && kept.is_empty() {
            return Ok(());
        }
        let mut body = String::from("[team] stopped: ");
        if branches.is_empty() {
            body.push_str("no builder branch was left.");
        } else {
            let _ = write!(
                body,
                "the unmerged builder branches stay in the repository: {}.",
                branches.join(", ")
            );
        }
        if !kept.is_empty() {
            let _ = write!(
                body,
                " These builder folders could not be removed: {}.",
                kept.join("; ")
            );
        }
        let actor = self.actor().await?;
        self.parts
            .comments
            .add_system(&ticket, &body, None, None, actor)
            .await
    }

    /// Ends the team; false when the write found the team changed and so took no effect.
    async fn finish(&self, team: &TeamRecord, now: Timestamp) -> Result<bool, AppError> {
        let mut over = team.clone();
        over.state = TeamState::Stopped;
        over.finished_at = Some(now);
        let Some(written) = self.parts.teams.update_team(&over, now).await? else {
            return Ok(false);
        };
        if let Some(change) = &written.change {
            self.parts.signal.notify(change);
        }
        Ok(true)
    }

    /// The keys of the tickets whose team is not over; each holds one place of the limit.
    pub async fn active_keys(&self) -> Result<std::collections::HashSet<String>, AppError> {
        self.parts.teams.active_ticket_keys().await
    }

    /// The team of the ticket that is not over.
    pub async fn active(
        &self,
        ticket: Id<nullradix_domain::Ticket>,
    ) -> Result<Option<TeamRecord>, AppError> {
        self.parts.teams.active_team(ticket).await
    }
}

fn unplaced() -> AppError {
    AppError::invalid(
        "team-ticket-unplaced",
        "the ticket has no worktree for its team",
    )
}

/// Where an orchestrator is launched: a team the write inserts, or one that exists.
enum Target<'a> {
    New(&'a NewTeam),
    Existing(&'a TeamRecord),
}

/// What the profile of a seat comes to: choice, agent and label overrides.
#[derive(Clone)]
pub(super) struct Seat {
    pub(super) choice: ProfileChoice,
    pub(super) resolved: nullradix_domain::RunAgent,
    pub(super) overrides: nullradix_domain::LabelOverrides,
    pub(super) fallback_from: Option<String>,
}

impl Seat {
    fn of(
        config: &nullradix_domain::DispatcherConfig,
        record: &TicketRecord,
        member: Option<&TeamMember>,
    ) -> Self {
        let choice = member_choice(config, record, member);
        let resolved = run_agent(config, &choice.profile, &record.labels);
        // the labels of the ticket tune the builders only, not the orchestrator or reviewer
        let overrides = if member.is_some_and(|member| member.role == TeamRole::Builder) {
            label_overrides(config, &record.labels, resolved.agent)
        } else {
            nullradix_domain::LabelOverrides::default()
        };
        Self {
            choice,
            resolved,
            overrides,
            fallback_from: None,
        }
    }

    /// The seat of the orchestrator on an account a caller confirmed; labels tune builders only.
    fn given(account: &TeamAccount) -> Self {
        Self {
            choice: account.choice.clone(),
            resolved: account.resolved.clone(),
            overrides: nullradix_domain::LabelOverrides::default(),
            fallback_from: account.fallback_from.clone(),
        }
    }

    pub(super) fn request(
        &self,
        config: &nullradix_domain::DispatcherConfig,
        record: &TicketRecord,
    ) -> AccountRequest {
        let mut request = AccountRequest::for_ticket(config, &self.choice, &record.labels);
        if let Some(model) = &self.overrides.model {
            request.model = Some(model.clone());
        }
        if let Some(effort) = &self.overrides.effort {
            request.effort = Some(effort.clone());
        }
        request
    }
}
