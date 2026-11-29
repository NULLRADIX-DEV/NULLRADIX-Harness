//! What the dispatcher is doing, and the controls for it: switch, pause, resume, pass now.

use std::sync::Arc;
use std::time::Duration;

use nullradix_domain::{
    Account, Board, DispatcherConfig, DispatcherPhase, Id, MergePhase, PlanStep, PlannedTicket,
    Run, Timestamp, Version, choose_profile, idle_reason, phase, plan_steps, unlocks,
};

use super::accounts::{
    AccountPick, AccountPicker, AccountRequest, PauseReason, PickContext, PickMode,
};
use super::candidates::{Candidate, Candidates};
use super::local_time::LocalTime;
use super::merge_jobs::MergeJobRepository;
use super::pass::{DispatchPass, PassReport, counts_for_wip, idle_message};
use super::planning::PlanningRuns;
use super::research::ResearchRuns;
use super::start::TicketStarter;
use super::state::DispatcherStateService;
use crate::accounts::AccountService;
use crate::boards::{self, BoardRepository};
use crate::dispatcher_config::DispatcherConfigService;
use crate::runs::RunService;
use crate::worktrees::WorktreeRepository;
use crate::{AppError, Clock};
use nullradix_domain::RunKind;

/// A planned ticket with the reason the dispatcher does or does not take it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketReadiness {
    pub key: String,
    pub title: String,
    /// `ready`, `ready - waits for a free place`, or what is missing.
    pub reason: String,
    /// Planned or done tickets it waits for, directly or for their merge.
    pub waits_on: Vec<String>,
    /// The dispatcher takes it now or once a place is free.
    pub ready: bool,
}

/// A run of the dispatcher not ended, with what the overview shows beside it.
#[derive(Debug, Clone, PartialEq)]
pub struct ActiveRun {
    pub run: Run,
    /// Slug of the account the run uses.
    pub account: Option<String>,
    /// Planned tickets waiting for its ticket, also through others.
    pub unlocks: usize,
}

/// A merge job still to be processed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedMerge {
    /// The ticket owning the worktree.
    pub ticket: Option<String>,
    pub phase: MergePhase,
    pub branch: String,
    /// None: the branch the main checkout has checked out.
    pub target: Option<String>,
    /// Why it waits: a busy checkout or the files of a conflict.
    pub note: Option<String>,
    pub since: Timestamp,
}

/// An account the dispatcher keeps runs off until a moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PausedAccount {
    pub account: Id<Account>,
    pub slug: String,
    pub until: Timestamp,
    pub reason: PauseReason,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DispatcherStatus {
    pub enabled: bool,
    pub phase: DispatcherPhase,
    pub message: String,
    pub paused_until: Option<Timestamp>,
    pub wip: i64,
    /// Tickets being worked on: running work and merge runs and setups under way.
    pub active: usize,
    /// Running planning runs; they do not count for the limit.
    pub planning: usize,
    /// Runs of the dispatcher not ended.
    pub runs: Vec<ActiveRun>,
    pub tickets: Vec<TicketReadiness>,
    /// The planned tickets in steps by their dependencies.
    pub steps: Vec<PlanStep>,
    pub merges: Vec<QueuedMerge>,
    pub account_pauses: Vec<PausedAccount>,
    pub last_pass_at: Option<Timestamp>,
    pub last_errors: Vec<String>,
    /// When the scheduler passes next, if one runs.
    pub next_pass_at: Option<Timestamp>,
    pub agent_prefix: String,
    pub board: Option<Id<Board>>,
    pub version: Version,
}

/// How long a pause lasts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseFor {
    Minutes(u32),
    Until(Timestamp),
}

/// A planned ticket with its reason and what the overview groups it by.
fn readiness_row(candidate: &Candidate, reason: String) -> TicketReadiness {
    let record = candidate.ticket().record();
    let ready = candidate.not_ready.is_none() && reason.starts_with("ready");
    let waits_on = candidate
        .not_ready
        .as_ref()
        .map_or_else(Vec::new, |reason| {
            reason.waits_on().iter().map(ToString::to_string).collect()
        });
    TicketReadiness {
        key: record.key.to_string(),
        title: record.title.as_str().to_owned(),
        reason,
        waits_on,
        ready,
    }
}

pub struct DispatcherService {
    research: Arc<ResearchRuns>,
    planning: Arc<PlanningRuns>,
    config: Arc<DispatcherConfigService>,
    state: Arc<DispatcherStateService>,
    pass: Arc<DispatchPass>,
    candidates: Arc<Candidates>,
    starter: Arc<TicketStarter>,
    accounts: Arc<AccountPicker>,
    runs: Arc<RunService>,
    boards: Arc<dyn BoardRepository>,
    account_list: Arc<AccountService>,
    merge_jobs: Arc<dyn MergeJobRepository>,
    worktrees: Arc<dyn WorktreeRepository>,
    clock: Arc<dyn Clock>,
    local: Arc<dyn LocalTime>,
    /// Time between passes of the scheduler; none when no scheduler runs.
    interval: Option<Duration>,
}

