//! Accounts of dispatcher runs: choice, pauses until a reset, usage samples.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use nullradix_domain::{
    Account, AccountChoice, AccountChoiceInput, AccountReserve, AccountState, AgentKind,
    AllowedAccounts, DispatchRun, DispatcherConfig, EstimatedReserve, FallbackProfile,
    FallbackUsed, Id, Placement, ProfileChoice, ReserveFor, Run, RunKind, RunningWork, Timestamp,
    UsageSample, UsageSnapshot, allowed_accounts, choose_account, estimate_reserve, fallback_for,
    label_overrides, pending_reserve, place_fallback, run_agent,
};
use parking_lot::Mutex;
use strum::{EnumString, IntoStaticStr};
use uuid::Uuid;

use super::agent_holds::{AgentHolds, agent_command};
use super::state::DispatcherStateService;
use crate::accounts::AccountService;
use crate::budgets::BudgetService;
use crate::runs::RunService;
use crate::usage::{AccountStatus, AccountUsage, UsageService};
use crate::{AppError, Change, ChangeSignal, Clock, IdGenerator};

/// Longest a pause may run ahead; a week's limit resets within a week.
pub const MAX_PAUSE_DAYS: u64 = 14;

/// How many past samples the reserve estimate reads at most.
pub const SAMPLE_LIMIT: u32 = 500;

/// How often a choice is made again after a pause turned up while it was made.
const CHOICE_ATTEMPTS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, IntoStaticStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum PauseReason {
    UsageLimit,
    AuthMissing,
    Manual,
}

impl PauseReason {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// An account the choice skips until `until`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountPause {
    pub account: Id<Account>,
    pub until: Timestamp,
    pub reason: PauseReason,
    /// The run whose outcome caused the pause.
    pub run: Option<Id<Run>>,
    pub created_at: Timestamp,
}

#[async_trait]
pub trait AccountPauseRepository: Send + Sync {
    /// Every stored pause, also the ended ones.
    async fn all(&self) -> Result<Vec<AccountPause>, AppError>;
    /// Stores the pause of its account, replacing an earlier one.
    async fn put(&self, pause: &AccountPause) -> Result<Change, AppError>;
    /// Removes the pause of an account; none when it had none.
    async fn remove(&self, account: Id<Account>, at: Timestamp)
    -> Result<Option<Change>, AppError>;
    /// Removes every pause and returns the accounts with one.
    async fn clear(&self, at: Timestamp) -> Result<Vec<Change>, AppError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, IntoStaticStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum SamplePhase {
    Start,
    End,
    Poll,
}

impl SamplePhase {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// One reading of the limits of an account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSample {
    pub id: Uuid,
    pub account: Id<Account>,
    pub run: Option<Id<Run>>,
    pub phase: SamplePhase,
    pub usage: UsageSnapshot,
    pub at: Timestamp,
}

#[async_trait]
pub trait UsageSampleRepository: Send + Sync {
    /// Stores a start or end row; a second one of the same run and phase is dropped.
    async fn record(&self, sample: &NewSample) -> Result<(), AppError>;
    /// Stores a reading only when it differs from the latest one of the account.
    async fn record_poll(&self, sample: &NewSample) -> Result<bool, AppError>;
    /// Runs with a start and an end row, oldest end first, the latest `limit` of them.
    async fn history(&self, limit: u32) -> Result<Vec<UsageSample>, AppError>;
    /// The start rows of these runs.
    async fn starts(&self, runs: &[Id<Run>]) -> Result<HashMap<Id<Run>, UsageSnapshot>, AppError>;
}

/// The limits and login of accounts as Anthropic and Claude's files say.
#[async_trait]
pub trait AccountLimits: Send + Sync {
    async fn status(&self, accounts: &[Account], fresh: bool) -> Vec<AccountStatus>;
    /// Whether each account has a login, read from Claude's files without asking Anthropic.
    async fn logged_in(&self, accounts: &[Account]) -> HashMap<Id<Account>, bool>;
}

#[async_trait]
impl AccountLimits for UsageService {
    async fn status(&self, accounts: &[Account], fresh: bool) -> Vec<AccountStatus> {
        UsageService::status(self, accounts, fresh).await
    }

