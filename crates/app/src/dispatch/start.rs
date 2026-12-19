//! Taking a ready ticket: claim it, bring its worktree up, run the setup and start Claude.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use nullradix_domain::{
    Actor, ActorKind, ActorName, AgentKind, BuildEstimate, DispatcherConfig, FallbackUsed, Id,
    LabelOverrides, Level, NotReady, ProfileChoice, ReadinessMode, Run, RunAgent, RunKind,
    RunTrigger, SETUP_REASON, SetupState, StartText, SystemMarker, TeamOrigin, TeamRole,
    TeamTemplate, TicketKey, TicketRecord, TicketStatus, Timestamp, Version, choose_profile,
    escalate, failed_attempts, label_overrides, run_agent, start_comment, team_label,
};
use parking_lot::Mutex;
use tokio::sync::OnceCell;
use tokio_util::sync::CancellationToken;

use super::abort::{AbortAttempts, AbortRequest, Standing};
use super::accounts::{AccountPick, AccountPicker, AccountRequest, Chosen, PickMode};
use super::candidates::{Candidate, Candidates};
use super::check_port::CheckPort;
use super::checks::Launching;
use super::log::DispatchLog;
use super::runs::{DispatchRuns, StartDispatchRun};
use super::setup::{SetupOutcome, SetupRequest, WorktreeSetupPort};
use crate::authors::author_invalid;
use crate::boards::ActorRepository;
use crate::comments::CommentService;
use crate::dispatcher_prompts::DispatcherPromptService;
use crate::notifier::{Notice, Notifier};
use crate::repositories::RunnerService;
use crate::runs::RunService;
use crate::teams::{TeamAccount, TeamRequest, TeamService, TeamStarted};
use crate::tickets::{TicketPatch, TicketService, WriteOptions};
use crate::worktrees::{Resumed, StartMode, WorktreeService};
use crate::{AppError, Clock, ErrorKind, IdGenerator};

/// Name of the actor writing for the dispatcher.
pub const DISPATCHER_NAME: &str = "dispatcher";

/// Output of a failed setup step, going into the comment.
const OUTPUT_TAIL_CHARS: usize = 2000;
/// Longest step text in a block reason.
const STEP_REASON_CHARS: usize = 200;

/// How taking a ticket ended.
#[derive(Debug, Clone, PartialEq)]
pub enum StartOutcome {
    Started(Id<Run>),
    /// The setup commands run in the background; Claude starts when they succeed.
    SettingUp,
    /// The ticket stays where it is; the text says why.
    Skipped(String),
    /// The daemon shuts down and starts nothing.
    ShuttingDown,
    /// The ticket changed or was claimed meanwhile; the text says how.
    Conflict(String),
    /// The ticket is not ready for whoever starts it; the text says what is missing.
    NotReady(String),
    /// A run or a setup holds the worktree of the ticket.
    FolderBusy(String),
    /// No account is free; the ticket stays unclaimed and the text says why.
    WaitsForAccount(String),
    /// A budget of the ticket's project is reached; the text names it.
    BudgetReached(String),
    /// Starting failed after the ticket was claimed, and it was given back.
    Failed(String),
}

/// How starting the run of a claimed ticket ended.
enum Begun {
    Started(Box<Run>),
    /// The ticket changed meanwhile and the run was stopped.
    Changed,
    WaitsForAccount(String),
}

/// What was decided before the ticket is claimed.
#[derive(Debug, Clone)]
struct Picked {
    choice: ProfileChoice,
    account: Chosen,
    request: AccountRequest,
    overrides: LabelOverrides,
    /// The agent of the run with the model and effort that fit it.
    resolved: RunAgent,
    /// Who started the run.
    trigger: RunTrigger,
    /// The level and budget of the estimate the run starts with.
    estimate: Option<BuildEstimate>,
    /// The profile the run replaced when every account of its agent was out.
    fallback_from: Option<String>,
}

/// The pieces of a start the background part needs as well.
struct Launch {
    key: TicketKey,
    agent: String,
    branch: String,
    cwd: String,
    picked: Picked,
    notes: Vec<String>,
    /// The version of the ticket after the last write of this start.
    version: Version,
    /// The template of the team that takes the ticket; none starts a work run.
    team: Option<TeamTemplate>,
    /// Main checkout of the repository.
    root: String,
}

pub struct TicketStarter {
    candidates: Arc<Candidates>,
    tickets: Arc<TicketService>,
    comments: Arc<CommentService>,
    worktrees: Arc<WorktreeService>,
    runners: Arc<RunnerService>,
    runs: Arc<RunService>,
    pub(super) dispatch: Arc<DispatchRuns>,
    accounts: Arc<AccountPicker>,
    prompts: Arc<DispatcherPromptService>,
    teams: Arc<TeamService>,
    setup: Arc<dyn WorktreeSetupPort>,
    pub(super) checks: Arc<dyn CheckPort>,
    actors: Arc<dyn ActorRepository>,
    pub(super) log: Arc<DispatchLog>,
    aborts: Arc<AbortAttempts>,
    notifier: Arc<dyn Notifier>,
    pub(super) clock: Arc<dyn Clock>,
    ids: Arc<dyn IdGenerator>,
    actor: OnceCell<Actor>,
    /// Tickets whose setup or checks run in the background; they count for the limit.
    pub(super) launching: Mutex<HashMap<String, Launching>>,
    /// Tickets whose run could not be started: the version they were given back at and until when.
    held: Mutex<HashMap<String, (Version, Timestamp)>>,
    /// Stops the setups and checks running in the background.
    pub(super) cancel: CancellationToken,
}

