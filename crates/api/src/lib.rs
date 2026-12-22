//! HTTP API served by the daemon.

mod accounts;
mod agents;
mod auth;
mod autostart;
mod backups;
mod boards;
mod body_guard;
mod budgets;
mod claude_theme;
mod code_map;
mod comments;
mod costs;
mod customizations;
mod daemon_stop;
mod dependency_graph;
mod dispatch_runs;
mod dispatch_stats;
mod dispatcher_config;
mod dispatcher_control;
mod dispatcher_overview;
mod dispatcher_prompts;
mod doc_comments;
mod doc_revisions;
mod docs;
mod estimates;
mod events;
mod extract;
mod favorites;
mod health;
mod hooks;
mod host;
mod images;
mod inbox;
mod interface_settings;
mod known_values;
mod limits;
mod login;
mod mcp;
mod mcp_code;
mod mcp_docs;
mod mcp_team;
mod memory;
mod memory_backup;
mod memory_code_links;
mod memory_consolidation;
mod memory_context;
mod memory_duplicates;
mod memory_history;
mod memory_sources;
mod memory_usage;
mod merge;
mod notes;
mod notification_settings;
mod notifications;
mod plugin;
mod problem;
mod projects;
mod question_drafts;
mod questions;
mod repositories;
mod review;
mod run_log;
mod runs;
mod search;
mod search_logs;
mod secrets;
mod server;
mod session_detail;
mod sessions;
mod snippets;
mod spec_progress;
mod team_templates;
mod teams;
mod theme_catalog;
mod theme_fetch;
mod themes;
mod ticket_drafts;
mod ticket_templates;
mod tickets;
mod usage;
mod web;
mod worktrees;