    async fn logged_in(&self, accounts: &[Account]) -> HashMap<Id<Account>, bool> {
        UsageService::logged_in(self, accounts).await
    }
}

#[must_use]
pub fn pause_invalid(message: &str) -> AppError {
    AppError::invalid("account-pause-invalid", message.to_owned())
}

/// Pauses and resumes accounts for the choice.
pub struct AccountPauses {
    repository: Arc<dyn AccountPauseRepository>,
    accounts: Arc<AccountService>,
    state: Arc<DispatcherStateService>,
    clock: Arc<dyn Clock>,
    signal: ChangeSignal,
}

impl std::fmt::Debug for AccountPauses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountPauses").finish_non_exhaustive()
    }
}

impl AccountPauses {
    #[must_use]
    pub fn new(
        repository: Arc<dyn AccountPauseRepository>,
        accounts: Arc<AccountService>,
        state: Arc<DispatcherStateService>,
        clock: Arc<dyn Clock>,
        signal: ChangeSignal,
    ) -> Self {
        Self {
            repository,
            accounts,
            state,
            clock,
            signal,
        }
    }

    /// The pauses not ended yet.
    pub async fn active(&self) -> Result<Vec<AccountPause>, AppError> {
        let now = self.clock.now();
        let mut pauses = self.repository.all().await?;
        pauses.retain(|pause| pause.until > now);
        Ok(pauses)
    }

    /// Keeps runs off the account until `until`; the pause of the account is replaced.
    pub async fn pause_account(
        &self,
        account: Id<Account>,
        until: Timestamp,
        reason: PauseReason,
        run: Option<Id<Run>>,
    ) -> Result<AccountPause, AppError> {
        let now = self.clock.now();
        if until <= now {
            return Err(pause_invalid("the pause must end in the future"));
        }
        let latest = now
            .checked_add(Duration::from_hours(MAX_PAUSE_DAYS * 24))
            .ok_or_else(|| pause_invalid("the pause ends too far ahead"))?;
        if until > latest {
            return Err(pause_invalid(&format!(
                "the pause must end within {MAX_PAUSE_DAYS} days"
            )));
        }
        self.accounts.get(account).await?;
        let pause = AccountPause {
            account,
            until,
            reason,
            run,
            created_at: now,
        };
        let change = self.repository.put(&pause).await?;
        self.signal.notify(&change);
        Ok(pause)
    }

    /// Lets runs use the account again; a dispatcher paused as a whole only for it resumes too.
    pub async fn resume_account(&self, account: Id<Account>) -> Result<bool, AppError> {
        self.accounts.get(account).await?;
        let Some(change) = self.repository.remove(account, self.clock.now()).await? else {
            return Ok(false);
        };
        self.signal.notify(&change);
        self.state.resume().await?;
        Ok(true)
    }

    /// Ends every account pause, as resuming the dispatcher does.
    pub async fn resume_all(&self) -> Result<(), AppError> {
        for change in self.repository.clear(self.clock.now()).await? {
            self.signal.notify(&change);
        }
        Ok(())
    }
}

/// What a run asks of the account choice.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccountRequest {
    pub allowed: AllowedAccounts,
    /// Only accounts of the kind this agent logs in with come into question.
    pub agent: AgentKind,
    /// The profile the run starts with; side runs have none and reserve nothing.
    pub profile: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Where the run goes when every account of its agent is out.
    pub fallback: Option<FallbackRequest>,
}

/// The fallback profile of a run: its agent, accounts, model and effort.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FallbackRequest {
    pub profile: String,
    pub agent: AgentKind,
    pub allowed: AllowedAccounts,
    pub model: Option<String>,
    pub effort: Option<String>,
}

impl AccountRequest {
    /// The request of a ticket run with its profile choice and labels.
    #[must_use]
    pub fn for_ticket(
        config: &DispatcherConfig,
        choice: &ProfileChoice,
        labels: &[String],
    ) -> Self {
        let resolved = run_agent(config, &choice.profile, labels);
        let profile = config
            .profile(&choice.profile)
            .map(|found| super::invocation::resolved_profile(found, &resolved));
        Self {
            allowed: allowed_accounts(config, choice, labels),
            agent: resolved.agent,
            profile: Some(choice.profile.clone()),
            model: profile
                .as_ref()
                .and_then(|profile| super::invocation::agent_model(config, profile)),
            effort: profile
                .as_ref()
                .and_then(|profile| super::invocation::agent_effort(config, profile)),
            fallback: None,
        }
    }

