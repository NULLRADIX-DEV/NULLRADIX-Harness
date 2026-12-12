//! Budgets: spending limits per local day or month, shown with how far the spend has come.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use nullradix_domain::{
    Account, BUDGETS_MAX, Budget, BudgetLimits, BudgetPeriod, BudgetProblem, BudgetScope,
    BudgetStanding, BudgetState, Id, LimitChange, PeriodBounds, Project, Spend, Timestamp, Version,
    leading, local_day_of, period_days, standing,
};
use parking_lot::Mutex;

use crate::accounts::AccountRepository;
use crate::dispatch::local_time::{LocalTime, local_day_start};
use crate::notifier::{Notice, NoticeKind, NoticeSubject, Notifier};
use crate::projects::ProjectRepository;
use crate::{AppError, Change, ChangeSignal, Clock, FieldProblem, IdGenerator};

/// How an insert ended.
#[derive(Debug)]
pub enum BudgetInsert {
    Inserted(Change),
    /// A budget of the same scope and period exists.
    Duplicate,
    /// The project or account of the scope was removed meanwhile.
    MissingTarget,
    /// The most budgets are stored already.
    TooMany,
}

/// How a version-guarded write ended.
#[derive(Debug)]
pub enum BudgetWrite {
    Written(Change),
    /// The stored budget has another version.
    Stale,
    Missing,
}

#[async_trait]
pub trait BudgetRepository: Send + Sync {
    async fn list(&self) -> Result<Vec<Budget>, AppError>;
    async fn get(&self, id: Id<Budget>) -> Result<Option<Budget>, AppError>;
    /// Stores `budget` unless its scope and period are taken or `max` budgets exist.
    async fn insert(&self, budget: &Budget, max: usize) -> Result<BudgetInsert, AppError>;
    /// Stores `next` if the stored row still has version `expected`.
    async fn update(&self, next: &Budget, expected: Version) -> Result<BudgetWrite, AppError>;
    async fn delete(
        &self,
        id: Id<Budget>,
        expected: Version,
        at: Timestamp,
    ) -> Result<BudgetWrite, AppError>;
}

/// What runs cost, read from the run records.
#[async_trait]
pub trait BudgetSpend: Send + Sync {
    /// The runs of `scope` from `from` up to `until`; a project scope needs its key.
    async fn spend(
        &self,
        scope: BudgetScope,
        project_key: Option<&str>,
        from: Timestamp,
        until: Timestamp,
    ) -> Result<Spend, AppError>;
}

#[must_use]
pub fn budget_not_found(id: Id<Budget>) -> AppError {
    AppError::not_found("budget-not-found", format!("budget {id} does not exist"))
}

#[must_use]
pub fn budget_needs_person() -> AppError {
    AppError::forbidden(
        "budget-needs-person",
        "budgets stay with the person: change them in the app or in a terminal outside the run",
    )
}

#[must_use]
pub fn budget_not_reached(id: Id<Budget>) -> AppError {
    AppError::conflict(
        "budget-not-reached",
        format!("budget {id} has not reached its limit, so there is nothing to release"),
    )
}

fn duplicate(scope: BudgetScope, period: BudgetPeriod) -> AppError {
    AppError::conflict(
        "budget-duplicate",
        format!(
            "there is already a {} budget for {}",
            period.as_str(),
            match scope {
                BudgetScope::All => "all runs",
                BudgetScope::Project(_) => "this project",
                BudgetScope::Account(_) => "this account",
            }
        ),
    )
}

fn too_many() -> AppError {
    AppError::conflict(
        "budget-too-many",
        format!("at most {BUDGETS_MAX} budgets are kept, delete one first"),
    )
}

fn invalid(problems: &[BudgetProblem]) -> AppError {
    let message = problems
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ");
    AppError::invalid("budget-invalid", message).with_fields(
        problems
            .iter()
            .map(|problem| FieldProblem {
                field: problem.field.to_owned(),
                message: problem.message.clone(),
            })
            .collect(),
    )
}

/// The refusal for a scope whose project or account does not exist.
fn target_problem(scope: BudgetScope) -> Option<BudgetProblem> {
    match scope {
        BudgetScope::All => None,
        BudgetScope::Project(_) => {
            Some(BudgetProblem::new("projectId", "there is no such project"))
        }
        BudgetScope::Account(_) => {
            Some(BudgetProblem::new("accountId", "there is no such account"))
        }
    }
}

/// What a request to create a budget says; text as it came in.
#[derive(Debug, Clone, Copy)]
pub struct NewBudget<'a> {
    pub scope: &'a str,
    pub project_id: Option<Id<Project>>,
    pub account_id: Option<Id<Account>>,
    pub period: &'a str,
    pub limit_usd: Option<f64>,
    pub limit_tokens: Option<i64>,
}

/// What a request to change a budget says.
#[derive(Debug, Clone, Copy)]
pub struct BudgetChanges {
    pub limit_usd: LimitChange<f64>,
    pub limit_tokens: LimitChange<i64>,
}

/// Key and name of the project a budget counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRef {
    pub key: String,
    pub name: String,
}

/// A budget with the names of its scope and its standing in the current period.
#[derive(Debug, Clone, PartialEq)]
pub struct BudgetView {
    pub budget: Budget,
    pub project: Option<ProjectRef>,
    pub account_name: Option<String>,
    pub period: PeriodBounds,
    pub spend: Spend,
    pub standing: BudgetStanding,
}

/// Where a budget crossing 80 or 100 percent is told, in words.
#[async_trait]
pub trait BudgetNotices: Send + Sync {
    async fn warn(&self, message: &str);
    /// A notice that could not be sent.
    async fn error(&self, message: &str);
}

/// The word with its first letter in upper case.
fn capitalized(word: &str) -> String {
    let mut letters = word.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// How far a budget is along when it is told of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Level {
    Warning,
    Reached,
}

/// A budget at 80 percent or more, with the line the log gets when it crosses.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Crossing {
    budget: Id<Budget>,
    period_start: Timestamp,
    level: Level,
    /// A released budget has crossed before; it is not told again.
    quiet: bool,
    text: String,
    /// The notice: the period and scope as its heading, the spend as its text.
    notice: Notice,
}

/// Where new runs are held back by a reached budget, with the reason of each hold.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BudgetHolds {
    /// A budget over all runs is reached.
    pub all: Option<String>,
    /// By project key.
    pub projects: HashMap<String, String>,
    pub accounts: HashMap<Id<Account>, String>,
    crossings: Vec<Crossing>,
}

impl BudgetHolds {
    /// Why a run of a subject of `project` may not start: the all-runs hold, else the project's.
    #[must_use]
    pub fn refusal(&self, project: &str) -> Option<&str> {
        self.all
            .as_deref()
            .or_else(|| self.projects.get(project).map(String::as_str))
    }
}

/// What the service needs to read and write.
pub struct BudgetPorts {
    pub repository: Arc<dyn BudgetRepository>,
    pub spend: Arc<dyn BudgetSpend>,
    pub projects: Arc<dyn ProjectRepository>,
    pub accounts: Arc<dyn AccountRepository>,
    pub local: Arc<dyn LocalTime>,
}

pub struct BudgetService {
    ports: BudgetPorts,
    clock: Arc<dyn Clock>,
    ids: Arc<dyn IdGenerator>,
    signal: ChangeSignal,
    notices: OnceLock<Arc<dyn BudgetNotices>>,
    notifier: OnceLock<Arc<dyn Notifier>>,
    /// The period start each budget and level was told of last; a new period tells again.
    told: Mutex<HashMap<(Id<Budget>, Level), Timestamp>>,
}

