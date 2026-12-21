use std::env;
use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, bail};
use nullradix_api::{API_VERSION, AllowedHosts, ApiState, Limits};
use nullradix_app::accounts::AccountService;
use nullradix_app::auth::AuthService;
use nullradix_app::autostart::{Autostart, AutostartService, NoAutostart};
use nullradix_app::backups::{RestoreRequest, spawn_schedule};
use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::budgets::{BudgetPorts, BudgetService};
use nullradix_app::claude_theme::ClaudeThemeService;
use nullradix_app::code_map::{
    CHECK_EVERY, CodeMapParts, CodeMapService, ExtractorVersions, IndexListener,
};
use nullradix_app::code_query::{CodeQueryParts, CodeQueryService};
use nullradix_app::codex_catalog::CodexCatalog;
use nullradix_app::comments::CommentService;
use nullradix_app::customizations::CustomizationService;
use nullradix_app::dependency_graph::DependencyGraphService;
use nullradix_app::dispatch::accounts::AccountPauses;
use nullradix_app::dispatch::assemble::{DispatcherDeps, assemble};
use nullradix_app::dispatch::codex_cli::CodexCli;
use nullradix_app::dispatch::control::DispatcherService;
use nullradix_app::dispatch::local_time::LocalTime;
use nullradix_app::dispatch::pass::DispatchPass;
use nullradix_app::dispatch::review_decide::ReviewDecisions;
use nullradix_app::dispatch::runs::{DispatchRuns, McpServer, RunFilesPort};
use nullradix_app::dispatch::scheduler::{PASS_INTERVAL, spawn_scheduler};
use nullradix_app::dispatch::start::TicketStarter;
use nullradix_app::dispatch::stats::DispatchStatsService;
use nullradix_app::dispatcher_config::DispatcherConfigService;
use nullradix_app::dispatcher_prompts::DispatcherPromptService;
use nullradix_app::docs::progress::SpecProgressService;
use nullradix_app::favorites::FavoriteService;
use nullradix_app::hooks::HookService;
use nullradix_app::images::ImageService;
use nullradix_app::inbox::InboxService;
use nullradix_app::known_values::KnownValueService;
use nullradix_app::login::LoginService;
use nullradix_app::memory::{
    BackupParts, MemoryBackupService, MemoryService, SyncAndPrune, USAGE_FLUSH_INTERVAL,
};
use nullradix_app::memory_sources::{
    BoardTargets, Discovery as SourceDiscovery, DiscoveryEnvironment, MemorySourceService,
    SYNC_INTERVAL, spawn_schedule as spawn_source_schedule,
};
use nullradix_app::notes::NoteService;
use nullradix_app::notification_settings::NotificationSettingsService;
use nullradix_app::notifications::browser::NoticeHub;
use nullradix_app::notifications::channel::ChannelKind;
use nullradix_app::notifications::service::{Channels, NotificationService};
use nullradix_app::notifier::Notifier;
use nullradix_app::plugin::PluginService;
use nullradix_app::projects::ProjectService;
use nullradix_app::questions::QuestionService;
use nullradix_app::repositories::RunnerService;
use nullradix_app::review::{ReviewParts, ReviewService};
use nullradix_app::runs::RunService;
use nullradix_app::secrets::service::SecretVault;
use nullradix_app::secrets::vault::SecretStoreKeys;
use nullradix_app::session_context::SessionContext;
use nullradix_app::sessions::SessionService;
use nullradix_app::snippets::SnippetService;
use nullradix_app::theme_catalog::CatalogService;
use nullradix_app::theme_fetch::ThemeAssets;
use nullradix_app::theme_preview::ThemePreviews;
use nullradix_app::themes::ThemeService;
use nullradix_app::tickets::TicketService;
use nullradix_app::usage::UsageService;
use nullradix_app::worktrees::WorktreeService;
use nullradix_app::{ChangeSignal, Clock, SystemClock, UuidV7Generator};
use nullradix_client::{Discovery, DiscoveryFile, Spool};
use nullradix_codemap::{FsCodeSource, TreeSitterParser};
use nullradix_domain::{Actor, ConfigDir, NetworkShares, Reach, Timestamp};
use nullradix_os::Paths;
use nullradix_runner::{
    CurlAssetFetcher, CurlCatalogFetcher, CurlPost, CurlTokenEndpoint, CurlUsageApi,
    DiscordChannel, LocalAccountFolders, LocalChecks, LocalClaudeLogins, LocalCliProbe,
    LocalCodexAccounts, LocalDetached, LocalLoginRenewal, LocalLoginRunner, LocalRunner,
    LocalSetup, NtfyChannel, Post, SupervisorCommand, TelegramChannel, TranscriptRoots,
};
use nullradix_store::Store;
use tokio::net::TcpListener;
use tokio::task;
use tokio_util::sync::CancellationToken;

use crate::claude_slots::{FolderSlots, default_claude_dir};
use crate::config::{Config, Profile};
use crate::database_backups::{self, AfterSwap, Prepared, Report};
use crate::desktop::{LoginEntry, ToastNotifier};
use crate::intake;
use crate::logging;
use crate::secrets::OsSecretStore;
use crate::stop_signal::{self, Stop};
use crate::themes::FolderThemes;
use crate::token;

/// Time open connections get to finish once a shutdown is requested.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(10);
/// How often the daemon checks on active runs.
const RUN_POLL: Duration = Duration::from_millis(500);
/// The code map waits this long after start, so its first store work does not slow the start.
const CODE_MAP_DELAY: Duration = Duration::from_secs(2);

/// The empty folder draft runs work in, under the data folder.
const DRAFTS_DIR: &str = "drafts";

/// Creates the daemon folders for the owner only.
pub(crate) fn private_roots(paths: &Paths) -> anyhow::Result<()> {
    let runs = paths.data.join("runs");
    let accounts = paths.data.join("accounts");
    let backups = paths.data.join(database_backups::BACKUPS_DIR);
    let restore = paths.data.join(database_backups::RESTORE_DIR);
    let drafts = paths.data.join(DRAFTS_DIR);
    for dir in [
        &paths.data,
        &paths.config,
        &paths.cache,
        &paths.logs,
        &runs,
        &accounts,
        &backups,
        &restore,
        &drafts,
    ] {
        nullradix_os::create_data_dir(dir)
            .with_context(|| format!("cannot create {}", dir.display()))?;
    }
    Ok(())
}

/// Makes the database files private to the owner.
fn private_database(path: &Path) -> io::Result<()> {
    nullradix_os::ensure_private_file(path)?;
    for suffix in ["-wal", "-shm"] {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        nullradix_os::tighten_private_file(Path::new(&name))?;
    }
    Ok(())
}

pub(crate) fn run(config: &Config) -> anyhow::Result<()> {
    private_roots(&config.paths)?;
    let _logging = logging::init(&config.paths.logs, &config.log_filter)?;
    let data = &config.paths.data;
    let _lock = lock_profile(data)?;
    let discovery = DiscoveryFile::in_dir(data);
    // whatever is left belongs to a dead daemon, we hold the lock now
    discovery.remove()?;
    let stop = stop_signal::listen()?;
    let mut held = None;
    let mut restored = None;
    let served = loop {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("nullradix")
            .build()
            .context("cannot start the async runtime")?;
        let served = runtime.block_on(async {
            let waiting = match opening(stop.asked(), restored.take()) {
                Opening::Stop(dropped) => {
                    if let Some(Swap { request, .. }) = dropped {
                        database_backups::refuse_stopped(config, request).await?;
                    }
                    return Ok(Served::Stopped);
                }
                Opening::Serve(waiting) => waiting,
            };
            let restored = match waiting {
                Some(Swap { request, safety }) => {
                    Some(database_backups::swap(config, request, safety).await)
                }
                None => None,
            };
            // a stop during the swap ends the daemon before it serves again
            match database_backups::after_swap(config, stop.asked(), restored).await? {
                AfterSwap::Serve(restored) => {
                    serve(config, &discovery, &mut held, restored, &stop).await
                }
                AfterSwap::Stop => Ok(Served::Stopped),
            }
        });
        // ends every task of this round: the next one starts on a clean slate
        runtime.shutdown_timeout(SHUTDOWN_GRACE);
        match served {
            Ok(Served::Restore(swap)) => restored = Some(swap),
            Ok(Served::Again) => {}
            other => break other,
        }
    };
    if let Err(error) = discovery.remove() {
        tracing::warn!(%error, "cannot remove the discovery file");
    }
    served?;
    tracing::info!("daemon stopped");
    Ok(())
}