use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderValue, Request, StatusCode, header};
use axum::middleware;
use axum::response::{IntoResponse, Response};
use nullradix_app::accounts::AccountService;
use nullradix_app::auth::AuthService;
use nullradix_app::autostart::AutostartService;
use nullradix_app::backups::BackupService;
use nullradix_app::boards::BoardService;
use nullradix_app::budgets::BudgetService;
use nullradix_app::claude_theme::ClaudeThemeService;
use nullradix_app::code_query::CodeQueryService;
use nullradix_app::comments::CommentService;
use nullradix_app::costs::CostsService;
use nullradix_app::customizations::CustomizationService;
use nullradix_app::dependency_graph::DependencyGraphService;
use nullradix_app::dispatch::accounts::AccountPauses;
use nullradix_app::dispatch::control::DispatcherService;
use nullradix_app::dispatch::review_decide::ReviewDecisions;
use nullradix_app::dispatch::runs::DispatchRuns;
use nullradix_app::dispatch::stats::DispatchStatsService;
use nullradix_app::dispatcher_config::DispatcherConfigService;
use nullradix_app::dispatcher_prompts::DispatcherPromptService;
use nullradix_app::docs::progress::SpecProgressService;
use nullradix_app::docs::{DocCommentService, DocsService};
use nullradix_app::favorites::FavoriteService;
use nullradix_app::hooks::HookService;
use nullradix_app::inbox::InboxService;
use nullradix_app::interface_settings::InterfaceSettingsService;
use nullradix_app::known_values::KnownValueService;
use nullradix_app::login::LoginService;
use nullradix_app::notes::NoteService;
use nullradix_app::notification_settings::NotificationSettingsService;
use nullradix_app::notifications::browser::NoticeHub;
use nullradix_app::notifications::service::NotificationService;
use nullradix_app::plugin::PluginService;
use nullradix_app::projects::ProjectService;
use nullradix_app::questions::QuestionService;
use nullradix_app::repositories::RunnerService;
use nullradix_app::review::ReviewService;
use nullradix_app::runs::RunService;
use nullradix_app::search::SearchService;
use nullradix_app::sessions::SessionService;
use nullradix_app::snippets::SnippetService;
use nullradix_app::teams::TeamCatalog;
use nullradix_app::teams::TeamChannel;
use nullradix_app::theme_catalog::CatalogService;
use nullradix_app::theme_fetch::ThemeAssets;
use nullradix_app::theme_preview::ThemePreviews;
use nullradix_app::themes::ThemeService;
use nullradix_app::ticket_templates::TicketTemplateService;
use nullradix_app::tickets::TicketService;
use nullradix_app::usage::UsageService;
use nullradix_app::worktrees::WorktreeService;
use nullradix_app::{AppError, ChangeFeed, ChangeSignal};
use tokio_util::sync::CancellationToken;
use tower::ServiceBuilder;
use tower_http::compression::predicate::{Predicate, SizeAbove};
use tower_http::compression::{CompressionLayer, CompressionLevel};
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;
use utoipa::openapi::security::{ApiKey, ApiKeyValue, HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::{Modify, OpenApi};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

pub use accounts::{
    AccountDto, AccountKindDto, AccountList, CreateAccount, SetRunToken, UpdateAccount,
};
pub use agents::{CodexCliDto, CodexCliStatus};
pub use auth::{
    CLAUDE_CODE_CLIENT, CLIENT_HEADER, CWD_HEADER, Elevation, Handoff, KEY_HEADER, Me,
    PrincipalKind, RUN_HEADER, RedeemStepUp, SESSION_COOKIE, SESSION_HEADER, SetStepUp, StepUpCode,
    StepUpSetting, TurnOffCode, cwd_header_value,
};
pub use autostart::{AutostartDto, SetAutostart};
pub use backups::{
    BackupDto, BackupFailureDto, BackupReasonDto, BackupSettingsDto, BackupsDto, LastRestoreDto,
    RestoreBackup, RestoreOutcomeDto, RestoreStarted, SetBackupSettings,
};
pub use boards::{BoardDeleted, BoardDto, BoardList, CreateBoard, RenameBoard, SetBoardRepository};
pub use budgets::{
    BudgetDto, BudgetList, BudgetPeriodDto, BudgetScopeDto, BudgetStandingDto, BudgetStateDto,
    CreateBudget, ReleaseBudget, UpdateBudget,
};
pub use claude_theme::{ClaudeThemeDto, ClaudeThemeStateDto, ClaudeThemeTargetDto, SetClaudeTheme};
pub use code_map::{
    CodeDependencyDto, CodeDepsDto, CodeDepsList, CodeDepsOutcome, CodeDirectionDto,
    CodeEdgeEndDto, CodeEdgeKindDto, CodeEntryDto, CodeGraphDto, CodeGraphEdgeDto,
    CodeGraphNodeDto, CodeIndexDto, CodeIndexRequestedDto, CodeLanguageDto, CodeMapDto,
    CodeMapStateKind, CodeModuleDto, CodeModuleList, CodeOutlineDto, CodeOutlineKind,
    CodeOutlineList, CodeOutlineSymbolDto, CodeRepositoryDto, CodeResolutionDto, CodeSiteDto,
    CodeSymbolDto, CodeSymbolKindDto, CodeSymbolList, ModuleDependencyDto, RepositoryDepsDto,
    RepositoryMapDto, RepositoryModulesDto, RepositoryOutlineDto, RepositorySymbolsDto,
};
pub use comments::{ActorKindDto, AddComment, CommentDto, CommentList, SystemMarkerDto};
pub use costs::{CostGroupByDto, CostGroupDto, CostReportDto, CostTotalsDto};
pub use customizations::{
    BaseStateDto, CreateCustomization, CustomizationDto, CustomizationList, EffectiveDto,
    ExtensionPointDto, FindingDto as CustomizationFindingDto, OverlayKindDto, OverlayStateDto,
    RebaseCustomization, SourceDto, UpdateCustomization,
};
pub use dependency_graph::{DependencyGraphDto, GraphEdgeDto, GraphNodeDto};
pub use dispatch_runs::{
    AbortCategoryDto, AbortDto, DeniedToolDto, DispatchDto, LineKindDto, ModelUsageDto,
    RunDetailDto, RunKindDto, RunProfileDto, RunResultDto, RunTriggerDto, RunUsageDto,
    ScreenshotDto, ScreenshotList, StartDispatchRunBody, TranscriptDto, TranscriptLineDto,
};
pub use dispatch_stats::{
    AbortReasonDto, DispatchStatsDto, OutcomeCountDto, ProfileRowDto, SeriesPointDto,
    SeriesUnitDto, StatsFilterDto, StatsKpisDto, StatsLadderDto, StatsSeriesDto, StatsUsageDto,
};
pub use dispatcher_config::{
    AccountStrategyDto, AgentKindDto, AutopilotSettingsDto, CheckStepDto, ClaudeSettingsDto,
    CodexSettingsDto, DispatcherConfigDto, DispatcherConfigView, JoinWorktreesDto,
    MergeStrategyDto, PlanningSettingsDto, ProfileDto, PromptTemplatesDto, ResearchSettingsDto,
    RuleConditionDto, RuleDto, TimeWindowDto, UpdateDispatcherConfig, WorktreeSetupStepDto,
};
pub use dispatcher_control::{
    AccountPauseDto, DispatcherOverviewDto, DispatcherPhaseDto, DispatcherRunDto,
    DispatcherStatusDto, PassReportDto, PauseDispatcher, PlanStepDto, QueuedMergeDto,
    TicketReadinessDto, UpdateDispatcher, WorkerDto,
};
pub use dispatcher_overview::{
    AppliedSuggestionDto, ApplySuggestion, EvidenceDto, InsufficientDto, LogLineDto, LogPageDto,
    PatchOpDto, PatchValueDto, SuggestionDto, SuggestionKindDto, SuggestionListDto,
};
pub use dispatcher_prompts::{
    PlaceholderDto, PreviewPrompt, PromptDetail, PromptDto, PromptKindDto, PromptListDto,
    PromptPreviewDto, SetPrompt,
};
pub use doc_comments::{
    CreateDocComment, DocCommentDto, DocCommentFilterDto, DocCommentListDto, DocCommentStatusDto,
    EditDocComment, ReopenDocComment, ResolveDocComment, comment_text, no_comments,
};
pub use doc_revisions::{
    DocRevisionDto, DocRevisionFailureDto, DocRevisionStateDto, StartDocRevision,
};
pub use docs::{
    DocDto, DocFileDto, DocGroupDto, DocHitDto, DocListDto, DocSearchDto, DocSectionDto,
    DocSourceDto, DocSourceStateDto, DocTicketDto, DocTicketsDto, WriteSection,
};
pub use estimates::{
    CardEstimateDto, ConfirmEstimate, EstimateLevelDto, EstimateModeDto, EstimateStateDto,
    SplitEstimate,
};
pub use events::{
    ChangeDto, ChangeOpDto, EntityDto, NoticeEventDto, NoticeKindDto, StreamPosition,
};
pub use extract::{ApiJson, ApiPath, ApiQuery, SecretJson};
pub use favorites::{FavoriteDto, FavoriteList, MarkFavorite, ResumptionDto};
pub use health::Health;
pub use hooks::{HookEventDto, HookEventList, HookKindDto, HookReplyDto, RecordedHookDto};
pub use host::AllowedHosts;
pub use images::ImageDto;
pub use inbox::{
    InboxCounts, InboxItemDto, InboxItemTypeDto, InboxKindDto, InboxList, InboxOrder, InboxRefDto,
};
pub use interface_settings::{
    DensityDto, DoneGroupingDto, FontScaleDto, InterfaceSettingsDto, PatchInterfaceSettings,
    RailHoverDto,
};
pub use known_values::{
    BoardKnownValues, BranchList, CodexModelDto, CreatedBranchDto, KnownKeys, KnownValues,
    NewBranch, ProjectKnownValues, TitledKeyDto,
};
pub use limits::BACKUP_TIMEOUT;
pub use limits::Limits;
pub use login::{
    AccountLoginDto, CreateAccountLogin, LoginCode, LoginDto, LoginStateDto, StartLogin,
};
pub use mcp::MCP_MESSAGE_MAX;
pub use memory::{
    CreateMemory, DecideMemory, MemoryAreaCount, MemoryCounts, MemoryDto, MemoryEdgeKindDto,
    MemoryGraphDto, MemoryGraphEdge, MemoryGraphNode, MemoryKindDto, MemoryList, MemoryOriginDto,
    MemoryScopeDto, MemoryStateDto, MemorySummaryDto, MemoryVersion, UpdateMemory, ValidityDto,
};
pub use memory_backup::{
    MemoryBackupBranchDto, MemoryBackupBranchesDto, MemoryBackupDto, MemoryBackupImportDto,
    MemoryBackupSettingsDto, MemoryBackupStatusDto,
};
pub use memory_code_links::{
    AddMemoryCodeLink, MemoryCodeLinkAdded, MemoryCodeLinkDto, MemoryCodeLinkKindDto,
    MemoryCodeLinkList,
};
pub use memory_consolidation::{
    MemoryConsolidation, MemoryConsolidationReport, MemoryConsolidationSettings, MemoryUpkeepEntry,
    MemoryUpkeepList, ReviewMemory, SwitchMemoryConsolidation,
};
pub use memory_context::{
    ContextBudgetDto, ContextFormDto, ContextPartDto, ContextPreviewDto, ContextTextDto,
    SetContextBudget,
};
pub use memory_duplicates::{
    DismissMemoryDuplicates, LiftMemoryDuplicates, MemoryDuplicateCluster, MemoryDuplicateEntry,
    MemoryDuplicateList, MemoryDuplicateOutcome, MemoryDuplicateRef, MergeMemoryDuplicates,
};
pub use memory_history::{
    MemoryActorDto, MemoryActorKindDto, MemoryChangeKindDto, MemorySnapshotDto, MemoryVersionDto,
    MemoryVersionList, MemoryVersionSummaryDto, RestoreMemoryVersion,
};
pub use memory_sources::{
    CreateMemorySource, MemoryDiscoveryDto, MemoryDiscoveryOriginDto, MemoryDiscoveryReportDto,
    MemoryDiscoverySkippedDto, MemoryImportDto, MemorySourceDto, MemorySourceEntriesDto,
    MemorySourceKindDto, MemorySourceList, MemorySyncDto, SwitchMemorySource, UpdateMemorySource,
};
pub use memory_usage::{
    DismissMemoryGap, MemoryGapDto, MemoryGapList, MemoryGapsCleared, MemoryUsageDto,
    MemoryUsageList,
};
pub use merge::{
    MergeJobDto, MergeJobList, MergeOutcomeDto, MergePhaseDto, MergeRetryDto, RetryMerge,
};
pub use notes::{
    CreateNote, DropNote, NoteDto, NoteList, NoteStateDto, PromoteNote, PromotedNote, SeenNote,
};
pub use notification_settings::{
    DeliveryDto, DiscordDto, NotificationEventDto, NotificationSettingsDto, NtfyDto, QuietHoursDto,
    SetChannelSecret, TelegramDto, UpdateDiscord, UpdateNotificationSettings, UpdateNtfy,
    UpdateQuietHours, UpdateTelegram,
};
pub use notifications::{
    NotificationChannelDto, TelegramChatDto, TelegramChatList, TestNotification,
};
pub use plugin::{
    PluginAccountDto, PluginAccountResultDto, PluginAccountStateDto, PluginDto, PluginInstallDto,
    PluginOutcomeDto,
};
pub use problem::{AddedDto, ApiError, ConfirmationDto, FieldProblemDto, Problem, SimilarNoteDto};
pub use projects::{CreateProject, ProjectDto, ProjectList, UpdateProject};
pub use question_drafts::{
    DroppedQuestionDto, QuestionDraftDto, QuestionDraftFailureDto, QuestionDraftItemDto,
    QuestionDraftStateDto, QuestionSourceDto, StartQuestionDrafts,
};
pub use questions::{
    AddQuestionComment, AnswerQuestion, CreateQuestion, DecideQuestion, DecisionDto, NewOption,
    OpenQuestionDto, OptionDto, QuestionCommentDto, QuestionCommentList, QuestionCounts,
    QuestionDetailDto, QuestionDto, QuestionList, QuestionStateDto, QuestionTicketDto, ResearchDto,
    SetQuestionDependencies, SetQuestionTickets, SubmitResearch, UpdateQuestion, WaitingDto,
};
pub use repositories::{
    CheckoutDto, RepositoryDto, RepositoryList, RunnerDto, RunnerList, RunnerOsDto,
};
pub use review::{
    AcceptReview, BranchCommitDto, BranchCommitsDto, CommitsStatusDto, ReturnReview, ReviewDto,
    ReviewFileContentDto, ReviewFileDto, ReviewPatchDto, ReviewStateDto, TestRunDto,
};
pub use run_log::{RunLogLineDto, RunLogPage};
pub use runs::{
    OutputLineDto, OutputStreamDto, RunDto, RunList, RunOutput, RunStatusDto, StartRun,
};
pub use search::{SearchAnswer, SearchFieldDto, SearchHitDto, SearchKindDto, SearchStatusDto};
pub use search_logs::{LogAnswer, LogHitDto, LogStopDto};
pub use secrets::{SecretsCauseDto, SecretsHealth, SecretsReset, SecretsStatusDto};
pub use server::serve;
pub use session_detail::{
    ChangeOriginDto, ChangedFileDto, ClaimSession, ContextUsageDto, DiffHunkDto, DiffLineDto,
    DiffLineKindDto, FileDiffDto, FileStatusDto, SessionChangesDto, SessionDetailDto,
    SystemLevelDto, TodoItemDto, TodoStatusDto, TokenTotalsDto, ToolResultDto, TranscriptEntryDto,
    TranscriptInfoDto, TranscriptPageDto,
};
pub use sessions::{
    DisplayStateDto, SessionClientDto, SessionDto, SessionList, SessionStateDto, SessionTicketDto,
    SubagentDto, SubagentStateDto,
};
pub use snippets::{CreateSnippet, SnippetDto, SnippetList, UpdateSnippet};
pub use spec_progress::{SpecProgressDto, SpecProgressListDto};
pub use team_templates::{
    CreateTeamTemplate, PutTeamSettings, ReviewFocusDto, TeamSettingsDto, TeamTemplateDto,
    TeamTemplateList, TemplateSeatDto, UpdateTeamTemplate,
};
pub use teams::{
    MemberStepDto, MessageAuthorDto, MessageKindDto, PostTeamMessage, ReportTaken, ReportTeam,
    ResumeTeam, ReviewFindingDto, ReviewTaken, ReviewTeam, RoundVerdictDto, RunTeamDto,
    SplitPartDto, SplitTaken, SplitTeam, StopTeam, TeamCardDto, TeamCardList, TeamDto,
    TeamMemberDto, TeamMessageDto, TeamMessageList, TeamOriginDto, TeamPartDto, TeamPartStateDto,
    TeamRoleDto, TeamRoundDto, TeamStateDto,
};
pub use theme_catalog::{
    AddCatalogSource, CatalogDto, CatalogProblemDto, CatalogSourceDto, CatalogSourceListDto,
    CatalogSourceStatusDto, CatalogStateDto, CatalogThemeDto, SkippedEntryDto,
};
pub use themes::{
    ChooseTheme, ColorSchemeDto, SaveThemeSettings, SetThemeCode, ThemeDto, ThemeListDto,
    ThemeOptionDto, ThemeSettingDto, ThemeSettingValueDto, ThemeSettingsDto,
};
pub use ticket_drafts::{
    AcceptTicketDrafts, DraftDocument, DraftFailureDto, DraftSourceDto, DroppedDraftDto,
    StartTicketDraft, TicketDraftDto, TicketDraftInput, TicketDraftItemDto, TicketDraftStateDto,
};
pub use ticket_templates::{PutTicketTemplates, TicketTemplateDto, TicketTemplatesDto};
pub use tickets::{
    AcceptTicket, AddStep, CardDto, CardList, CardTextDto, ChangeStep, ClaimPlanning, ClaimTicket,
    ColumnDto, CreateTicket, HistoryDto, ImportTickets, ImportedTickets, MoveStep, MoveTicket,
    NextPlanning, NextPlanningClaim, PriorityDto, ReleaseTicket, StepDto, TicketDetailDto,
    TicketDto, TicketList, TicketStatusDto, UpdateTicket, WritePlan,
};
pub use usage::{AccountStatusDto, AccountStatusList, UsageDto, UsageReasonDto, UsageWindowDto};
pub use worktrees::{
    CleanedWorktree, FinishTicket, FinishedTicket, ResumeOutcome, ResumedTicket, StartTicket,
    StartedTicket, TargetCreatedDto,
};

/// Major version of the HTTP contract; clients refuse to talk to a different one.
pub const API_VERSION: u32 = 1;

/// Prefix of every API route; the rest of the URL space belongs to the web UI.
pub const API_PREFIX: &str = "/api/v1";

#[derive(OpenApi)]
#[openapi(
    info(title = "NULLRADIX API"),
    components(schemas(
        Problem,
        ChangeDto,
        NoticeEventDto,
        NoticeKindDto,
        StreamPosition,
        CodeDirectionDto,
        DocCommentFilterDto
    )),
    modifiers(&SecuritySchemes),
    security(("bearer" = []), ("session" = [], "key" = []))
)]
struct ApiDoc;

struct SecuritySchemes;

impl Modify for SecuritySchemes {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let components = openapi.components.get_or_insert_with(Default::default);
        components.add_security_scheme(
            "bearer",
            SecurityScheme::Http(HttpBuilder::new().scheme(HttpAuthScheme::Bearer).build()),
        );
        components.add_security_scheme(
            "session",
            SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::new(SESSION_COOKIE))),
        );
        components.add_security_scheme(
            "key",
            SecurityScheme::ApiKey(ApiKey::Header(ApiKeyValue::new(KEY_HEADER))),
        );
    }
}

impl std::fmt::Debug for ApiState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApiState").finish_non_exhaustive()
    }
}