impl std::fmt::Debug for BudgetService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BudgetService").finish_non_exhaustive()
    }
}

/// Where a view sorts: all runs, projects by key, accounts by position, day before month.
type SortKey = (u8, String, i64, BudgetPeriod, Id<Budget>);

impl BudgetService {
    #[must_use]
    pub fn new(
        ports: BudgetPorts,
        clock: Arc<dyn Clock>,
        ids: Arc<dyn IdGenerator>,
        signal: ChangeSignal,
    ) -> Self {
        Self {
            ports,
            clock,
            ids,
            signal,
            notices: OnceLock::new(),
            notifier: OnceLock::new(),
            told: Mutex::default(),
        }
    }

    /// Where crossings are told; the first call counts.
    pub fn set_notices(&self, notices: Arc<dyn BudgetNotices>) {
        let _ = self.notices.set(notices);
    }

    /// A budget with new limits crosses anew, so what was told of it no longer counts.
    fn forget_told(&self, id: Id<Budget>) {
        self.told.lock().retain(|(budget, _), _| *budget != id);
    }

    /// Where crossings are sent to the person; the first call counts.
    pub fn set_notifier(&self, notifier: Arc<dyn Notifier>) {
        let _ = self.notifier.set(notifier);
    }

    /// All budgets with their standing, in display order.
    pub async fn list(&self) -> Result<Vec<BudgetView>, AppError> {
        let budgets = self.ports.repository.list().await?;
        self.present(budgets, self.clock.now()).await
    }

    pub async fn get(&self, id: Id<Budget>) -> Result<BudgetView, AppError> {
        let budget = self
            .ports
            .repository
            .get(id)
            .await?
            .ok_or_else(|| budget_not_found(id))?;
        self.present_one(budget).await
    }

    pub async fn create(&self, request: &NewBudget<'_>) -> Result<BudgetView, AppError> {
        let mut problems = Vec::new();
        let scope = BudgetScope::parse(request.scope, request.project_id, request.account_id)
            .map_err(|found| problems.extend(found))
            .ok();
        let period = BudgetPeriod::parse(request.period);
        if period.is_none() {
            problems.push(BudgetProblem::new("period", "must be day or month"));
        }
        let limits = BudgetLimits::parse(request.limit_usd, request.limit_tokens)
            .map_err(|found| problems.extend(found))
            .ok();
        if let Some(missing) = self.missing_target(scope).await? {
            problems.push(missing);
        }
        let (Some(scope), Some(period), Some(limits), true) =
            (scope, period, limits, problems.is_empty())
        else {
            return Err(invalid(&problems));
        };
        let budget = Budget::create(
            self.ids.as_ref().next(),
            scope,
            period,
            limits,
            self.clock.now(),
        );
        match self.ports.repository.insert(&budget, BUDGETS_MAX).await? {
            BudgetInsert::Inserted(change) => self.signal.notify(&change),
            BudgetInsert::Duplicate => return Err(duplicate(scope, period)),
            BudgetInsert::MissingTarget => {
                return Err(invalid(
                    &target_problem(scope).into_iter().collect::<Vec<_>>(),
                ));
            }
            BudgetInsert::TooMany => return Err(too_many()),
        }
        self.present_one(budget).await
    }

    /// Changes the limits; what is left out stays.
    pub async fn update(
        &self,
        id: Id<Budget>,
        changes: &BudgetChanges,
        expected: Version,
    ) -> Result<BudgetView, AppError> {
        let current = self
            .ports
            .repository
            .get(id)
            .await?
            .ok_or_else(|| budget_not_found(id))?;
        if current.record().version != expected {
            return Err(AppError::version_conflict("budget", id));
        }
        let limits = current
            .record()
            .limits
            .changed(changes.limit_usd, changes.limit_tokens)
            .map_err(|problems| invalid(&problems))?;
        let Some(next) = current.limits_changed(limits, self.clock.now()) else {
            return self.present_one(current).await;
        };
        match self.ports.repository.update(&next, expected).await? {
            BudgetWrite::Written(change) => {
                self.forget_told(id);
                self.signal.notify(&change);
            }
            BudgetWrite::Stale => return Err(AppError::version_conflict("budget", id)),
            BudgetWrite::Missing => return Err(budget_not_found(id)),
        }
        self.present_one(next).await
    }

    pub async fn delete(&self, id: Id<Budget>, expected: Version) -> Result<(), AppError> {
        match self
            .ports
            .repository
            .delete(id, expected, self.clock.now())
            .await?
        {
            BudgetWrite::Written(change) => {
                self.forget_told(id);
                self.signal.notify(&change);
                Ok(())
            }
            BudgetWrite::Stale => Err(AppError::version_conflict("budget", id)),
            BudgetWrite::Missing => Err(budget_not_found(id)),
        }
    }

    /// Lets runs start until the end of the period; only a reached budget can be released.
    pub async fn release(&self, id: Id<Budget>, expected: Version) -> Result<BudgetView, AppError> {
        let current = self
            .ports
            .repository
            .get(id)
            .await?
            .ok_or_else(|| budget_not_found(id))?;
        if current.record().version != expected {
            return Err(AppError::version_conflict("budget", id));
        }
        let view = self.present_one(current.clone()).await?;
        if view.standing.state != BudgetState::Reached {
            return Err(budget_not_reached(id));
        }
        let next = current.released(view.period.ends_at, self.clock.now());
        match self.ports.repository.update(&next, expected).await? {
            BudgetWrite::Written(change) => self.signal.notify(&change),
            BudgetWrite::Stale => return Err(AppError::version_conflict("budget", id)),
            BudgetWrite::Missing => return Err(budget_not_found(id)),
        }
        self.present_one(next).await
    }

    /// Where reached budgets keep runs from starting at `now`; without budgets one small read.
    pub async fn holds(&self, now: Timestamp) -> Result<BudgetHolds, AppError> {
        let budgets = self.ports.repository.list().await?;
        if budgets.is_empty() {
            return Ok(BudgetHolds::default());
        }
        let mut holds = BudgetHolds::default();
        for view in self.present(budgets, now).await? {
            let state = view.standing.state;
            if !matches!(
                state,
                BudgetState::Warning | BudgetState::Reached | BudgetState::Released
            ) {
                continue;
            }
            let record = view.budget.record();
            let (name, what) = match (&view.project, &view.account_name) {
                (Some(project), _) => (project.key.clone(), project.key.clone()),
                (_, Some(name)) => (name.clone(), format!("account {name}")),
                _ => (String::from("all runs"), String::from("all runs")),
            };
            let period = record.period.as_str();
            let spent =
                leading(&view.budget, view.spend).map_or_else(String::new, |found| found.text());
            let (level, text) = if state == BudgetState::Warning {
                (
                    Level::Warning,
                    format!(
                        "{period} budget of {what} at {} % ({spent})",
                        view.standing.percent
                    ),
                )
            } else {
                (
                    Level::Reached,
                    format!("{period} budget of {what} reached ({spent})"),
                )
            };
            holds.crossings.push(Crossing {
                budget: record.id,
                period_start: view.period.starts_at,
                level,
                quiet: state == BudgetState::Released,
                text: text.clone(),
                notice: Notice {
                    kind: match level {
                        Level::Warning => NoticeKind::BudgetWarning,
                        Level::Reached => NoticeKind::BudgetReached,
                    },
                    subject: NoticeSubject::Budget(record.id.as_uuid().to_string()),
                    title: format!("{} budget of {name}", capitalized(period)),
                    text: format!("{spent} ({} %)", view.standing.percent),
                },
            });
            if state != BudgetState::Reached {
                continue;
            }
            match record.scope {
                BudgetScope::All => {
                    holds.all.get_or_insert(text);
                }
                BudgetScope::Project(_) => {
                    if let Some(project) = &view.project {
                        holds.projects.entry(project.key.clone()).or_insert(text);
                    }
                }
                BudgetScope::Account(id) => {
                    holds.accounts.entry(id).or_insert(text);
                }
            }
        }
        Ok(holds)
    }