/// A restore waiting for the stopped daemon to swap the database.
struct Swap {
    request: RestoreRequest,
    safety: String,
}

/// How a round begins: a stop asked meanwhile drops a waiting swap, otherwise it goes on.
enum Opening {
    Stop(Option<Swap>),
    Serve(Option<Swap>),
}

fn opening(stop_asked: bool, waiting: Option<Swap>) -> Opening {
    if stop_asked {
        Opening::Stop(waiting)
    } else {
        Opening::Serve(waiting)
    }
}

/// How a round ends after a refused restore: a stop asked meanwhile ends the daemon.
const fn after_refusal(stop_asked: bool) -> Served {
    if stop_asked {
        Served::Stopped
    } else {
        Served::Again
    }
}

/// How a round of serving ended.
enum Served {
    Stopped,
    /// A restore stopped the daemon; swap the database, then serve again.
    Restore(Swap),
    /// The restore was refused after the stop; serve again as before.
    Again,
}

/// Binds the loopback address once and announces it in the discovery file.
async fn listen(
    config: &Config,
    discovery: &DiscoveryFile,
    held: &mut Option<std::net::TcpListener>,
) -> anyhow::Result<TcpListener> {
    if !config.address.ip().is_loopback() {
        bail!(
            "refusing to listen on {}: credentials would travel unencrypted, use a loopback address",
            config.address
        );
    }
    // the same socket serves on after a restore: clients keep the address
    let listener = if let Some(socket) = held {
        TcpListener::from_std(socket.try_clone()?)?
    } else {
        let bound = TcpListener::bind(config.address)
            .await
            .with_context(|| format!("cannot listen on {}", config.address))?;
        let socket = bound.into_std()?;
        *held = Some(socket.try_clone()?);
        TcpListener::from_std(socket)?
    };
    let address = listener.local_addr()?;
    let record = Discovery {
        pid: std::process::id(),
        address,
        version: String::from(env!("CARGO_PKG_VERSION")),
        api_version: API_VERSION,
        started_at: SystemClock.now().as_millis(),
        serve_args: config.serve_args.clone(),
    };
    let writer = discovery.clone();
    task::spawn_blocking(move || writer.write(&record)).await??;
    tracing::info!(
        %address,
        profile = ?config.profile,
        data = %config.paths.data.display(),
        "daemon started"
    );
    Ok(listener)
}