    /// Adds the fallback profile of a ticket run; labels naming an agent or account pin the run.
    #[must_use]
    pub fn with_fallback(
        mut self,
        config: &DispatcherConfig,
        profile: &str,
        labels: &[String],
    ) -> Self {
        let Some(next) = fallback_for(config, profile, labels) else {
            return self;
        };
        let name = next.name.to_owned();
        let Some(found) = config.profile(&name) else {
            return self;
        };
        let resolved = run_agent(config, &name, labels);
        let run = super::invocation::resolved_profile(found, &resolved);
        let overrides = label_overrides(config, labels, resolved.agent);
        self.fallback = Some(FallbackRequest {
            profile: name,
            agent: next.agent,
            allowed: next.allowed,
            model: overrides
                .model
                .or_else(|| super::invocation::agent_model(config, &run)),
            effort: overrides
                .effort
                .or_else(|| super::invocation::agent_effort(config, &run)),
        });
        self
    }

    /// The request of the fallback profile once a run went there; it has no fallback of its own.
    #[must_use]
    pub fn switched_to(&self, used: &FallbackUsed) -> Option<Self> {
        let next = self
            .fallback
            .as_ref()
            .filter(|next| next.profile == used.profile)?;
        Some(Self {
            allowed: next.allowed.clone(),
            agent: next.agent,
            profile: Some(next.profile.clone()),
            model: next.model.clone(),
            effort: next.effort.clone(),
            fallback: None,
        })
    }

    /// The request of a run without a ticket: the profile's accounts, agent, model and effort.
    #[must_use]
    pub fn for_profile(config: &DispatcherConfig, profile: &str) -> Self {
        let Some(found) = config.profile(profile) else {
            return Self::default();
        };
        let resolved = run_agent(config, profile, &[]);
        let run = super::invocation::resolved_profile(found, &resolved);
        Self {
            allowed: AllowedAccounts {
                slugs: found.accounts.clone(),
                from: (!found.accounts.is_empty()).then(|| format!("profile {profile}")),
            },
            agent: resolved.agent,
            profile: None,
            model: super::invocation::agent_model(config, &run),
            effort: super::invocation::agent_effort(config, &run),
            fallback: None,
        }
    }
}

/// The account a run starts with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chosen {
    pub account: Id<Account>,
    pub slug: String,
    /// Why this account, for the start comment.
    pub why: String,
    pub snapshot: UsageSnapshot,
    /// Set when the account belongs to the fallback profile of the request.
    pub fallback: Option<FallbackUsed>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountPick {
    Picked(Chosen),
    Waiting {
        reason: String,
        resume_at: Option<Timestamp>,
    },
}

/// A start keeps the readings; a preview reads without writing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickMode {
    Start,
    Preview,
}

pub struct AccountPicker {
    accounts: Arc<AccountService>,
    limits: Arc<dyn AccountLimits>,
    pauses: Arc<AccountPauses>,
    samples: Arc<dyn UsageSampleRepository>,
    runs: Arc<RunService>,
    budgets: Arc<BudgetService>,
    clock: Arc<dyn Clock>,
    ids: Arc<dyn IdGenerator>,
    /// Picks whose run does not exist yet, by ticket; they count as work under way.
    held: Mutex<HashMap<String, RunningWork>>,
    /// Agents whose program is missing.
    holds: Arc<AgentHolds>,
}

/// What a choice looks at, besides the request and the configuration.
struct Inputs<'a> {
    accounts: &'a [Account],
    states: &'a HashMap<Id<Account>, AccountState>,
    pending: &'a HashMap<Id<Account>, AccountReserve>,
    reserve: AccountReserve,
    now: Timestamp,
}

/// The fallback profile of a choice with the reserve of its own agent.
struct Fallback {
    name: String,
    agent: AgentKind,
    allowed: AllowedAccounts,
    estimate: EstimatedReserve,
}

/// The fixed buffer a reserve falls back to.
const fn buffer(config: &DispatcherConfig) -> AccountReserve {
    AccountReserve {
        five_hour: config.account_reserve_five_hour,
        week: config.account_reserve_week,
    }
}

/// What one or many choices of a pass read: accounts, readings, history and work under way.
pub struct PickContext {
    accounts: Vec<Account>,
    states: HashMap<Id<Account>, AccountState>,
    samples: Vec<UsageSample>,
    running: Vec<RunningWork>,
    /// Readings of accounts of a fallback agent, read when a first choice waited.
    fallback_states: Mutex<HashMap<Id<Account>, AccountState>>,
}

impl std::fmt::Debug for AccountPicker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountPicker").finish_non_exhaustive()
    }
}