    /// [`Self::holds`] at the clock's moment.
    pub async fn holds_now(&self) -> Result<BudgetHolds, AppError> {
        self.holds(self.clock.now()).await
    }

    /// Tells the log and the person once per budget, level and period; a released budget is quiet.
    pub async fn announce(&self, holds: &BudgetHolds) {
        let (notices, notifier) = (self.notices.get(), self.notifier.get());
        if notices.is_none() && notifier.is_none() {
            return;
        }
        let fresh: Vec<&Crossing> = {
            let mut told = self.told.lock();
            holds
                .crossings
                .iter()
                .filter(|crossing| {
                    if crossing.level == Level::Reached {
                        told.insert((crossing.budget, Level::Warning), crossing.period_start);
                    }
                    let before =
                        told.insert((crossing.budget, crossing.level), crossing.period_start);
                    before != Some(crossing.period_start) && !crossing.quiet
                })
                .collect()
        };
        for crossing in fresh {
            if let Some(notices) = notices {
                notices.warn(&crossing.text).await;
            }
            let Some(notifier) = notifier else {
                continue;
            };
            if let Err(error) = notifier.notify(&crossing.notice).await
                && let Some(notices) = notices
            {
                notices
                    .error(&format!("cannot show a notice: {}", error.message()))
                    .await;
            }
        }
    }

    /// The first moment of the local day or month holding `now` and of the one after it.
    async fn period_bounds(&self, period: BudgetPeriod, now: Timestamp) -> PeriodBounds {
        let local = self.ports.local.as_ref();
        let offset = local.offset_minutes(now).await;
        let (first, after) = period_days(period, local_day_of(now, offset));
        PeriodBounds {
            starts_at: local_day_start(local, first, offset).await,
            ends_at: local_day_start(local, after, offset).await,
        }
    }

    /// The field problem of a project or account the scope names but nobody has.
    async fn missing_target(
        &self,
        scope: Option<BudgetScope>,
    ) -> Result<Option<BudgetProblem>, AppError> {
        let missing = match scope {
            Some(BudgetScope::Project(id)) => self.ports.projects.get(id).await?.is_none(),
            Some(BudgetScope::Account(id)) => self.ports.accounts.get(id).await?.is_none(),
            _ => false,
        };
        Ok(scope.filter(|_| missing).and_then(target_problem))
    }

    async fn present_one(&self, budget: Budget) -> Result<BudgetView, AppError> {
        let id = budget.record().id;
        self.present(vec![budget], self.clock.now())
            .await?
            .pop()
            .ok_or_else(|| budget_not_found(id))
    }

    /// The projects the budgets name; none are read when no budget names one.
    async fn projects_of(
        &self,
        budgets: &[Budget],
    ) -> Result<HashMap<Id<Project>, Project>, AppError> {
        if !budgets
            .iter()
            .any(|budget| matches!(budget.record().scope, BudgetScope::Project(_)))
        {
            return Ok(HashMap::new());
        }
        Ok(self
            .ports
            .projects
            .list()
            .await?
            .into_iter()
            .map(|project| (project.id(), project))
            .collect())
    }

    /// The accounts the budgets name; none are read when no budget names one.
    async fn accounts_of(
        &self,
        budgets: &[Budget],
    ) -> Result<HashMap<Id<Account>, Account>, AppError> {
        if !budgets
            .iter()
            .any(|budget| matches!(budget.record().scope, BudgetScope::Account(_)))
        {
            return Ok(HashMap::new());
        }
        Ok(self
            .ports
            .accounts
            .list()
            .await?
            .into_iter()
            .map(|account| (account.id(), account))
            .collect())
    }

    /// The budgets with names and standing; one a project or account was removed from is left out.
    async fn present(
        &self,
        budgets: Vec<Budget>,
        now: Timestamp,
    ) -> Result<Vec<BudgetView>, AppError> {
        let wants = |wanted: BudgetPeriod| {
            budgets
                .iter()
                .any(|budget| budget.record().period == wanted)
        };
        let day = if wants(BudgetPeriod::Day) {
            Some(self.period_bounds(BudgetPeriod::Day, now).await)
        } else {
            None
        };
        let month = if wants(BudgetPeriod::Month) {
            Some(self.period_bounds(BudgetPeriod::Month, now).await)
        } else {
            None
        };
        let projects = self.projects_of(&budgets).await?;
        let accounts = self.accounts_of(&budgets).await?;
        let mut views: Vec<(SortKey, BudgetView)> = Vec::with_capacity(budgets.len());
        for budget in budgets {
            let record = budget.record();
            let Some(period) = (match record.period {
                BudgetPeriod::Day => day,
                BudgetPeriod::Month => month,
            }) else {
                continue;
            };
            let (order, text, position, project, account_name) = match record.scope {
                BudgetScope::All => (0, String::new(), 0, None, None),
                BudgetScope::Project(id) => {
                    let Some(project) = projects.get(&id) else {
                        continue;
                    };
                    let key = project.key().to_string();
                    let named = ProjectRef {
                        key: key.clone(),
                        name: project.name().as_str().to_owned(),
                    };
                    (1, key, 0, Some(named), None)
                }
                BudgetScope::Account(id) => {
                    let Some(account) = accounts.get(&id) else {
                        continue;
                    };
                    (
                        2,
                        String::new(),
                        account.position(),
                        None,
                        Some(account.name().as_str().to_owned()),
                    )
                }
            };
            let spend = self
                .ports
                .spend
                .spend(
                    record.scope,
                    project.as_ref().map(|named| named.key.as_str()),
                    period.starts_at,
                    period.ends_at,
                )
                .await?;
            let key = (order, text, position, record.period, record.id);
            let standing = standing(&budget, spend, now);
            views.push((
                key,
                BudgetView {
                    budget,
                    project,
                    account_name,
                    period,
                    spend,
                    standing,
                },
            ));
        }
        views.sort_by(|(first, _), (second, _)| first.cmp(second));
        Ok(views.into_iter().map(|(_, view)| view).collect())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};

    use nullradix_domain::{
        AccountName, AccountSlug, BudgetState, ConfigDir, ProjectKey, ProjectName,
    };
    use parking_lot::Mutex;
    use uuid::Uuid;

    use super::*;
    use crate::{ChangeOp, Entity, UuidV7Generator};

    struct ManualClock(AtomicI64);

    impl Clock for ManualClock {
        fn now(&self) -> Timestamp {
            Timestamp::from_millis(self.0.load(Ordering::SeqCst))
        }
    }

    fn at(text: &str) -> Timestamp {
        Timestamp::parse_rfc3339(text).unwrap()
    }

    #[derive(Default)]
    struct Memory {
        rows: Mutex<BTreeMap<Uuid, Budget>>,
        feed: Mutex<Vec<ChangeOp>>,
        /// Answers every insert as if the project or account was removed meanwhile.
        target_gone: AtomicBool,
        /// How often the budgets were listed.
        lists: AtomicUsize,
    }