#[allow(clippy::too_many_lines, reason = "wires every service of the daemon")]
async fn serve(
    config: &Config,
    discovery: &DiscoveryFile,
    held: &mut Option<std::net::TcpListener>,
    restored: Option<Report>,
    stop: &Stop,
) -> anyhow::Result<Served> {
    // the routes take a while to build; they need nothing of what the start opens
    let routes = task::spawn_blocking(nullradix_api::build_routes);
    let database = database_backups::database_path(config);
    // never past here while a swap is marked: no empty database may replace the one aside
    let settled = database_backups::before_open(config).await?;
    let unrecorded = database_backups::to_record(settled, restored);
    private_database(&database).context("cannot secure the database file")?;
    let store = Store::open(&database)
        .await
        .context("cannot open the database")?;
    let auth = Arc::new(AuthService::new(
        Arc::new(store.clone()),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
    ));
    ensure_local_token(config, &auth).await?;
    let pruned = auth.prune_expired_sessions().await?;
    tracing::debug!(pruned, "expired sessions removed");
    let listener = listen(config, discovery, held).await?;
    let signal = ChangeSignal::new();
    let shutdown = CancellationToken::new();
    let projects = Arc::new(ProjectService::new(
        Arc::new(store.clone()),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    ));
    let dispatcher_config = dispatcher_config_service(&store, &signal);
    dispatcher_config
        .sync_hash()
        .await
        .context("cannot record the dispatcher configuration")?;
    let account_services =
        start_accounts(config, &store, &signal, &shutdown, &dispatcher_config).await?;
    let roots =
        start_transcript_roots(config, &account_services.accounts, &signal, &shutdown).await?;
    let (runner, runners) = start_runners(config, &store, &signal, roots).await?;
    let telegram = Arc::new(TelegramChannel::new(Arc::new(CurlPost::new())));
    let notification_settings = Arc::new(
        NotificationSettingsService::new(
            Arc::new(store.clone()),
            account_services.vault.clone(),
            Arc::new(SystemClock),
            signal.clone(),
        )
        .with_telegram_chats(telegram.clone()),
    );
    let notice_hub = Arc::new(NoticeHub::new());
    let notifications = start_notifier(
        config,
        &notification_settings,
        &account_services.vault,
        &notice_hub,
        telegram,
    )
    .await;
    let notice_worker = notifications.start();
    let board = start_board(&store, &runners, &signal, &notifications).await?;
    let memory = memory_service(&store, &signal);
    let (code_map_service, mut code_map) =
        start_code_map(config, &store, &runners, &memory, &signal, &shutdown);
    let (runs, dispatch_runs) = start_runs(
        &store,
        runner.clone(),
        &dispatcher_config,
        &account_services.accounts,
        &signal,
        config,
    )
    .await?;
    let (themes, catalog, customizations, snippets) = start_extensions(config, &store, &signal);
    start_plugin_refresh(
        config,
        &account_services.accounts,
        &customizations,
        &dispatcher_config,
    )
    .await;
    let theme_assets = start_theme_assets(config, &themes);
    let theme_previews = start_theme_previews(config, &catalog).await;
    let claude_theme = start_claude_theme(config, &store, &themes, &signal);
    if let Err(error) = claude_theme.reconcile().await {
        tracing::warn!(%error, "cannot sync the Claude theme");
    }
    let autostart = start_autostart(config);
    autostart.refresh().await;
    let plugin = Arc::new(PluginService::new(
        Arc::new(crate::plugin_install::DaemonPlugin::new(
            config,
            account_services.accounts.clone(),
            customizations.clone(),
            dispatcher_config.clone(),
        )),
        Arc::new(store.clone()),
        Arc::new(SystemClock),
        signal.clone(),
    ));
    let (favorites, sessions) = start_sessions(&store, &runners, &signal, &notifications);
    let code_query = Arc::new(CodeQueryService::new(CodeQueryParts {
        indexes: Arc::new(store.clone()),
        views: Arc::new(store.clone()),
        requests: code_map_service,
        projects: projects.clone(),
        boards: board.boards.clone(),
        runners: runners.clone(),
        runs: runs.clone(),
        sessions: sessions.clone(),
    }));
    let session_context = Arc::new(session_context(memory.clone(), board.boards.clone()));
    let hooks = start_hooks(
        config,
        &store,
        HookParts {
            sessions: &sessions,
            hints: &code_query,
            context: session_context,
        },
        &shutdown,
    );
    let memory_sources = memory_source_service(&store, &memory, &signal, &board, &runners);
    let dispatcher_prompts =
        dispatcher_prompt_service(&dispatcher_config, &board, &memory, &dispatch_runs);
    let budgets = Arc::new(BudgetService::new(
        BudgetPorts {
            repository: Arc::new(store.clone()),
            spend: Arc::new(store.clone()),
            projects: Arc::new(store.clone()),
            accounts: Arc::new(store.clone()),
            local: Arc::new(OsLocalTime),
        },
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    ));
    let team_catalog = Arc::new(nullradix_app::teams::TeamCatalog::new(
        Arc::new(store.clone()),
        Arc::new(store.clone()),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    ));
    let (dispatcher, account_pauses, deciding, dispatching) = start_dispatcher(
        &store,
        &signal,
        &shutdown,
        DispatcherParts {
            config: dispatcher_config.clone(),
            accounts: account_services.accounts.clone(),
            usage: account_services.usage.clone(),
            runners: runners.clone(),
            runs: runs.clone(),
            dispatch: dispatch_runs.clone(),
            prompts: dispatcher_prompts.clone(),
            team_templates: team_catalog.clone(),
            board: &board,
            budgets: budgets.clone(),
            notifier: notifications.clone(),
            plugin: config.profile.plugin_id(),
            drafts_dir: config.paths.data.join(DRAFTS_DIR),
            shares: network_shares(config),
        },
    );
    let backups = database_backups::service(config, &store, runs.clone(), &signal);
    if let Some(restore) = &unrecorded
        && let Err(error) = backups.record_restore(restore).await
    {
        tracing::warn!(%error, "cannot record the outcome of the restore");
    }
    let schedule = spawn_schedule(backups.clone(), shutdown.clone());
    let source_schedule = spawn_source_schedule(
        Arc::new(SyncAndPrune::new(memory_sources.clone(), memory.clone())),
        shutdown.clone(),
        SYNC_INTERVAL,
    );
    let usage_flush = memory.spawn_usage_flush(shutdown.clone(), USAGE_FLUSH_INTERVAL);
    let memory_backup = Arc::new(MemoryBackupService::new(BackupParts {
        memory: memory.clone(),
        sources: Arc::new(store.clone()),
        folder: Arc::new(nullradix_runner::LocalMemoryBackup),
        store: Arc::new(store.clone()),
        feed: Arc::new(store.clone()),
        clock: Arc::new(SystemClock),
        signal: signal.clone(),
        data_dir: config.paths.data.to_string_lossy().into_owned(),
        host: backup_host(),
        ids: backup_ids(),
    }));
    let backup_schedule = memory_backup.spawn(shutdown.clone());
    let memory_usage = memory.clone();
    let docs = Arc::new(nullradix_app::docs::DocsService::new(
        board.boards.clone(),
        runners.clone(),
        Arc::new(store.clone()),
        Arc::new(store.clone()),
        Arc::new(SystemClock),
        signal.clone(),
    ));
    let doc_comments = Arc::new(nullradix_app::docs::DocCommentService::new(
        docs.clone(),
        Arc::new(UuidV7Generator),
    ));
    let doc_revisions = Arc::new(nullradix_app::docs::DocRevisions::new(
        docs.clone(),
        deciding.drafts.answers(),
        runs.clone(),
    ));
    let question_drafts = Arc::new(nullradix_app::docs::QuestionDrafts::new(
        docs.clone(),
        deciding.drafts.answers(),
        runs.clone(),
    ));
    let limits = Limits::default();
    let state = ApiState {
        auth,
        projects,
        accounts: account_services.accounts,
        dispatcher_config: dispatcher_config.clone(),
        dispatcher_prompts,
        dispatcher: dispatcher.clone(),
        dispatch_stats: Arc::new(DispatchStatsService::new(
            Arc::new(store.clone()),
            dispatcher_config.clone(),
            Arc::new(store.clone()),
            Arc::new(SystemClock),
            Arc::new(OsLocalTime),
        )),
        costs: Arc::new(nullradix_app::costs::CostsService::new(
            Arc::new(store.clone()),
            Arc::new(store.clone()),
            Arc::new(store.clone()),
            Arc::new(store.clone()),
            Arc::new(SystemClock),
            Arc::new(OsLocalTime),
        )),
        budgets,
        dispatcher_log: deciding.log,
        suggestions: Arc::new(
            nullradix_app::dispatch::suggestions::SuggestionService::new(
                Arc::new(store.clone()),
                dispatcher_config.clone(),
                Arc::new(SystemClock),
                signal.clone(),
            ),
        ),
        account_pauses,
        usage: account_services.usage,
        logins: account_services.logins.clone(),
        docs,
        doc_comments,
        doc_revisions,
        question_drafts,
        boards: board.boards,
        tickets: board.tickets,
        dependency_graph: Arc::new(DependencyGraphService::new(Arc::new(store.clone()))),
        spec_progress: Arc::new(SpecProgressService::new(Arc::new(store.clone()))),
        comments: board.comments,
        team_channel: Arc::new(nullradix_app::teams::TeamChannel::new(
            Arc::new(store.clone()),
            Arc::new(store.clone()),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        )),
        questions: board.questions,
        worktrees: board.worktrees,
        reviews: board.reviews,
        decisions: deciding.decisions,
        merges: deciding.merges,
        retries: deciding.retries,
        drafts: deciding.drafts,
        notes: board.notes,
        known_values: Arc::new(
            KnownValueService::new(
                Arc::new(store.clone()),
                Arc::new(store.clone()),
                Arc::new(store.clone()),
                Arc::new(store.clone()),
            )
            .with_codex_catalog(Arc::new(CodexCatalog::new(
                Arc::new(store.clone()),
                Arc::new(codex_accounts(config)),
                Arc::new(SystemClock),
            ))),
        ),
        inbox: board.inbox,
        runners,
        person: board.person,
        runs: runs.clone(),
        dispatch_runs,
        hooks,
        sessions,
        favorites,
        themes,
        theme_assets,
        theme_previews,
        images: start_images(config, &store),
        catalog,
        claude_theme,
        interface_settings: Arc::new(
            nullradix_app::interface_settings::InterfaceSettingsService::new(
                Arc::new(store.clone()),
                Arc::new(SystemClock),
                signal.clone(),
            ),
        ),
        notification_settings,
        notifications,
        notice_hub,
        autostart,
        plugin,
        customizations,
        snippets,
        ticket_templates: Arc::new(nullradix_app::ticket_templates::TicketTemplateService::new(
            Arc::new(store.clone()),
            Arc::new(store.clone()),
            Arc::new(SystemClock),
            signal.clone(),
        )),
        team_templates: team_catalog.clone(),
        backups: backups.clone(),
        memory: memory.clone(),
        memory_sources,
        memory_backup,
        code_query,
        search: Arc::new(nullradix_app::search::SearchService::new(
            Arc::new(store.clone()),
            Arc::new(store.clone()),
            Arc::new(store.clone()),
            runner,
            Arc::new(SystemClock),
        )),
        changes: Arc::new(store.clone()),
        signal,
        shutdown: shutdown.clone(),
        allowed_hosts: AllowedHosts::loopback_and(config.allowed_hosts.iter().cloned()),
        limits: limits.clone(),
        secure_cookies: false,
        web_dir: config.web_dir.clone(),
    };
    let (trigger, stopping, asked) = (shutdown.clone(), backups.clone(), stop.clone());
    tokio::spawn(async move {
        stop_signal::stop_round(asked, &stopping, &trigger).await;
    });
    let routes = routes.await.context("cannot build the routes")?;
    let http = nullradix_api::serve(
        listener,
        nullradix_api::with_layers(routes, state),
        &limits,
        shutdown.clone().cancelled_owned(),
    );
    let served = tokio::select! {
        result = http => result.context("the HTTP server failed"),
        () = async {
            shutdown.cancelled().await;
            tokio::time::sleep(SHUTDOWN_GRACE).await;
        } => {
            tracing::warn!("open connections did not close in time");
            Ok(())
        }
    };
    dispatching.stop().await;
    // it must not touch the store once the store closes
    notice_worker.abort();
    let _ = notice_worker.await;
    if tokio::time::timeout(SHUTDOWN_GRACE, &mut code_map)
        .await
        .is_err()
    {
        // it must not touch the store once the store closes
        code_map.abort();
        tracing::warn!("the code map did not stop in time");
    }
    if schedule.await.is_err() {
        tracing::warn!("the backup schedule ended badly");
    }
    if source_schedule.await.is_err() {
        tracing::warn!("the memory source schedule ended badly");
    }
    if backup_schedule.await.is_err() {
        tracing::warn!("the memory backup ended badly");
    }
    // writes the counted use once more, so it must end before the store closes
    if usage_flush.await.is_err() {
        tracing::warn!("the memory usage writer ended badly");
    }
    // the last counts came in while the server drained and the dispatcher stopped
    if let Err(error) = memory_usage.flush_usage().await {
        tracing::warn!(%error, "cannot write the last memory use");
    }
    // the store is still open: a restore a stop dropped is recorded before the round ends
    let waiting = match backups.take_restore().await {
        Ok(waiting) => waiting,
        Err(error) => {
            tracing::warn!(%error, "cannot record the restore the stop dropped");
            None
        }
    };
    let next = match waiting {
        None => Served::Stopped,
        Some(request) => {
            let stopping = || stop.asked();
            match database_backups::prepare(&backups, runs.as_ref(), &store, request, &stopping)
                .await
            {
                Prepared::Swap { request, safety } => Served::Restore(Swap { request, safety }),
                Prepared::Refused(refusal) => {
                    tracing::warn!(detail = %refusal.detail, "restore refused");
                    if let Err(error) = backups.record_restore(&refusal).await {
                        tracing::warn!(%error, "cannot record the refused restore");
                    }
                    after_refusal(stop.asked())
                }
            }
        }
    };
    account_services.logins.close();
    store.close().await;
    served?;
    Ok(next)
}