impl std::fmt::Debug for TicketStarter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TicketStarter").finish_non_exhaustive()
    }
}

/// Everything a starter works with.
pub struct StarterParts {
    pub candidates: Arc<Candidates>,
    pub tickets: Arc<TicketService>,
    pub comments: Arc<CommentService>,
    pub worktrees: Arc<WorktreeService>,
    pub runners: Arc<RunnerService>,
    pub runs: Arc<RunService>,
    pub dispatch: Arc<DispatchRuns>,
    pub accounts: Arc<AccountPicker>,
    pub prompts: Arc<DispatcherPromptService>,
    pub teams: Arc<TeamService>,
    pub setup: Arc<dyn WorktreeSetupPort>,
    pub checks: Arc<dyn CheckPort>,
    pub actors: Arc<dyn ActorRepository>,
    pub log: Arc<DispatchLog>,
    pub aborts: Arc<AbortAttempts>,
    pub notifier: Arc<dyn Notifier>,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
}

/// Whether the assignee is the agent of a work run or of a team on the ticket.
fn is_ours(config: &DispatcherConfig, key: &str, assignee: Option<&str>) -> bool {
    let name = assignee;
    name == Some(config.work_agent(key).as_str()) || name == Some(config.team_agent(key).as_str())
}

/// What a start becomes when every account of its agent is out and the fallback profile runs.
pub(crate) struct Switched {
    pub choice: ProfileChoice,
    pub resolved: RunAgent,
    pub overrides: LabelOverrides,
    pub request: AccountRequest,
    pub fallback_from: Option<String>,
}

/// Switches a choice to the fallback profile an account of the request was picked for.
pub(crate) fn switch_to_fallback(
    config: &DispatcherConfig,
    labels: &[String],
    choice: &ProfileChoice,
    plain_why: &str,
    request: &AccountRequest,
    used: &FallbackUsed,
) -> Result<Switched, AppError> {
    let request = request.switched_to(used).ok_or_else(|| {
        AppError::unavailable(
            "dispatch-fallback-invalid",
            format!(
                "the fallback profile {} is not in the request",
                used.profile
            ),
        )
    })?;
    let resolved = run_agent(config, &used.profile, labels);
    let overrides = label_overrides(config, labels, resolved.agent);
    let switched = ProfileChoice {
        profile: used.profile.clone(),
        why: format!(
            "{plain_why}, replaced by fallback profile {} ({}){}",
            used.profile,
            used.agent,
            overrides.note()
        ),
        ..choice.clone()
    };
    Ok(Switched {
        choice: switched,
        resolved,
        overrides,
        request,
        fallback_from: Some(choice.profile.clone()),
    })
}

pub(super) fn same_folder(left: &str, right: &str) -> bool {
    let plain = |text: &str| text.replace('\\', "/").trim_end_matches('/').to_owned();
    plain(left) == plain(right)
}

/// The profile after the ladder, the agent it runs and the label overrides noted in its reason.
fn lifted_choice(
    config: &DispatcherConfig,
    record: &TicketRecord,
    attempt: usize,
    level: Option<Level>,
    team: Option<&TeamTemplate>,
) -> (ProfileChoice, RunAgent, LabelOverrides) {
    let base = choose_profile(config, &record.labels, record.priority, &record.plan, level);
    let mut choice = escalate(config, base, attempt);
    // a team starts with its orchestrator, which may run on a profile of its own
    let own = team
        .and_then(|template| template.members_of(TeamRole::Orchestrator).first().copied())
        .and_then(|member| member.profile.as_deref())
        .filter(|name| config.profile(name).is_some());
    if let Some(name) = own {
        name.clone_into(&mut choice.profile);
        choice.why = format!("team profile {name}");
    }
    let resolved = run_agent(config, &choice.profile, &record.labels);
    let overrides = label_overrides(config, &record.labels, resolved.agent);
    choice.why.push_str(&overrides.note());
    (choice, resolved, overrides)
}

/// The estimate line of the start comment: the minutes, the level and the budget, if there is one.
fn estimate_text(estimate: BuildEstimate) -> Option<String> {
    let budget = estimate.budget_minutes?;
    let minutes = estimate
        .minutes
        .map_or_else(String::new, |minutes| format!("{minutes} min estimated, "));
    Some(format!(
        "{minutes}level {}, budget {budget} min.",
        estimate.level.as_str()
    ))
}

fn tail(text: &str, limit: usize) -> String {
    let count = text.chars().count();
    if count <= limit {
        return text.trim().to_owned();
    }
    text.chars()
        .skip(count - limit)
        .collect::<String>()
        .trim()
        .to_owned()
}

