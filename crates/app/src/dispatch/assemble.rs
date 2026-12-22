//! Puts the dispatcher's parts together; every composition root wires them alike.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;

use super::abort::AbortAttempts;
use super::accounts::{
    AccountLimits, AccountPauseRepository, AccountPauses, AccountPicker, PickerParts,
    UsageSampleRepository,
};
use super::candidates::{Candidates, HeldAgents};
use super::check_port::CheckPort;
use super::codex_cli::{CliProbe, CodexCli};
use super::control::{ControlParts, DispatcherService};
use super::detached::DetachedWorktreePort;
use super::drafts::{DraftParts, TicketDrafts};
use super::estimate_store::EstimateRepository;
use super::estimates::{EstimateParts, EstimateService, StartEstimates};
use super::evaluate::EvaluateRuns;
use super::local_time::LocalTime;
use super::log::{DispatchLog, DispatcherLogRepository, LogLevel};
use super::merge::{MergeAll, MergeCatchUp, MergeParts};
use super::merge_git::MergeGit;
use super::merge_jobs::{MergeGate, MergeJobRepository, MergeQueue, QueueOnAccept};
use super::merge_retry::{MergeRetry, RetryParts};
use super::pass::{DispatchPass, PassPhase};
use super::pauses::{DispatchPauses, PauseParts};
use super::planning::{PlanOrphans, PlanningParts, PlanningRuns, StartPlanning};
use super::research::{ResearchOrphans, ResearchParts, ResearchRuns, StartResearch};
use super::review_decide::{DecisionParts, ReviewDecisions};
use super::review_gate::ReviewGate;
use super::runs::DispatchRuns;
use super::setup::WorktreeSetupPort;
use super::stale::ReleaseStale;
use super::start::{StarterParts, TicketStarter};
use super::start_ready::StartReady;
use super::state::{DispatcherStateRepository, DispatcherStateService};
use super::titles::SubjectTitles;
use super::tracking::AutoRunRepository;
use crate::accounts::AccountService;
use crate::boards::{ActorRepository, BoardRepository};
use crate::budgets::{BudgetNotices, BudgetService};
use crate::comments::CommentService;
use crate::dispatcher_config::DispatcherConfigService;
use crate::dispatcher_prompts::DispatcherPromptService;
use crate::notifier::Notifier;
use crate::projects::ProjectRepository;
use crate::questions::QuestionService;
use crate::repositories::RunnerService;
use crate::review::ReviewService;
use crate::runs::RunService;
use crate::teams::{
    TeamChannel, TeamParts, TeamRepository, TeamService, TeamStartPolicy, TeamStep,
    TeamTemplateSource,
};
use crate::tickets::TicketService;
use crate::worktrees::{WorktreeRepository, WorktreeService};
use crate::{ChangeSignal, Clock, IdGenerator};