/// Maps the code of every repository checked out here, in the background until shutdown.
fn start_code_map(
    config: &Config,
    store: &Store,
    runners: &RunnerService,
    memory: &Arc<MemoryService>,
    signal: &ChangeSignal,
    shutdown: &CancellationToken,
) -> (Arc<CodeMapService>, task::JoinHandle<()>) {
    // entries linked to code that moved become due for review after each run
    let listener: Arc<dyn IndexListener> = memory.clone();
    let service = Arc::new(
        CodeMapService::new(CodeMapParts {
            indexes: Arc::new(store.clone()),
            checkouts: Arc::new(store.clone()),
            source: Arc::new(FsCodeSource::default().with_shares(network_shares(config))),
            parser: Arc::new(TreeSitterParser::default()),
            clock: Arc::new(SystemClock),
            local: runners.local().id(),
            shutdown: shutdown.clone(),
            check_every: CHECK_EVERY,
            extractors: ExtractorVersions::default(),
        })
        .with_listener(listener),
    );
    let (feed, signal, stop) = (store.clone(), signal.clone(), shutdown.clone());
    let worker = Arc::clone(&service);
    let handle = tokio::spawn(async move {
        tokio::select! {
            () = stop.cancelled() => return,
            () = tokio::time::sleep(CODE_MAP_DELAY) => {}
        }
        worker.run_worker(&feed, &signal).await;
    });
    (service, handle)
}

/// Local time as the machine tells it, per moment because daylight saving moves it.
struct OsLocalTime;

/// The failure to read the offset is reported once per process.
static OFFSET_WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[async_trait::async_trait]
impl LocalTime for OsLocalTime {
    async fn offset_minutes(&self, at: Timestamp) -> i32 {
        self.offsets(&[at]).await.first().copied().unwrap_or(0)
    }

    async fn offsets(&self, moments: &[Timestamp]) -> Vec<i32> {
        let millis: Vec<i64> = moments.iter().map(|moment| moment.as_millis()).collect();
        let found = task::spawn_blocking(move || {
            let zone = nullradix_os::LocalZone::system()?;
            Some(
                millis
                    .iter()
                    .map(|at| zone.offset_minutes(*at))
                    .collect::<Vec<_>>(),
            )
        })
        .await
        .ok()
        .flatten();
        let Some(found) = found else {
            if !OFFSET_WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                tracing::warn!("cannot read the local time zone, local times are shown in UTC");
            }
            return vec![0; moments.len()];
        };
        found
            .into_iter()
            .map(|offset| offset.unwrap_or(0))
            .collect()
    }
}

/// What the dispatcher needs from the other services.
struct DispatcherParts<'a> {
    config: Arc<DispatcherConfigService>,
    accounts: Arc<AccountService>,
    usage: Arc<UsageService>,
    runners: Arc<RunnerService>,
    runs: Arc<RunService>,
    dispatch: Arc<DispatchRuns>,
    prompts: Arc<DispatcherPromptService>,
    team_templates: Arc<nullradix_app::teams::TeamCatalog>,
    board: &'a BoardServices,
    budgets: Arc<BudgetService>,
    notifier: Arc<dyn Notifier>,
    plugin: String,
    drafts_dir: PathBuf,
    shares: NetworkShares,
}

/// What runs for the dispatcher and must end before the store closes.
struct Dispatching {
    scheduler: task::JoinHandle<()>,
    pass: Arc<DispatchPass>,
    starter: Arc<TicketStarter>,
    teams: Arc<nullradix_app::teams::TeamService>,
}

impl Dispatching {
    /// Waits for the passes under way, then stops the setups and waits for them.
    async fn stop(self) {
        if tokio::time::timeout(SHUTDOWN_GRACE, self.scheduler)
            .await
            .is_err()
        {
            tracing::warn!("the dispatcher pass did not end in time");
        }
        // a pass outliving its caller may still start setups
        if tokio::time::timeout(SHUTDOWN_GRACE, self.pass.settle())
            .await
            .is_err()
        {
            tracing::warn!("a dispatcher pass did not end in time");
        }
        self.starter.shutdown(SHUTDOWN_GRACE).await;
        self.teams.shutdown(SHUTDOWN_GRACE).await;
    }
}

/// What decides over reviews and merges for the API.
struct Deciding {
    decisions: Arc<ReviewDecisions>,
    merges: Arc<nullradix_app::dispatch::merge_jobs::MergeQueue>,
    retries: Arc<nullradix_app::dispatch::merge_retry::MergeRetry>,
    log: Arc<nullradix_app::dispatch::log::DispatchLog>,
    drafts: Arc<nullradix_app::dispatch::drafts::TicketDrafts>,
}

/// The dispatcher and its beat: a pass every minute until the daemon stops.
fn start_dispatcher(
    store: &Store,
    signal: &ChangeSignal,
    shutdown: &CancellationToken,
    parts: DispatcherParts<'_>,
) -> (
    Arc<DispatcherService>,
    Arc<AccountPauses>,
    Deciding,
    Dispatching,
) {
    let dispatcher = assemble(DispatcherDeps {
        config: parts.config,
        states: Arc::new(store.clone()),
        log: Arc::new(store.clone()),
        accounts: parts.accounts,
        limits: parts.usage,
        pauses: Arc::new(store.clone()),
        samples: Arc::new(store.clone()),
        setup: Arc::new(LocalSetup::default().with_network_shares(parts.shares.clone())),
        checks: Arc::new(LocalChecks::default().with_network_shares(parts.shares.clone())),
        detached: Arc::new(
            LocalDetached::new(Some(parts.plugin.clone()))
                .with_network_shares(parts.shares.clone()),
        ),
        tracking: Arc::new(store.clone()),
        questions: parts.board.questions.clone(),
        actors: Arc::new(store.clone()),
        boards: Arc::new(store.clone()),
        runners: parts.runners,
        runs: parts.runs,
        dispatch: parts.dispatch,
        prompts: parts.prompts,
        tickets: parts.board.tickets.clone(),
        comments: parts.board.comments.clone(),
        worktrees: parts.board.worktrees.clone(),
        worktree_repository: Arc::new(store.clone()),
        merge_jobs: Arc::new(store.clone()),
        titles: Arc::new(store.clone()),
        merge_git: Arc::new(
            nullradix_runner::LocalMergeGit::new(Some(parts.plugin))
                .with_network_shares(parts.shares.clone()),
        ),
        reviews: parts.board.reviews.clone(),
        budgets: parts.budgets,
        clock: Arc::new(SystemClock),
        ids: Arc::new(UuidV7Generator),
        signal: signal.clone(),
        local_time: Arc::new(OsLocalTime),
        notifier: parts.notifier,
        interval: Some(PASS_INTERVAL),
        projects: Arc::new(store.clone()),
        estimates: Arc::new(store.clone()),
        drafts_dir: parts.drafts_dir,
        cli_probe: Arc::new(LocalCliProbe::new()),
        teams: Arc::new(store.clone()),
        team_channel: Arc::new(nullradix_app::teams::TeamChannel::new(
            Arc::new(store.clone()),
            Arc::new(store.clone()),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        )),
        team_templates: parts.team_templates,
        team_policy: nullradix_app::teams::TeamStartPolicy { automatic: true },
    });
    spawn_codex_check(dispatcher.codex_cli.clone(), shutdown.clone());
    let scheduler = spawn_scheduler(
        dispatcher.pass.clone(),
        PASS_INTERVAL,
        shutdown.clone().cancelled_owned(),
    );
    let dispatching = Dispatching {
        scheduler,
        pass: dispatcher.pass,
        starter: dispatcher.starter,
        teams: dispatcher.teams,
    };
    (
        dispatcher.service,
        dispatcher.pauses,
        Deciding {
            decisions: dispatcher.decisions,
            merges: dispatcher.merges,
            retries: dispatcher.retries,
            log: dispatcher.log,
            drafts: dispatcher.drafts,
        },
        dispatching,
    )
}