impl TicketStarter {
    #[must_use]
    pub fn new(parts: StarterParts) -> Arc<Self> {
        Arc::new(Self {
            candidates: parts.candidates,
            tickets: parts.tickets,
            comments: parts.comments,
            worktrees: parts.worktrees,
            runners: parts.runners,
            runs: parts.runs,
            dispatch: parts.dispatch,
            accounts: parts.accounts,
            prompts: parts.prompts,
            teams: parts.teams,
            setup: parts.setup,
            checks: parts.checks,
            actors: parts.actors,
            log: parts.log,
            aborts: parts.aborts,
            notifier: parts.notifier,
            clock: parts.clock,
            ids: parts.ids,
            actor: OnceCell::new(),
            launching: Mutex::default(),
            held: Mutex::default(),
            cancel: CancellationToken::new(),
        })
    }

    /// Keeps the tickets of an agent from starting until `until`; the text says why.
    pub fn hold_agent(&self, agent: AgentKind, until: Timestamp, command: &str, text: String) {
        self.accounts.holds().hold(agent, until, command, text);
    }

    /// The places of the ticket limit the runs and the teams use.
    pub async fn busy_places(&self, runs: &[Run]) -> Result<usize, AppError> {
        let keys = self.teams.active_keys().await?;
        Ok(super::pass::busy_places(runs, &keys))
    }

    /// Tickets being set up or checked right now.
    #[must_use]
    pub fn launching(&self) -> usize {
        self.launching.lock().len()
    }

    /// The places of the limit that setups or checks hold: a team already holds its own.
    pub async fn launching_places(&self) -> Result<usize, AppError> {
        // read first: a setup ending meanwhile has its run in the list read afterwards
        let launching = self.launching_keys();
        let teams = self.teams.active_keys().await?;
        Ok(launching.difference(&teams).count())
    }

    /// The tickets being set up or checked right now.
    #[must_use]
    pub fn launching_keys(&self) -> HashSet<String> {
        self.launching.lock().keys().cloned().collect()
    }

    /// Keeps the ticket from starting again until it changes or the minutes have passed.
    pub fn hold_off(&self, key: &str, version: Version, minutes: i64) {
        let until = self
            .clock
            .now()
            .as_millis()
            .saturating_add(minutes.saturating_mul(60_000));
        self.held
            .lock()
            .insert(key.to_owned(), (version, Timestamp::from_millis(until)));
    }

    /// Why a fresh candidate is not taken now, if it is not.
    fn not_to_start(&self, fresh: &Candidate, mode: ReadinessMode) -> Option<String> {
        if let Some(reason) = &fresh.not_ready {
            return Some(reason.to_string());
        }
        // the pause keeps the dispatcher from retrying; a person may try again
        if mode == ReadinessMode::Person {
            return None;
        }
        let key = fresh.key().to_string();
        self.held_off(&key, fresh.ticket().record().version)
            .then(|| String::from("paused after a start that failed"))
    }

    /// Whether the ticket was held off at this version and the time has not come yet.
    fn held_off(&self, key: &str, version: Version) -> bool {
        let mut held = self.held.lock();
        let Some(&(at, until)) = held.get(key) else {
            return false;
        };
        if at == version && self.clock.now() < until {
            return true;
        }
        held.remove(key);
        false
    }

    /// Whether a setup runs in that folder right now.
    fn sets_up_in(&self, folder: &str) -> bool {
        self.launching
            .lock()
            .values()
            .any(|running| same_folder(&running.cwd, folder))
    }

    /// Stops the running setups and checks, kills their processes and waits up to `limit`.
    pub async fn shutdown(&self, limit: Duration) {
        self.cancel.cancel();
        if tokio::time::timeout(limit, self.wait_idle()).await.is_err() {
            self.log
                .error("setups and checks did not stop in time", None)
                .await;
        }
    }