impl std::fmt::Debug for DispatcherService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DispatcherService").finish_non_exhaustive()
    }
}

/// Everything the service works with.
pub struct ControlParts {
    pub research: Arc<ResearchRuns>,
    pub planning: Arc<PlanningRuns>,
    pub config: Arc<DispatcherConfigService>,
    pub state: Arc<DispatcherStateService>,
    pub pass: Arc<DispatchPass>,
    pub candidates: Arc<Candidates>,
    pub starter: Arc<TicketStarter>,
    pub accounts: Arc<AccountPicker>,
    pub runs: Arc<RunService>,
    pub boards: Arc<dyn BoardRepository>,
    pub account_list: Arc<AccountService>,
    pub merge_jobs: Arc<dyn MergeJobRepository>,
    pub worktrees: Arc<dyn WorktreeRepository>,
    pub clock: Arc<dyn Clock>,
    pub local: Arc<dyn LocalTime>,
    pub interval: Option<Duration>,
}

impl DispatcherService {
    #[must_use]
    pub fn new(parts: ControlParts) -> Self {
        Self {
            research: parts.research,
            planning: parts.planning,
            config: parts.config,
            state: parts.state,
            pass: parts.pass,
            candidates: parts.candidates,
            starter: parts.starter,
            accounts: parts.accounts,
            runs: parts.runs,
            boards: parts.boards,
            account_list: parts.account_list,
            merge_jobs: parts.merge_jobs,
            worktrees: parts.worktrees,
            clock: parts.clock,
            local: parts.local,
            interval: parts.interval,
        }
    }

    /// The pass, for slices putting their steps in or taking its lock.
    #[must_use]
    pub const fn pass(&self) -> &Arc<DispatchPass> {
        &self.pass
    }

    /// Starts the research of an open question at once, whatever the switch or the window say.
    pub async fn start_research(&self, question: &str) -> Result<Run, AppError> {
        self.research.start_manual(question).await
    }

    /// Starts the planning of a ticket at once, whatever the switch or the window say.
    pub async fn start_planning(&self, ticket: &str) -> Result<Run, AppError> {
        self.planning.start_manual(ticket).await
    }

    async fn check_board(&self, board: Option<Id<Board>>) -> Result<(), AppError> {
        if let Some(id) = board
            && self.boards.get(id).await?.is_none()
        {
            return Err(boards::not_found(id));
        }
        Ok(())
    }

    /// Why no account is free for a ready ticket, in the words of the start; none when one is.
    async fn waits_for_account(
        &self,
        context: &PickContext,
        config: &DispatcherConfig,
        candidate: &Candidate,
    ) -> Result<Option<String>, AppError> {
        let record = candidate.ticket().record();
        let choice = choose_profile(config, &record.labels, record.priority, &record.plan);
        let request = AccountRequest::for_ticket(config, &choice, &record.labels);
        Ok(
            match self
                .accounts
                .pick_in(context, &request, config, PickMode::Preview)
                .await?
            {
                AccountPick::Waiting { reason, .. } => Some(format!("waits - {reason}")),
                AccountPick::Picked(_) => None,
            },
        )
    }

    pub async fn status(&self, board: Option<Id<Board>>) -> Result<DispatcherStatus, AppError> {
        self.check_board(board).await?;
        let config = self.config.get().await?.config;
        let state = self.state.get().await?;
        let now = self.clock.now();
        let enabled = state.enabled(config.enabled);
        let paused_until = state.paused_until(now);
        let minute = self.local.minute_of_day(now).await;
        let idle = idle_reason(enabled, paused_until, config.window.as_ref(), now, minute);
        // read first: a setup ending meanwhile has its run in the list read afterwards
        let launching = self.starter.launching();
        let runs: Vec<Run> = self
            .runs
            .active()
            .await?
            .into_iter()
            .filter(|run| run.dispatch().is_some())
            .collect();
        let working = runs.iter().filter(|run| counts_for_wip(run)).count();
        let active = working + launching;
        let planning = runs
            .iter()
            .filter_map(Run::dispatch)
            .filter(|dispatch| dispatch.kind == RunKind::Plan)
            .count();
        let mut free = config.wip - i64::try_from(active).unwrap_or(i64::MAX);
        let mut tickets = Vec::new();
        let context = self.accounts.load(None, PickMode::Preview).await?;
        for candidate in self.candidates.scan(&config, board).await? {
            let reason = match &candidate.not_ready {
                Some(reason) => reason.to_string(),
                // with no account free the ticket waits without taking a place
                None => match self
                    .waits_for_account(&context, &config, &candidate)
                    .await?
                {
                    Some(waits) => waits,
                    None if free > 0 => {
                        free -= 1;
                        String::from("ready")
                    }
                    None => String::from("ready - waits for a free place"),
                },
            };
            tickets.push(readiness_row(&candidate, reason));
        }
        let (steps, runs, account_pauses) = self.around(&tickets, runs).await?;
        let merges = self.queued_merges().await?;
        let last = self.pass.last_report().or_else(|| {
            state
                .record()
                .last_pass
                .as_deref()
                .and_then(PassReport::from_json)
        });
        let message = match &idle {
            Some(reason) => idle_message(reason),
            None if active > 0 => format!("{active} ticket(s) in progress"),
            // the last pass started nothing because no account was free
            None => last
                .as_ref()
                .and_then(|report| report.waiting.clone())
                .unwrap_or_else(|| String::from("Idle")),
        };
        let last_pass_at = last
            .as_ref()
            .map(|report| Timestamp::from_millis(report.at));
        let next_pass_at = last_pass_at
            .zip(self.interval)
            .and_then(|(at, interval)| at.checked_add(interval));
        Ok(DispatcherStatus {
            enabled,
            phase: phase(idle.as_ref(), active),
            message,
            paused_until,
            wip: config.wip,
            active,
            planning,
            runs,
            tickets,
            steps,
            merges,
            account_pauses,
            last_pass_at,
            last_errors: last.map_or_else(Vec::new, |report| report.errors),
            next_pass_at,
            agent_prefix: config.agent_prefix,
            board,
            version: state.record().version,
        })
    }