fn dispatcher_config_service(store: &Store, signal: &ChangeSignal) -> Arc<DispatcherConfigService> {
    Arc::new(DispatcherConfigService::new(
        Arc::new(store.clone()),
        Arc::new(store.clone()),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    ))
}

/// The memory of session starts; debug builds let the tests lengthen its wait.
fn session_context(memory: Arc<MemoryService>, boards: Arc<BoardService>) -> SessionContext {
    let context = SessionContext::new(memory, boards);
    if !cfg!(debug_assertions) {
        return context;
    }
    match std::env::var("NULLRADIX_SESSION_CONTEXT_WAIT_MS")
        .ok()
        .and_then(|millis| millis.parse::<u64>().ok())
    {
        Some(millis) => context.with_wait(Duration::from_millis(millis)),
        None => context,
    }
}

fn memory_service(store: &Store, signal: &ChangeSignal) -> Arc<MemoryService> {
    Arc::new(
        MemoryService::new(
        Arc::new(store.clone()),
        Arc::new(store.clone()),
        Arc::new(store.clone()),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    )
    // the journal days are the person's own days
    .with_local_time(Arc::new(OsLocalTime)),
    )
}

fn memory_source_service(
    store: &Store,
    memory: &Arc<MemoryService>,
    signal: &ChangeSignal,
    board: &BoardServices,
    runners: &Arc<RunnerService>,
) -> Arc<MemorySourceService> {
    let discovery = SourceDiscovery::new(
        Arc::new(store.clone()),
        Arc::new(store.clone()),
        Arc::new(BoardTargets {
            boards: board.boards.clone(),
            runners: runners.clone(),
        }),
        discovery_environment(),
    );
    Arc::new(
        MemorySourceService::new(
            Arc::new(store.clone()),
            Arc::new(store.clone()),
            Arc::new(store.clone()),
            memory.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        )
        .with_discovery(discovery),
    )
}

/// Where Claude Code keeps its files, read the way Claude Code reads them.
fn discovery_environment() -> DiscoveryEnvironment {
    let text = |path: std::path::PathBuf| path.to_string_lossy().into_owned();
    // the variable replaces the system folders, so a test keeps its repositories out of it
    let temp_dirs = match std::env::var_os("NULLRADIX_MEMORY_TEMP_DIRS") {
        Some(list) => std::env::split_paths(&list).map(text).collect(),
        None => vec![text(std::env::temp_dir())],
    };
    DiscoveryEnvironment {
        config_dir: nullradix_os::claude_config_dir().map(text),
        home: nullradix_os::user_home().map(text),
        temp_dirs,
    }
}

fn dispatcher_prompt_service(
    config: &Arc<DispatcherConfigService>,
    board: &BoardServices,
    memory: &Arc<MemoryService>,
    dispatch: &DispatchRuns,
) -> Arc<DispatcherPromptService> {
    Arc::new(DispatcherPromptService::new(
        config.clone(),
        board.tickets.clone(),
        board.questions.clone(),
        memory.clone(),
        dispatch.files(),
    ))
}

/// Accounts with their secrets, usage limits and logins.
struct AccountServices {
    accounts: Arc<AccountService>,
    vault: Arc<SecretVault>,
    usage: Arc<UsageService>,
    logins: Arc<LoginService>,
}

async fn start_accounts(
    config: &Config,
    store: &Store,
    signal: &ChangeSignal,
    shutdown: &CancellationToken,
    dispatcher_config: &Arc<DispatcherConfigService>,
) -> anyhow::Result<AccountServices> {
    let secret_store = Arc::new(OsSecretStore::open(config).await?);
    let vault = Arc::new(SecretVault::new(
        Arc::new(store.clone()),
        Arc::new(SecretStoreKeys::new(secret_store.clone())),
        Arc::new(SystemClock),
    ));
    spawn_secret_check(vault.clone(), shutdown.clone());
    let accounts = Arc::new(
        AccountService::new(
            Arc::new(store.clone()),
            vault.clone(),
            Arc::new(account_folders(config)),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        )
        .with_token_cleanup(secret_store),
    );
    let files = Arc::new(claude_logins(config));
    let renewal = LocalLoginRenewal::new(
        files.clone(),
        Arc::new(CurlTokenEndpoint::anthropic()),
        Arc::new(SystemClock),
    );
    let codex = Arc::new(codex_accounts(config));
    let usage = Arc::new(
        UsageService::new(
            files.clone(),
            Arc::new(CurlUsageApi::anthropic()),
            Arc::new(SystemClock),
        )
        .with_renewal(Arc::new(renewal))
        .with_codex(codex.clone()),
    );
    let logins = Arc::new(
        LoginService::new(
            Arc::new(login_runner(config)),
            accounts.clone(),
            files,
            Arc::new(SystemClock),
        )
        .with_codex(codex)
        .with_commands(dispatcher_config.clone()),
    );
    Ok(AccountServices {
        accounts,
        vault,
        usage,
        logins,
    })
}

/// Looks at the vault once after the start, so health can report it without reading anything.
fn spawn_secret_check(vault: Arc<SecretVault>, shutdown: CancellationToken) {
    tokio::spawn(async move {
        tokio::select! {
            () = shutdown.cancelled() => {}
            status = vault.status() => tracing::debug!(?status, "the secret vault was checked"),
        }
    });
}

/// Checks the Codex CLI once after the start, so health can report it.
fn spawn_codex_check(codex: Arc<CodexCli>, shutdown: CancellationToken) {
    tokio::spawn(async move {
        tokio::select! {
            () = shutdown.cancelled() => {}
            state = codex.state() => tracing::debug!(?state, "the Codex CLI was checked"),
        }
    });
}

/// The login runner; a home override gives it the home and default folder the usage reading uses.
fn login_runner(config: &Config) -> LocalLoginRunner {
    if config.isolated {
        LocalLoginRunner::claude()
            .with_home(Some(config.paths.data.clone()))
            .with_default_folder(Some(config.paths.data.join(".claude")))
            .with_network_shares(network_shares(config))
    } else {
        LocalLoginRunner::claude().with_network_shares(network_shares(config))
    }
}

/// Hosts allowed for network paths of repositories, run folders and account folders.
fn network_shares(config: &Config) -> NetworkShares {
    NetworkShares::new(&config.network_shares)
}

/// New accounts get folders in the data folder; a home override also moves `~` there.
fn account_folders(config: &Config) -> LocalAccountFolders {
    let folders = LocalAccountFolders::new(config.paths.data.join("accounts"))
        .with_network_shares(network_shares(config));
    if config.isolated {
        folders.with_home(Some(config.paths.data.clone()))
    } else {
        folders
    }
}

/// Claude's login files: the real ones, or none of them when a home override isolates the run.
fn claude_logins(config: &Config) -> LocalClaudeLogins {
    let logins = if config.isolated {
        LocalClaudeLogins::new(Some(config.paths.data.clone()), None)
    } else {
        LocalClaudeLogins::from_environment()
    };
    logins.with_network_shares(network_shares(config))
}

/// Codex's login and session files: the real ones, or none when a home override isolates the run.
fn codex_accounts(config: &Config) -> LocalCodexAccounts {
    let accounts = if config.isolated {
        LocalCodexAccounts::new(Some(config.paths.data.clone()))
    } else {
        LocalCodexAccounts::from_environment()
    };
    accounts.with_network_shares(network_shares(config))
}

/// Favorites and session details, both read from what the runners found.
fn start_sessions(
    store: &Store,
    runners: &Arc<RunnerService>,
    signal: &ChangeSignal,
    notifications: &Arc<NotificationService>,
) -> (Arc<FavoriteService>, Arc<SessionService>) {
    let favorites = Arc::new(FavoriteService::new(
        Arc::new(store.clone()),
        runners.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    ));
    let sessions = Arc::new(
        SessionService::new(
            Arc::new(store.clone()),
            runners.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        )
        .with_notices(notifications.clone()),
    );
    (favorites, sessions)
}