/// Everything the handlers need, built by the composition root.
#[derive(Clone)]
pub struct ApiState {
    pub auth: Arc<AuthService>,
    pub projects: Arc<ProjectService>,
    pub accounts: Arc<AccountService>,
    pub dispatcher_config: Arc<DispatcherConfigService>,
    pub dispatcher_prompts: Arc<DispatcherPromptService>,
    pub dispatcher: Arc<DispatcherService>,
    pub dispatch_stats: Arc<DispatchStatsService>,
    pub costs: Arc<CostsService>,
    pub budgets: Arc<BudgetService>,
    pub dispatcher_log: Arc<nullradix_app::dispatch::log::DispatchLog>,
    pub suggestions: Arc<nullradix_app::dispatch::suggestions::SuggestionService>,
    pub account_pauses: Arc<AccountPauses>,
    pub usage: Arc<UsageService>,
    pub logins: Arc<LoginService>,
    pub boards: Arc<BoardService>,
    pub docs: Arc<DocsService>,
    pub doc_comments: Arc<DocCommentService>,
    /// Claude proposes new text for lines of a document.
    pub doc_revisions: Arc<nullradix_app::docs::DocRevisions>,
    /// Claude finds the open questions of a document.
    pub question_drafts: Arc<nullradix_app::docs::QuestionDrafts>,
    pub tickets: Arc<TicketService>,
    pub dependency_graph: Arc<DependencyGraphService>,
    pub spec_progress: Arc<SpecProgressService>,
    pub comments: Arc<CommentService>,
    /// The channel of a ticket's team.
    pub team_channel: Arc<TeamChannel>,
    pub questions: Arc<QuestionService>,
    pub worktrees: Arc<WorktreeService>,
    pub reviews: Arc<ReviewService>,
    /// Accept and return of a held review.
    pub decisions: Arc<ReviewDecisions>,
    pub merges: Arc<nullradix_app::dispatch::merge_jobs::MergeQueue>,
    pub retries: Arc<nullradix_app::dispatch::merge_retry::MergeRetry>,
    /// Tickets from text: draft runs on a board.
    pub drafts: Arc<nullradix_app::dispatch::drafts::TicketDrafts>,
    pub notes: Arc<NoteService>,
    pub known_values: Arc<KnownValueService>,
    pub inbox: Arc<InboxService>,
    pub runners: Arc<RunnerService>,
    /// The person every token and browser session acts for.
    pub person: Arc<nullradix_domain::Actor>,
    pub runs: Arc<RunService>,
    pub dispatch_runs: Arc<DispatchRuns>,
    pub hooks: Arc<HookService>,
    pub sessions: Arc<SessionService>,
    pub favorites: Arc<FavoriteService>,
    pub themes: Arc<ThemeService>,
    pub theme_assets: Arc<ThemeAssets>,
    pub theme_previews: Arc<ThemePreviews>,
    pub images: Arc<nullradix_app::images::ImageService>,
    pub catalog: Arc<CatalogService>,
    pub claude_theme: Arc<ClaudeThemeService>,
    pub interface_settings: Arc<InterfaceSettingsService>,
    pub notification_settings: Arc<NotificationSettingsService>,
    pub notifications: Arc<NotificationService>,
    /// Open event streams listen here for notices of the browser delivery.
    pub notice_hub: Arc<NoticeHub>,
    pub autostart: Arc<AutostartService>,
    pub plugin: Arc<PluginService>,
    pub backups: Arc<BackupService>,
    pub customizations: Arc<CustomizationService>,
    pub snippets: Arc<SnippetService>,
    pub ticket_templates: Arc<TicketTemplateService>,
    pub team_templates: Arc<TeamCatalog>,
    pub memory: Arc<nullradix_app::memory::MemoryService>,
    pub memory_sources: Arc<nullradix_app::memory_sources::MemorySourceService>,
    pub memory_backup: Arc<nullradix_app::memory::MemoryBackupService>,
    pub code_query: Arc<CodeQueryService>,
    pub search: Arc<SearchService>,
    pub changes: Arc<dyn ChangeFeed>,
    pub signal: ChangeSignal,
    /// Cancelled when the daemon stops; long-lived responses end with it.
    pub shutdown: CancellationToken,
    pub allowed_hosts: AllowedHosts,
    pub limits: Limits,
    pub secure_cookies: bool,
    /// Built web UI to serve next to the API, if any.
    pub web_dir: Option<PathBuf>,
}

fn account_routes() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(routes!(accounts::list_accounts, accounts::create_account))
        .routes(routes!(usage::account_usage))
        .routes(routes!(login::create_account_login))
        .routes(routes!(
            login::get_login,
            login::start_login,
            login::cancel_login
        ))
        .routes(routes!(login::send_login_code))
        .routes(routes!(accounts::update_account, accounts::delete_account))
        .routes(routes!(accounts::set_run_token, accounts::clear_run_token))
        .routes(routes!(accounts::resume_account))
        .routes(routes!(secrets::secrets_status))
        .routes(routes!(secrets::reset_secrets))
}

fn extension_routes(router: OpenApiRouter<ApiState>) -> OpenApiRouter<ApiState> {
    router
        .routes(routes!(themes::list_themes, themes::install_theme))
        .routes(routes!(themes::remove_theme))
        .routes(routes!(themes::set_theme_code))
        .routes(routes!(
            themes::theme_settings,
            themes::save_theme_settings,
            themes::reset_theme_settings
        ))
        .routes(routes!(themes::theme_file))
        .routes(routes!(images::upload_image))
        .routes(routes!(images::image))
        .routes(routes!(theme_fetch::fetch_theme_asset))
        .routes(routes!(themes::choose_theme))
        .routes(routes!(
            claude_theme::claude_theme,
            claude_theme::set_claude_theme
        ))
        .routes(routes!(
            interface_settings::interface_settings,
            interface_settings::patch_interface_settings
        ))
        .routes(routes!(
            notification_settings::notification_settings,
            notification_settings::patch_notification_settings
        ))
        .routes(routes!(
            notification_settings::set_channel_secret,
            notification_settings::clear_channel_secret
        ))
        .routes(routes!(notifications::test_notification))
        .routes(routes!(notifications::telegram_chats))
        .routes(routes!(agents::codex_cli))
        .routes(routes!(autostart::autostart, autostart::set_autostart))
        .routes(routes!(plugin::plugin))
        .routes(routes!(plugin::install_plugin))
        .routes(routes!(backups::list_backups, backups::create_backup))
        .routes(routes!(backups::backup_file))
        .routes(routes!(backups::delete_backup))
        .routes(routes!(backups::set_backup_settings))
        .routes(routes!(backups::restore_backup))
        .routes(routes!(
            theme_catalog::list_catalog_sources,
            theme_catalog::add_catalog_source
        ))
        .routes(routes!(theme_catalog::remove_catalog_source))
        .routes(routes!(theme_catalog::browse_catalog))
        .routes(routes!(theme_catalog::install_catalog_theme))
        .routes(routes!(theme_catalog::catalog_theme_preview))
        .routes(routes!(
            customizations::list_customizations,
            customizations::create_customization
        ))
        .routes(routes!(
            customizations::get_customization,
            customizations::update_customization,
            customizations::delete_customization
        ))
        .routes(routes!(customizations::rebase_customization))
        .routes(routes!(customizations::effective_customization))
        .routes(routes!(snippets::list_snippets, snippets::create_snippet))
        .routes(routes!(
            snippets::get_snippet,
            snippets::update_snippet,
            snippets::delete_snippet
        ))
        .routes(routes!(snippets::active_snippets))
        .merge(team_routes())
        .merge(memory_routes())
}

fn memory_routes() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(routes!(memory::list_memory, memory::create_memory))
        .routes(routes!(memory::count_memory))
        .routes(routes!(memory::memory_graph))
        .routes(routes!(
            memory::get_memory,
            memory::update_memory,
            memory::delete_memory
        ))
        .routes(routes!(memory::confirm_memory))
        .routes(routes!(memory::reject_memory))
        .routes(routes!(memory::archive_memory))
        .routes(routes!(memory::restore_memory))
        .routes(routes!(mcp::mcp))
}

fn memory_context_routes() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(routes!(memory_context::memory_context_preview))
        .routes(routes!(memory_context::set_memory_context_budget))
}

fn memory_duplicate_routes() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(routes!(memory_duplicates::list_memory_duplicates))
        .routes(routes!(memory_duplicates::merge_memory_duplicates))
        .routes(routes!(memory_duplicates::lift_memory_duplicates))
        .routes(routes!(memory_duplicates::dismiss_memory_duplicates))
}

fn memory_backup_routes() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(routes!(
            memory_backup::get_memory_backup,
            memory_backup::put_memory_backup
        ))
        .routes(routes!(memory_backup::run_memory_backup))
        .routes(routes!(memory_backup::list_memory_backup_branches))
        .routes(routes!(memory_backup::import_memory_backup))
}

fn memory_consolidation_routes() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(routes!(memory_consolidation::get_memory_consolidation))
        .routes(routes!(memory_consolidation::switch_memory_consolidation))
        .routes(routes!(memory_consolidation::run_memory_consolidation))
        .routes(routes!(memory_consolidation::review_memory))
}

fn memory_usage_routes() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(routes!(memory_usage::list_memory_usage))
        .routes(routes!(memory_usage::list_memory_gaps))
        .routes(routes!(memory_usage::dismiss_memory_gap))
        .routes(routes!(memory_usage::clear_memory_gaps))
}

fn memory_code_link_routes() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(routes!(
            memory_code_links::list_memory_code_links,
            memory_code_links::add_memory_code_link
        ))
        .routes(routes!(memory_code_links::remove_memory_code_link))
}

fn memory_history_routes() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(routes!(memory_history::list_memory_versions))
        .routes(routes!(memory_history::get_memory_version))
        .routes(routes!(memory_history::restore_memory_version))
        .merge(memory_code_link_routes())
}

// Merged in routes(): one more chain of routes in memory_routes overflows a Windows debug stack.
fn memory_source_routes() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(routes!(
            memory_sources::list_memory_sources,
            memory_sources::create_memory_source
        ))
        .routes(routes!(
            memory_sources::update_memory_source,
            memory_sources::delete_memory_source
        ))
        .routes(routes!(memory_sources::sync_memory_source))
        .routes(routes!(memory_sources::switch_memory_source))
        .routes(routes!(memory_sources::discover_memory_sources))
        .routes(routes!(memory_sources::reset_memory_discovery))
        .routes(routes!(memory_sources::export_memory))
        .routes(routes!(memory_sources::import_memory))
}

fn team_routes() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(routes!(teams::get_team))
        .routes(routes!(teams::list_team_cards))
        .routes(routes!(teams::split_team))
        .routes(routes!(teams::report_team))
        .routes(routes!(teams::review_team))
        .routes(routes!(teams::stop_team))
        .routes(routes!(teams::resume_team))
        .routes(routes!(teams::list_team_messages, teams::post_team_message))
        .routes(routes!(teams::list_run_team_messages))
}