    /// The steps of the planned tickets, the runs with account and unlocks, the account pauses.
    async fn around(
        &self,
        tickets: &[TicketReadiness],
        runs: Vec<Run>,
    ) -> Result<(Vec<PlanStep>, Vec<ActiveRun>, Vec<PausedAccount>), AppError> {
        let planned: Vec<PlannedTicket> = tickets
            .iter()
            .map(|ticket| PlannedTicket {
                key: ticket.key.clone(),
                waits_on: ticket.waits_on.clone(),
                ready: ticket.ready,
            })
            .collect();
        let steps = plan_steps(&planned);
        let accounts = self.account_list.list().await?;
        let slug_of = |id: Id<Account>| {
            accounts
                .iter()
                .find(|account| account.id() == id)
                .map(|account| account.slug().as_str().to_owned())
        };
        let runs: Vec<ActiveRun> = runs
            .into_iter()
            .map(|run| {
                let dispatch = run.dispatch();
                let account = dispatch
                    .and_then(|dispatch| dispatch.account)
                    .and_then(|id| slug_of(Id::from_uuid(id)));
                let unlocks = dispatch
                    .and_then(|dispatch| dispatch.subject_key.as_deref())
                    .map_or(0, |key| unlocks(key, &planned));
                ActiveRun {
                    run,
                    account,
                    unlocks,
                }
            })
            .collect();
        let account_pauses = self
            .accounts
            .pauses()
            .active()
            .await?
            .into_iter()
            .map(|pause| PausedAccount {
                account: pause.account,
                slug: slug_of(pause.account).unwrap_or_else(|| pause.account.to_string()),
                until: pause.until,
                reason: pause.reason,
            })
            .collect();
        Ok((steps, runs, account_pauses))
    }

    /// Open merge jobs with their branch, oldest first.
    async fn queued_merges(&self) -> Result<Vec<QueuedMerge>, AppError> {
        let mut out = Vec::new();
        for job in self.merge_jobs.open().await? {
            let record = job.record();
            let Some(entry) = self.worktrees.get(record.worktree).await? else {
                continue;
            };
            out.push(QueuedMerge {
                ticket: entry.owner().map(|owner| owner.key.to_string()),
                phase: record.phase,
                branch: entry.worktree.record().branch.as_str().to_owned(),
                target: record.target_branch.clone(),
                note: record.held_by.clone().or_else(|| record.problem.clone()),
                since: record.since,
            });
        }
        Ok(out)
    }

    /// Turns starting new tickets on or off, whatever the configuration says.
    pub async fn set_enabled(&self, enabled: bool) -> Result<DispatcherStatus, AppError> {
        self.state.set_enabled(Some(enabled)).await?;
        self.status(None).await
    }

    pub async fn pause(&self, how: PauseFor) -> Result<DispatcherStatus, AppError> {
        match how {
            PauseFor::Minutes(minutes) => self.state.pause_for(minutes).await?,
            PauseFor::Until(until) => self.state.pause_until(until).await?,
        };
        self.status(None).await
    }

    pub async fn resume(&self) -> Result<DispatcherStatus, AppError> {
        self.state.resume().await?;
        self.accounts.pauses().resume_all().await?;
        self.status(None).await
    }

    /// Runs one pass now, or joins the running one; a pass serves every board.
    pub async fn run_pass(&self) -> PassReport {
        self.pass.run().await
    }
}