/// Where the proxy keeps what it loaded for themes; only copies, in the cache folder.
fn theme_asset_cache(config: &Config) -> std::path::PathBuf {
    config.paths.cache.join("theme-assets")
}

/// The asset proxy: public https only, whatever the setting for local catalogs says.
fn start_theme_assets(config: &Config, themes: &Arc<ThemeService>) -> Arc<ThemeAssets> {
    Arc::new(ThemeAssets::new(
        themes.clone(),
        Arc::new(CurlAssetFetcher::new()),
        Arc::new(crate::theme_assets::ZipFiles),
        Arc::new(crate::theme_assets::FolderAssets::new(theme_asset_cache(
            config,
        ))),
    ))
}

/// Pasted images; the ones no text names any more go in the background after the start.
fn start_images(config: &Config, store: &Store) -> Arc<ImageService> {
    let images = Arc::new(ImageService::new(
        Arc::new(crate::image_files::FolderImages::new(
            config.paths.data.join("images"),
        )),
        Arc::new(store.clone()),
    ));
    let sweeping = images.clone();
    tokio::spawn(async move {
        match sweeping.sweep().await {
            Ok(0) => {}
            Ok(removed) => tracing::info!(removed, "removed pasted images no text names"),
            Err(error) => tracing::warn!(%error, "cannot remove unused pasted images"),
        }
    });
    images
}

/// Previews are only a copy and live in the cache folder.
fn theme_preview_cache(config: &Config) -> std::path::PathBuf {
    config.paths.cache.join("theme-previews")
}

/// The preview proxy has the same reach as the catalog.
async fn start_theme_previews(
    config: &Config,
    catalog: &Arc<CatalogService>,
) -> Arc<ThemePreviews> {
    let folder = crate::theme_assets::FolderPreviews::new(theme_preview_cache(config));
    // A stop in the middle of a removal leaves a folder of a missing source.
    match catalog.sources().await {
        Ok(list) => {
            let ids: Vec<_> = list
                .sources
                .iter()
                .map(|source| source.id().clone())
                .collect();
            if let Err(error) = folder.prune(&ids).await {
                tracing::warn!(%error, "cannot remove the previews of removed sources");
            }
        }
        Err(error) => tracing::warn!(%error, "cannot list the sources to prune their previews"),
    }
    Arc::new(ThemePreviews::new(
        catalog.clone(),
        Arc::new(CurlCatalogFetcher::new(catalog_reach(config))),
        Arc::new(folder),
    ))
}

fn catalog_reach(config: &Config) -> Reach {
    if config.theme_catalog_local {
        Reach::Anywhere
    } else {
        Reach::Public
    }
}

/// Themes from the data folder and the customizations in the database.
fn start_extensions(
    config: &Config,
    store: &Store,
    signal: &ChangeSignal,
) -> (
    Arc<ThemeService>,
    Arc<CatalogService>,
    Arc<CustomizationService>,
    Arc<SnippetService>,
) {
    let themes = Arc::new(ThemeService::new(
        Arc::new(store.clone()),
        Arc::new(FolderThemes::new(config.paths.themes()).with_cache(theme_asset_cache(config))),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    ));
    let reach = catalog_reach(config);
    let mut catalog = CatalogService::new(
        Arc::new(store.clone()),
        Arc::new(CurlCatalogFetcher::new(reach)),
        themes.clone(),
        Arc::new(SystemClock),
        signal.clone(),
        reach,
    );
    if !config.no_default_theme_catalog {
        catalog = catalog.with_default_source();
    }
    let catalog = Arc::new(catalog);
    let customizations = Arc::new(CustomizationService::new(
        Arc::new(store.clone()),
        Arc::new(crate::plugin::ShippedStandards),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    ));
    let snippets = Arc::new(SnippetService::new(
        Arc::new(store.clone()),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    ));
    (themes, catalog, customizations, snippets)
}

/// What the plugin refresh needs; none when a list cannot be read.
async fn plugin_refresh_inputs(
    accounts: &AccountService,
    customizations: &CustomizationService,
    dispatcher: &DispatcherConfigService,
) -> Option<crate::refresh::Inputs> {
    match crate::refresh::Inputs::read(accounts, customizations, dispatcher).await {
        Ok(inputs) => Some(inputs),
        Err(error) => {
            tracing::warn!(%error, "cannot read what the plugin refresh needs");
            None
        }
    }
}

/// Brings the plugin we installed up to this program, in the background.
async fn start_plugin_refresh(
    config: &Config,
    accounts: &AccountService,
    customizations: &CustomizationService,
    dispatcher: &DispatcherConfigService,
) {
    if let Some(inputs) = plugin_refresh_inputs(accounts, customizations, dispatcher).await {
        crate::refresh::start(config, inputs);
    }
}

/// Notices through the settings; a home override has no desktop toast, remote channels stay opt-in.
async fn start_notifier(
    config: &Config,
    settings: &Arc<NotificationSettingsService>,
    vault: &Arc<SecretVault>,
    hub: &Arc<NoticeHub>,
    telegram: Arc<TelegramChannel>,
) -> Arc<NotificationService> {
    let mut channels = Channels::new();
    channels.insert(ChannelKind::Browser, hub.clone());
    if !config.isolated {
        let toasts = ToastNotifier::new(config.profile, config.paths.data.clone()).await;
        channels.insert(ChannelKind::Desktop, Arc::new(toasts));
    }
    let post: Arc<dyn Post> = Arc::new(CurlPost::new());
    channels.insert(ChannelKind::Ntfy, Arc::new(NtfyChannel::new(post.clone())));
    channels.insert(ChannelKind::Discord, Arc::new(DiscordChannel::new(post)));
    channels.insert(ChannelKind::Telegram, telegram);
    Arc::new(NotificationService::new(
        settings.clone(),
        vault.clone(),
        channels,
        Arc::new(SystemClock),
        Arc::new(OsLocalTime),
    ))
}

/// The login entry of the real user; an isolated daemon must never touch it.
fn start_autostart(config: &Config) -> Arc<AutostartService> {
    let port: Arc<dyn Autostart> = match LoginEntry::new(config.profile) {
        Some(entry) if !config.isolated => Arc::new(entry),
        _ => Arc::new(NoAutostart),
    };
    Arc::new(AutostartService::new(port))
}

/// The Claude part of themes goes into the default Claude folder and every account's folder.
fn start_claude_theme(
    config: &Config,
    store: &Store,
    themes: &Arc<ThemeService>,
    signal: &ChangeSignal,
) -> Arc<ClaudeThemeService> {
    let home = config.isolated.then_some(config.paths.data.as_path());
    Arc::new(ClaudeThemeService::new(
        Arc::new(store.clone()),
        themes.clone(),
        Arc::new(store.clone()),
        Arc::new(
            FolderSlots::new(config.paths.themes(), default_claude_dir(home))
                .with_network_shares(network_shares(config)),
        ),
        Arc::new(SystemClock),
        signal.clone(),
    ))
}

struct BoardServices {
    boards: Arc<BoardService>,
    tickets: Arc<TicketService>,
    comments: Arc<CommentService>,
    questions: Arc<QuestionService>,
    worktrees: Arc<WorktreeService>,
    reviews: Arc<ReviewService>,
    notes: Arc<NoteService>,
    inbox: Arc<InboxService>,
    /// The person every token and browser session acts for.
    person: Arc<Actor>,
}