/// What the dispatcher is built from.
pub struct DispatcherDeps {
    pub config: Arc<DispatcherConfigService>,
    pub states: Arc<dyn DispatcherStateRepository>,
    pub log: Arc<dyn DispatcherLogRepository>,
    pub accounts: Arc<AccountService>,
    pub limits: Arc<dyn AccountLimits>,
    pub pauses: Arc<dyn AccountPauseRepository>,
    pub samples: Arc<dyn UsageSampleRepository>,
    pub setup: Arc<dyn WorktreeSetupPort>,
    pub checks: Arc<dyn CheckPort>,
    pub detached: Arc<dyn DetachedWorktreePort>,
    pub tracking: Arc<dyn AutoRunRepository>,
    pub questions: Arc<QuestionService>,
    pub actors: Arc<dyn ActorRepository>,
    pub boards: Arc<dyn BoardRepository>,
    pub runners: Arc<RunnerService>,
    pub runs: Arc<RunService>,
    pub dispatch: Arc<DispatchRuns>,
    pub prompts: Arc<DispatcherPromptService>,
    pub tickets: Arc<TicketService>,
    pub comments: Arc<CommentService>,
    pub worktrees: Arc<WorktreeService>,
    pub worktree_repository: Arc<dyn WorktreeRepository>,
    pub merge_jobs: Arc<dyn MergeJobRepository>,
    pub titles: Arc<dyn SubjectTitles>,
    pub merge_git: Arc<dyn MergeGit>,
    pub reviews: Arc<ReviewService>,
    /// Holds new runs back when a budget is reached; tells the log and the notifier of crossings.
    pub budgets: Arc<BudgetService>,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
    pub signal: ChangeSignal,
    pub local_time: Arc<dyn LocalTime>,
    pub notifier: Arc<dyn Notifier>,
    /// Time between scheduled passes; none when no scheduler runs.
    pub interval: Option<Duration>,
    pub projects: Arc<dyn ProjectRepository>,
    /// Stores the estimates of tickets.
    pub estimates: Arc<dyn EstimateRepository>,
    /// The empty folder draft runs work in.
    pub drafts_dir: PathBuf,
    /// Runs `codex --version` for the health of the Codex CLI.
    pub cli_probe: Arc<dyn CliProbe>,
    /// The teams of tickets.
    pub teams: Arc<dyn TeamRepository>,
    /// The channel of a team; its start and its step write status messages there.
    pub team_channel: Arc<TeamChannel>,
    /// The templates a ticket may start a team from.
    pub team_templates: Arc<dyn TeamTemplateSource>,
    /// Whether estimates and the by-default switch start teams; the label always does.
    pub team_policy: TeamStartPolicy,
}

pub struct Dispatcher {
    pub service: Arc<DispatcherService>,
    pub pass: Arc<DispatchPass>,
    pub starter: Arc<TicketStarter>,
    pub accounts: Arc<AccountPicker>,
    pub pauses: Arc<AccountPauses>,
    /// Settles finished runs; the pause hook of a later slice is set here.
    pub evaluate: Arc<EvaluateRuns>,
    pub research: Arc<ResearchRuns>,
    pub planning: Arc<PlanningRuns>,
    /// Accept and return of a held review, serialized with the pass.
    pub decisions: Arc<ReviewDecisions>,
    /// Queues merges and lists the jobs of a ticket.
    pub merges: Arc<MergeQueue>,
    /// Retry of a merge, serialized with the pass.
    pub retries: Arc<MergeRetry>,
    pub log: Arc<DispatchLog>,
    /// Tickets from text: draft runs on a board.
    pub drafts: Arc<TicketDrafts>,
    /// Estimate runs: settled and started by the pass, started by hand.
    pub estimates: Arc<EstimateService>,
    /// Whether the Codex CLI is installed, and its version.
    pub codex_cli: Arc<CodexCli>,
    /// Starts teams for tickets; the manager of a goal calls it as the dispatcher does.
    pub teams: Arc<TeamService>,
}

impl std::fmt::Debug for Dispatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dispatcher").finish_non_exhaustive()
    }
}

/// Writes what a budget reached to the dispatcher log.
struct BudgetLog(Arc<DispatchLog>);

#[async_trait]
impl BudgetNotices for BudgetLog {
    async fn warn(&self, message: &str) {
        self.0.write(LogLevel::Warn, message, None, None).await;
    }

    async fn error(&self, message: &str) {
        self.0.write(LogLevel::Error, message, None, None).await;
    }
}