fn known_value_routes() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(routes!(known_values::known_values))
        .routes(routes!(known_values::known_keys))
        .routes(routes!(known_values::project_known_values))
        .routes(routes!(known_values::board_known_values))
        .routes(routes!(
            known_values::board_branches,
            known_values::create_board_branch
        ))
}

fn doc_routes() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(routes!(docs::list_docs))
        .routes(routes!(docs::read_doc))
        .routes(routes!(docs::search_docs))
        .routes(routes!(docs::doc_tickets))
        .routes(routes!(docs::write_doc_section))
        // routes registered above this layer get the body limit
        .layer(DefaultBodyLimit::max(docs::SECTION_BODY_MAX))
        .merge(doc_comment_routes())
        .merge(doc_revision_routes())
        .merge(question_draft_routes())
}

fn question_draft_routes() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(routes!(question_drafts::start_question_drafts))
        .routes(routes!(
            question_drafts::get_question_draft,
            question_drafts::cancel_question_draft
        ))
        .layer(DefaultBodyLimit::max(
            question_drafts::QUESTION_DRAFT_BODY_MAX,
        ))
}

fn doc_revision_routes() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(routes!(doc_revisions::start_doc_revision))
        .routes(routes!(
            doc_revisions::get_doc_revision,
            doc_revisions::cancel_doc_revision
        ))
        .layer(DefaultBodyLimit::max(doc_revisions::REVISION_BODY_MAX))
}

fn doc_comment_routes() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(routes!(
            doc_comments::list_doc_comments,
            doc_comments::create_doc_comment
        ))
        .routes(routes!(
            doc_comments::get_doc_comment,
            doc_comments::edit_doc_comment,
            doc_comments::delete_doc_comment
        ))
        .routes(routes!(doc_comments::resolve_doc_comment))
        .routes(routes!(doc_comments::reopen_doc_comment))
        .layer(DefaultBodyLimit::max(doc_comments::COMMENT_BODY_MAX))
}

fn search_routes() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(routes!(search::search))
        .routes(routes!(search_logs::search_logs))
}

fn project_routes() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(routes!(projects::list_projects, projects::create_project))
        .routes(routes!(
            projects::get_project,
            projects::update_project,
            projects::delete_project
        ))
        .routes(routes!(
            ticket_templates::ticket_templates,
            ticket_templates::put_ticket_templates,
            ticket_templates::delete_ticket_templates
        ))
        .merge(team_template_routes())
}

fn team_template_routes() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(routes!(
            team_templates::list_team_templates,
            team_templates::create_team_template
        ))
        .routes(routes!(
            team_templates::update_team_template,
            team_templates::delete_team_template
        ))
        .routes(routes!(
            team_templates::get_team_settings,
            team_templates::put_team_settings
        ))
}

fn code_map_routes() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(routes!(code_map::get_code_map))
        .routes(routes!(code_map::index_code_map))
        .routes(routes!(code_map::list_code_modules))
        .routes(routes!(code_map::code_graph))
        .routes(routes!(code_map::find_code_symbols))
        .routes(routes!(code_map::code_outline))
        .routes(routes!(code_map::code_dependencies))
}

fn run_routes() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(routes!(runs::list_runs, runs::start_run))
        .routes(routes!(runs::get_run))
        .routes(routes!(runs::cancel_run))
        .routes(routes!(runs::run_output))
        .routes(routes!(run_log::run_log))
        .routes(routes!(dispatch_runs::run_transcript))
        .routes(routes!(dispatch_runs::list_screenshots))
        .routes(routes!(dispatch_runs::screenshot))
}

fn step_up_routes() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(routes!(auth::create_step_up_code))
        .routes(routes!(auth::create_turn_off_code))
        .routes(routes!(auth::redeem_step_up))
        .routes(routes!(auth::step_up_setting, auth::set_step_up_setting))
}

fn ticket_draft_routes() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(routes!(ticket_drafts::start_ticket_draft))
        .routes(routes!(ticket_drafts::accept_ticket_drafts))
        .routes(routes!(
            ticket_drafts::get_ticket_draft,
            ticket_drafts::cancel_ticket_draft
        ))
}

fn review_routes() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(routes!(merge::list_merges))
        .routes(routes!(merge::retry_merge))
        .routes(routes!(review::get_review))
        .routes(routes!(review::get_review_diff))
        .routes(routes!(review::get_review_file))
        .routes(routes!(review::get_commits))
        .routes(routes!(review::accept_review))
        .routes(routes!(review::return_review))
}

fn question_routes() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(routes!(
            questions::list_questions,
            questions::create_question
        ))
        .routes(routes!(questions::get_question, questions::update_question))
        .routes(routes!(questions::set_question_tickets))
        .routes(routes!(questions::set_question_dependencies))
        .routes(routes!(questions::answer_question))
        .routes(routes!(questions::discard_question))
        .routes(routes!(questions::reopen_question))
        .routes(routes!(
            questions::list_question_comments,
            questions::add_question_comment
        ))
}

fn dispatcher_routes() -> OpenApiRouter<ApiState> {
    OpenApiRouter::new()
        .routes(routes!(
            dispatcher_config::get_dispatcher_config,
            dispatcher_config::update_dispatcher_config
        ))
        .routes(routes!(dispatcher_prompts::list_prompts))
        .routes(routes!(
            dispatcher_prompts::get_prompt,
            dispatcher_prompts::set_prompt,
            dispatcher_prompts::reset_prompt
        ))
        .routes(routes!(dispatcher_prompts::preview_prompt))
        .routes(routes!(dispatch_stats::get_dispatch_stats))
        .routes(routes!(costs::get_costs))
        .routes(routes!(budgets::list_budgets, budgets::create_budget))
        .routes(routes!(
            budgets::get_budget,
            budgets::update_budget,
            budgets::delete_budget
        ))
        .routes(routes!(budgets::release_budget))
        .routes(routes!(dispatch_runs::start_dispatch_run))
        .routes(routes!(
            dispatcher_control::get_dispatcher,
            dispatcher_control::update_dispatcher
        ))
        .routes(routes!(dispatcher_control::get_dispatcher_overview))
        .routes(routes!(dispatcher_control::pause_dispatcher))
        .routes(routes!(dispatcher_control::resume_dispatcher))
        .routes(routes!(dispatcher_control::run_pass))
        .routes(routes!(dispatcher_overview::get_dispatcher_log))
        .routes(routes!(dispatcher_overview::list_suggestions))
        .routes(routes!(dispatcher_overview::apply_suggestion))
        .routes(routes!(
            dispatcher_overview::dismiss_suggestion,
            dispatcher_overview::restore_suggestion
        ))
        .routes(routes!(questions::submit_research))
        .routes(routes!(dispatch_runs::start_research_run))
        .routes(routes!(dispatch_runs::start_plan_run))
        .routes(routes!(estimates::get_estimate))
        .routes(routes!(estimates::start_estimate_run))
        .routes(routes!(estimates::confirm_estimate))
        .routes(routes!(estimates::split_estimate))
        .routes(routes!(dispatch_runs::start_work_run))
}

fn routes() -> OpenApiRouter<ApiState> {
    let v1 = OpenApiRouter::new()
        .routes(routes!(health::health))
        .routes(routes!(daemon_stop::stop_daemon))
        .routes(routes!(auth::create_handoff))
        .routes(routes!(auth::redeem_handoff))
        .routes(routes!(auth::logout))
        .routes(routes!(auth::me))
        .routes(routes!(events::events))
        .merge(project_routes())
        .routes(routes!(boards::list_all_boards))
        .routes(routes!(boards::list_boards, boards::create_board))
        .routes(routes!(
            boards::get_board,
            boards::rename_board,
            boards::delete_board
        ))
        .routes(routes!(
            boards::set_board_repository,
            boards::clear_board_repository
        ))
        .routes(routes!(repositories::list_runners))
        .routes(routes!(repositories::list_repositories))
        .routes(routes!(tickets::list_tickets))
        .routes(routes!(tickets::list_cards))
        .routes(routes!(tickets::create_ticket))
        .routes(routes!(tickets::import_tickets))
        .routes(routes!(
            tickets::get_ticket,
            tickets::update_ticket,
            tickets::delete_ticket
        ))
        .routes(routes!(tickets::move_ticket))
        .routes(routes!(tickets::add_step))
        .routes(routes!(comments::list_comments, comments::add_comment))
        .routes(routes!(tickets::change_step, tickets::remove_step))
        .routes(routes!(tickets::move_step))
        .routes(routes!(tickets::claim_ticket))
        .routes(routes!(worktrees::start_ticket))
        .routes(routes!(worktrees::finish_ticket))
        .routes(routes!(worktrees::resume_ticket))
        .routes(routes!(tickets::release_ticket))
        .routes(routes!(tickets::accept_ticket))
        .routes(routes!(tickets::write_plan))
        .routes(routes!(tickets::claim_planning, tickets::release_planning))
        .routes(routes!(dependency_graph::dependency_graph))
        .routes(routes!(spec_progress::spec_progress))
        .routes(routes!(tickets::next_planning))
        .routes(routes!(tickets::claim_next_planning))
        .routes(routes!(notes::list_notes, notes::add_note))
        .routes(routes!(notes::get_note))
        .routes(routes!(notes::seen_note))
        .routes(routes!(notes::promote_note))
        .routes(routes!(notes::drop_note))
        .routes(routes!(inbox::get_inbox))
        .routes(routes!(inbox::save_inbox_order, inbox::clear_inbox_order))
        .routes(routes!(sessions::list_sessions))
        .routes(routes!(sessions::get_session))
        .routes(routes!(session_detail::session_detail))
        .routes(routes!(session_detail::session_transcript))
        .routes(routes!(session_detail::session_changes))
        .routes(routes!(session_detail::session_file_diff))
        .routes(routes!(session_detail::claim_session))
        .routes(routes!(favorites::list_favorites))
        .routes(routes!(
            favorites::mark_favorite,
            favorites::unmark_favorite
        ))
        .routes(routes!(sessions::list_ticket_sessions))
        .routes(routes!(hooks::receive_hook))
        .routes(routes!(hooks::list_hook_events))
        .merge(account_routes())
        .merge(step_up_routes())
        .merge(run_routes())
        .merge(question_routes())
        .merge(review_routes())
        .merge(ticket_draft_routes());
    let v1 = extension_routes(v1)
        .merge(dispatcher_routes())
        .merge(memory_source_routes())
        .merge(memory_history_routes())
        .merge(memory_context_routes())
        .merge(memory_usage_routes())
        .merge(memory_consolidation_routes())
        .merge(memory_duplicate_routes())
        .merge(memory_backup_routes())
        .merge(known_value_routes())
        .merge(search_routes())
        .merge(doc_routes())
        .merge(code_map_routes());
    let mut doc = ApiDoc::openapi();
    doc.info.version = API_VERSION.to_string();
    doc.info.license = Some(
        utoipa::openapi::LicenseBuilder::new()
            .name("NULLRADIX License")
            .url(Some(
                "https://github.com/NULLRADIX-DEV/NULLRADIX-Harness/blob/main/LICENSE.md",
            ))
            .build(),
    );
    OpenApiRouter::with_openapi(doc).nest(API_PREFIX, v1)
}

