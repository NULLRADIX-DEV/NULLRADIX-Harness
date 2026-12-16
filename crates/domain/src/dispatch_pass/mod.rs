//! What the dispatcher decides before it starts a ticket: readiness, profile, account, state.

mod account_choice;
mod attempts;
mod escalation;
mod known_tools;
mod label_keywords;
mod profile_choice;
mod readiness;
mod state;
mod team_label;
mod usage_estimate;
mod window;

pub use account_choice::{
    ACCOUNT_LABEL_PREFIX, AccountChoice, AccountChoiceInput, AccountReserve, AccountState,
    AllowedAccounts, FallbackProfile, FallbackUsed, Placement, UsageSnapshot, account_label,
    allowed_accounts, choose_account, choose_with_fallback, clock_text, fallback_for,
    place_fallback,
};
pub use attempts::{ABORT_PREFIX, failed_attempts, is_abort, is_abort_of};
pub use escalation::{
    AGENT_LABEL_PREFIX, LabelOverrides, escalate, label_agent, label_level, label_overrides,
    label_problem,
};
pub use known_tools::known_tools;
pub use label_keywords::label_keywords;
pub(crate) use profile_choice::ESTIMATE_WHY;
pub use profile_choice::{
    PROFILE_LABEL_PREFIX, ProfileChoice, ProfileReason, RunAgent, choose_profile, plan_estimate,
    plan_file_count, run_agent,
};
pub use readiness::{
    BuildEstimate, EstimateFacts, NotReady, ReadinessFacts, ReadinessMode, RepositoryFact,
    estimator_runs, level_fixed, not_ready,
};
pub use state::{
    DispatcherPhase, DispatcherState, DispatcherStateRecord, IdleReason, idle_reason, phase,
};
pub use team_label::{TEAM_LABEL_PREFIX, TEAM_SINGLE, team_label};
pub use usage_estimate::{
    EstimatedReserve, MAX_SAMPLES, MIN_SAMPLES, ReserveFor, RunningWork, UsageSample,
    estimate_reserve, pending_reserve,
};
pub use window::minutes_of_day;