/// Everything a picker works with.
pub struct PickerParts {
    pub accounts: Arc<AccountService>,
    pub limits: Arc<dyn AccountLimits>,
    pub pauses: Arc<AccountPauses>,
    pub samples: Arc<dyn UsageSampleRepository>,
    pub runs: Arc<RunService>,
    pub budgets: Arc<BudgetService>,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
}

/// The numbers of an available reading, as the choice sees them.
fn snapshot_of(usage: &AccountUsage) -> UsageSnapshot {
    if !usage.available() {
        return UsageSnapshot::default();
    }
    UsageSnapshot {
        five_hour: usage.five_hour.map(|window| i64::from(window.percent)),
        seven_day: usage.seven_day.map(|window| i64::from(window.percent)),
        five_hour_resets_at: usage.five_hour.and_then(|window| window.resets_at),
        seven_day_resets_at: usage.seven_day.and_then(|window| window.resets_at),
    }
}

impl AccountPicker {
    #[must_use]
    pub fn new(parts: PickerParts) -> Self {
        Self {
            accounts: parts.accounts,
            limits: parts.limits,
            pauses: parts.pauses,
            samples: parts.samples,
            runs: parts.runs,
            budgets: parts.budgets,
            clock: parts.clock,
            ids: parts.ids,
            held: Mutex::default(),
            holds: Arc::default(),
        }
    }

    /// The agents held back for a missing program.
    #[must_use]
    pub const fn holds(&self) -> &Arc<AgentHolds> {
        &self.holds
    }

    /// Counts a pick whose run starts later, as work under way until `release`.
    pub fn hold(&self, ticket: &str, chosen: &Chosen, request: &AccountRequest) {
        let Some(profile) = &request.profile else {
            return;
        };
        self.held.lock().insert(
            ticket.to_owned(),
            RunningWork {
                account: chosen.account,
                profile: profile.clone(),
                agent: request.agent,
                model: request.model.clone(),
                effort: request.effort.clone(),
                start: chosen.snapshot,
            },
        );
    }

    /// Ends the hold of a ticket.
    pub fn release(&self, ticket: &str) {
        self.held.lock().remove(ticket);
    }

    /// The pauses, for callers showing or setting them.
    #[must_use]
    pub const fn pauses(&self) -> &Arc<AccountPauses> {
        &self.pauses
    }