    impl Memory {
        fn record(&self, op: ChangeOp, id: Id<Budget>) -> Change {
            let mut feed = self.feed.lock();
            feed.push(op);
            Change {
                seq: i64::try_from(feed.len()).unwrap(),
                entity: Entity::Budget,
                entity_id: id.as_uuid(),
                op,
                at: Timestamp::from_millis(0),
            }
        }
    }

    #[async_trait]
    impl BudgetRepository for Memory {
        async fn list(&self) -> Result<Vec<Budget>, AppError> {
            self.lists.fetch_add(1, Ordering::SeqCst);
            Ok(self.rows.lock().values().cloned().collect())
        }

        async fn get(&self, id: Id<Budget>) -> Result<Option<Budget>, AppError> {
            Ok(self.rows.lock().get(&id.as_uuid()).cloned())
        }

        async fn insert(&self, budget: &Budget, max: usize) -> Result<BudgetInsert, AppError> {
            let mut rows = self.rows.lock();
            let record = budget.record();
            if self.target_gone.load(Ordering::SeqCst) {
                return Ok(BudgetInsert::MissingTarget);
            }
            if rows.values().any(|row| {
                row.record().scope == record.scope && row.record().period == record.period
            }) {
                return Ok(BudgetInsert::Duplicate);
            }
            if rows.len() >= max {
                return Ok(BudgetInsert::TooMany);
            }
            rows.insert(record.id.as_uuid(), budget.clone());
            drop(rows);
            Ok(BudgetInsert::Inserted(
                self.record(ChangeOp::Insert, record.id),
            ))
        }

        async fn update(&self, next: &Budget, expected: Version) -> Result<BudgetWrite, AppError> {
            let id = next.record().id;
            let mut rows = self.rows.lock();
            match rows.get(&id.as_uuid()).map(|row| row.record().version) {
                None => Ok(BudgetWrite::Missing),
                Some(version) if version != expected => Ok(BudgetWrite::Stale),
                Some(_) => {
                    rows.insert(id.as_uuid(), next.clone());
                    drop(rows);
                    Ok(BudgetWrite::Written(self.record(ChangeOp::Update, id)))
                }
            }
        }

        async fn delete(
            &self,
            id: Id<Budget>,
            expected: Version,
            _at: Timestamp,
        ) -> Result<BudgetWrite, AppError> {
            let mut rows = self.rows.lock();
            match rows.get(&id.as_uuid()).map(|row| row.record().version) {
                None => Ok(BudgetWrite::Missing),
                Some(version) if version != expected => Ok(BudgetWrite::Stale),
                Some(_) => {
                    rows.remove(&id.as_uuid());
                    drop(rows);
                    Ok(BudgetWrite::Written(self.record(ChangeOp::Delete, id)))
                }
            }
        }
    }

    /// Answers one spend and remembers what it was asked.
    #[derive(Default)]
    struct Spends {
        asked: Mutex<Vec<(BudgetScope, Timestamp, Timestamp)>>,
        /// What every spend costs; 8.00 USD while unset.
        cost_usd: Mutex<Option<f64>>,
    }

    #[async_trait]
    impl BudgetSpend for Spends {
        async fn spend(
            &self,
            scope: BudgetScope,
            _project_key: Option<&str>,
            from: Timestamp,
            until: Timestamp,
        ) -> Result<Spend, AppError> {
            self.asked.lock().push((scope, from, until));
            Ok(Spend {
                cost_usd: self.cost_usd.lock().unwrap_or(8.0),
                tokens: 10,
            })
        }
    }

    struct Projects(Vec<Project>);

    #[async_trait]
    impl ProjectRepository for Projects {
        async fn insert(&self, _project: &Project) -> Result<Change, AppError> {
            unreachable!()
        }

        async fn list(&self) -> Result<Vec<Project>, AppError> {
            Ok(self.0.clone())
        }

        async fn get(&self, id: Id<Project>) -> Result<Option<Project>, AppError> {
            Ok(self.0.iter().find(|project| project.id() == id).cloned())
        }

        async fn update(&self, _project: &Project, _expected: Version) -> Result<Change, AppError> {
            unreachable!()
        }

        async fn set_remote_url(
            &self,
            _id: Id<Project>,
            _remote_url: &str,
            _at: Timestamp,
        ) -> Result<Option<Change>, AppError> {
            unreachable!()
        }
        async fn delete(
            &self,
            _id: Id<Project>,
            _expected: Version,
            _at: Timestamp,
        ) -> Result<Change, AppError> {
            unreachable!()
        }
    }

    struct Accounts(Vec<Account>);

    #[async_trait]
    impl AccountRepository for Accounts {
        async fn insert(&self, _account: &Account) -> Result<Change, AppError> {
            unreachable!()
        }

        async fn list(&self) -> Result<Vec<Account>, AppError> {
            Ok(self.0.clone())
        }

        async fn get(&self, id: Id<Account>) -> Result<Option<Account>, AppError> {
            Ok(self.0.iter().find(|account| account.id() == id).cloned())
        }

        async fn update(&self, _account: &Account, _expected: Version) -> Result<Change, AppError> {
            unreachable!()
        }

        async fn delete(
            &self,
            _id: Id<Account>,
            _expected: Version,
            _at: Timestamp,
        ) -> Result<Change, AppError> {
            unreachable!()
        }
    }

    /// Local time with one offset change: `before` until `switch`, `after` from then on.
    struct Switching {
        switch: Timestamp,
        before: i32,
        after: i32,
    }

    #[async_trait]
    impl LocalTime for Switching {
        async fn offset_minutes(&self, moment: Timestamp) -> i32 {
            if moment < self.switch {
                self.before
            } else {
                self.after
            }
        }
    }

    fn project(number: u128, key: &str, name: &str) -> Project {
        Project::new(
            Id::from_uuid(Uuid::from_u128(number)),
            ProjectKey::parse(key).unwrap(),
            ProjectName::parse(name).unwrap(),
            Timestamp::from_millis(1),
        )
    }

    fn account(number: u128, name: &str, position: i64) -> Account {
        Account::new(
            Id::from_uuid(Uuid::from_u128(number)),
            AccountSlug::parse(&name.to_lowercase()).unwrap(),
            AccountName::parse(name).unwrap(),
            ConfigDir::parse("/accounts/x").unwrap(),
            position,
            Timestamp::from_millis(1),
        )
    }

    struct Fixture {
        service: BudgetService,
        clock: Arc<ManualClock>,
        memory: Arc<Memory>,
        spends: Arc<Spends>,
        arc: Id<Project>,
        beta: Id<Project>,
        max: Id<Account>,
        work: Id<Account>,
    }

    fn fixture_in(local: Arc<dyn LocalTime>, now: &str) -> Fixture {
        let memory = Arc::new(Memory::default());
        let spends = Arc::new(Spends::default());
        let projects = vec![project(10, "BET", "Beta"), project(11, "ARC", "Arches")];
        let accounts = vec![account(20, "Max", 1), account(21, "Work", 2)];
        let (beta, arc) = (projects[0].id(), projects[1].id());
        let (max, work) = (accounts[0].id(), accounts[1].id());
        let clock = Arc::new(ManualClock(AtomicI64::new(at(now).as_millis())));
        let service = BudgetService::new(
            BudgetPorts {
                repository: memory.clone(),
                spend: spends.clone(),
                projects: Arc::new(Projects(projects)),
                accounts: Arc::new(Accounts(accounts)),
                local,
            },
            clock.clone(),
            Arc::new(UuidV7Generator),
            ChangeSignal::new(),
        );
        Fixture {
            service,
            clock,
            memory,
            spends,
            arc,
            beta,
            max,
            work,
        }
    }