/// The pass with its steps of this slice and the service controlling it.
#[allow(
    clippy::too_many_lines,
    reason = "the wiring of every step of the pass reads best in one place"
)]
#[must_use]
pub fn assemble(deps: DispatcherDeps) -> Dispatcher {
    let codex_cli = Arc::new(CodexCli::new(
        deps.cli_probe.clone(),
        deps.config.clone(),
        deps.accounts.clone(),
        deps.clock.clone(),
    ));
    let log = Arc::new(DispatchLog::new(
        deps.log,
        deps.clock.clone(),
        deps.ids.clone(),
    ));
    deps.budgets.set_notices(Arc::new(BudgetLog(log.clone())));
    deps.budgets.set_notifier(deps.notifier.clone());
    let state = Arc::new(DispatcherStateService::new(
        deps.states,
        deps.clock.clone(),
        deps.signal.clone(),
    ));
    let pauses = Arc::new(AccountPauses::new(
        deps.pauses,
        deps.accounts.clone(),
        state.clone(),
        deps.clock.clone(),
        deps.signal.clone(),
    ));
    let accounts = Arc::new(AccountPicker::new(PickerParts {
        accounts: deps.accounts.clone(),
        limits: deps.limits.clone(),
        pauses: pauses.clone(),
        samples: deps.samples,
        runs: deps.runs.clone(),
        budgets: deps.budgets.clone(),
        clock: deps.clock.clone(),
        ids: deps.ids.clone(),
    }));
    let candidates = Arc::new(
        Candidates::new(
            deps.tickets.clone(),
            deps.boards.clone(),
            deps.runners.clone(),
            deps.budgets.clone(),
            deps.estimates.clone(),
            deps.projects.clone(),
            HeldAgents::new(deps.clock.clone(), accounts.holds().clone()),
        )
        .with_team_source(deps.team_templates.clone())
        .with_team_policy(deps.team_policy)
        .with_active_teams(deps.teams.clone()),
    );
    deps.worktrees.set_teams(deps.teams.clone());
    let teams = Arc::new(TeamService::new(TeamParts {
        teams: deps.teams.clone(),
        channel: deps.team_channel.clone(),
        tickets: deps.tickets.clone(),
        config: deps.config.clone(),
        accounts: accounts.clone(),
        dispatch: deps.dispatch.clone(),
        runs: deps.runs.clone(),
        templates: deps.team_templates.clone(),
        prompts: deps.prompts.clone(),
        git: deps.merge_git.clone(),
        setup: deps.setup.clone(),
        detached: deps.detached.clone(),
        comments: deps.comments.clone(),
        actors: deps.actors.clone(),
        boards: deps.boards.clone(),
        runners: deps.runners.clone(),
        clock: deps.clock.clone(),
        ids: deps.ids.clone(),
        signal: deps.signal.clone(),
    }));
    let aborts = Arc::new(
        AbortAttempts::new(deps.tickets.clone(), deps.comments.clone(), log.clone())
            .with_notifier(deps.notifier.clone()),
    );
    let starter = TicketStarter::new(StarterParts {
        candidates: candidates.clone(),
        tickets: deps.tickets.clone(),
        comments: deps.comments.clone(),
        worktrees: deps.worktrees.clone(),
        runners: deps.runners.clone(),
        runs: deps.runs.clone(),
        dispatch: deps.dispatch.clone(),
        accounts: accounts.clone(),
        prompts: deps.prompts.clone(),
        teams: teams.clone(),
        setup: deps.setup,
        checks: deps.checks,
        actors: deps.actors,
        log: log.clone(),
        aborts: aborts.clone(),
        notifier: deps.notifier.clone(),
        clock: deps.clock.clone(),
        ids: deps.ids.clone(),
    });
    let pass = DispatchPass::new(
        deps.config.clone(),
        state.clone(),
        deps.clock.clone(),
        deps.local_time.clone(),
        log.clone(),
        deps.budgets.clone(),
    );
    let research = ResearchRuns::new(ResearchParts {
        questions: deps.questions.clone(),
        tickets: deps.tickets.clone(),
        comments: deps.comments.clone(),
        boards: deps.boards.clone(),
        runners: deps.runners.clone(),
        runs: deps.runs.clone(),
        dispatch: deps.dispatch.clone(),
        prompts: deps.prompts.clone(),
        detached: deps.detached.clone(),
        tracking: deps.tracking.clone(),
        accounts: accounts.clone(),
        state: state.clone(),
        config: deps.config.clone(),
        pass: pass.clone(),
        local: deps.local_time.clone(),
        starter: starter.clone(),
        log: log.clone(),
        clock: deps.clock.clone(),
        notifier: deps.notifier.clone(),
        budgets: deps.budgets.clone(),
    });
    let merges = Arc::new(MergeQueue::new(
        deps.merge_jobs.clone(),
        deps.worktree_repository.clone(),
        deps.config.clone(),
        deps.clock.clone(),
        deps.ids.clone(),
        deps.signal.clone(),
    ));
    let planning = PlanningRuns::new(PlanningParts {
        tickets: deps.tickets.clone(),
        comments: deps.comments.clone(),
        boards: deps.boards.clone(),
        runners: deps.runners.clone(),
        runs: deps.runs.clone(),
        dispatch: deps.dispatch.clone(),
        prompts: deps.prompts.clone(),
        detached: deps.detached.clone(),
        tracking: deps.tracking.clone(),
        accounts: accounts.clone(),
        state: state.clone(),
        config: deps.config.clone(),
        pass: pass.clone(),
        local: deps.local_time.clone(),
        starter: starter.clone(),
        log: log.clone(),
        clock: deps.clock.clone(),
        budgets: deps.budgets.clone(),
    });
    let drafts = TicketDrafts::new(DraftParts {
        runs: deps.runs.clone(),
        config: deps.config.clone(),
        accounts: deps.accounts.clone(),
        picker: accounts.clone(),
        codex: deps.dispatch.codex_accounts(),
        boards: deps.boards.clone(),
        projects: deps.projects,
        tickets: deps.tickets.clone(),
        signal: deps.signal.clone(),
        memory_plugin: deps.dispatch.memory_plugin().to_owned(),
        folder: deps.drafts_dir,
    });
    let estimates = EstimateService::new(EstimateParts {
        answers: drafts.answers(),
        repository: deps.estimates,
        tickets: deps.tickets.clone(),
        candidates: candidates.clone(),
        runs: deps.runs.clone(),
        config: deps.config.clone(),
        budgets: deps.budgets.clone(),
        teams: deps.teams.clone(),
        log: log.clone(),
        clock: deps.clock.clone(),
        signal: deps.signal.clone(),
    });
    let merge_all = Arc::new(
        MergeAll::new(MergeParts {
            queue: merges.clone(),
            worktrees: deps.worktree_repository.clone(),
            worktree_service: deps.worktrees.clone(),
            tickets: deps.tickets.clone(),
            comments: deps.comments.clone(),
            runners: deps.runners.clone(),
            git: deps.merge_git.clone(),
            starter: starter.clone(),
            log: log.clone(),
            clock: deps.clock.clone(),
            signal: deps.signal.clone(),
            runs: deps.runs.clone(),
            dispatch: deps.dispatch.clone(),
            prompts: deps.prompts.clone(),
            accounts: accounts.clone(),
        })
        .with_notifier(deps.notifier.clone()),
    );
    let evaluate = Arc::new(
        EvaluateRuns::new(
            deps.tickets.clone(),
            deps.comments.clone(),
            deps.runs.clone(),
            starter.clone(),
            log.clone(),
            aborts.clone(),
        )
        .with_accounts(accounts.clone())
        .with_notifier(deps.notifier.clone())
        .with_gate(Arc::new(MergeGate::new(
            Arc::new(
                ReviewGate::new(
                    deps.reviews.clone(),
                    deps.tickets.clone(),
                    deps.comments.clone(),
                    deps.runs.clone(),
                    starter.clone(),
                )
                .with_notifier(deps.notifier.clone()),
            ),
            merges.clone(),
        )))
        .with_research(research.clone())
        .with_planning(planning.clone())
        .with_merge(merge_all.clone())
        .with_estimates(estimates.clone()),
    );
    evaluate.set_pause_hook(Arc::new(DispatchPauses::new(PauseParts {
        tickets: deps.tickets.clone(),
        comments: deps.comments.clone(),
        runs: deps.runs.clone(),
        accounts: deps.accounts.clone(),
        pauses: pauses.clone(),
        limits: deps.limits.clone(),
        state: state.clone(),
        starter: starter.clone(),
        local: deps.local_time.clone(),
        clock: deps.clock.clone(),
        log: log.clone(),
        notifier: deps.notifier.clone(),
    })));
    pass.set_step(PassPhase::Evaluate, evaluate.clone());
    pass.set_step(
        PassPhase::Teams,
        Arc::new(
            TeamStep::new(
                teams.clone(),
                deps.runs.clone(),
                starter.clone(),
                log.clone(),
            )
            .with_pauses(evaluate.clone())
            .with_budgets(deps.budgets.clone())
            .with_estimates(estimates.clone())
            .with_notifier(deps.notifier.clone()),
        ),
    );
    pass.set_step(
        PassPhase::ResearchOrphans,
        Arc::new(ResearchOrphans(research.clone())),
    );
    pass.set_step(
        PassPhase::PlanOrphans,
        Arc::new(PlanOrphans(planning.clone())),
    );
    pass.set_step(
        PassPhase::ReleaseStale,
        Arc::new(
            ReleaseStale::new(
                deps.tickets.clone(),
                aborts.clone(),
                deps.runs.clone(),
                starter.clone(),
            )
            .with_teams(deps.teams.clone()),
        ),
    );
    pass.set_step(
        PassPhase::StartEstimates,
        Arc::new(StartEstimates(estimates.clone())),
    );
    pass.set_step(
        PassPhase::StartReady,
        Arc::new(StartReady::new(
            candidates.clone(),
            starter.clone(),
            deps.runs.clone(),
        )),
    );
    pass.set_step(
        PassPhase::StartResearch,
        Arc::new(StartResearch(research.clone())),
    );
    pass.set_step(
        PassPhase::MergeCatchUp,
        Arc::new(MergeCatchUp::new(
            merges.clone(),
            deps.tickets.clone(),
            deps.worktree_repository.clone(),
            deps.runners.clone(),
            deps.runs.clone(),
            deps.merge_git.clone(),
        )),
    );
    pass.set_step(PassPhase::MergeAll, merge_all);
    pass.set_step(
        PassPhase::StartPlanning,
        Arc::new(StartPlanning(planning.clone())),
    );
    let decisions = Arc::new(
        ReviewDecisions::new(DecisionParts {
            pass: pass.clone(),
            tickets: deps.tickets.clone(),
            comments: deps.comments.clone(),
            worktrees: deps.worktrees,
            reviews: deps.reviews,
            runs: deps.runs.clone(),
            starter: starter.clone(),
        })
        .with_hook(Arc::new(QueueOnAccept(merges.clone()))),
    );
    let retries = Arc::new(MergeRetry::new(RetryParts {
        pass: pass.clone(),
        queue: merges.clone(),
        tickets: deps.tickets.clone(),
        comments: deps.comments.clone(),
        worktrees: deps.worktree_repository.clone(),
        runs: deps.runs.clone(),
        starter: starter.clone(),
        clock: deps.clock.clone(),
        signal: deps.signal.clone(),
    }));
    let service = Arc::new(DispatcherService::new(ControlParts {
        tickets: deps.tickets.clone(),
        research: research.clone(),
        planning: planning.clone(),
        estimates: estimates.clone(),
        config: deps.config,
        codex_cli: codex_cli.clone(),
        state,
        pass: pass.clone(),
        candidates,
        starter: starter.clone(),
        accounts: accounts.clone(),
        runs: deps.runs,
        boards: deps.boards,
        account_list: deps.accounts.clone(),
        titles: deps.titles,
        merge_jobs: deps.merge_jobs.clone(),
        worktrees: deps.worktree_repository.clone(),
        budgets: deps.budgets,
        teams: teams.clone(),
        clock: deps.clock,
        local: deps.local_time,
        interval: deps.interval,
    }));
    Dispatcher {
        service,
        pass,
        starter,
        accounts,
        pauses,
        evaluate,
        research,
        planning,
        decisions,
        merges,
        retries,
        log,
        drafts,
        estimates,
        codex_cli,
        teams,
    }
}