    /// Waits until no setup or check runs in the background any more.
    pub async fn wait_idle(&self) {
        while self.launching() > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// The actor the dispatcher writes as.
    pub async fn actor(&self) -> Result<&Actor, AppError> {
        self.actor
            .get_or_try_init(|| async {
                let name =
                    ActorName::parse(DISPATCHER_NAME).map_err(|error| author_invalid(&error))?;
                let candidate = Actor::new(
                    self.ids.as_ref().next(),
                    ActorKind::Dispatcher,
                    name,
                    self.clock.now(),
                );
                self.actors.ensure(&candidate).await
            })
            .await
    }

    /// Takes the ticket if it is still ready; a failure after the claim gives it back.
    pub async fn start(
        self: &Arc<Self>,
        candidate: &Candidate,
        config: &DispatcherConfig,
    ) -> StartOutcome {
        self.start_as(
            candidate.key(),
            config,
            ReadinessMode::Dispatcher,
            RunTrigger::Dispatcher,
        )
        .await
    }

    /// Takes the ticket for a person: no opt label or board switch is needed, the run is manual.
    pub async fn start_by_hand(
        self: &Arc<Self>,
        key: &str,
        config: &DispatcherConfig,
    ) -> Result<StartOutcome, AppError> {
        let key = self
            .tickets
            .get(key)
            .await?
            .view
            .ticket
            .record()
            .key
            .clone();
        Ok(self
            .start_as(&key, config, ReadinessMode::Person, RunTrigger::Manual)
            .await)
    }

    async fn start_as(
        self: &Arc<Self>,
        key: &TicketKey,
        config: &DispatcherConfig,
        mode: ReadinessMode,
        trigger: RunTrigger,
    ) -> StartOutcome {
        let text = key.to_string();
        match self.take(key, config, mode, trigger).await {
            Ok(outcome) => outcome,
            Err(error) => {
                let message = error.message().to_owned();
                self.log
                    .error(&format!("cannot start {text}: {message}"), Some(&text))
                    .await;
                StartOutcome::Failed(message)
            }
        }
    }

    /// Why the folder of the ticket cannot take a start now; a run there must end first.
    async fn folder_in_use(&self, path: &str) -> Result<Option<String>, AppError> {
        if self.busy(path).await? {
            return Ok(Some(String::from("the worktree is busy with a run")));
        }
        Ok(self
            .sets_up_in(path)
            .then(|| String::from("a setup runs in the worktree")))
    }

    async fn take(
        self: &Arc<Self>,
        key: &TicketKey,
        config: &DispatcherConfig,
        mode: ReadinessMode,
        trigger: RunTrigger,
    ) -> Result<StartOutcome, AppError> {
        if self.cancel.is_cancelled() {
            return Ok(StartOutcome::ShuttingDown);
        }
        let Some(mut fresh) = self.candidates.fresh(config, key, mode).await? else {
            return Ok(StartOutcome::NotReady(if mode == ReadinessMode::Person {
                NotReady::NotPlanned.to_string()
            } else {
                String::from("no longer planned")
            }));
        };
        if let Some(NotReady::BudgetReached(reason)) = &fresh.not_ready {
            return Ok(StartOutcome::BudgetReached(reason.clone()));
        }
        if let Some(reason) = self.not_to_start(&fresh, mode) {
            return Ok(StartOutcome::NotReady(reason));
        }
        let Some(root) = fresh.root.clone() else {
            return Ok(StartOutcome::Skipped(String::from(
                "the repository is not reachable",
            )));
        };
        // a team never builds in a worktree other tickets work in as well; nothing is claimed
        let planned = fresh.ticket().record();
        if fresh.team.is_some()
            && planned.branch.is_some()
            && self.worktrees.shared(&key.to_string()).await?
        {
            // a label asked for the team; a team chosen by estimate or default works alone
            if team_label(&planned.labels).is_some() {
                return Ok(StartOutcome::NotReady(String::from(
                    "the ticket shares a worktree; a team needs its own",
                )));
            }
            fresh.team = None;
        }
        let record = fresh.ticket().record();
        if let Some(path) = &record.worktree
            && let Some(busy) = self.folder_in_use(path).await?
        {
            return Ok(StartOutcome::FolderBusy(busy));
        }
        let actor = self.actor().await?;
        let text = key.to_string();
        let comments = self.tickets.get(&text).await?.comments;
        let earlier = failed_attempts(
            comments.iter().map(|line| line.comment.record()),
            actor.id(),
        );
        let picked = match self
            .pick_account(
                config,
                record,
                earlier + 1,
                trigger,
                fresh.build,
                fresh.team.as_ref(),
            )
            .await?
        {
            Ok(picked) => picked,
            Err(outcome) => return Ok(outcome),
        };
        let agent = if fresh.team.is_some() {
            config.team_agent(&text)
        } else {
            config.work_agent(&text)
        };
        let claimed = self
            .tickets
            .claim(
                &text,
                &agent,
                Some("planned"),
                actor,
                Some(record.version),
                false,
                false,
            )
            .await;
        let version = match claimed {
            Ok(view) => view.ticket.record().version,
            Err(error) => {
                return if error.kind() == ErrorKind::Internal {
                    Err(error)
                } else {
                    Ok(StartOutcome::Conflict(error.message().to_owned()))
                };
            }
        };
        let launched = self
            .launch(&fresh, &root, config, picked, agent.clone(), version)
            .await;
        if let Err(error) = &launched {
            self.start_failed(key, &agent, config, error).await;
        }
        launched
    }

    /// The profile, agent and account of a run, or why the ticket cannot start now.
    async fn pick_account(
        &self,
        config: &DispatcherConfig,
        record: &TicketRecord,
        attempt: usize,
        trigger: RunTrigger,
        estimate: Option<BuildEstimate>,
        team: Option<&TeamTemplate>,
    ) -> Result<Result<Picked, StartOutcome>, AppError> {
        let level = estimate.map(|found| found.level);
        let (mut choice, mut resolved, mut overrides) =
            lifted_choice(config, record, attempt, level, team);
        let plain_why = choice
            .why
            .strip_suffix(overrides.note().as_str())
            .unwrap_or(&choice.why)
            .to_owned();
        // the account is chosen before the claim: with none free the ticket waits unclaimed
        let mut request = AccountRequest::for_ticket(config, &choice, &record.labels)
            .with_fallback(config, &choice.profile, &record.labels);
        if let Some(model) = &overrides.model {
            request.model = Some(model.clone());
        }
        if let Some(effort) = &overrides.effort {
            request.effort = Some(effort.clone());
        }
        let mut account = match self
            .accounts
            .pick(&request, config, PickMode::Start)
            .await?
        {
            AccountPick::Picked(chosen) => chosen,
            AccountPick::Waiting { reason, .. } => {
                return Ok(Err(StartOutcome::WaitsForAccount(reason)));
            }
        };
        let mut fallback_from = None;
        if let Some(used) = account.fallback.take() {
            let switched =
                switch_to_fallback(config, &record.labels, &choice, &plain_why, &request, &used)?;
            // every account of the agent is out: the run is the fallback profile's
            resolved = switched.resolved;
            overrides = switched.overrides;
            fallback_from = switched.fallback_from;
            choice = switched.choice;
            request = switched.request;
        }
        let picked = Picked {
            choice,
            account,
            request,
            overrides,
            resolved,
            trigger,
            estimate,
            fallback_from,
        };
        Ok(Ok(picked))
    }

    /// A runner unable to start Claude is no fault of the ticket: the run settles it, no attempt.
    async fn start_failed(
        &self,
        key: &TicketKey,
        agent: &str,
        config: &DispatcherConfig,
        error: &AppError,
    ) {
        if !crate::runs::is_start_failure(error) {
            self.count_failed_start(key, agent, config, error.message())
                .await;
        }
    }

    /// Counts a failed start as an aborted attempt, as legacy did; the claim is given back already.
    async fn count_failed_start(
        &self,
        key: &TicketKey,
        agent: &str,
        config: &DispatcherConfig,
        message: &str,
    ) {
        let Ok(actor) = self.actor().await else {
            return;
        };
        let reason = format!("the worker could not be started: {message}");
        let request = AbortRequest {
            key,
            run: None,
            agent,
            reason: &reason,
            detail: None,
            standing: Standing::GivenBack,
            expected: None,
            superseded: false,
        };
        if let Err(error) = self.aborts.abort(&request, config, actor).await {
            self.log
                .error(
                    &format!(
                        "cannot count the failed start of {key}: {}",
                        error.message()
                    ),
                    Some(&key.to_string()),
                )
                .await;
        }
    }

    /// Whether a run of the dispatcher works in that folder now.
    pub(super) async fn busy(&self, path: &str) -> Result<bool, AppError> {
        Ok(self
            .runs
            .active()
            .await?
            .iter()
            .filter_map(Run::dispatch)
            .any(|dispatch| same_folder(&dispatch.cwd, path)))
    }

    /// The worktree, then the setup and the run; what fails or waits gives the claim back.
    async fn launch(
        self: &Arc<Self>,
        candidate: &Candidate,
        root: &str,
        config: &DispatcherConfig,
        picked: Picked,
        agent: String,
        claimed: Version,
    ) -> Result<StartOutcome, AppError> {
        let mut version = claimed;
        let outcome = self
            .place_and_run(candidate, root, config, picked, agent, &mut version)
            .await;
        if !matches!(
            outcome,
            Ok(StartOutcome::Started(_) | StartOutcome::SettingUp)
        ) {
            self.give_back(candidate.key(), config, version).await;
        }
        outcome
    }

    async fn place_and_run(
        self: &Arc<Self>,
        candidate: &Candidate,
        root: &str,
        config: &DispatcherConfig,
        picked: Picked,
        agent: String,
        version: &mut Version,
    ) -> Result<StartOutcome, AppError> {
        let actor = self.actor().await?;
        let key = candidate.key().clone();
        let text = key.to_string();
        let mut notes = Vec::new();
        let mut placed = None;
        let team = candidate.team.clone();
        if candidate.ticket().record().branch.is_some() {
            match self.worktrees.resume(&text, actor).await? {
                Resumed::Ready(worktree) => {
                    let moved = self
                        .tickets
                        .move_to(
                            &text,
                            Some("in_progress"),
                            None,
                            actor,
                            None,
                            WriteOptions::default(),
                        )
                        .await?;
                    *version = moved.ticket.record().version;
                    placed = Some((worktree.branch, worktree.path, false));
                }
                Resumed::Reset(note) => {
                    notes.push(note);
                    *version = self.tickets.get(&text).await?.view.ticket.record().version;
                }
                Resumed::Skipped(reason) => return Ok(StartOutcome::Skipped(reason)),
            }
        }
        let (branch, cwd, created) = if let Some(placed) = placed {
            placed
        } else {
            // a team builds in worktrees of its own, so it never joins another ticket's
            let mode = match config.join_worktrees {
                _ if team.is_some() => StartMode::New,
                nullradix_domain::JoinWorktrees::SameSpec => StartMode::AutoJoinSameSpec,
                nullradix_domain::JoinWorktrees::None => StartMode::New,
            };
            let started = self
                .worktrees
                .start(
                    &text,
                    self.runners.local().id(),
                    root,
                    mode,
                    false,
                    false,
                    actor,
                )
                .await?;
            *version = started.ticket.ticket.record().version;
            notes.extend(started.warnings);
            if let Some(created) = started.target_created {
                let body = format!(
                    "[dispatch] merge: target branch {} created from {}",
                    created.branch, created.from
                );
                self.note(&key, &body, SystemMarker::Merge, None).await;
            }
            (started.branch, started.worktree, !started.joined)
        };
        let launch = Launch {
            key,
            agent,
            branch,
            cwd,
            picked,
            notes,
            version: *version,
            team,
            root: root.to_owned(),
        };
        if self.sets_up_in(&launch.cwd) {
            return Ok(StartOutcome::FolderBusy(String::from(
                "a setup runs in the worktree",
            )));
        }
        if self.needs_setup(config, created, &text).await? {
            return Ok(if self.defer(config.clone(), launch) {
                StartOutcome::SettingUp
            } else {
                StartOutcome::ShuttingDown
            });
        }
        Ok(match self.begin_run(&launch, config).await? {
            Begun::Started(run) => StartOutcome::Started(run.id()),
            Begun::Changed => {
                StartOutcome::Conflict(String::from("the ticket changed while the run started"))
            }
            Begun::WaitsForAccount(reason) => StartOutcome::WaitsForAccount(reason),
        })
    }

    /// Setup runs for a new worktree and for one whose setup did not finish.
    async fn needs_setup(
        &self,
        config: &DispatcherConfig,
        created: bool,
        key: &str,
    ) -> Result<bool, AppError> {
        if config.worktree_setup.is_empty() {
            return Ok(false);
        }
        let Some((worktree, state)) = self.worktrees.setup_state(key).await? else {
            return Ok(false);
        };
        let unfinished = matches!(state, SetupState::Pending | SetupState::Failed);
        if created || unfinished {
            self.worktrees
                .mark_setup(worktree, SetupState::Pending)
                .await?;
            return Ok(true);
        }
        Ok(false)
    }

    /// Runs the setup apart from the pass; false when shutting down, then nothing runs.
    fn defer(self: &Arc<Self>, config: DispatcherConfig, launch: Launch) -> bool {
        let text = launch.key.to_string();
        {
            // checked under the lock wait_idle reads; no setup starts after it
            let mut launching = self.launching.lock();
            if self.cancel.is_cancelled() {
                return false;
            }
            launching.insert(text.clone(), Launching::setup(&launch.cwd));
            // the run does not exist yet; the pick must count as work under way meanwhile
            self.accounts
                .hold(&text, &launch.picked.account, &launch.picked.request);
        }
        let this = Arc::clone(self);
        tokio::spawn(async move {
            // also gives the hold and the entry back when the setup panics
            let _guard = LaunchGuard {
                starter: Arc::clone(&this),
                text: text.clone(),
            };
            if let Err(error) = this.set_up(&config, &launch).await {
                let message = format!("cannot start {text}: {}", error.message());
                this.log.error(&message, Some(&text)).await;
                this.give_back(&launch.key, &config, launch.version).await;
                this.start_failed(&launch.key, &launch.agent, &config, &error)
                    .await;
            }
        });
        true
    }

    async fn set_up(&self, config: &DispatcherConfig, launch: &Launch) -> Result<(), AppError> {
        let text = launch.key.to_string();
        let minutes = u64::try_from(config.worktree_setup_timeout_minutes)
            .unwrap_or(1)
            .max(1);
        let outcome = self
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
        let Some((worktree, _)) = self.worktrees.setup_state(&text).await? else {
            return Ok(());
        };
        match outcome {
            SetupOutcome::Done => {
                self.worktrees
                    .mark_setup(worktree, SetupState::Done)
                    .await?;
                // the ticket may have been taken, moved or released while the setup ran
                if !self.still_ours(&launch.key, config).await? {
                    self.log
                        .write(
                            super::log::LogLevel::Info,
                            &format!("skipped the run of {text}: the ticket changed during setup"),
                            Some(&text),
                            None,
                        )
                        .await;
                    return Ok(());
                }
                match self.begin_run(launch, config).await? {
                    Begun::WaitsForAccount(reason) => {
                        self.log
                            .write(
                                super::log::LogLevel::Info,
                                &format!("{text} not started: waits - {reason}"),
                                Some(&text),
                                None,
                            )
                            .await;
                        self.give_back(&launch.key, config, launch.version).await;
                    }
                    // the run was stopped; a claim that is still ours goes back
                    Begun::Changed => self.give_back(&launch.key, config, launch.version).await,
                    Begun::Started(_) => {}
                }
                Ok(())
            }
            SetupOutcome::Cancelled => {
                self.give_back(&launch.key, config, launch.version).await;
                Ok(())
            }
            SetupOutcome::Failed(failure) => {
                self.worktrees
                    .mark_setup(worktree, SetupState::Failed)
                    .await?;
                // a ticket changed during the setup is not blocked for it
                if !self.still_ours(&launch.key, config).await? {
                    self.log
                        .write(
                            super::log::LogLevel::Info,
                            &format!("skipped blocking {text}: the ticket changed during setup"),
                            Some(&text),
                            None,
                        )
                        .await;
                    return Ok(());
                }
                self.block_for_setup(launch, &failure.step(), &failure.cause(), &failure.output)
                    .await
            }
        }
    }

    /// Whether the ticket is still in progress with the agent of the dispatcher.
    async fn still_ours(
        &self,
        key: &TicketKey,
        config: &DispatcherConfig,
    ) -> Result<bool, AppError> {
        let text = key.to_string();
        let detail = self.tickets.get(&text).await?;
        let record = detail.view.ticket.record();
        Ok(record.status == TicketStatus::InProgress
            && is_ours(config, &text, record.assignee.as_deref()))
    }

    /// A failed setup blocks the ticket for a person; it is no attempt of the agent.
    async fn block_for_setup(
        &self,
        launch: &Launch,
        step: &str,
        cause: &str,
        output: &str,
    ) -> Result<(), AppError> {
        let actor = self.actor().await?;
        let text = launch.key.to_string();
        let short: String = step.chars().take(STEP_REASON_CHARS).collect();
        let reason = format!("{SETUP_REASON} {short}");
        let read = self.tickets.get(&text).await?;
        let version = read.view.ticket.record().version;
        let title = read.view.ticket.record().title.as_str().to_owned();
        let patch = TicketPatch {
            status: Some(String::from("blocked")),
            blocked_reason: Some(Some(reason.clone())),
            assignee: Some(None),
            ..TicketPatch::default()
        };
        self.tickets
            .update(&text, &patch, actor, version, WriteOptions::default())
            .await?;
        let mut body = format!("[dispatch] setup: {step} failed ({cause}).");
        let output = tail(output, OUTPUT_TAIL_CHARS);
        if !output.is_empty() {
            body.push('\n');
            body.push_str(&output);
        }
        self.note(&launch.key, &body, SystemMarker::Setup, None)
            .await;
        self.log
            .error(&format!("setup of {text} failed: {reason}"), Some(&text))
            .await;
        let notice = Notice::blocked(false, &text, &title, &reason);
        if let Err(error) = self.notifier.notify(&notice).await {
            self.log
                .error(
                    &format!("cannot show a notice: {}", error.message()),
                    Some(&text),
                )
                .await;
        }
        Ok(())
    }

    /// Starts the run and notes it; the run is stopped when the ticket changed meanwhile.
    async fn begin_run(
        &self,
        launch: &Launch,
        config: &DispatcherConfig,
    ) -> Result<Begun, AppError> {
        let text = launch.key.to_string();
        // a pause may have come in since the account was chosen
        let account = match self
            .accounts
            .confirm(&launch.picked.account, &launch.picked.request, config)
            .await?
        {
            AccountPick::Picked(chosen) => chosen,
            AccountPick::Waiting { reason, .. } => {
                return Ok(Begun::WaitsForAccount(reason));
            }
        };
        if let Some(template) = &launch.team {
            return Box::pin(self.begin_team(launch, template, &account, config)).await;
        }
        let prompt = self.prompts.work_prompt(&text, &launch.branch).await?;
        let run = self
            .dispatch
            .start(StartDispatchRun {
                kind: RunKind::Work,
                trigger: launch.picked.trigger,
                subject: text.clone(),
                prompt,
                cwd: PathBuf::from(&launch.cwd),
                profile: Some(launch.picked.choice.profile.clone()),
                overrides: launch.picked.overrides.clone(),
                resolved: Some(launch.picked.resolved.clone()),
                fallback_from: launch.picked.fallback_from.clone(),
                account: Some(account.account),
                extra_tools: Vec::new(),
                agent: Some(launch.agent.clone()),
            })
            .await?;
        // the run is live now: a failed check keeps it rather than giving the claim back
        let ours = match self.still_ours(&launch.key, config).await {
            Ok(ours) => ours,
            Err(error) => {
                self.log
                    .error(
                        &format!("cannot check the claim of {text}: {}", error.message()),
                        Some(&text),
                    )
                    .await;
                true
            }
        };
        if !ours {
            if let Err(error) = self.runs.cancel(run.id()).await {
                self.log
                    .error(
                        &format!("cannot stop the run of {text}: {}", error.message()),
                        Some(&text),
                    )
                    .await;
            }
            return Ok(Begun::Changed);
        }
        self.accounts.record_start(run.id(), &account).await;
        // the run exists now and counts as work under way by itself
        self.accounts.release(&text);
        let profile = run.dispatch().map(|dispatch| &dispatch.profile);
        let estimate = launch.picked.estimate.and_then(estimate_text);
        let body = start_comment(&StartText {
            agent: &launch.agent,
            branch: &launch.branch,
            profile: &launch.picked.choice.profile,
            model: profile.and_then(|p| p.model.as_deref()),
            effort: profile.and_then(|p| p.effort.as_deref()),
            max_turns: profile.map_or(0, |p| p.max_turns),
            timeout_minutes: profile.map_or(0, |p| p.timeout_minutes),
            why: &launch.picked.choice.why,
            account: account.slug.as_str(),
            account_why: &account.why,
            estimate: estimate.as_deref(),
            notes: &launch.notes,
        });
        self.note(&launch.key, &body, SystemMarker::Start, Some(run.id()))
            .await;
        self.log
            .write(
                super::log::LogLevel::Info,
                &format!("started {text} as {} in {}", launch.agent, launch.cwd),
                Some(&text),
                Some(run.id()),
            )
            .await;
        Ok(Begun::Started(Box::new(run)))
    }

    /// Starts the team of the ticket: its orchestrator run is the run of the start.
    async fn begin_team(
        &self,
        launch: &Launch,
        template: &TeamTemplate,
        account: &Chosen,
        config: &DispatcherConfig,
    ) -> Result<Begun, AppError> {
        let text = launch.key.to_string();
        let origin = if launch.picked.trigger == RunTrigger::Manual {
            TeamOrigin::Person
        } else {
            TeamOrigin::Dispatcher
        };
        let request = TeamRequest {
            ticket: launch.key.clone(),
            template: template.clone(),
            origin,
            trigger: launch.picked.trigger,
            root: launch.root.clone(),
            // the account confirmed just now is the one the orchestrator runs with
            account: Some(TeamAccount {
                chosen: account.clone(),
                choice: launch.picked.choice.clone(),
                resolved: launch.picked.resolved.clone(),
                overrides: launch.picked.overrides.clone(),
                fallback_from: launch.picked.fallback_from.clone(),
            }),
        };
        let (team, run) = match self.teams.start(&request).await? {
            TeamStarted::WaitsForAccount(reason) => return Ok(Begun::WaitsForAccount(reason)),
            TeamStarted::Started { team, run } => (team, run),
        };
        // the run is live now: a failed check keeps it rather than giving the claim back
        let ours = self.still_ours(&launch.key, config).await.unwrap_or(true);
        if !ours {
            if let Err(error) = self
                .teams
                .stop(&team, "the ticket changed while it started")
                .await
            {
                self.log
                    .error(
                        &format!("cannot stop the team of {text}: {}", error.message()),
                        Some(&text),
                    )
                    .await;
            }
            return Ok(Begun::Changed);
        }
        self.accounts.release(&text);
        let profile = run.dispatch().map(|dispatch| &dispatch.profile);
        let estimate = launch.picked.estimate.and_then(estimate_text);
        let body = start_comment(&StartText {
            agent: &launch.agent,
            branch: &launch.branch,
            profile: profile.map_or(launch.picked.choice.profile.as_str(), |p| p.name.as_str()),
            model: profile.and_then(|p| p.model.as_deref()),
            effort: profile.and_then(|p| p.effort.as_deref()),
            max_turns: profile.map_or(0, |p| p.max_turns),
            timeout_minutes: profile.map_or(0, |p| p.timeout_minutes),
            why: &launch.picked.choice.why,
            account: account.slug.as_str(),
            account_why: &account.why,
            estimate: estimate.as_deref(),
            notes: &launch.notes,
        });
        self.note(&launch.key, &body, SystemMarker::Start, Some(run.id()))
            .await;
        self.log
            .write(
                super::log::LogLevel::Info,
                &format!(
                    "started team {} of {text} as {} in {}",
                    template.name, launch.agent, launch.cwd
                ),
                Some(&text),
                Some(run.id()),
            )
            .await;
        Ok(Begun::Started(run))
    }

    /// A comment on the ticket; failing to write it never undoes a started run.
    async fn note(&self, key: &TicketKey, body: &str, marker: SystemMarker, run: Option<Id<Run>>) {
        let Ok(actor) = self.actor().await else {
            return;
        };
        if let Err(error) = self
            .comments
            .add_system(key, body, Some(marker), run, actor)
            .await
        {
            self.log
                .error(
                    &format!("comment on {key} not written: {}", error.message()),
                    Some(&key.to_string()),
                )
                .await;
        }
    }

    /// Clears the claim only while the ticket is as this start left it; the link stays.
    async fn give_back(&self, key: &TicketKey, config: &DispatcherConfig, version: Version) {
        let Ok(actor) = self.actor().await else {
            return;
        };
        let text = key.to_string();
        let ours = self.tickets.get(&text).await.is_ok_and(|detail| {
            let record = detail.view.ticket.record();
            record.version == version && is_ours(config, &text, record.assignee.as_deref())
        });
        if !ours {
            return;
        }
        let released = self
            .tickets
            .release(
                &text,
                Some("planned"),
                actor,
                Some(version),
                WriteOptions::default(),
            )
            .await;
        if let Err(error) = released
            && error.kind() != ErrorKind::Conflict
        {
            self.log
                .error(
                    &format!("cannot give {text} back: {}", error.message()),
                    Some(&text),
                )
                .await;
        }
    }
}

/// Gives the account hold and the launching entry of a ticket back when its task ends or panics.
struct LaunchGuard {
    starter: Arc<TicketStarter>,
    text: String,
}

impl Drop for LaunchGuard {
    fn drop(&mut self) {
        self.starter.accounts.release(&self.text);
        self.starter.launching.lock().remove(&self.text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_compare_by_their_forward_slash_spelling() {
        assert!(same_folder("C:\\w\\ARC-0001\\", "C:/w/ARC-0001"));
        assert!(!same_folder("/w/ARC-0001", "/w/ARC-0002"));
    }

    #[test]
    fn the_estimate_line_names_minutes_level_and_budget_and_needs_a_budget() {
        let found = BuildEstimate {
            level: nullradix_domain::Level::Strong,
            minutes: Some(25),
            budget_minutes: Some(50),
        };
        assert_eq!(
            estimate_text(found).as_deref(),
            Some("25 min estimated, level strong, budget 50 min.")
        );
        let bare = BuildEstimate {
            minutes: None,
            ..found
        };
        assert!(
            estimate_text(bare)
                .unwrap()
                .starts_with("level strong, budget 50 min")
        );
        let none = BuildEstimate {
            budget_minutes: None,
            ..found
        };
        assert_eq!(estimate_text(none), None);
    }

    #[test]
    fn only_the_end_of_an_output_is_kept() {
        assert_eq!(tail("  short  ", 20), "short");
        assert_eq!(tail("abcdef", 3), "def");
    }
}