async fn start_board(
    store: &Store,
    runners: &Arc<RunnerService>,
    signal: &ChangeSignal,
    notifications: &Arc<NotificationService>,
) -> anyhow::Result<BoardServices> {
    let person = local_person(store, &person_name(), &UuidV7Generator, &SystemClock)
        .await
        .context("cannot record the local person; NULLRADIX_PERSON takes up to 100 characters")?;
    tracing::debug!(person = %person.id(), "acting person");
    let boards = Arc::new(BoardService::new(
        Arc::new(store.clone()),
        Arc::new(store.clone()),
        Arc::new(store.clone()),
        Arc::clone(runners),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    ));
    let tickets = Arc::new(TicketService::new(
        Arc::new(store.clone()),
        Arc::new(store.clone()),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    ));
    let comments = Arc::new(CommentService::new(
        Arc::new(store.clone()),
        Arc::new(store.clone()),
        Arc::new(store.clone()),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    ));
    let questions = Arc::new(
        QuestionService::new(
            Arc::new(store.clone()),
            Arc::new(store.clone()),
            Arc::new(store.clone()),
            Arc::new(store.clone()),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        )
        .with_notifier(notifications.clone()),
    );
    let worktrees = Arc::new(WorktreeService::new(
        Arc::clone(&tickets),
        Arc::new(store.clone()),
        Arc::new(store.clone()),
        Arc::clone(runners),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    ));
    let reviews = Arc::new(ReviewService::new(ReviewParts {
        tickets: Arc::clone(&tickets),
        worktrees: Arc::new(store.clone()),
        runners: Arc::clone(runners),
        reviews: Arc::new(store.clone()),
        merge_jobs: Arc::new(store.clone()),
        clock: Arc::new(SystemClock),
        ids: Arc::new(UuidV7Generator),
        signal: signal.clone(),
    }));
    let notes = Arc::new(NoteService::new(
        Arc::new(store.clone()),
        Arc::clone(&tickets),
        Arc::new(store.clone()),
        Arc::new(store.clone()),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    ));
    Ok(BoardServices {
        boards,
        tickets,
        comments,
        questions,
        worktrees,
        reviews,
        notes,
        inbox: Arc::new(InboxService::new(
            Arc::new(store.clone()),
            Arc::new(SystemClock),
            signal.clone(),
        )),
        person: Arc::new(person),
    })
}

/// `NULLRADIX_PERSON`, else the account name of the operating system.
fn person_name() -> String {
    ["NULLRADIX_PERSON", "USERNAME", "USER"]
        .iter()
        .find_map(|name| env::var(name).ok().filter(|value| !value.trim().is_empty()))
        .unwrap_or_else(|| String::from("owner"))
}
/// Sets the config folders whose transcripts may be read: Claude's own and one per account.
async fn refresh_roots(
    folders: &LocalAccountFolders,
    accounts: &AccountService,
    roots: &TranscriptRoots,
) -> anyhow::Result<()> {
    let dirs: Vec<ConfigDir> = accounts
        .list()
        .await
        .context("cannot list the accounts")?
        .iter()
        .filter_map(|account| account.config_dir().cloned())
        .collect();
    roots.replace(folders.transcript_roots(nullradix_os::claude_config_dirs(), &dirs));
    Ok(())
}

/// The config folders whose transcripts may be read, kept current as accounts change.
async fn start_transcript_roots(
    config: &Config,
    accounts: &Arc<AccountService>,
    signal: &ChangeSignal,
    shutdown: &CancellationToken,
) -> anyhow::Result<TranscriptRoots> {
    let roots = TranscriptRoots::default();
    let folders = account_folders(config);
    refresh_roots(&folders, accounts, &roots).await?;
    keep_roots_current(
        folders,
        accounts.clone(),
        signal,
        roots.clone(),
        shutdown.clone(),
    );
    Ok(roots)
}

/// Reads the account folders again after every change; a new account's transcripts open at once.
fn keep_roots_current(
    folders: LocalAccountFolders,
    accounts: Arc<AccountService>,
    signal: &ChangeSignal,
    roots: TranscriptRoots,
    shutdown: CancellationToken,
) {
    let mut changes = signal.subscribe();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                outcome = changes.changed() => {
                    if outcome.is_err() {
                        return;
                    }
                }
                () = shutdown.cancelled() => return,
            }
            if let Err(error) = refresh_roots(&folders, &accounts, &roots).await {
                tracing::warn!(%error, "transcript folders not refreshed");
            }
        }
    });
}

/// The runner of this profile; its worktrees get the plugin of the profile.
fn local_runner(runs: PathBuf, supervisor: SupervisorCommand, profile: Profile) -> LocalRunner {
    LocalRunner::new(runs, supervisor, Some(profile.plugin_id()))
}

/// The runner on this machine, recorded as the local runner; runs start under this binary.
async fn start_runners(
    config: &Config,
    store: &Store,
    signal: &ChangeSignal,
    roots: TranscriptRoots,
) -> anyhow::Result<(Arc<LocalRunner>, Arc<RunnerService>)> {
    let supervisor = SupervisorCommand {
        program: std::env::current_exe().context("cannot locate the nullradix binary")?,
        args: vec![String::from("run-supervisor")],
    };
    let runner = Arc::new(
        local_runner(config.paths.data.join("runs"), supervisor, config.profile)
            .with_live_transcript_roots(roots)
            .with_network_shares(network_shares(config)),
    );
    let runners = RunnerService::start(
        Arc::new(store.clone()),
        Arc::new(store.clone()),
        runner.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    )
    .await
    .context("cannot record the local runner")?;
    tracing::debug!(runner = %runners.local().id(), "local runner");
    Ok((runner, Arc::new(runners)))
}

/// Run services on the local runner, watching runs left over from the previous daemon.
async fn start_runs(
    store: &Store,
    runner: Arc<LocalRunner>,
    dispatcher_config: &Arc<DispatcherConfigService>,
    accounts: &Arc<AccountService>,
    signal: &ChangeSignal,
    config: &Config,
) -> anyhow::Result<(Arc<RunService>, Arc<DispatchRuns>)> {
    let runs = RunService::new(
        Arc::new(store.clone()),
        runner.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
        RUN_POLL,
    );
    let recovered = runs.recover().await.context("cannot recover active runs")?;
    if recovered > 0 {
        tracing::info!(recovered, "watching runs from before the restart");
    }
    let files: Arc<dyn RunFilesPort> = runner;
    let dispatch = Arc::new(
        DispatchRuns::new(
            runs.clone(),
            dispatcher_config.clone(),
            accounts.clone(),
            Arc::new(store.clone()),
            Arc::new(store.clone()),
            files,
            config.profile.plugin_name(),
        )
        .with_codex_accounts(Arc::new(codex_accounts(config)))
        .with_mcp_server(McpServer {
            program: None,
            home: config
                .home()
                .map(|home| home.to_string_lossy().into_owned()),
            profile: clap::ValueEnum::to_possible_value(&config.profile)
                .map(|value| value.get_name().to_owned()),
        }),
    );
    Ok((runs, dispatch))
}

/// What the hook service answers from.
struct HookParts<'a> {
    sessions: &'a Arc<SessionService>,
    hints: &'a Arc<CodeQueryService>,
    context: Arc<SessionContext>,
}

/// Hook service; what hooks spooled while the daemon was away is taken in alongside.
fn start_hooks(
    config: &Config,
    store: &Store,
    parts: HookParts<'_>,
    shutdown: &CancellationToken,
) -> Arc<HookService> {
    let hooks = Arc::new(
        HookService::new(Arc::new(store.clone()), Arc::new(SystemClock))
            .with_sessions(Arc::clone(parts.sessions))
            .with_hints(parts.hints.clone())
            .with_context(parts.context),
    );
    let spool = Spool::in_dir(&config.paths.data);
    intake::start(Arc::clone(&hooks), spool, shutdown.clone());
    hooks
}

/// Makes sure the token file holds a token the daemon accepts.
async fn ensure_local_token(config: &Config, auth: &AuthService) -> anyhow::Result<()> {
    let path = token::path(&config.paths);
    let reader = path.clone();
    let existing = task::spawn_blocking(move || token::read(&reader))
        .await?
        .with_context(|| format!("cannot read {}", path.display()))?;
    let secret = auth.local_token(existing.clone()).await?;
    if existing.as_ref() != Some(&secret) {
        let writer = path.clone();
        task::spawn_blocking(move || token::write(&writer, &secret))
            .await?
            .with_context(|| format!("cannot write {}", path.display()))?;
    }
    Ok(())
}

/// Holds an exclusive lock so only one daemon serves a profile.
pub(crate) fn lock_profile(data: &Path) -> anyhow::Result<File> {
    let path = data.join("daemon.lock");
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .with_context(|| format!("cannot open {}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => {
            bail!("another daemon is already running for this profile")
        }
        Err(TryLockError::Error(error)) => {
            Err(error).with_context(|| format!("cannot lock {}", path.display()))
        }
    }
}