    fn fixture() -> Fixture {
        fixture_in(
            Arc::new(crate::dispatch::local_time::UtcTime),
            "2026-12-08T12:00:00Z",
        )
    }

    fn day_usd(usd: f64) -> NewBudget<'static> {
        NewBudget {
            scope: "all",
            project_id: None,
            account_id: None,
            period: "day",
            limit_usd: Some(usd),
            limit_tokens: None,
        }
    }

    fn fields(error: &AppError) -> Vec<&str> {
        error
            .fields()
            .iter()
            .map(|problem| problem.field.as_str())
            .collect()
    }

    #[tokio::test]
    async fn a_project_or_account_removed_while_storing_is_refused_with_its_field() {
        let fixture = fixture();
        fixture.memory.target_gone.store(true, Ordering::SeqCst);
        for (request, field) in [
            (
                NewBudget {
                    scope: "project",
                    project_id: Some(fixture.arc),
                    ..day_usd(1.0)
                },
                "projectId",
            ),
            (
                NewBudget {
                    scope: "account",
                    account_id: Some(fixture.max),
                    ..day_usd(1.0)
                },
                "accountId",
            ),
        ] {
            let error = fixture.service.create(&request).await.unwrap_err();
            assert_eq!(error.code(), "budget-invalid");
            assert_eq!(fields(&error), [field]);
        }
        assert_eq!(fixture.service.list().await.unwrap().len(), 0);
    }

    #[tokio::test]
    async fn a_budget_is_created_with_its_standing() {
        let fixture = fixture();
        let view = fixture.service.create(&day_usd(10.0)).await.unwrap();
        assert_eq!(view.budget.record().limits.cents(), Some(1000));
        assert_eq!(view.budget.record().version, Version::INITIAL);
        assert_eq!(
            view.spend,
            Spend {
                cost_usd: 8.0,
                tokens: 10
            }
        );
        assert_eq!(
            (view.standing.percent, view.standing.state),
            (80, BudgetState::Warning)
        );
        assert_eq!(view.period.starts_at, at("2026-12-08T00:00:00Z"));
        assert_eq!(view.period.ends_at, at("2026-12-09T00:00:00Z"));
        assert_eq!(*fixture.memory.feed.lock(), [ChangeOp::Insert]);
        // the spend was read for exactly the period
        assert_eq!(
            *fixture.spends.asked.lock(),
            [(BudgetScope::All, view.period.starts_at, view.period.ends_at)]
        );
    }

    #[tokio::test]
    async fn budgets_are_listed_all_then_projects_then_accounts_day_before_month() {
        let fixture = fixture();
        let specs = [
            ("account", None, Some(fixture.work), "month"),
            ("project", Some(fixture.beta), None, "day"),
            ("account", None, Some(fixture.max), "day"),
            ("all", None, None, "month"),
            ("all", None, None, "day"),
            ("account", None, Some(fixture.max), "month"),
            ("project", Some(fixture.arc), None, "month"),
        ];
        for (scope, project_id, account_id, period) in specs {
            let request = NewBudget {
                scope,
                project_id,
                account_id,
                period,
                ..day_usd(10.0)
            };
            fixture.service.create(&request).await.unwrap();
        }
        let listed: Vec<(String, &str)> = fixture
            .service
            .list()
            .await
            .unwrap()
            .into_iter()
            .map(|view| {
                let record = view.budget.record();
                let who = view
                    .project
                    .map(|project| project.key)
                    .or(view.account_name)
                    .unwrap_or_default();
                (
                    format!("{}:{who}", record.scope.as_str()),
                    record.period.as_str(),
                )
            })
            .collect();
        assert_eq!(
            listed,
            [
                ("all:", "day"),
                ("all:", "month"),
                ("project:ARC", "month"),
                ("project:BET", "day"),
                ("account:Max", "day"),
                ("account:Max", "month"),
                ("account:Work", "month"),
            ]
            .map(|(who, period)| (who.to_owned(), period))
        );
    }

    #[tokio::test]
    async fn bad_input_names_every_field_and_stores_nothing() {
        let fixture = fixture();
        let unknown_project = Id::from_uuid(Uuid::from_u128(99));
        let unknown_account = Id::from_uuid(Uuid::from_u128(98));
        let cases: [(NewBudget<'_>, &[&str]); 8] = [
            (day_usd(0.001), &["limitUsd"]),
            (
                NewBudget {
                    limit_usd: None,
                    ..day_usd(1.0)
                },
                &["limitUsd"],
            ),
            (
                NewBudget {
                    project_id: Some(fixture.arc),
                    ..day_usd(1.0)
                },
                &["projectId"],
            ),
            (
                NewBudget {
                    scope: "project",
                    project_id: Some(unknown_project),
                    ..day_usd(1.0)
                },
                &["projectId"],
            ),
            (
                NewBudget {
                    scope: "account",
                    account_id: Some(unknown_account),
                    ..day_usd(1.0)
                },
                &["accountId"],
            ),
            (
                NewBudget {
                    scope: "team",
                    period: "week",
                    limit_tokens: Some(0),
                    ..day_usd(1.0)
                },
                &["scope", "period", "limitTokens"],
            ),
            (
                NewBudget {
                    period: "",
                    ..day_usd(1.0)
                },
                &["period"],
            ),
            (
                NewBudget {
                    limit_tokens: Some(1_000_000_000_001),
                    ..day_usd(1.0)
                },
                &["limitTokens"],
            ),
        ];
        for (request, expected) in cases {
            let error = fixture.service.create(&request).await.unwrap_err();
            assert_eq!(error.code(), "budget-invalid", "{request:?}");
            assert_eq!(fields(&error), expected, "{request:?}");
        }
        assert!(fixture.memory.rows.lock().is_empty());
        assert!(fixture.memory.feed.lock().is_empty());
    }

    #[tokio::test]
    async fn a_scope_and_period_exist_once_and_at_most_100_budgets_are_kept() {
        let fixture = fixture();
        fixture.service.create(&day_usd(1.0)).await.unwrap();
        let error = fixture.service.create(&day_usd(2.0)).await.unwrap_err();
        assert_eq!(error.code(), "budget-duplicate");
        let month = NewBudget {
            period: "month",
            ..day_usd(2.0)
        };
        fixture.service.create(&month).await.unwrap();
        // fill up with rows of other scopes straight in the store
        for number in 0..u128::try_from(BUDGETS_MAX - 2).unwrap() {
            let budget = Budget::create(
                Id::from_uuid(Uuid::from_u128(1000 + number)),
                BudgetScope::Account(Id::from_uuid(Uuid::from_u128(5000 + number))),
                BudgetPeriod::Day,
                BudgetLimits::parse(Some(1.0), None).unwrap(),
                Timestamp::from_millis(1),
            );
            fixture
                .memory
                .rows
                .lock()
                .insert(budget.record().id.as_uuid(), budget);
        }
        assert_eq!(fixture.memory.rows.lock().len(), BUDGETS_MAX);
        let error = fixture
            .service
            .create(&NewBudget {
                scope: "project",
                project_id: Some(fixture.arc),
                ..day_usd(1.0)
            })
            .await
            .unwrap_err();
        assert_eq!(error.code(), "budget-too-many");
        assert_eq!(fixture.memory.rows.lock().len(), BUDGETS_MAX);
    }

    #[tokio::test]
    async fn an_update_changes_limits_under_the_current_version_only() {
        let fixture = fixture();
        let created = fixture
            .service
            .create(&NewBudget {
                limit_tokens: Some(500),
                ..day_usd(10.0)
            })
            .await
            .unwrap();
        let id = created.budget.record().id;
        let keep = BudgetChanges {
            limit_usd: LimitChange::Keep,
            limit_tokens: LimitChange::Keep,
        };
        let cleared = fixture
            .service
            .update(
                id,
                &BudgetChanges {
                    limit_tokens: LimitChange::Clear,
                    ..keep
                },
                Version::INITIAL,
            )
            .await
            .unwrap();
        let limits = cleared.budget.record().limits;
        assert_eq!((limits.cents(), limits.tokens()), (Some(1000), None));
        assert_eq!(cleared.budget.record().version, Version::from_stored(2));
        // nothing differs: no version bump, no change
        let same = fixture
            .service
            .update(id, &keep, Version::from_stored(2))
            .await
            .unwrap();
        assert_eq!(same.budget.record().version, Version::from_stored(2));
        assert_eq!(
            *fixture.memory.feed.lock(),
            [ChangeOp::Insert, ChangeOp::Update]
        );
        let stale = fixture
            .service
            .update(id, &keep, Version::INITIAL)
            .await
            .unwrap_err();
        assert_eq!(stale.code(), "version-conflict");
        let both = fixture
            .service
            .update(
                id,
                &BudgetChanges {
                    limit_usd: LimitChange::Clear,
                    limit_tokens: LimitChange::Keep,
                },
                Version::from_stored(2),
            )
            .await
            .unwrap_err();
        assert_eq!(
            (both.code(), fields(&both)),
            ("budget-invalid", vec!["limitUsd"])
        );
        let gone = fixture
            .service
            .update(Id::from_uuid(Uuid::from_u128(7)), &keep, Version::INITIAL)
            .await
            .unwrap_err();
        assert_eq!(gone.code(), "budget-not-found");
    }

    #[tokio::test]
    async fn a_delete_needs_the_current_version() {
        let fixture = fixture();
        let id = fixture
            .service
            .create(&day_usd(1.0))
            .await
            .unwrap()
            .budget
            .record()
            .id;
        let stale = fixture
            .service
            .delete(id, Version::from_stored(2))
            .await
            .unwrap_err();
        assert_eq!(stale.code(), "version-conflict");
        fixture.service.delete(id, Version::INITIAL).await.unwrap();
        let again = fixture
            .service
            .delete(id, Version::INITIAL)
            .await
            .unwrap_err();
        assert_eq!(again.code(), "budget-not-found");
        assert_eq!(
            fixture.service.get(id).await.unwrap_err().code(),
            "budget-not-found"
        );
        assert_eq!(fixture.service.list().await.unwrap().len(), 0);
        assert_eq!(
            *fixture.memory.feed.lock(),
            [ChangeOp::Insert, ChangeOp::Delete]
        );
    }

    #[tokio::test]
    async fn a_budget_of_a_removed_project_is_left_out() {
        let fixture = fixture();
        let gone = Budget::create(
            Id::from_uuid(Uuid::from_u128(1)),
            BudgetScope::Project(Id::from_uuid(Uuid::from_u128(404))),
            BudgetPeriod::Day,
            BudgetLimits::parse(Some(1.0), None).unwrap(),
            Timestamp::from_millis(1),
        );
        fixture
            .memory
            .rows
            .lock()
            .insert(gone.record().id.as_uuid(), gone.clone());
        assert_eq!(fixture.service.list().await.unwrap().len(), 0);
        let error = fixture.service.get(gone.record().id).await.unwrap_err();
        assert_eq!(error.code(), "budget-not-found");
    }

    fn berlin() -> Arc<Switching> {
        // UTC+1 until the last Sunday of March 01:00 UTC, UTC+2 after
        Arc::new(Switching {
            switch: at("2026-03-29T01:00:00Z"),
            before: 60,
            after: 120,
        })
    }

    #[tokio::test]
    async fn a_day_with_a_clock_change_is_23_hours_long() {
        let fixture = fixture_in(berlin(), "2026-03-29T10:00:00Z");
        let bounds = fixture
            .service
            .period_bounds(BudgetPeriod::Day, at("2026-03-29T10:00:00Z"))
            .await;
        // local midnight of the 29th is 23:00 UTC of the 28th, the next one 22:00 UTC of the 29th
        assert_eq!(bounds.starts_at, at("2026-03-28T23:00:00Z"));
        assert_eq!(bounds.ends_at, at("2026-03-29T22:00:00Z"));
        let before = fixture
            .service
            .period_bounds(BudgetPeriod::Day, at("2026-03-28T10:00:00Z"))
            .await;
        assert_eq!(before.starts_at, at("2026-03-27T23:00:00Z"));
        assert_eq!(before.ends_at, at("2026-03-28T23:00:00Z"));
    }

    #[tokio::test]
    async fn a_month_follows_the_clock_at_both_of_its_ends() {
        let fixture = fixture_in(berlin(), "2026-03-15T10:00:00Z");
        let march = fixture
            .service
            .period_bounds(BudgetPeriod::Month, at("2026-03-15T10:00:00Z"))
            .await;
        // March starts at UTC+1 and ends at UTC+2
        assert_eq!(march.starts_at, at("2026-02-28T23:00:00Z"));
        assert_eq!(march.ends_at, at("2026-03-31T22:00:00Z"));
    }

    #[tokio::test]
    async fn december_ends_in_the_next_year() {
        let fixture = fixture();
        let december = fixture
            .service
            .period_bounds(BudgetPeriod::Month, at("2026-12-31T23:30:00Z"))
            .await;
        assert_eq!(december.starts_at, at("2026-12-01T00:00:00Z"));
        assert_eq!(december.ends_at, at("2027-01-01T00:00:00Z"));
    }

    #[tokio::test]
    async fn a_day_that_starts_in_a_clock_jump_starts_when_the_jump_ends() {
        // UTC-4 until 04:00 UTC, then UTC-3: the jump skips local midnight of September 6th
        let jump = Arc::new(Switching {
            switch: at("2026-09-06T04:00:00Z"),
            before: -240,
            after: -180,
        });
        let fixture = fixture_in(jump, "2026-09-06T12:00:00Z");
        let day = fixture
            .service
            .period_bounds(BudgetPeriod::Day, at("2026-09-06T12:00:00Z"))
            .await;
        assert_eq!(day.starts_at, at("2026-09-06T04:00:00Z"));
        assert_eq!(day.ends_at, at("2026-09-07T03:00:00Z"));
    }

    /// Remembers what the log was told.
    #[derive(Default)]
    struct Told(Mutex<Vec<String>>, Mutex<Vec<String>>);

    #[async_trait]
    impl BudgetNotices for Told {
        async fn warn(&self, message: &str) {
            self.0.lock().push(message.to_owned());
        }

        async fn error(&self, message: &str) {
            self.1.lock().push(message.to_owned());
        }
    }

    /// Remembers the notices; fails each one while `broken`.
    #[derive(Default)]
    struct Shown {
        notices: Mutex<Vec<Notice>>,
        broken: AtomicBool,
    }

    #[async_trait]
    impl Notifier for Shown {
        async fn notify(&self, notice: &Notice) -> Result<(), AppError> {
            if self.broken.load(Ordering::SeqCst) {
                return Err(crate::notifier::toast_failed("no helper"));
            }
            self.notices.lock().push(notice.clone());
            Ok(())
        }
    }

    impl Shown {
        fn kinds(&self) -> Vec<NoticeKind> {
            self.notices
                .lock()
                .iter()
                .map(|notice| notice.kind)
                .collect()
        }
    }

    fn with_notifier(fixture: &Fixture) -> Arc<Shown> {
        let shown = Arc::new(Shown::default());
        fixture.service.set_notifier(shown.clone());
        shown
    }

    impl Fixture {
        async fn announce(&self) {
            let holds = self.service.holds_now().await.unwrap();
            self.service.announce(&holds).await;
        }

        fn spent(&self, cost_usd: f64) {
            *self.spends.cost_usd.lock() = Some(cost_usd);
        }

        fn at(&self, moment: &str) {
            self.clock.0.store(at(moment).as_millis(), Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn without_budgets_nothing_is_held_after_one_read_of_the_budgets() {
        let fixture = fixture();
        let holds = fixture
            .service
            .holds(at("2026-12-08T12:00:00Z"))
            .await
            .unwrap();
        assert_eq!(holds, BudgetHolds::default());
        assert_eq!(holds.refusal("ARC"), None);
        assert_eq!(fixture.memory.lists.load(Ordering::SeqCst), 1);
        assert!(fixture.spends.asked.lock().is_empty());
    }

    #[tokio::test]
    async fn a_reached_budget_holds_its_scope_in_its_words() {
        let fixture = fixture();
        // every spend is 8.00 USD and 10 tokens
        fixture.service.create(&day_usd(8.0)).await.unwrap();
        fixture
            .service
            .create(&NewBudget {
                scope: "project",
                project_id: Some(fixture.arc),
                period: "month",
                limit_usd: Some(4.0),
                ..day_usd(1.0)
            })
            .await
            .unwrap();
        fixture
            .service
            .create(&NewBudget {
                scope: "account",
                account_id: Some(fixture.max),
                limit_usd: None,
                limit_tokens: Some(10),
                ..day_usd(1.0)
            })
            .await
            .unwrap();
        // 80 percent warns but holds nothing
        fixture
            .service
            .create(&NewBudget {
                scope: "project",
                project_id: Some(fixture.beta),
                period: "month",
                limit_usd: Some(10.0),
                ..day_usd(1.0)
            })
            .await
            .unwrap();
        let holds = fixture
            .service
            .holds(at("2026-12-08T12:00:00Z"))
            .await
            .unwrap();
        assert_eq!(
            holds.all.as_deref(),
            Some("day budget of all runs reached (8.00 of 8.00 USD)")
        );
        assert_eq!(
            holds.projects,
            HashMap::from([(
                String::from("ARC"),
                String::from("month budget of ARC reached (8.00 of 4.00 USD)")
            )])
        );
        assert_eq!(
            holds.accounts,
            HashMap::from([(
                fixture.max,
                String::from("day budget of account Max reached (10 of 10 tokens)")
            )])
        );
        // the all-runs hold names itself first, then the project's
        assert_eq!(
            holds.refusal("ARC"),
            Some("day budget of all runs reached (8.00 of 8.00 USD)")
        );
        assert_eq!(holds.refusal("BET"), holds.all.as_deref());
    }

    #[tokio::test]
    async fn a_release_ends_the_hold_until_the_period_ends() {
        let fixture = fixture();
        let view = fixture.service.create(&day_usd(8.0)).await.unwrap();
        let id = view.budget.record().id;
        let now = at("2026-12-08T12:00:00Z");
        assert!(fixture.service.holds(now).await.unwrap().all.is_some());
        let stale = fixture
            .service
            .release(id, Version::from_stored(9))
            .await
            .unwrap_err();
        assert_eq!(stale.code(), "version-conflict");
        let released = fixture
            .service
            .release(id, view.budget.record().version)
            .await
            .unwrap();
        assert_eq!(released.standing.state, BudgetState::Released);
        assert_eq!(
            released.budget.record().released_until,
            Some(at("2026-12-09T00:00:00Z"))
        );
        assert_eq!(
            *fixture.memory.feed.lock(),
            [ChangeOp::Insert, ChangeOp::Update]
        );
        assert_eq!(fixture.service.holds(now).await.unwrap().all, None);
        let again = fixture
            .service
            .release(id, released.budget.record().version)
            .await
            .unwrap_err();
        assert_eq!(again.code(), "budget-not-reached");
        // the next day applies the budget again
        fixture
            .clock
            .0
            .store(at("2026-12-09T08:00:00Z").as_millis(), Ordering::SeqCst);
        assert!(fixture.service.holds_now().await.unwrap().all.is_some());
        let gone = fixture
            .service
            .release(Id::from_uuid(Uuid::from_u128(99)), Version::INITIAL)
            .await
            .unwrap_err();
        assert_eq!(gone.code(), "budget-not-found");
    }

    #[tokio::test]
    async fn raising_the_limit_lifts_the_hold_by_itself() {
        let fixture = fixture();
        let view = fixture.service.create(&day_usd(8.0)).await.unwrap();
        fixture
            .service
            .update(
                view.budget.record().id,
                &BudgetChanges {
                    limit_usd: LimitChange::Set(20.0),
                    limit_tokens: LimitChange::Keep,
                },
                view.budget.record().version,
            )
            .await
            .unwrap();
        assert_eq!(fixture.service.holds_now().await.unwrap().all, None);
    }

    #[tokio::test]
    async fn a_crossing_is_told_once_per_budget_level_and_period() {
        let fixture = fixture();
        let told = Arc::new(Told::default());
        fixture.service.set_notices(told.clone());
        // 8.00 of 10.00 USD: 80 percent
        let view = fixture.service.create(&day_usd(10.0)).await.unwrap();
        for _ in 0..2 {
            let holds = fixture.service.holds_now().await.unwrap();
            fixture.service.announce(&holds).await;
        }
        assert_eq!(
            *told.0.lock(),
            ["day budget of all runs at 80 % (8.00 of 10.00 USD)"]
        );
        // a lower limit reaches it: one more line, the warning is not told again
        fixture
            .service
            .update(
                view.budget.record().id,
                &BudgetChanges {
                    limit_usd: LimitChange::Set(8.0),
                    limit_tokens: LimitChange::Keep,
                },
                view.budget.record().version,
            )
            .await
            .unwrap();
        for _ in 0..2 {
            let holds = fixture.service.holds_now().await.unwrap();
            fixture.service.announce(&holds).await;
        }
        assert_eq!(told.0.lock().len(), 2);
        assert_eq!(
            told.0.lock()[1],
            "day budget of all runs reached (8.00 of 8.00 USD)"
        );
        // the next day is a new period and tells again
        fixture
            .clock
            .0
            .store(at("2026-12-09T08:00:00Z").as_millis(), Ordering::SeqCst);
        let holds = fixture.service.holds_now().await.unwrap();
        fixture.service.announce(&holds).await;
        assert_eq!(told.0.lock().len(), 3);
    }

    #[tokio::test]
    async fn a_budget_first_seen_reached_is_told_as_reached_only() {
        let fixture = fixture();
        let told = Arc::new(Told::default());
        fixture.service.set_notices(told.clone());
        fixture.service.create(&day_usd(5.0)).await.unwrap();
        let holds = fixture.service.holds_now().await.unwrap();
        fixture.service.announce(&holds).await;
        assert_eq!(
            *told.0.lock(),
            ["day budget of all runs reached (8.00 of 5.00 USD)"]
        );
    }

    #[tokio::test]
    async fn the_person_is_told_once_per_crossing_not_while_the_budget_stays_over() {
        let fixture = fixture();
        let shown = with_notifier(&fixture);
        let view = fixture.service.create(&day_usd(10.0)).await.unwrap();
        // 79 percent
        fixture.spent(7.9);
        fixture.announce().await;
        assert_eq!(shown.kinds(), Vec::<NoticeKind>::new());
        // 80 percent, then 85: one warning
        fixture.spent(8.0);
        fixture.announce().await;
        fixture.spent(8.5);
        fixture.announce().await;
        let warning = shown.notices.lock().clone();
        assert_eq!(
            warning,
            [Notice {
                kind: NoticeKind::BudgetWarning,
                subject: NoticeSubject::Budget(view.budget.record().id.as_uuid().to_string()),
                title: String::from("Day budget of all runs"),
                text: String::from("8.00 of 10.00 USD (80 %)"),
            }]
        );
        // 100 percent: one reached notice, however many passes follow
        for _ in 0..3 {
            fixture.spent(10.0);
            fixture.announce().await;
        }
        let notices = shown.notices.lock().clone();
        assert_eq!(notices.len(), 2);
        assert_eq!(notices[1].kind, NoticeKind::BudgetReached);
        assert_eq!(notices[1].text, "10.00 of 10.00 USD (100 %)");
    }

    #[tokio::test]
    async fn a_new_period_tells_the_crossing_again() {
        let fixture = fixture();
        let shown = with_notifier(&fixture);
        fixture.service.create(&day_usd(10.0)).await.unwrap();
        fixture.spent(10.0);
        fixture.announce().await;
        fixture.announce().await;
        assert_eq!(shown.kinds(), [NoticeKind::BudgetReached]);
        fixture.at("2026-12-09T08:00:00Z");
        fixture.announce().await;
        fixture.announce().await;
        assert_eq!(
            shown.kinds(),
            [NoticeKind::BudgetReached, NoticeKind::BudgetReached]
        );
    }

    #[tokio::test]
    async fn a_released_budget_tells_nothing_until_a_new_period_reaches_it_again() {
        let fixture = fixture();
        let shown = with_notifier(&fixture);
        let view = fixture.service.create(&day_usd(5.0)).await.unwrap();
        fixture
            .service
            .release(view.budget.record().id, view.budget.record().version)
            .await
            .unwrap();
        fixture.announce().await;
        assert_eq!(shown.kinds(), Vec::<NoticeKind>::new());
        fixture.at("2026-12-09T08:00:00Z");
        fixture.announce().await;
        assert_eq!(shown.kinds(), [NoticeKind::BudgetReached]);
    }

    #[tokio::test]
    async fn the_heading_names_the_period_and_the_scope() {
        let fixture = fixture();
        let shown = with_notifier(&fixture);
        let month = |scope, project_id, account_id| NewBudget {
            scope,
            project_id,
            account_id,
            period: "month",
            ..day_usd(10.0)
        };
        fixture
            .service
            .create(&month("project", Some(fixture.arc), None))
            .await
            .unwrap();
        fixture
            .service
            .create(&month("account", None, Some(fixture.max)))
            .await
            .unwrap();
        fixture.announce().await;
        let mut titles: Vec<_> = shown
            .notices
            .lock()
            .iter()
            .map(|notice| notice.title.clone())
            .collect();
        titles.sort();
        assert_eq!(titles, ["Month budget of ARC", "Month budget of Max"]);
    }

    #[tokio::test]
    async fn a_token_budget_is_told_in_tokens() {
        let fixture = fixture();
        let shown = with_notifier(&fixture);
        fixture
            .service
            .create(&NewBudget {
                limit_usd: None,
                limit_tokens: Some(12),
                ..day_usd(1.0)
            })
            .await
            .unwrap();
        fixture.announce().await;
        assert_eq!(shown.notices.lock()[0].text, "10 of 12 tokens (83 %)");
    }

    #[tokio::test]
    async fn a_notice_that_cannot_be_shown_is_logged_and_the_others_go_on() {
        let fixture = fixture();
        let told = Arc::new(Told::default());
        fixture.service.set_notices(told.clone());
        let shown = with_notifier(&fixture);
        fixture.service.create(&day_usd(10.0)).await.unwrap();
        fixture
            .service
            .create(&NewBudget {
                period: "month",
                ..day_usd(10.0)
            })
            .await
            .unwrap();
        shown.broken.store(true, Ordering::SeqCst);
        fixture.announce().await;
        assert_eq!(told.0.lock().len(), 2);
        assert_eq!(
            *told.1.lock(),
            ["cannot show a notice: cannot show the toast: no helper"; 2]
        );
        assert_eq!(shown.kinds(), Vec::<NoticeKind>::new());
    }

    async fn set_limit(fixture: &Fixture, view: &BudgetView, usd: f64) -> BudgetView {
        fixture
            .service
            .update(
                view.budget.record().id,
                &BudgetChanges {
                    limit_usd: LimitChange::Set(usd),
                    limit_tokens: LimitChange::Keep,
                },
                view.budget.record().version,
            )
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_changed_limit_tells_a_reached_budget_again() {
        let fixture = fixture();
        let shown = with_notifier(&fixture);
        // 8.00 spent
        let view = fixture.service.create(&day_usd(8.0)).await.unwrap();
        fixture.announce().await;
        let view = set_limit(&fixture, &view, 20.0).await;
        fixture.announce().await;
        set_limit(&fixture, &view, 8.0).await;
        fixture.announce().await;
        fixture.announce().await;
        assert_eq!(
            shown.kinds(),
            [NoticeKind::BudgetReached, NoticeKind::BudgetReached]
        );
    }

    #[tokio::test]
    async fn a_changed_limit_tells_a_warning_again() {
        let fixture = fixture();
        let shown = with_notifier(&fixture);
        let view = fixture.service.create(&day_usd(10.0)).await.unwrap();
        fixture.announce().await;
        let view = set_limit(&fixture, &view, 20.0).await;
        fixture.announce().await;
        set_limit(&fixture, &view, 10.0).await;
        fixture.announce().await;
        fixture.announce().await;
        assert_eq!(
            shown.kinds(),
            [NoticeKind::BudgetWarning, NoticeKind::BudgetWarning]
        );
    }

    #[tokio::test]
    async fn a_deleted_budget_is_forgotten() {
        let fixture = fixture();
        with_notifier(&fixture);
        let view = fixture.service.create(&day_usd(10.0)).await.unwrap();
        fixture.announce().await;
        let id = view.budget.record().id;
        assert!(
            fixture
                .service
                .told
                .lock()
                .keys()
                .any(|(budget, _)| *budget == id)
        );
        fixture
            .service
            .delete(id, view.budget.record().version)
            .await
            .unwrap();
        assert!(fixture.service.told.lock().is_empty());
    }

    #[tokio::test]
    async fn reaching_a_limit_counts_as_telling_the_warning() {
        let fixture = fixture();
        let shown = with_notifier(&fixture);
        fixture.service.create(&day_usd(10.0)).await.unwrap();
        fixture.spent(10.0);
        fixture.announce().await;
        // the spend falls back to 85 percent without a change of the budget
        fixture.spent(8.5);
        fixture.announce().await;
        assert_eq!(shown.kinds(), [NoticeKind::BudgetReached]);
    }
}