/// Pages run same-origin scripts and inline scripts named by hash; nothing leaves the origin.
pub(crate) const APP_CSP: &str = concat!(
    "default-src 'self'; script-src 'self'; worker-src 'self'; frame-src 'none'; ",
    "form-action 'self'; frame-ancestors 'none'; object-src 'none'; base-uri 'self'; ",
    "img-src 'self' data:; font-src 'self' data:; ",
    "style-src 'self'; connect-src 'self'; media-src 'self'"
);

/// Bodies up to this many bytes fit in one packet, so compressing them only costs time.
const COMPRESS_ABOVE: u64 = 1400;

/// The routes before their layers and state; the daemon builds them while it opens the store.
#[derive(Debug)]
pub struct Routes(Router<ApiState>);

/// Builds every route with its OpenAPI parts, which takes a while.
#[must_use]
pub fn build_routes() -> Routes {
    let (router, _) = routes().split_for_parts();
    Routes(router)
}

pub fn router(state: ApiState) -> Router {
    with_layers(build_routes(), state)
}

/// The routes of `build_routes` with their layers, serving `state`.
pub fn with_layers(routes: Routes, state: ApiState) -> Router {
    routes
        .0
        .fallback(fallback)
        .method_not_allowed_fallback(method_not_allowed)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            teams::member_scope,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth::authenticate,
        ))
        .layer(middleware::from_fn(body_guard::buffer_small_body))
        .layer(
            ServiceBuilder::new()
                .layer(compression())
                .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))
                .layer(TraceLayer::new_for_http().make_span_with(request_span))
                .layer(PropagateRequestIdLayer::x_request_id())
                .layer(security_header(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
                .layer(security_header(header::X_FRAME_OPTIONS, "DENY"))
                .layer(security_header(header::REFERRER_POLICY, "no-referrer"))
                .layer(security_header(header::CONTENT_SECURITY_POLICY, APP_CSP))
                .layer(middleware::from_fn(web::no_store_for_api))
                .layer(middleware::from_fn_with_state(
                    state.limits.request_timeout,
                    limits::limit_request_time,
                ))
                .layer(middleware::from_fn_with_state(
                    state.allowed_hosts.clone(),
                    host::check_host,
                )),
        )
        .with_state(state)
}

/// Text bodies above one packet go out compressed at the fastest level when the client asks.
fn compression() -> CompressionLayer<impl Predicate> {
    CompressionLayer::new()
        .quality(CompressionLevel::Fastest)
        .compress_when(SizeAbove::new(COMPRESS_ABOVE).and(Compressible))
}

/// Goes out unpacked: the 4.4 MB big-run log took 169 ms with gzip, 149 brotli, 84 plain.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Uncompressed;

/// Only types that shrink: JSON, text, scripts and SVG; never the event stream, which must flow.
#[derive(Clone, Copy)]
struct Compressible;

impl Predicate for Compressible {
    fn should_compress<B: axum::body::HttpBody>(&self, response: &Response<B>) -> bool {
        if response.extensions().get::<Uncompressed>().is_some() {
            return false;
        }
        let Some(kind) = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
        else {
            return false;
        };
        let essence = kind
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        match essence.split_once('/') {
            Some(("text", subtype)) => subtype != "event-stream",
            Some(("application", subtype)) => {
                matches!(subtype, "json" | "javascript") || subtype.ends_with("+json")
            }
            Some((kind, subtype)) => kind == "image" && subtype == "svg+xml",
            None => false,
        }
    }
}

fn security_header(
    name: header::HeaderName,
    value: &'static str,
) -> SetResponseHeaderLayer<HeaderValue> {
    SetResponseHeaderLayer::if_not_present(name, HeaderValue::from_static(value))
}

async fn fallback(State(state): State<ApiState>, request: axum::extract::Request) -> Response {
    match &state.web_dir {
        Some(dir) if !web::is_api_path(request.uri().path()) => web::serve(dir, request).await,
        _ => route_not_found().into_response(),
    }
}

fn route_not_found() -> ApiError {
    AppError::not_found("route-not-found", "no such route").into()
}

async fn method_not_allowed() -> Response {
    problem::response(
        StatusCode::METHOD_NOT_ALLOWED,
        "method-not-allowed",
        "method not allowed on this route",
    )
}

fn request_span<B>(request: &Request<B>) -> tracing::Span {
    let request_id = request
        .headers()
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    tracing::info_span!(
        "request",
        method = %request.method(),
        path = %request.uri().path(),
        request_id,
    )
}

/// OpenAPI document of the whole API.
pub fn openapi_json() -> Result<String, serde_json::Error> {
    routes().split_for_parts().1.to_pretty_json()
}

#[cfg(test)]
pub(crate) mod tests {
    use axum::body::{Body, to_bytes};
    use axum::http::{HeaderValue, header};
    use nullradix_app::SystemClock;
    use nullradix_app::UuidV7Generator;
    use nullradix_app::auth::Secret;
    use nullradix_app::code_query::CodeQueryParts;
    use nullradix_app::secrets::service::SecretVault;
    use nullradix_store::Store;
    use tower::ServiceExt;

    use super::*;

    /// The kinds of the notices the questions of a test API sent.
    #[derive(Debug, Default)]
    pub(crate) struct NoticeLog(std::sync::Mutex<Vec<nullradix_app::notifier::NoticeKind>>);

    impl NoticeLog {
        /// What was sent since the last call.
        pub(crate) fn taken(&self) -> Vec<nullradix_app::notifier::NoticeKind> {
            std::mem::take(&mut *self.0.lock().unwrap())
        }
    }

    #[async_trait::async_trait]
    impl nullradix_app::notifier::Notifier for NoticeLog {
        async fn notify(
            &self,
            notice: &nullradix_app::notifier::Notice,
        ) -> Result<(), nullradix_app::AppError> {
            self.0.lock().unwrap().push(notice.kind);
            Ok(())
        }
    }

    pub(crate) struct TestApi {
        pub(crate) notices: Arc<NoticeLog>,
        pub(crate) notice_hub: Arc<NoticeHub>,
        pub(crate) router: Router,
        pub(crate) token: Secret,
        pub(crate) auth: Arc<AuthService>,
        pub(crate) projects: Arc<ProjectService>,
        pub(crate) boards: Arc<BoardService>,
        pub(crate) runners: Arc<RunnerService>,
        pub(crate) person: Arc<nullradix_domain::Actor>,
        pub(crate) changes: Arc<dyn ChangeFeed>,
        pub(crate) shutdown: CancellationToken,
        pub(crate) accounts: Arc<AccountService>,
        pub(crate) pauses: Arc<AccountPauses>,
        pub(crate) logins: Arc<LoginService>,
        pub(crate) fetcher: Arc<crate::theme_catalog::fake::Fetcher>,
        pub(crate) assets: Arc<crate::theme_fetch::fake::Hosts>,
        pub(crate) store: Arc<Store>,
        pub(crate) index_requests: Arc<IndexRequestLog>,
        pub(crate) sessions: Arc<SessionService>,
        pub(crate) slots: Arc<crate::claude_theme::fake::Slots>,
        pub(crate) interface_settings: Arc<InterfaceSettingsService>,
        pub(crate) vault: Arc<SecretVault>,
        /// The fake Claude login and usage endpoint, with the calls it saw.
        pub(crate) claude: Arc<FakeClaude>,
        pub(crate) plugin: Arc<crate::plugin::fake::Installer>,
        pub(crate) backups: Arc<BackupService>,
        pub(crate) backups_dir: nullradix_testkit::TestDir,
        pub(crate) _accounts_dir: nullradix_testkit::TestDir,
        /// Where the test runner keeps the folders of its runs.
        pub(crate) runs_dir: nullradix_testkit::TestDir,
        pub(crate) drafts: Arc<nullradix_app::dispatch::drafts::TicketDrafts>,
        /// Stands in for `codex --version`.
        pub(crate) cli: Arc<crate::agents::fake::Probe>,
        pub(crate) dispatcher_config: Arc<DispatcherConfigService>,
    }

    pub(crate) async fn test_api() -> TestApi {
        test_api_with_web(None).await
    }

    pub(crate) async fn test_api_with_web(web_dir: Option<PathBuf>) -> TestApi {
        test_api_with(web_dir, Limits::default()).await
    }

    type TicketServices = (
        Arc<TicketService>,
        Arc<CommentService>,
        Arc<QuestionService>,
        Arc<WorktreeService>,
        Arc<NoteService>,
    );

    fn ticket_services(
        store: &Arc<Store>,
        runners: &Arc<RunnerService>,
        signal: &ChangeSignal,
        notices: &Arc<NoticeLog>,
    ) -> TicketServices {
        let tickets = Arc::new(TicketService::new(
            store.clone(),
            store.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        ));
        let comments = Arc::new(CommentService::new(
            store.clone(),
            store.clone(),
            store.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        ));
        let questions = Arc::new(
            QuestionService::new(
                store.clone(),
                store.clone(),
                store.clone(),
                store.clone(),
                Arc::new(SystemClock),
                Arc::new(UuidV7Generator),
                signal.clone(),
            )
            .with_notifier(notices.clone()),
        );
        let worktrees = Arc::new(WorktreeService::new(
            tickets.clone(),
            store.clone(),
            store.clone(),
            runners.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        ));
        let notes = Arc::new(NoteService::new(
            store.clone(),
            tickets.clone(),
            store.clone(),
            store.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        ));
        (tickets, comments, questions, worktrees, notes)
    }

    /// The Claude config folder the test runner reads transcripts below.
    pub(crate) fn transcript_root() -> PathBuf {
        std::env::temp_dir()
            .join("nullradix-api-tests")
            .join("claude")
    }

    async fn test_runners(
        store: &Arc<Store>,
        signal: &ChangeSignal,
        runs_dir: &std::path::Path,
    ) -> (Arc<nullradix_runner::LocalRunner>, Arc<RunnerService>) {
        let runner = Arc::new(
            nullradix_runner::LocalRunner::new(
                runs_dir.to_path_buf(),
                nullradix_runner::SupervisorCommand {
                    program: PathBuf::from("nullradix-missing-supervisor"),
                    args: Vec::new(),
                },
                None,
            )
            .with_transcript_roots(vec![transcript_root()]),
        );
        let runners = RunnerService::start(
            store.clone(),
            store.clone(),
            runner.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        )
        .await
        .unwrap();
        (runner, Arc::new(runners))
    }

    fn session_services(
        store: &Arc<Store>,
        runners: &Arc<RunnerService>,
        signal: &ChangeSignal,
    ) -> (Arc<SessionService>, Arc<FavoriteService>) {
        let favorites = Arc::new(FavoriteService::new(
            store.clone(),
            runners.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        ));
        let sessions = Arc::new(SessionService::new(
            store.clone(),
            runners.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        ));
        (sessions, favorites)
    }