/// Hands out the id the environment names, for a backup branch that has to read the same twice.
struct FixedId(uuid::Uuid);

impl nullradix_app::IdGenerator for FixedId {
    fn next_uuid(&self) -> uuid::Uuid {
        self.0
    }
}

/// The computer name of the memory backup; debug builds take `NULLRADIX_BACKUP_HOST` (tests).
fn backup_host() -> String {
    std::env::var("NULLRADIX_BACKUP_HOST")
        .ok()
        .filter(|_| cfg!(debug_assertions))
        .unwrap_or_else(nullradix_os::host_name)
}

/// The ids of the memory backup: random; debug builds take `NULLRADIX_BACKUP_ID` (tests).
fn backup_ids() -> Arc<dyn nullradix_app::IdGenerator> {
    let fixed = std::env::var("NULLRADIX_BACKUP_ID")
        .ok()
        .filter(|_| cfg!(debug_assertions))
        .and_then(|text| uuid::Uuid::parse_str(&text).ok());
    match fixed {
        Some(id) => Arc::new(FixedId(id)),
        None => Arc::new(UuidV7Generator),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::time::Duration;

    use nullradix_app::runs::RunnerPort;
    use nullradix_app::worktrees::NewWorktree;

    use super::*;

    fn waiting() -> Swap {
        Swap {
            request: RestoreRequest {
                staged: PathBuf::from("restore.db"),
                source: String::from("a.db"),
                schema: 1,
            },
            safety: String::from("safety.db"),
        }
    }

    #[test]
    fn a_stop_between_rounds_drops_the_waiting_swap() {
        assert!(matches!(
            opening(true, Some(waiting())),
            Opening::Stop(Some(_))
        ));
        assert!(matches!(opening(true, None), Opening::Stop(None)));
        assert!(matches!(
            opening(false, Some(waiting())),
            Opening::Serve(Some(_))
        ));
        assert!(matches!(opening(false, None), Opening::Serve(None)));
    }

    #[test]
    fn a_refused_restore_ends_the_daemon_when_a_stop_came_meanwhile() {
        assert!(matches!(after_refusal(true), Served::Stopped));
        assert!(matches!(after_refusal(false), Served::Again));
    }

    async fn accounts(dir: &Path, signal: &ChangeSignal) -> Arc<AccountService> {
        let store = Arc::new(Store::in_memory().await.unwrap());
        Arc::new(AccountService::new(
            store.clone(),
            nullradix_app::secrets::testing::memory_vault(store),
            Arc::new(LocalAccountFolders::new(dir.join("accounts"))),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        ))
    }

    #[tokio::test]
    async fn the_folder_of_an_account_added_after_the_start_is_read_at_once() {
        let temp = nullradix_testkit::tempdir();
        let signal = ChangeSignal::new();
        let accounts = accounts(temp.path(), &signal).await;
        let folders = LocalAccountFolders::new(temp.path().join("accounts"));
        let roots = TranscriptRoots::default();
        refresh_roots(&folders, &accounts, &roots).await.unwrap();
        let before = roots.get();
        let shutdown = CancellationToken::new();
        keep_roots_current(
            folders,
            accounts.clone(),
            &signal,
            roots.clone(),
            shutdown.clone(),
        );

        let max = accounts.create("Max", None, None).await.unwrap();
        let folder = PathBuf::from(max.config_dir().unwrap().as_str());
        for _ in 0..200 {
            if roots.get().contains(&folder) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(roots.get().contains(&folder));
        assert!(!before.contains(&folder));
        shutdown.cancel();
    }

    #[tokio::test]
    async fn a_runner_of_the_dev_profile_enables_the_dev_plugin_in_its_worktrees() {
        let temp = nullradix_testkit::tempdir();
        let root = temp.path().join("arches");
        fs::create_dir_all(&root).unwrap();
        for args in [
            vec!["init", "-q", "-b", "main"],
            vec!["commit", "-q", "--allow-empty", "-m", "init"],
        ] {
            let done = std::process::Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .current_dir(&root)
                .output()
                .unwrap();
            assert!(done.status.success());
        }
        let supervisor = SupervisorCommand {
            program: PathBuf::from("nullradix-missing-supervisor"),
            args: Vec::new(),
        };
        let runner = local_runner(temp.path().join("runs"), supervisor, Profile::Dev);
        let path = temp.path().join("arches-worktrees").join("ARC-0001");
        let text = |path: &Path| path.to_string_lossy().replace('\\', "/");

        runner
            .create_worktree(&NewWorktree {
                cwd: text(&root),
                root: text(&root),
                branch: String::from("ticket/a"),
                path: text(&path),
                target: None,
            })
            .await
            .unwrap();

        let settings = fs::read_to_string(path.join(".claude/settings.local.json")).unwrap();
        assert!(
            settings.contains("nullradix-dev@nullradix-dev-local"),
            "{settings}"
        );
    }

    #[cfg(unix)]
    fn mode_of(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[cfg(unix)]
    fn set_mode(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn the_roots_are_private_and_older_open_ones_are_tightened() {
        let temp = nullradix_testkit::tempdir();
        let paths = Paths::below(temp.path());
        for old in [&paths.data, &paths.logs, &paths.data.join("runs")] {
            fs::create_dir_all(old).unwrap();
            set_mode(old, 0o755);
        }
        private_roots(&paths).unwrap();
        for dir in [&paths.data, &paths.config, &paths.cache, &paths.logs] {
            assert_eq!(mode_of(dir), 0o700, "{}", dir.display());
        }
        assert_eq!(mode_of(&paths.data.join("runs")), 0o700);
        assert_eq!(mode_of(&paths.data.join("accounts")), 0o700);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_new_database_and_its_wal_files_are_private() {
        let temp = nullradix_testkit::tempdir();
        let path = temp.path().join("nullradix.db");
        private_database(&path).unwrap();
        assert_eq!(mode_of(&path), 0o600);
        let store = Store::open(&path).await.unwrap();
        for suffix in ["", "-wal", "-shm"] {
            let file = PathBuf::from(format!("{}{suffix}", path.display()));
            assert_eq!(mode_of(&file), 0o600, "{}", file.display());
        }
        store.close().await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_database_files_of_an_older_install_are_tightened() {
        let temp = nullradix_testkit::tempdir();
        let path = temp.path().join("nullradix.db");
        // an open store keeps its wal files, like a killed daemon
        let store = Store::open(&path).await.unwrap();
        let files: Vec<PathBuf> = ["", "-wal", "-shm"]
            .iter()
            .map(|suffix| PathBuf::from(format!("{}{suffix}", path.display())))
            .collect();
        for file in &files {
            assert!(file.exists(), "{}", file.display());
            set_mode(file, 0o644);
        }
        private_database(&path).unwrap();
        for file in &files {
            assert_eq!(mode_of(file), 0o600, "{}", file.display());
        }
        store.close().await;
    }

    #[tokio::test]
    async fn the_plugin_refresh_gets_the_accounts_the_customizations_and_the_claude_command() {
        let temp = nullradix_testkit::tempdir();
        let signal = ChangeSignal::new();
        let accounts = accounts(temp.path(), &signal).await;
        accounts.create("Max", None, None).await.unwrap();
        let store = Store::in_memory().await.unwrap();
        let customizations = CustomizationService::new(
            Arc::new(store.clone()),
            Arc::new(crate::plugin::ShippedStandards),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        );
        customizations
            .create(
                nullradix_domain::ExtensionPoint::Skill,
                "mine",
                Some("---\nname: mine\ndescription: Own\n---\nOwn\n"),
            )
            .await
            .unwrap();
        let dispatcher = dispatcher_config_service(&store, &signal);

        let inputs = plugin_refresh_inputs(&accounts, &customizations, &dispatcher)
            .await
            .unwrap();

        assert!(inputs.accounts.iter().any(|account| account.name == "Max"));
        assert_eq!(inputs.customs.len(), 1);
        let configured = dispatcher.get().await.unwrap().config.claude.command;
        assert_eq!(inputs.claude_command, configured);
    }
}