    /// Reads what choices need; with a request only its accounts are asked, else all.
    pub async fn load(
        &self,
        request: Option<&AccountRequest>,
        mode: PickMode,
    ) -> Result<PickContext, AppError> {
        let accounts = self.accounts.list().await?;
        let asked: Vec<Account> = accounts
            .iter()
            .filter(|account| request.is_none_or(|request| allows(&request.allowed, account)))
            .cloned()
            .collect();
        let mut states = self
            .read_states(
                &accounts,
                &asked,
                request.map(|request| request.agent),
                mode,
            )
            .await;
        for (account, reason) in self.budgets.holds_now().await?.accounts {
            states.entry(account).or_default().budget = Some(reason);
        }
        // a failed read falls back to the fixed buffer rather than failing the start
        let samples = self
            .samples
            .history(SAMPLE_LIMIT)
            .await
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "cannot read the usage history");
                Vec::new()
            });
        let mut running = self.running_work().await.unwrap_or_else(|error| {
            tracing::warn!(%error, "cannot read the runs under way");
            Vec::new()
        });
        running.extend(self.held.lock().values().cloned());
        Ok(PickContext {
            accounts,
            states,
            samples,
            running,
            fallback_states: Mutex::default(),
        })
    }

    /// Picks the account of a run, or says why none is free.
    pub async fn pick(
        &self,
        request: &AccountRequest,
        config: &DispatcherConfig,
        mode: PickMode,
    ) -> Result<AccountPick, AppError> {
        let context = self.load(Some(request), mode).await?;
        self.pick_in(&context, request, config, mode).await
    }

    /// Picks from what `load` read.
    pub async fn pick_in(
        &self,
        context: &PickContext,
        request: &AccountRequest,
        config: &DispatcherConfig,
        mode: PickMode,
    ) -> Result<AccountPick, AppError> {
        if let Some(text) = self.held_reason(request.agent, config) {
            return Ok(AccountPick::Waiting {
                reason: text,
                resume_at: None,
            });
        }
        let accounts = &context.accounts;
        let mut states = context.states.clone();
        let (reserve, estimate, mut pending) = Self::reserves(request, config, context);
        // a fallback whose program is missing is no way out
        let wanted = request
            .fallback
            .as_ref()
            .filter(|wanted| self.held_reason(wanted.agent, config).is_none());
        let mut next: Option<Fallback> = None;
        for _ in 0..CHOICE_ATTEMPTS {
            let pauses = self.pauses.active().await?;
            for pause in &pauses {
                states.entry(pause.account).or_default().paused_until = Some(pause.until);
            }
            let first = choose_account(&Self::choice_input(
                request,
                config,
                &Inputs {
                    accounts,
                    states: &states,
                    pending: &pending,
                    reserve,
                    now: self.clock.now(),
                },
            ));
            let mut placement = Placement {
                choice: first.clone(),
                fallback: None,
            };
            if let (AccountChoice::Waiting { .. }, Some(wanted)) = (&first, wanted) {
                // the accounts of the other agent are only read when they are needed
                if next.is_none() {
                    let (opened, own) = self
                        .open_fallback(context, wanted, config, mode, &mut states)
                        .await;
                    pending = own;
                    next = Some(opened);
                }
                if let Some(next) = &next {
                    placement = place_fallback(
                        &Self::choice_input(
                            request,
                            config,
                            &Inputs {
                                accounts,
                                states: &states,
                                pending: &pending,
                                reserve,
                                now: self.clock.now(),
                            },
                        ),
                        first,
                        Some(&FallbackProfile {
                            name: &next.name,
                            agent: next.agent,
                            allowed: next.allowed.clone(),
                            reserve: next.estimate.reserve,
                        }),
                    );
                }
            }
            match placement.choice {
                AccountChoice::Waiting { reason, resume_at } => {
                    return Ok(AccountPick::Waiting { reason, resume_at });
                }
                AccountChoice::Picked {
                    account,
                    slug,
                    why,
                    snapshot,
                } => {
                    // a pause coming in while the choice was made keeps the run off that account
                    if mode == PickMode::Start && self.paused_since(account, &pauses).await? {
                        continue;
                    }
                    let (reserve, estimate) = match (&placement.fallback, &next) {
                        (Some(_), Some(next)) => (next.estimate.reserve, Some(&next.estimate)),
                        _ => (reserve, estimate.as_ref()),
                    };
                    return Ok(AccountPick::Picked(Chosen {
                        account,
                        slug,
                        why: with_reserve(&why, reserve, estimate),
                        snapshot,
                        fallback: placement.fallback,
                    }));
                }
            }
        }
        Ok(AccountPick::Waiting {
            reason: String::from("the accounts keep changing, try again"),
            resume_at: None,
        })
    }

    /// Why runs of the agent wait: its program was missing and the hold lasts.
    fn held_reason(&self, agent: AgentKind, config: &DispatcherConfig) -> Option<String> {
        self.holds
            .active(agent, self.clock.now(), agent_command(config, agent))
    }

    /// Reads the accounts of the fallback profile into the readings; sizes its reserve.
    async fn open_fallback(
        &self,
        context: &PickContext,
        wanted: &FallbackRequest,
        config: &DispatcherConfig,
        mode: PickMode,
        states: &mut HashMap<Id<Account>, AccountState>,
    ) -> (Fallback, HashMap<Id<Account>, AccountReserve>) {
        let read = self.read_fallback(context, wanted, mode).await;
        for (account, state) in read {
            let known = states.entry(account).or_default();
            known.logged_in = state.logged_in;
            known.usage = state.usage;
        }
        let pending = pending_reserve(&context.running, &context.samples, buffer(config), states);
        (Self::fallback_of(wanted, config, context), pending)
    }

    fn choice_input<'a>(
        request: &'a AccountRequest,
        config: &DispatcherConfig,
        inputs: &Inputs<'a>,
    ) -> AccountChoiceInput<'a> {
        AccountChoiceInput {
            allowed: &request.allowed,
            agent: request.agent,
            accounts: inputs.accounts,
            states: inputs.states,
            strategy: config.account_strategy,
            limit_percent: config.account_limit_percent,
            now: inputs.now,
            reserve: inputs.reserve,
            pending: inputs.pending,
            reset_grace_minutes: config.account_reset_grace_minutes,
        }
    }

    /// Logins and limits of the accounts the fallback profile may use; each is read once a pass.
    async fn read_fallback(
        &self,
        context: &PickContext,
        wanted: &FallbackRequest,
        mode: PickMode,
    ) -> HashMap<Id<Account>, AccountState> {
        let asked: Vec<Account> = context
            .accounts
            .iter()
            .filter(|account| allows(&wanted.allowed, account))
            .cloned()
            .collect();
        let missing: Vec<Account> = {
            let known = context.fallback_states.lock();
            asked
                .iter()
                .filter(|account| !known.contains_key(&account.id()))
                .cloned()
                .collect()
        };
        if !missing.is_empty() {
            let read = self
                .read_states(&context.accounts, &missing, Some(wanted.agent), mode)
                .await;
            let mut known = context.fallback_states.lock();
            for account in &missing {
                known
                    .entry(account.id())
                    .or_insert_with(|| read.get(&account.id()).cloned().unwrap_or_default());
            }
        }
        let known = context.fallback_states.lock();
        asked
            .iter()
            .filter_map(|account| Some((account.id(), known.get(&account.id())?.clone())))
            .collect()
    }

    /// The reserve of the fallback profile from the samples of its own agent.
    fn fallback_of(
        wanted: &FallbackRequest,
        config: &DispatcherConfig,
        context: &PickContext,
    ) -> Fallback {
        let estimate = estimate_reserve(
            &context.samples,
            &ReserveFor {
                profile: &wanted.profile,
                agent: wanted.agent,
                model: wanted.model.as_deref(),
                effort: wanted.effort.as_deref(),
            },
            buffer(config),
        );
        Fallback {
            name: wanted.profile.clone(),
            agent: wanted.agent,
            allowed: wanted.allowed.clone(),
            estimate,
        }
    }

    /// Whether the account has a pause the pauses read before did not show.
    async fn paused_since(
        &self,
        account: Id<Account>,
        seen: &[AccountPause],
    ) -> Result<bool, AppError> {
        let known = seen.iter().find(|pause| pause.account == account);
        Ok(self
            .pauses
            .active()
            .await?
            .iter()
            .any(|pause| pause.account == account && Some(pause) != known))
    }

    /// Checks a chosen account is still free just before its run starts, else chooses again.
    pub async fn confirm(
        &self,
        chosen: &Chosen,
        request: &AccountRequest,
        config: &DispatcherConfig,
    ) -> Result<AccountPick, AppError> {
        let paused = self
            .pauses
            .active()
            .await?
            .iter()
            .any(|pause| pause.account == chosen.account);
        if paused {
            return Ok(match self.pick(request, config, PickMode::Start).await? {
                // the run was prepared for another profile; the next pass chooses again
                AccountPick::Picked(again) if again.fallback != chosen.fallback => {
                    AccountPick::Waiting {
                        reason: String::from("the account was paused, the run is chosen again"),
                        resume_at: None,
                    }
                }
                other => other,
            });
        }
        Ok(AccountPick::Picked(chosen.clone()))
    }

    /// Logins and limits of the asked accounts, kept as samples when a run starts.
    async fn read_states(
        &self,
        all: &[Account],
        asked: &[Account],
        agent: Option<AgentKind>,
        mode: PickMode,
    ) -> HashMap<Id<Account>, AccountState> {
        // sharing out matters among the accounts of the agent that runs
        let of_agent = |list: &[Account]| -> Vec<Account> {
            list.iter()
                .filter(|account| agent.is_none_or(|agent| account.kind() == agent.account_kind()))
                .cloned()
                .collect()
        };
        let (all, asked) = (of_agent(all), of_agent(asked));
        let (all, asked) = (all.as_slice(), asked.as_slice());
        // limits are only asked once there is something to share out or an account has a ceiling
        let enabled = all.iter().filter(|account| account.enabled());
        let multi = enabled.clone().count() > 1
            || enabled.into_iter().any(|account| {
                account.limit_five_hour().is_some() || account.limit_week().is_some()
            });
        let mut states = HashMap::new();
        if !multi {
            // a folder without a login must not start a run; the default has the server's
            let own: Vec<Account> = asked
                .iter()
                .filter(|account| account.enabled() && account.config_dir().is_some())
                .cloned()
                .collect();
            for (account, logged_in) in self.limits.logged_in(&own).await {
                states.insert(
                    account,
                    AccountState {
                        logged_in: Some(logged_in),
                        ..AccountState::default()
                    },
                );
            }
            return states;
        }
        for status in self.limits.status(asked, false).await {
            let usage = snapshot_of(&status.usage);
            if mode == PickMode::Start && status.usage.available() {
                self.record(None, status.account, SamplePhase::Poll, usage)
                    .await;
            }
            states.insert(
                status.account,
                AccountState {
                    logged_in: Some(status.logged_in),
                    usage,
                    ..AccountState::default()
                },
            );
        }
        states
    }

    /// The reserve of the run, how it was estimated, and what runs under way still need.
    fn reserves(
        request: &AccountRequest,
        config: &DispatcherConfig,
        context: &PickContext,
    ) -> (
        AccountReserve,
        Option<EstimatedReserve>,
        HashMap<Id<Account>, AccountReserve>,
    ) {
        let Some(profile) = &request.profile else {
            return (AccountReserve::default(), None, HashMap::new());
        };
        let fallback = buffer(config);
        let own = estimate_reserve(
            &context.samples,
            &ReserveFor {
                profile,
                agent: request.agent,
                model: request.model.as_deref(),
                effort: request.effort.as_deref(),
            },
            fallback,
        );
        let pending = pending_reserve(
            &context.running,
            &context.samples,
            fallback,
            &context.states,
        );
        (own.reserve, Some(own), pending)
    }

    /// Work runs under way with the use of their account at their start.
    async fn running_work(&self) -> Result<Vec<RunningWork>, AppError> {
        let active = self.runs.active().await?;
        let work: Vec<(Id<Run>, Id<Account>, &DispatchRun)> = active
            .iter()
            .filter_map(|run| {
                let dispatch = run.dispatch()?;
                let account = dispatch.account.map(Id::from_uuid)?;
                (dispatch.kind == RunKind::Work).then_some((run.id(), account, dispatch))
            })
            .collect();
        let ids: Vec<Id<Run>> = work.iter().map(|(id, ..)| *id).collect();
        let starts = self.samples.starts(&ids).await?;
        Ok(work
            .into_iter()
            .filter_map(|(id, account, dispatch)| {
                Some(RunningWork {
                    account,
                    profile: dispatch.profile.name.clone(),
                    agent: dispatch.profile.agent,
                    model: dispatch.profile.model.clone(),
                    effort: dispatch.profile.effort.clone(),
                    start: *starts.get(&id)?,
                })
            })
            .collect())
    }

    /// Keeps how full the account was when the run started.
    pub async fn record_start(&self, run: Id<Run>, chosen: &Chosen) {
        self.record(
            Some(run),
            chosen.account,
            SamplePhase::Start,
            chosen.snapshot,
        )
        .await;
    }

    /// Keeps how full the account is when the run ended; the evaluation of runs calls it.
    pub async fn record_end(&self, run: Id<Run>, account: Id<Account>) {
        let Ok(account) = self.accounts.get(account).await else {
            return;
        };
        let Some(status) = self.limits.status(&[account], true).await.pop() else {
            return;
        };
        if !status.usage.available() {
            return;
        }
        self.record(
            Some(run),
            status.account,
            SamplePhase::End,
            snapshot_of(&status.usage),
        )
        .await;
    }

    async fn record(
        &self,
        run: Option<Id<Run>>,
        account: Id<Account>,
        phase: SamplePhase,
        usage: UsageSnapshot,
    ) {
        let sample = NewSample {
            id: self.ids.next_uuid(),
            account,
            run,
            phase,
            usage,
            at: self.clock.now(),
        };
        let stored = match phase {
            SamplePhase::Poll => self.samples.record_poll(&sample).await.map(|_| ()),
            SamplePhase::Start | SamplePhase::End => self.samples.record(&sample).await,
        };
        if let Err(error) = stored {
            tracing::warn!(%error, "cannot keep a usage sample");
        }
    }
}