    /// Records the repositories asked to be indexed.
    #[derive(Default)]
    pub(crate) struct IndexRequestLog(
        std::sync::Mutex<Vec<nullradix_domain::Id<nullradix_domain::Repository>>>,
    );

    impl IndexRequestLog {
        pub(crate) fn taken(&self) -> Vec<nullradix_domain::Id<nullradix_domain::Repository>> {
            std::mem::take(&mut *self.0.lock().unwrap())
        }
    }

    impl nullradix_app::code_query::IndexRequests for IndexRequestLog {
        fn request(&self, repository: nullradix_domain::Id<nullradix_domain::Repository>) {
            self.0.lock().unwrap().push(repository);
        }
    }

    /// A logged in account with a fixed answer from the usage endpoint; counts what it is asked.
    #[derive(Default)]
    pub(crate) struct FakeClaude {
        /// Reads of the credentials.
        pub(crate) reads: std::sync::atomic::AtomicUsize,
        /// Calls to the usage endpoint.
        pub(crate) fetches: std::sync::atomic::AtomicUsize,
    }

    #[async_trait::async_trait]
    impl nullradix_app::usage::ClaudeLogins for FakeClaude {
        async fn read(
            &self,
            _dir: Option<&nullradix_domain::ConfigDir>,
        ) -> nullradix_app::usage::LoginRead {
            self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            nullradix_app::usage::LoginRead::Found(nullradix_app::usage::ClaudeLogin {
                token: nullradix_app::secrets::SecretValue::new("sk-ant-oat01-api-test"),
                expires_at: None,
                plan: Some(String::from("max")),
            })
        }

        async fn email(&self, _dir: Option<&nullradix_domain::ConfigDir>) -> Option<String> {
            Some(String::from("me@example.com"))
        }

        fn folder(&self, _dir: Option<&nullradix_domain::ConfigDir>) -> String {
            String::from("/claude")
        }
    }

    #[async_trait::async_trait]
    impl nullradix_app::usage::UsageApi for FakeClaude {
        async fn fetch(
            &self,
            _token: &nullradix_app::secrets::SecretValue,
        ) -> Result<nullradix_app::usage::UsageReply, AppError> {
            use nullradix_app::usage::UsageWindow;
            self.fetches
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(nullradix_app::usage::UsageReply {
                status: 200,
                five_hour: Some(UsageWindow {
                    percent: 42,
                    resets_at: Some(nullradix_domain::Timestamp::from_millis(1_900_000_000_000)),
                }),
                seven_day: Some(UsageWindow {
                    percent: 7,
                    resets_at: None,
                }),
                retry_after: None,
            })
        }
    }

    /// A login never ending by itself and accepting every code.
    struct IdleLogin;

    #[async_trait::async_trait]
    impl nullradix_app::login::LoginRunner for IdleLogin {
        async fn start(
            &self,
            _spec: &nullradix_app::login::LoginSpec,
        ) -> Result<nullradix_app::login::LoginProcess, AppError> {
            let (output_sender, output) = tokio::sync::mpsc::channel(1);
            let (exit_sender, exit) = tokio::sync::oneshot::channel();
            let (input, mut typed) = tokio::sync::mpsc::channel::<String>(4);
            tokio::spawn(async move { while typed.recv().await.is_some() {} });
            // killing ends the output and reports an exit, as a real process does
            let alive = std::sync::Mutex::new(Some((output_sender, exit_sender)));
            Ok(nullradix_app::login::LoginProcess {
                output,
                exit,
                input,
                kill: Box::new(move || {
                    if let Some((_, exit)) = alive.lock().unwrap().take() {
                        let _ = exit.send(None);
                    }
                }),
            })
        }
    }

    fn test_logins(accounts: &Arc<AccountService>) -> Arc<LoginService> {
        Arc::new(LoginService::new(
            Arc::new(IdleLogin),
            accounts.clone(),
            Arc::new(FakeClaude::default()),
            Arc::new(SystemClock),
        ))
    }

    /// Codex homes that always hold a login and no limits.
    struct LoggedInCodex;

    #[async_trait::async_trait]
    impl nullradix_app::usage::CodexAccounts for LoggedInCodex {
        async fn login(
            &self,
            _dir: Option<&nullradix_domain::ConfigDir>,
        ) -> nullradix_app::usage::CodexLoginRead {
            nullradix_app::usage::CodexLoginRead::Found(nullradix_app::usage::CodexLogin {
                email: None,
                plan: None,
                updated_at: None,
            })
        }

        async fn ensure_rules(
            &self,
            _dir: Option<&nullradix_domain::ConfigDir>,
            _content: &str,
        ) -> Result<(), String> {
            Ok(())
        }

        async fn limits(
            &self,
            _dir: Option<&nullradix_domain::ConfigDir>,
        ) -> Option<nullradix_app::usage::CodexUsage> {
            None
        }

        async fn models(
            &self,
            _dir: Option<&nullradix_domain::ConfigDir>,
        ) -> Option<nullradix_app::usage::CodexCatalogRead> {
            None
        }

        fn folder(&self, _dir: Option<&nullradix_domain::ConfigDir>) -> String {
            String::new()
        }
    }

    fn test_usage(claude: &Arc<FakeClaude>) -> Arc<UsageService> {
        Arc::new(
            UsageService::new(claude.clone(), claude.clone(), Arc::new(SystemClock))
                .with_codex(Arc::new(LoggedInCodex)),
        )
    }

    fn test_accounts(
        store: &Arc<Store>,
        signal: &ChangeSignal,
        vault: Arc<SecretVault>,
    ) -> (Arc<AccountService>, nullradix_testkit::TestDir) {
        let dir = nullradix_testkit::tempdir();
        let accounts = Arc::new(AccountService::new(
            store.clone(),
            vault,
            Arc::new(nullradix_runner::LocalAccountFolders::new(
                dir.path().join("accounts"),
            )),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        ));
        (accounts, dir)
    }

    /// Backups of the test database into folders of `dir`.
    fn test_backups(
        store: &Arc<Store>,
        runs: Arc<RunService>,
        signal: &ChangeSignal,
        dir: nullradix_testkit::TestDir,
    ) -> (Arc<BackupService>, nullradix_testkit::TestDir) {
        let backups = Arc::new(BackupService::new(nullradix_app::backups::BackupParts {
            files: store.clone(),
            settings: store.clone(),
            runs,
            clock: Arc::new(SystemClock),
            signal: signal.clone(),
            default_folder: dir.path().join("backups"),
            staging: dir.path().join("restore"),
            shares: nullradix_domain::NetworkShares::default(),
            owner: dir.path().display().to_string(),
        }));
        (backups, dir)
    }

    pub(crate) async fn test_api_with(web_dir: Option<PathBuf>, limits: Limits) -> TestApi {
        let store = Store::in_memory().await.unwrap();
        test_api_on(store, nullradix_testkit::tempdir(), web_dir, limits).await
    }

    /// The test daemon on a database file; only such a database can be copied into a backup.
    pub(crate) async fn test_api_on_disk() -> TestApi {
        let dir = nullradix_testkit::tempdir();
        let store = Store::open(&dir.path().join("nullradix.db")).await.unwrap();
        test_api_on(store, dir, None, Limits::default()).await
    }

    /// The test daemon on the database file of `first`, with an empty key store of its own.
    pub(crate) async fn test_api_beside(first: &TestApi) -> TestApi {
        let store = Store::open(&first.backups_dir.path().join("nullradix.db"))
            .await
            .unwrap();
        test_api_on(store, nullradix_testkit::tempdir(), None, Limits::default()).await
    }

    /// The test daemon with a vault of the test's own, such as one that counts its calls.
    pub(crate) async fn test_api_with_vault(
        vault: impl FnOnce(Arc<Store>) -> Arc<SecretVault>,
    ) -> TestApi {
        let store = Store::in_memory().await.unwrap();
        let vault = vault(Arc::new(store.clone()));
        let dir = nullradix_testkit::tempdir();
        test_api_around(store, dir, None, Limits::default(), Some(vault)).await
    }

    /// The Telegram bot of the test daemon: it saw one group and one person.
    struct FixedChats;

    #[async_trait::async_trait]
    impl nullradix_app::notification_settings::TelegramChats for FixedChats {
        async fn recent_chats(
            &self,
            _token: &str,
        ) -> Result<Vec<nullradix_app::notification_settings::TelegramChat>, String> {
            let chat = |id: &str, title: &str| nullradix_app::notification_settings::TelegramChat {
                id: id.to_owned(),
                title: title.to_owned(),
            };
            Ok(vec![chat("-1001234567890", "Team"), chat("42", "Ada")])
        }
    }

    async fn test_api_on(
        store: Store,
        dir: nullradix_testkit::TestDir,
        web_dir: Option<PathBuf>,
        limits: Limits,
    ) -> TestApi {
        test_api_around(store, dir, web_dir, limits, None).await
    }

    #[allow(
        clippy::too_many_lines,
        reason = "wires every service of the test daemon"
    )]
    async fn test_api_around(
        store: Store,
        dir: nullradix_testkit::TestDir,
        web_dir: Option<PathBuf>,
        limits: Limits,
        vault: Option<Arc<SecretVault>>,
    ) -> TestApi {
        let store = Arc::new(store);
        let auth = Arc::new(AuthService::new(
            store.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
        ));
        let token = auth.local_token(None).await.unwrap();
        let signal = ChangeSignal::new();
        let shutdown = CancellationToken::new();
        let projects = Arc::new(ProjectService::new(
            store.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        ));
        let vault =
            vault.unwrap_or_else(|| nullradix_app::secrets::testing::memory_vault(store.clone()));
        let (accounts, accounts_dir) = test_accounts(&store, &signal, vault.clone());
        let changes: Arc<dyn ChangeFeed> = store.clone();
        let runs_dir = nullradix_testkit::tempdir();
        let (runner, runners) = test_runners(&store, &signal, runs_dir.path()).await;
        let boards = Arc::new(BoardService::new(
            store.clone(),
            store.clone(),
            store.clone(),
            runners.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        ));
        let notices = Arc::new(NoticeLog::default());
        let (tickets, comments, questions, worktrees, notes) =
            ticket_services(&store, &runners, &signal, &notices);
        let reviews = Arc::new(ReviewService::new(nullradix_app::review::ReviewParts {
            tickets: tickets.clone(),
            worktrees: store.clone(),
            runners: runners.clone(),
            reviews: store.clone(),
            merge_jobs: store.clone(),
            clock: Arc::new(SystemClock),
            ids: Arc::new(UuidV7Generator),
            signal: signal.clone(),
        }));
        let person = Arc::new(
            nullradix_app::boards::local_person(
                store.as_ref(),
                "tester",
                &UuidV7Generator,
                &SystemClock,
            )
            .await
            .unwrap(),
        );
        let runs = RunService::new(
            store.clone(),
            runner.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
            std::time::Duration::from_millis(50),
        );
        let dispatcher_config = Arc::new(DispatcherConfigService::new(
            store.clone(),
            store.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        ));
        let dispatch_runs = Arc::new(
            DispatchRuns::new(
                runs.clone(),
                dispatcher_config.clone(),
                accounts.clone(),
                store.clone(),
                store.clone(),
                runner.clone(),
                "nullradix",
            )
            .with_codex_accounts(Arc::new(LoggedInCodex)),
        );
        let (sessions, favorites) = session_services(&store, &runners, &signal);
        let index_requests = Arc::new(IndexRequestLog::default());
        // a loaded machine must not make a session start give up on its code map hint
        let code_query = Arc::new(
            CodeQueryService::new(CodeQueryParts {
                indexes: store.clone(),
                views: store.clone(),
                requests: index_requests.clone(),
                projects: projects.clone(),
                boards: boards.clone(),
                runners: runners.clone(),
                runs: runs.clone(),
                sessions: sessions.clone(),
            })
            .with_hint_wait(std::time::Duration::from_secs(30)),
        );
        let memory = Arc::new(nullradix_app::memory::MemoryService::new(
            store.clone(),
            store.clone(),
            store.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        ));
        let hooks = Arc::new(
            HookService::new(store.clone(), Arc::new(SystemClock))
                .with_sessions(sessions.clone())
                .with_hints(code_query.clone())
                .with_context(Arc::new(
                    nullradix_app::session_context::SessionContext::new(
                        memory.clone(),
                        boards.clone(),
                    )
                    // a loaded machine must not make a session start give up on its memory
                    .with_wait(std::time::Duration::from_secs(30)),
                )),
        );
        let logins = test_logins(&accounts);
        let customizations = Arc::new(CustomizationService::new(
            store.clone(),
            Arc::new(nullradix_app::customizations::NoStandards),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        ));
        let snippets = Arc::new(SnippetService::new(
            store.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        ));
        let themes = Arc::new(ThemeService::new(
            store.clone(),
            Arc::new(crate::themes::fake::Files::default()),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        ));
        let fetcher = Arc::new(crate::theme_catalog::fake::Fetcher::default());
        let assets = Arc::new(crate::theme_fetch::fake::Hosts::default());
        let theme_assets = Arc::new(ThemeAssets::new(
            themes.clone(),
            assets.clone(),
            Arc::new(crate::theme_fetch::fake::Lines),
            Arc::new(nullradix_app::theme_fetch::NoAssetCache),
        ));
        let slots = Arc::new(crate::claude_theme::fake::Slots::default());
        let plugin = Arc::new(crate::plugin::fake::Installer::default());
        let catalog = Arc::new(CatalogService::new(
            store.clone(),
            fetcher.clone(),
            themes.clone(),
            Arc::new(SystemClock),
            signal.clone(),
            nullradix_domain::Reach::Public,
        ));
        let theme_previews = Arc::new(ThemePreviews::new(
            catalog.clone(),
            fetcher.clone(),
            Arc::new(crate::theme_catalog::fake::Previews::default()),
        ));
        let dispatcher_config = Arc::new(DispatcherConfigService::new(
            store.clone(),
            store.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        ));
        let memory_sources = Arc::new(nullradix_app::memory_sources::MemorySourceService::new(
            store.clone(),
            store.clone(),
            store.clone(),
            memory.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        ));
        let memory_backup = Arc::new(nullradix_app::memory::MemoryBackupService::new(
            nullradix_app::memory::BackupParts {
                memory: memory.clone(),
                sources: store.clone(),
                folder: Arc::new(nullradix_runner::LocalMemoryBackup),
                store: store.clone(),
                feed: store.clone(),
                clock: Arc::new(SystemClock),
                signal: signal.clone(),
                data_dir: String::from("/nullradix-test-data"),
                host: String::from("test-pc"),
                ids: Arc::new(UuidV7Generator),
            },
        ));
        let prompts = Arc::new(DispatcherPromptService::new(
            dispatcher_config.clone(),
            tickets.clone(),
            questions.clone(),
            memory.clone(),
            dispatch_runs.files(),
        ));
        let claude = Arc::new(FakeClaude::default());
        let usage = test_usage(&claude);
        let interface_settings = Arc::new(InterfaceSettingsService::new(
            store.clone(),
            Arc::new(SystemClock),
            signal.clone(),
        ));
        let notification_settings = Arc::new(
            NotificationSettingsService::new(
                store.clone(),
                vault.clone(),
                Arc::new(SystemClock),
                signal.clone(),
            )
            .with_telegram_chats(Arc::new(FixedChats)),
        );
        let notice_hub = Arc::new(NoticeHub::new());
        let mut channels = nullradix_app::notifications::service::Channels::new();
        channels.insert(
            nullradix_app::notifications::channel::ChannelKind::Browser,
            notice_hub.clone(),
        );
        let notifications = Arc::new(NotificationService::new(
            notification_settings.clone(),
            vault.clone(),
            channels,
            Arc::new(SystemClock),
            Arc::new(nullradix_app::dispatch::local_time::UtcTime),
        ));
        let budgets = Arc::new(BudgetService::new(
            nullradix_app::budgets::BudgetPorts {
                repository: store.clone(),
                spend: store.clone(),
                projects: store.clone(),
                accounts: store.clone(),
                local: Arc::new(nullradix_app::dispatch::local_time::UtcTime),
            },
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        ));
        let cli = Arc::new(crate::agents::fake::Probe::default());
        let team_catalog = Arc::new(TeamCatalog::new(
            store.clone(),
            store.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        ));
        let assembled = nullradix_app::dispatch::assemble::assemble(
            nullradix_app::dispatch::assemble::DispatcherDeps {
                config: dispatcher_config.clone(),
                states: store.clone(),
                log: store.clone(),
                accounts: accounts.clone(),
                limits: usage.clone(),
                pauses: store.clone(),
                samples: store.clone(),
                setup: Arc::new(nullradix_runner::LocalSetup::default()),
                checks: Arc::new(nullradix_runner::LocalChecks::default()),
                detached: Arc::new(nullradix_runner::LocalDetached::new(None)),
                tracking: store.clone(),
                questions: questions.clone(),
                actors: store.clone(),
                boards: store.clone(),
                runners: runners.clone(),
                runs: runs.clone(),
                dispatch: dispatch_runs.clone(),
                prompts: prompts.clone(),
                tickets: tickets.clone(),
                comments: comments.clone(),
                worktrees: worktrees.clone(),
                worktree_repository: store.clone(),
                merge_jobs: store.clone(),
                titles: store.clone(),
                merge_git: Arc::new(nullradix_runner::LocalMergeGit::new(None)),
                reviews: reviews.clone(),
                budgets: budgets.clone(),
                clock: Arc::new(SystemClock),
                ids: Arc::new(UuidV7Generator),
                signal: signal.clone(),
                local_time: Arc::new(nullradix_app::dispatch::local_time::UtcTime),
                notifier: Arc::new(nullradix_app::notifier::NoNotifier),
                interval: None,
                projects: store.clone(),
                estimates: store.clone(),
                drafts_dir: runs_dir.path().join("drafts"),
                cli_probe: cli.clone(),
                teams: store.clone(),
                team_channel: Arc::new(nullradix_app::teams::TeamChannel::new(
                    store.clone(),
                    store.clone(),
                    Arc::new(SystemClock),
                    Arc::new(UuidV7Generator),
                    signal.clone(),
                )),
                team_templates: team_catalog.clone(),
                // T9 turns automatic team starts on
                team_policy: nullradix_app::teams::TeamStartPolicy::default(),
            },
        );
        let pauses = assembled.pauses.clone();
        let (backups, backups_dir) = test_backups(&store, runs.clone(), &signal, dir);
        let docs = Arc::new(DocsService::new(
            boards.clone(),
            runners.clone(),
            store.clone(),
            store.clone(),
            Arc::new(SystemClock),
            signal.clone(),
        ));
        let doc_revisions = Arc::new(nullradix_app::docs::DocRevisions::new(
            docs.clone(),
            assembled.drafts.answers(),
            runs.clone(),
        ));
        let question_drafts = Arc::new(nullradix_app::docs::QuestionDrafts::new(
            docs.clone(),
            assembled.drafts.answers(),
            runs.clone(),
        ));
        let router = router(ApiState {
            auth: auth.clone(),
            projects: projects.clone(),
            accounts: accounts.clone(),
            dispatcher_config: dispatcher_config.clone(),
            dispatcher_prompts: prompts,
            dispatcher: assembled.service,
            dispatch_stats: Arc::new(DispatchStatsService::new(
                store.clone(),
                dispatcher_config.clone(),
                store.clone(),
                Arc::new(SystemClock),
                Arc::new(nullradix_app::dispatch::local_time::UtcTime),
            )),
            costs: Arc::new(CostsService::new(
                store.clone(),
                store.clone(),
                store.clone(),
                store.clone(),
                Arc::new(SystemClock),
                Arc::new(nullradix_app::dispatch::local_time::UtcTime),
            )),
            budgets,
            dispatcher_log: assembled.log.clone(),
            suggestions: Arc::new(
                nullradix_app::dispatch::suggestions::SuggestionService::new(
                    store.clone(),
                    dispatcher_config.clone(),
                    Arc::new(SystemClock),
                    signal.clone(),
                ),
            ),
            account_pauses: pauses.clone(),
            usage,
            logins: logins.clone(),
            boards: boards.clone(),
            docs: docs.clone(),
            doc_comments: Arc::new(DocCommentService::new(docs, Arc::new(UuidV7Generator))),
            doc_revisions,
            question_drafts,
            tickets,
            dependency_graph: Arc::new(DependencyGraphService::new(store.clone())),
            spec_progress: Arc::new(SpecProgressService::new(store.clone())),
            comments,
            team_channel: Arc::new(nullradix_app::teams::TeamChannel::new(
                store.clone(),
                store.clone(),
                Arc::new(SystemClock),
                Arc::new(UuidV7Generator),
                signal.clone(),
            )),
            questions,
            worktrees,
            reviews,
            decisions: assembled.decisions.clone(),
            merges: assembled.merges.clone(),
            retries: assembled.retries.clone(),
            drafts: assembled.drafts.clone(),
            notes,
            known_values: Arc::new(KnownValueService::new(
                store.clone(),
                store.clone(),
                store.clone(),
                store.clone(),
            )),
            inbox: Arc::new(InboxService::new(
                store.clone(),
                Arc::new(SystemClock),
                signal.clone(),
            )),
            runners: runners.clone(),
            person: person.clone(),
            runs,
            dispatch_runs,
            hooks,
            sessions: sessions.clone(),
            favorites,
            themes: themes.clone(),
            theme_assets,
            theme_previews,
            images: Arc::new(nullradix_app::images::ImageService::new(
                Arc::new(nullradix_app::images::MemoryImages::default()),
                store.clone(),
            )),
            claude_theme: Arc::new(nullradix_app::claude_theme::ClaudeThemeService::new(
                store.clone(),
                themes.clone(),
                store.clone(),
                slots.clone(),
                Arc::new(SystemClock),
                signal.clone(),
            )),
            interface_settings: interface_settings.clone(),
            notification_settings,
            notifications,
            notice_hub: notice_hub.clone(),
            autostart: Arc::new(nullradix_app::autostart::AutostartService::new(Arc::new(
                crate::autostart::fake::Entry::default(),
            ))),
            plugin: Arc::new(nullradix_app::plugin::PluginService::new(
                plugin.clone(),
                store.clone(),
                Arc::new(SystemClock),
                signal.clone(),
            )),
            backups: backups.clone(),
            catalog,
            customizations,
            snippets,
            ticket_templates: Arc::new(TicketTemplateService::new(
                store.clone(),
                store.clone(),
                Arc::new(SystemClock),
                signal.clone(),
            )),
            team_templates: team_catalog.clone(),
            memory,
            memory_sources,
            memory_backup,
            code_query,
            search: Arc::new(nullradix_app::search::SearchService::new(
                store.clone(),
                store.clone(),
                store.clone(),
                runner,
                Arc::new(SystemClock),
            )),
            changes: changes.clone(),
            signal,
            shutdown: shutdown.clone(),
            allowed_hosts: AllowedHosts::loopback_and([]),
            limits,
            secure_cookies: false,
            web_dir,
        });
        TestApi {
            router,
            token,
            notices,
            notice_hub,
            auth,
            projects,
            boards,
            runners,
            person,
            changes,
            shutdown,
            accounts,
            pauses,
            logins,
            fetcher,
            assets,
            store: store.clone(),
            index_requests,
            sessions,
            slots,
            interface_settings,
            vault,
            claude,
            plugin,
            backups,
            backups_dir,
            _accounts_dir: accounts_dir,
            runs_dir,
            drafts: assembled.drafts.clone(),
            cli,
            dispatcher_config,
        }
    }

    /// Name of the second pair from `open_session`, sent as the key header.
    pub(crate) const KEY_PAIR: &str = "nullradix_key";

    /// Redeems a handoff and returns the cookie and the tab key as two pairs.
    pub(crate) async fn open_session(api: &TestApi) -> String {
        let code = api.auth.create_handoff().unwrap();
        let request = local(Request::get(format!(
            "/api/v1/auth/handoff?code={}",
            code.expose()
        )))
        .body(Body::empty())
        .unwrap();
        let response = api.router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        let location = response.headers()[header::LOCATION].to_str().unwrap();
        let key = location.strip_prefix("/#k=").unwrap().to_owned();
        assert_eq!(key.len(), 64);
        let cookie = response.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .to_owned();
        assert!(cookie.contains("HttpOnly"));
        assert!(cookie.contains("SameSite=Strict"));
        let session = cookie.split(';').next().unwrap();
        format!("{session}; {KEY_PAIR}={key}")
    }

    /// The cookie of a session without the key of its tab.
    pub(crate) fn without_key(cookie: &str) -> String {
        cookie.split(';').next().unwrap().to_owned()
    }

    /// The key of a session opened with `open_session`.
    pub(crate) fn key_of(cookie: &str) -> String {
        cookie
            .split("; ")
            .find_map(|pair| pair.strip_prefix(&format!("{KEY_PAIR}=")))
            .unwrap()
            .to_owned()
    }

    /// Browsers send the key with every call, taken here from the extra cookie pair.
    fn stamp_key(request: &mut Request<Body>) {
        if request.headers().contains_key(crate::KEY_HEADER) {
            return;
        }
        let key = request
            .headers()
            .get(header::COOKIE)
            .and_then(|value| value.to_str().ok())
            .and_then(|text| {
                text.split("; ")
                    .find_map(|pair| pair.strip_prefix(&format!("{KEY_PAIR}=")))
                    .map(str::to_owned)
            });
        if let Some(key) = key {
            request
                .headers_mut()
                .insert(crate::KEY_HEADER, HeaderValue::from_str(&key).unwrap());
        }
    }

    pub(crate) fn local(request: axum::http::request::Builder) -> axum::http::request::Builder {
        request.header(header::HOST, "127.0.0.1:4711")
    }

    pub(crate) fn bearer(
        request: axum::http::request::Builder,
        token: &Secret,
    ) -> axum::http::request::Builder {
        local(request).header(header::AUTHORIZATION, format!("Bearer {}", token.expose()))
    }

    /// A write by the person in the browser: the session cookie and a same-origin header.
    pub(crate) fn as_person(
        request: axum::http::request::Builder,
        cookie: &str,
    ) -> axum::http::request::Builder {
        local(request)
            .header(header::COOKIE, cookie)
            .header(header::ORIGIN, "http://127.0.0.1:4711")
    }

    /// A request saying it comes from a dispatcher run, as the CLI sends it.
    pub(crate) fn in_run(request: axum::http::request::Builder) -> axum::http::request::Builder {
        request.header(crate::RUN_HEADER, "run-1")
    }

    /// A request saying it comes from a Claude session, as the CLI sends it.
    pub(crate) fn in_session(
        request: axum::http::request::Builder,
    ) -> axum::http::request::Builder {
        request.header(crate::SESSION_HEADER, "session-1")
    }

    pub(crate) async fn send(
        router: &Router,
        request: Request<Body>,
    ) -> (StatusCode, Option<HeaderValue>, serde_json::Value) {
        let mut request = request;
        stamp_key(&mut request);
        let response = router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let content_type = response.headers().get(header::CONTENT_TYPE).cloned();
        let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
        let json = if body.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::from_slice(&body).unwrap()
        };
        (status, content_type, json)
    }

    #[tokio::test]
    async fn unknown_routes_answer_with_problem_details() {
        let api = test_api().await;
        let request = bearer(Request::get("/api/v1/nope"), &api.token)
            .body(Body::empty())
            .unwrap();
        let (status, content_type, json) = send(&api.router, request).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(content_type.unwrap(), "application/problem+json");
        assert_eq!(json["code"], "route-not-found");
    }

    #[tokio::test]
    async fn wrong_methods_answer_with_problem_details() {
        let api = test_api().await;
        let request = local(Request::post("/api/v1/health"))
            .body(Body::empty())
            .unwrap();
        let (status, content_type, _) = send(&api.router, request).await;
        assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
        assert_eq!(content_type.unwrap(), "application/problem+json");
    }

    #[tokio::test]
    async fn refuses_foreign_host_names() {
        let api = test_api().await;
        let request = Request::get("/api/v1/health")
            .header(header::HOST, "attacker.example.com:4711")
            .body(Body::empty())
            .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(json["code"], "host-not-allowed");
    }

    #[tokio::test]
    async fn large_bodies_go_out_compressed_when_asked_and_the_event_stream_never() {
        use std::io::Read;

        let dir = nullradix_testkit::tempdir();
        std::fs::write(dir.path().join("index.html"), "<html>shell</html>").unwrap();
        std::fs::create_dir(dir.path().join("assets")).unwrap();
        let script = "console.log('a line the browser downloads');\n".repeat(200);
        std::fs::write(dir.path().join("assets").join("app.js"), &script).unwrap();
        let api = test_api_with_web(Some(dir.path().to_path_buf())).await;
        let fetch = async |path: &str, encoding: Option<&str>| {
            let mut request = bearer(Request::get(path), &api.token);
            if let Some(encoding) = encoding {
                request = request.header(header::ACCEPT_ENCODING, encoding);
            }
            let mut request = request.body(Body::empty()).unwrap();
            stamp_key(&mut request);
            let response = api.router.clone().oneshot(request).await.unwrap();
            let headers = response.headers().clone();
            let encoded = headers.get(header::CONTENT_ENCODING).cloned();
            (headers, encoded, response.into_body())
        };

        let (headers, encoded, body) = fetch("/assets/app.js", Some("gzip")).await;
        assert_eq!(encoded.unwrap(), "gzip");
        assert_eq!(headers[header::VARY], "accept-encoding");
        let packed = to_bytes(body, 64 * 1024).await.unwrap();
        assert!(packed.len() * 10 < script.len(), "{} bytes", packed.len());
        let mut unpacked = String::new();
        flate2::read::GzDecoder::new(packed.as_ref())
            .read_to_string(&mut unpacked)
            .unwrap();
        assert_eq!(unpacked, script);

        let (_, encoded, _) = fetch("/assets/app.js", Some("br;q=1, gzip;q=0.5")).await;
        assert_eq!(encoded.unwrap(), "br");
        let (_, encoded, body) = fetch("/assets/app.js", None).await;
        assert_eq!(encoded, None);
        assert_eq!(to_bytes(body, 64 * 1024).await.unwrap(), script.as_bytes());
        let (_, encoded, _) = fetch("/", Some("gzip")).await;
        assert_eq!(encoded, None, "a body of one packet stays as it is");
        let drawing = format!("<svg>{}</svg>", "<path d=\"M0 0h10v10z\"/>".repeat(200));
        std::fs::write(dir.path().join("assets").join("logo.svg"), drawing).unwrap();
        let (_, encoded, _) = fetch("/assets/logo.svg", Some("gzip")).await;
        assert_eq!(encoded.unwrap(), "gzip");
        // packed formats are left alone; only listed types are compressed
        for name in ["photo.png", "font.woff2"] {
            std::fs::write(dir.path().join("assets").join(name), vec![7_u8; 8000]).unwrap();
            let (_, encoded, _) = fetch(&format!("/assets/{name}"), Some("gzip")).await;
            assert_eq!(encoded, None, "{name}");
        }
        let (headers, encoded, _) = fetch("/api/v1/events", Some("gzip, br")).await;
        assert_eq!(headers[header::CONTENT_TYPE], "text/event-stream");
        assert_eq!(encoded, None, "events must reach the page as they happen");
    }

    #[test]
    fn openapi_document_lists_routes_and_security() {
        let json = openapi_json().unwrap();
        assert!(json.contains("\"/api/v1/health\""));
        assert!(json.contains("\"/api/v1/auth/handoffs\""));
        assert!(json.contains("NULLRADIX API"));
        assert!(json.contains("\"Problem\""));
        assert!(json.contains("\"nullradix_session\""));
    }

    #[test]
    fn openapi_document_asks_for_the_tab_key_with_the_session() {
        let json: serde_json::Value = serde_json::from_str(&openapi_json().unwrap()).unwrap();
        let key = &json["components"]["securitySchemes"]["key"];
        assert_eq!(
            (
                key["type"].as_str(),
                key["in"].as_str(),
                key["name"].as_str()
            ),
            (Some("apiKey"), Some("header"), Some("x-nullradix-key"))
        );
        assert_eq!(
            json["security"],
            serde_json::json!([{ "bearer": [] }, { "session": [], "key": [] }])
        );
        let events = &json["paths"]["/api/v1/events"]["get"]["parameters"];
        assert!(
            events
                .as_array()
                .unwrap()
                .iter()
                .any(|param| param["name"] == "k")
        );
    }

    #[test]
    fn openapi_version_is_the_api_version() {
        let json: serde_json::Value = serde_json::from_str(&openapi_json().unwrap()).unwrap();
        assert_eq!(json["info"]["version"], API_VERSION.to_string());
    }
}