fn allows(allowed: &AllowedAccounts, account: &Account) -> bool {
    allowed.slugs.is_empty()
        || allowed
            .slugs
            .iter()
            .any(|slug| slug == account.slug().as_str())
}

/// The reason text with the reserve and expected duration the ticket view reads.
fn with_reserve(why: &str, reserve: AccountReserve, estimate: Option<&EstimatedReserve>) -> String {
    let Some(estimate) = estimate else {
        return why.to_owned();
    };
    let minutes = estimate.minutes.map_or_else(String::new, |minutes| {
        format!("; duration about {minutes} min")
    });
    format!(
        "{why}; reserve 5 h {} %, week {} % ({}){minutes}",
        reserve.five_hour, reserve.week, estimate.source
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reason_carries_the_reserve_and_the_duration() {
        let estimate = EstimatedReserve {
            reserve: AccountReserve {
                five_hour: 4,
                week: 1,
            },
            source: String::from("buffer"),
            minutes: Some(12),
        };
        let reserve = AccountReserve {
            five_hour: 4,
            week: 1,
        };
        assert_eq!(
            with_reserve("all accounts -> max", reserve, Some(&estimate)),
            "all accounts -> max; reserve 5 h 4 %, week 1 % (buffer); duration about 12 min"
        );
        assert_eq!(with_reserve("why", reserve, None), "why");
    }

    fn config_with_fallback() -> DispatcherConfig {
        let mut config = DispatcherConfig::default();
        let first = config.profiles[0].name.clone();
        let second = config.profiles[1].name.clone();
        config.profiles[0].agent = AgentKind::Codex;
        config.profiles[0].model = None;
        config.profiles[0].effort = None;
        config.profiles[0].fallback = Some(second.clone());
        assert_ne!(first, second);
        config
    }

    #[test]
    fn a_request_names_the_fallback_profile_with_its_own_agent_and_model() {
        let config = config_with_fallback();
        let (first, second) = (&config.profiles[0], &config.profiles[1]);
        let request = AccountRequest {
            agent: AgentKind::Codex,
            ..AccountRequest::default()
        }
        .with_fallback(&config, &first.name, &[]);
        let next = request.fallback.as_ref().unwrap();
        assert_eq!(next.profile, second.name);
        assert_eq!(next.agent, second.agent);
        assert_eq!(
            next.model,
            super::super::invocation::agent_model(&config, second)
        );
        let used = FallbackUsed {
            profile: second.name.clone(),
            agent: second.agent,
        };
        let switched = request.switched_to(&used).unwrap();
        assert_eq!(switched.profile.as_deref(), Some(second.name.as_str()));
        assert_eq!(switched.fallback, None);
        let other = FallbackUsed {
            profile: String::from("nope"),
            agent: second.agent,
        };
        assert_eq!(request.switched_to(&other), None);
    }

    #[test]
    fn the_reserve_of_the_fallback_comes_from_the_samples_of_its_own_agent() {
        let config = config_with_fallback();
        let second = config.profiles[1].clone();
        let request =
            AccountRequest::default().with_fallback(&config, &config.profiles[0].name, &[]);
        let wanted = request.fallback.as_ref().unwrap();
        let snapshot = |five: i64| UsageSnapshot {
            five_hour: Some(five),
            seven_day: Some(five),
            five_hour_resets_at: Some(Timestamp::from_millis(10_000_000)),
            seven_day_resets_at: Some(Timestamp::from_millis(10_000_000)),
        };
        let sample = |agent: AgentKind, used: i64| UsageSample {
            profile: second.name.clone(),
            agent,
            model: wanted.model.clone(),
            effort: wanted.effort.clone(),
            started_at: Timestamp::from_millis(0),
            ended_at: Timestamp::from_millis(600_000),
            before: snapshot(10),
            after: snapshot(10 + used),
        };
        let mut samples: Vec<UsageSample> = (0..5).map(|_| sample(second.agent, 7)).collect();
        samples.extend((0..5).map(|_| sample(AgentKind::Codex, 30)));
        let context = PickContext {
            accounts: Vec::new(),
            states: HashMap::new(),
            samples,
            running: Vec::new(),
            fallback_states: Mutex::default(),
        };
        let fallback = AccountPicker::fallback_of(wanted, &config, &context);
        assert_eq!(fallback.estimate.reserve.five_hour, 7);
        assert_eq!(fallback.estimate.minutes, Some(10));
        assert!(fallback.estimate.source.starts_with("from 5 runs"));
    }

    #[test]
    fn labels_naming_an_agent_or_an_account_leave_no_fallback() {
        let config = config_with_fallback();
        let name = config.profiles[0].name.clone();
        for label in ["agent:codex", "account:max"] {
            let request =
                AccountRequest::default().with_fallback(&config, &name, &[label.to_owned()]);
            assert_eq!(request.fallback, None, "{label}");
        }
    }

    #[test]
    fn pause_reasons_use_the_stored_spelling() {
        assert_eq!(PauseReason::UsageLimit.as_str(), "usage-limit");
        assert_eq!(PauseReason::AuthMissing.as_str(), "auth-missing");
        assert_eq!("manual".parse::<PauseReason>(), Ok(PauseReason::Manual));
        assert_eq!(SamplePhase::Poll.as_str(), "poll");
    }

    #[test]
    fn an_unavailable_reading_knows_nothing() {
        let usage = AccountUsage::unavailable(crate::usage::UsageReason::NoLogin, None);
        assert_eq!(snapshot_of(&usage), UsageSnapshot::default());
    }
}
