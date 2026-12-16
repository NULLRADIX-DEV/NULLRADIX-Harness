//! Spending limits per local day or month and how far the spend has come.

use crate::timestamp::{civil_date, days_from_civil};
use crate::{Account, Id, Project, Timestamp, Version};

/// Most budgets kept at once.
pub const BUDGETS_MAX: usize = 100;
/// Largest dollar limit in cents.
pub const BUDGET_CENTS_MAX: i64 = 10_000_000;
/// Largest token limit.
pub const BUDGET_TOKENS_MAX: i64 = 1_000_000_000_000;
/// From this percent a budget warns.
pub const BUDGET_WARNING_PERCENT: u32 = 80;
/// From this percent a budget holds new runs.
pub const BUDGET_REACHED_PERCENT: u32 = 100;

const BUDGET_USD_MIN: f64 = 0.01;
const BUDGET_USD_MAX: f64 = 100_000.0;
/// A dollar amount may differ this much from whole cents.
const CENT_TOLERANCE: f64 = 1e-6;
const NANOS_PER_USD: f64 = 1e9;
pub(crate) const NANOS_PER_CENT: u128 = 10_000_000;

/// A refused field of a budget, named as the API names it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{field}: {message}")]
pub struct BudgetProblem {
    pub field: &'static str,
    pub message: String,
}

impl BudgetProblem {
    #[must_use]
    pub fn new(field: &'static str, message: &str) -> Self {
        Self {
            field,
            message: message.to_owned(),
        }
    }
}

/// The calendar unit a budget counts in; day and month of the local clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BudgetPeriod {
    Day,
    Month,
}

impl BudgetPeriod {
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "day" => Some(Self::Day),
            "month" => Some(Self::Month),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Month => "month",
        }
    }
}

/// Which runs a budget counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BudgetScope {
    /// Every run.
    All,
    /// Runs of the tickets and questions of one project.
    Project(Id<Project>),
    /// Runs on one account.
    Account(Id<Account>),
}

impl BudgetScope {
    /// The scope a request names; every field the combination refuses is reported.
    pub fn parse(
        scope: &str,
        project: Option<Id<Project>>,
        account: Option<Id<Account>>,
    ) -> Result<Self, Vec<BudgetProblem>> {
        let mut problems = Vec::new();
        let found = match scope {
            "all" => Some(Self::All),
            "project" => {
                let found = project.map(Self::Project);
                if found.is_none() {
                    problems.push(BudgetProblem::new(
                        "projectId",
                        "is required for the scope project",
                    ));
                }
                found
            }
            "account" => {
                let found = account.map(Self::Account);
                if found.is_none() {
                    problems.push(BudgetProblem::new(
                        "accountId",
                        "is required for the scope account",
                    ));
                }
                found
            }
            _ => {
                problems.push(BudgetProblem::new(
                    "scope",
                    "must be all, project or account",
                ));
                None
            }
        };
        if matches!(scope, "all" | "project" | "account") {
            if project.is_some() && scope != "project" {
                problems.push(BudgetProblem::new(
                    "projectId",
                    "is only allowed for the scope project",
                ));
            }
            if account.is_some() && scope != "account" {
                problems.push(BudgetProblem::new(
                    "accountId",
                    "is only allowed for the scope account",
                ));
            }
        }
        match found {
            Some(scope) if problems.is_empty() => Ok(scope),
            _ => Err(problems),
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Project(_) => "project",
            Self::Account(_) => "account",
        }
    }
}

/// What a request does to one limit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LimitChange<T> {
    Keep,
    Clear,
    Set(T),
}

/// The dollar and token limit of a budget; at least one is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetLimits {
    cents: Option<i64>,
    tokens: Option<i64>,
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "the amount is checked to lie between one cent and the largest limit"
)]
fn cents_of(usd: f64) -> Result<i64, &'static str> {
    if !usd.is_finite() {
        return Err("must be a number");
    }
    if !(BUDGET_USD_MIN..=BUDGET_USD_MAX).contains(&usd) {
        return Err("must be from 0.01 to 100000");
    }
    let scaled = usd * 100.0;
    let cents = scaled.round();
    if (scaled - cents).abs() > CENT_TOLERANCE {
        return Err("has at most two decimals");
    }
    Ok(cents as i64)
}

fn checked_tokens(tokens: i64) -> Result<i64, &'static str> {
    if (1..=BUDGET_TOKENS_MAX).contains(&tokens) {
        Ok(tokens)
    } else {
        Err("must be from 1 to 1000000000000")
    }
}

impl BudgetLimits {
    /// New limits from what a request sent; `None` leaves a limit unset.
    pub fn parse(usd: Option<f64>, tokens: Option<i64>) -> Result<Self, Vec<BudgetProblem>> {
        Self {
            cents: None,
            tokens: None,
        }
        .changed(
            usd.map_or(LimitChange::Clear, LimitChange::Set),
            tokens.map_or(LimitChange::Clear, LimitChange::Set),
        )
    }

    /// These limits with the changes applied; one limit must remain.
    pub fn changed(
        &self,
        usd: LimitChange<f64>,
        tokens: LimitChange<i64>,
    ) -> Result<Self, Vec<BudgetProblem>> {
        let mut problems = Vec::new();
        let cents = match usd {
            LimitChange::Keep => self.cents,
            LimitChange::Clear => None,
            LimitChange::Set(value) => cents_of(value)
                .map_err(|message| problems.push(BudgetProblem::new("limitUsd", message)))
                .ok(),
        };
        let tokens = match tokens {
            LimitChange::Keep => self.tokens,
            LimitChange::Clear => None,
            LimitChange::Set(value) => checked_tokens(value)
                .map_err(|message| problems.push(BudgetProblem::new("limitTokens", message)))
                .ok(),
        };
        if problems.is_empty() && cents.is_none() && tokens.is_none() {
            problems.push(BudgetProblem::new(
                "limitUsd",
                "set a dollar or a token limit",
            ));
        }
        if problems.is_empty() {
            Ok(Self { cents, tokens })
        } else {
            Err(problems)
        }
    }

    /// For stores only: trusts the values as stored; `None` when no limit is set.
    #[must_use]
    pub const fn restore(cents: Option<i64>, tokens: Option<i64>) -> Option<Self> {
        if cents.is_none() && tokens.is_none() {
            None
        } else {
            Some(Self { cents, tokens })
        }
    }

    #[must_use]
    pub const fn cents(&self) -> Option<i64> {
        self.cents
    }

    #[must_use]
    pub const fn tokens(&self) -> Option<i64> {
        self.tokens
    }

    /// The dollar limit; cents are small enough to be exact.
    #[must_use]
    pub fn usd(&self) -> Option<f64> {
        self.cents
            .and_then(|cents| i32::try_from(cents).ok())
            .map(|cents| f64::from(cents) / 100.0)
    }
}

/// Every field of a stored budget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetRecord {
    pub id: Id<Budget>,
    pub scope: BudgetScope,
    pub period: BudgetPeriod,
    pub limits: BudgetLimits,
    /// A reached budget lets runs start until this moment.
    pub released_until: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub version: Version,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Budget(BudgetRecord);

impl Budget {
    #[must_use]
    pub const fn create(
        id: Id<Self>,
        scope: BudgetScope,
        period: BudgetPeriod,
        limits: BudgetLimits,
        now: Timestamp,
    ) -> Self {
        Self(BudgetRecord {
            id,
            scope,
            period,
            limits,
            released_until: None,
            created_at: now,
            updated_at: now,
            version: Version::INITIAL,
        })
    }

    /// The budget with other limits; `None` when they are the same.
    #[must_use]
    pub fn limits_changed(&self, limits: BudgetLimits, now: Timestamp) -> Option<Self> {
        (limits != self.0.limits).then(|| {
            let mut record = self.0.clone();
            record.limits = limits;
            self.bumped(record, now)
        })
    }

    /// The budget letting runs start until `until`.
    #[must_use]
    pub fn released(&self, until: Timestamp, now: Timestamp) -> Self {
        let mut record = self.0.clone();
        record.released_until = Some(until);
        self.bumped(record, now)
    }

    fn bumped(&self, mut record: BudgetRecord, now: Timestamp) -> Self {
        record.updated_at = now.max(self.0.updated_at);
        record.version = self.0.version.next();
        Self(record)
    }

    #[must_use]
    pub const fn record(&self) -> &BudgetRecord {
        &self.0
    }

    /// For stores only: trusts the record as stored.
    #[must_use]
    pub const fn restore(record: BudgetRecord) -> Self {
        Self(record)
    }
}

/// What the runs of a scope cost in a period.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spend {
    pub cost_usd: f64,
    /// Input, output and cache write tokens; cache reads are left out.
    pub tokens: i64,
}

impl Spend {
    /// The cost to the nanodollar, the precision the standing counts in.
    #[must_use]
    pub fn cost_usd_rounded(&self) -> f64 {
        (self.cost_usd * NANOS_PER_USD).round() / NANOS_PER_USD
    }
}

/// The first moment of a period and the first moment after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeriodBounds {
    pub starts_at: Timestamp,
    pub ends_at: Timestamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetState {
    Ok,
    Warning,
    Reached,
    /// Reached, but a person lets runs start until the end of the period.
    Released,
}

impl BudgetState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Warning => "warning",
            Self::Reached => "reached",
            Self::Released => "released",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetStanding {
    /// The larger share of the set limits, rounded down.
    pub percent: u32,
    pub state: BudgetState,
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is above zero, and the cast saturates"
)]
pub(crate) fn dollar_nanos(cost_usd: f64) -> u128 {
    let nanos = (cost_usd * NANOS_PER_USD).round();
    if nanos > 0.0 { nanos as u128 } else { 0 }
}

pub(crate) fn share(spent: u128, limit: u128) -> u32 {
    if limit == 0 {
        return 0;
    }
    u32::try_from(spent.saturating_mul(100) / limit).unwrap_or(u32::MAX)
}

/// The share of each set limit that is spent, rounded down.
fn shares(budget: &Budget, spend: Spend) -> (Option<u32>, Option<u32>) {
    let record = budget.record();
    let by_cost = record.limits.cents().map(|cents| {
        share(
            dollar_nanos(spend.cost_usd),
            u128::try_from(cents).unwrap_or(0) * NANOS_PER_CENT,
        )
    });
    let by_tokens = record.limits.tokens().map(|limit| {
        share(
            u128::try_from(spend.tokens).unwrap_or(0),
            u128::try_from(limit).unwrap_or(0),
        )
    });
    (by_cost, by_tokens)
}

/// How far the spend has come against the limits, and what that means at `now`.
#[must_use]
pub fn standing(budget: &Budget, spend: Spend, now: Timestamp) -> BudgetStanding {
    let record = budget.record();
    let (by_cost, by_tokens) = shares(budget, spend);
    let percent = by_cost.into_iter().chain(by_tokens).max().unwrap_or(0);
    let state = if percent >= BUDGET_REACHED_PERCENT {
        if record.released_until.is_some_and(|until| until > now) {
            BudgetState::Released
        } else {
            BudgetState::Reached
        }
    } else if percent >= BUDGET_WARNING_PERCENT {
        BudgetState::Warning
    } else {
        BudgetState::Ok
    };
    BudgetStanding { percent, state }
}

/// The limit that is furthest along and what is spent against it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Leading {
    Usd { spent: f64, limit: f64 },
    Tokens { spent: i64, limit: i64 },
}

impl Leading {
    /// For example `12.40 of 12.00 USD` or `2.1M of 2M tokens`.
    #[must_use]
    pub fn text(&self) -> String {
        match *self {
            Self::Usd { spent, limit } => format!("{spent:.2} of {limit:.2} USD"),
            Self::Tokens { spent, limit } => {
                format!("{} of {} tokens", tokens_text(spent), tokens_text(limit))
            }
        }
    }
}

/// A token count with K, M or B and one decimal, rounded down.
#[must_use]
pub fn tokens_text(tokens: i64) -> String {
    for (size, suffix) in [(1_000_000_000, "B"), (1_000_000, "M"), (1_000, "K")] {
        if tokens >= size {
            let tenths = tokens.saturating_mul(10) / size;
            return match tenths % 10 {
                0 => format!("{}{suffix}", tenths / 10),
                tenth => format!("{}.{tenth}{suffix}", tenths / 10),
            };
        }
    }
    tokens.to_string()
}

/// The limit with the larger share; the dollar limit when both are equal.
#[must_use]
pub fn leading(budget: &Budget, spend: Spend) -> Option<Leading> {
    let limits = budget.record().limits;
    let (by_cost, by_tokens) = shares(budget, spend);
    let usd = || {
        limits.usd().map(|limit| Leading::Usd {
            spent: spend.cost_usd_rounded(),
            limit,
        })
    };
    let tokens = || {
        limits.tokens().map(|limit| Leading::Tokens {
            spent: spend.tokens,
            limit,
        })
    };
    match (by_cost, by_tokens) {
        (Some(cost), Some(count)) if count > cost => tokens(),
        (Some(_), _) => usd(),
        (None, _) => tokens(),
    }
}

/// The first local day of the period holding `today` and the first day after it.
#[must_use]
pub fn period_days(period: BudgetPeriod, today: i64) -> (i64, i64) {
    match period {
        BudgetPeriod::Day => (today, today + 1),
        BudgetPeriod::Month => {
            let (year, month, _) = civil_date(today);
            let (next_year, next_month) = if month == 12 {
                (year + 1, 1)
            } else {
                (year, month + 1)
            };
            (
                days_from_civil(year, month, 1),
                days_from_civil(next_year, next_month, 1),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    type Case<'a> = (
        &'a str,
        Option<Id<Project>>,
        Option<Id<Account>>,
        &'a [&'a str],
    );

    use uuid::Uuid;

    use super::*;

    fn at(millis: i64) -> Timestamp {
        Timestamp::from_millis(millis)
    }

    fn limits(usd: Option<f64>, tokens: Option<i64>) -> BudgetLimits {
        BudgetLimits::parse(usd, tokens).unwrap()
    }

    fn budget(usd: Option<f64>, tokens: Option<i64>) -> Budget {
        Budget::create(
            Id::from_uuid(Uuid::from_u128(1)),
            BudgetScope::All,
            BudgetPeriod::Day,
            limits(usd, tokens),
            at(1),
        )
    }

    fn state_of(budget: &Budget, cost_usd: f64, tokens: i64, now: i64) -> (u32, BudgetState) {
        let found = standing(budget, Spend { cost_usd, tokens }, at(now));
        (found.percent, found.state)
    }

    fn fields(result: Result<impl std::fmt::Debug, Vec<BudgetProblem>>) -> Vec<&'static str> {
        result
            .unwrap_err()
            .iter()
            .map(|problem| problem.field)
            .collect()
    }

    #[test]
    fn dollars_become_whole_cents_with_at_most_two_decimals() {
        for (usd, cents) in [
            (0.01, 1),
            (0.1, 10),
            (0.29, 29),
            (12.5, 1250),
            (40.12, 4012),
            (1234.56, 123_456),
            (100_000.0, BUDGET_CENTS_MAX),
        ] {
            assert_eq!(limits(Some(usd), None).cents(), Some(cents), "{usd}");
        }
        for usd in [0.001, 0.015, 1.005, 12.345, 0.009, 100_000.01] {
            assert_eq!(
                fields(BudgetLimits::parse(Some(usd), None)),
                ["limitUsd"],
                "{usd}"
            );
        }
        for usd in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(BudgetLimits::parse(Some(usd), None).is_err(), "{usd}");
        }
        assert_eq!(limits(Some(12.5), None).usd(), Some(12.5));
        assert_eq!(limits(None, Some(5)).usd(), None);
    }

    #[test]
    fn tokens_are_bounded_and_one_limit_is_needed() {
        assert_eq!(limits(None, Some(1)).tokens(), Some(1));
        assert_eq!(
            limits(None, Some(BUDGET_TOKENS_MAX)).tokens(),
            Some(BUDGET_TOKENS_MAX)
        );
        for tokens in [0, -5, BUDGET_TOKENS_MAX + 1] {
            assert_eq!(
                fields(BudgetLimits::parse(None, Some(tokens))),
                ["limitTokens"],
                "{tokens}"
            );
        }
        let none = BudgetLimits::parse(None, None).unwrap_err();
        assert_eq!(none.len(), 1);
        assert_eq!(none[0].field, "limitUsd");
        assert_eq!(none[0].message, "set a dollar or a token limit");
        assert_eq!(
            fields(BudgetLimits::parse(Some(0.001), Some(0))),
            ["limitUsd", "limitTokens"]
        );
    }

    #[test]
    fn a_limit_is_kept_cleared_or_set_but_one_stays() {
        let both = limits(Some(10.0), Some(500));
        let usd_only = both.changed(LimitChange::Keep, LimitChange::Clear).unwrap();
        assert_eq!((usd_only.cents(), usd_only.tokens()), (Some(1000), None));
        let swapped = usd_only
            .changed(LimitChange::Clear, LimitChange::Set(7))
            .unwrap();
        assert_eq!((swapped.cents(), swapped.tokens()), (None, Some(7)));
        assert_eq!(
            fields(both.changed(LimitChange::Clear, LimitChange::Clear)),
            ["limitUsd"]
        );
        assert_eq!(
            fields(usd_only.changed(LimitChange::Clear, LimitChange::Keep)),
            ["limitUsd"]
        );
        assert_eq!(
            fields(both.changed(LimitChange::Set(0.001), LimitChange::Keep)),
            ["limitUsd"]
        );
        assert_eq!(
            both.changed(LimitChange::Keep, LimitChange::Keep).unwrap(),
            both
        );
        assert_eq!(BudgetLimits::restore(None, None), None);
        assert_eq!(
            BudgetLimits::restore(Some(5), None).unwrap().cents(),
            Some(5)
        );
    }

    #[test]
    fn the_scope_follows_its_ids() {
        let project = Id::from_uuid(Uuid::from_u128(2));
        let account = Id::from_uuid(Uuid::from_u128(3));
        assert_eq!(BudgetScope::parse("all", None, None), Ok(BudgetScope::All));
        assert_eq!(
            BudgetScope::parse("project", Some(project), None),
            Ok(BudgetScope::Project(project))
        );
        assert_eq!(
            BudgetScope::parse("account", None, Some(account)),
            Ok(BudgetScope::Account(account))
        );
        let cases: [Case<'_>; 9] = [
            ("all", Some(project), None, &["projectId"]),
            ("all", None, Some(account), &["accountId"]),
            (
                "all",
                Some(project),
                Some(account),
                &["projectId", "accountId"],
            ),
            ("project", None, None, &["projectId"]),
            ("project", None, Some(account), &["projectId", "accountId"]),
            ("account", Some(project), None, &["accountId", "projectId"]),
            ("project", Some(project), Some(account), &["accountId"]),
            ("account", Some(project), Some(account), &["projectId"]),
            ("team", None, None, &["scope"]),
        ];
        for (scope, project, account, expected) in cases {
            assert_eq!(
                fields(BudgetScope::parse(scope, project, account)),
                expected,
                "{scope}"
            );
        }
        assert_eq!(
            fields(BudgetScope::parse("account", None, None)),
            ["accountId"]
        );
    }

    #[test]
    fn periods_are_named_by_their_text() {
        assert_eq!(BudgetPeriod::parse("day"), Some(BudgetPeriod::Day));
        assert_eq!(BudgetPeriod::parse("month"), Some(BudgetPeriod::Month));
        assert_eq!(BudgetPeriod::parse("week"), None);
        assert_eq!(BudgetPeriod::parse("Day"), None);
        assert_eq!(BudgetPeriod::Month.as_str(), "month");
        assert!(BudgetPeriod::Day < BudgetPeriod::Month);
    }

    #[test]
    fn the_larger_share_of_the_limits_counts() {
        let both = budget(Some(10.0), Some(1000));
        // dollars at 50 %, tokens at 90 %
        assert_eq!(state_of(&both, 5.0, 900, 0), (90, BudgetState::Warning));
        // dollars at 120 %, tokens at 10 %
        assert_eq!(state_of(&both, 12.0, 100, 0), (120, BudgetState::Reached));
        let usd_only = budget(Some(10.0), None);
        assert_eq!(
            state_of(&usd_only, 3.0, 1_000_000, 0),
            (30, BudgetState::Ok)
        );
        let tokens_only = budget(None, Some(1000));
        assert_eq!(state_of(&tokens_only, 99.0, 250, 0), (25, BudgetState::Ok));
    }

    #[test]
    fn the_state_changes_at_80_and_100_percent() {
        let capped = budget(Some(10.0), None);
        assert_eq!(state_of(&capped, 0.0, 0, 0), (0, BudgetState::Ok));
        assert_eq!(state_of(&capped, 7.99, 0, 0), (79, BudgetState::Ok));
        assert_eq!(state_of(&capped, 8.0, 0, 0), (80, BudgetState::Warning));
        assert_eq!(state_of(&capped, 9.99, 0, 0), (99, BudgetState::Warning));
        assert_eq!(state_of(&capped, 10.0, 0, 0), (100, BudgetState::Reached));
        assert_eq!(state_of(&capped, 10.01, 0, 0), (100, BudgetState::Reached));
        let tokens = budget(None, Some(1000));
        assert_eq!(state_of(&tokens, 0.0, 799, 0), (79, BudgetState::Ok));
        assert_eq!(state_of(&tokens, 0.0, 800, 0), (80, BudgetState::Warning));
        assert_eq!(state_of(&tokens, 0.0, 1000, 0), (100, BudgetState::Reached));
    }

    #[test]
    fn float_sums_do_not_move_a_boundary() {
        // 0.1 + 0.2 is 0.30000000000000004 and 0.8 is not exact either
        let small = budget(Some(1.0), None);
        assert_eq!(state_of(&small, 0.1 + 0.7, 0, 0).0, 80);
        let thirty = budget(Some(0.3), None);
        assert_eq!(state_of(&thirty, 0.1 + 0.2, 0, 0).0, 100);
        let cents = budget(Some(0.29), None);
        assert_eq!(state_of(&cents, 0.29, 0, 0), (100, BudgetState::Reached));
    }

    #[test]
    fn bad_spends_count_as_nothing_and_huge_ones_saturate() {
        let capped = budget(Some(10.0), Some(1000));
        assert_eq!(state_of(&capped, f64::NAN, -5, 0), (0, BudgetState::Ok));
        assert_eq!(state_of(&capped, -3.0, 0, 0), (0, BudgetState::Ok));
        assert_eq!(state_of(&capped, 0.0, i64::MAX, 0).1, BudgetState::Reached);
        assert_eq!(state_of(&capped, 1e300, 0, 0).0, u32::MAX);
    }

    #[test]
    fn the_leading_limit_names_what_is_spent_against_it() {
        let both = budget(Some(12.0), Some(2_000_000));
        let text = |spend: Spend| leading(&both, spend).map(|found| found.text());
        // dollars at 103 %, tokens at 5 %
        assert_eq!(
            text(Spend {
                cost_usd: 12.4,
                tokens: 100_000
            }),
            Some(String::from("12.40 of 12.00 USD"))
        );
        // dollars at 10 %, tokens at 105 %
        assert_eq!(
            text(Spend {
                cost_usd: 1.2,
                tokens: 2_100_000
            }),
            Some(String::from("2.1M of 2M tokens"))
        );
        // equal shares name the dollars
        assert_eq!(
            text(Spend {
                cost_usd: 12.0,
                tokens: 2_000_000
            }),
            Some(String::from("12.00 of 12.00 USD"))
        );
        let tokens_only = budget(None, Some(1_500));
        assert_eq!(
            leading(
                &tokens_only,
                Spend {
                    cost_usd: 99.0,
                    tokens: 1_499
                }
            )
            .map(|found| found.text()),
            Some(String::from("1.4K of 1.5K tokens"))
        );
    }

    #[test]
    fn token_counts_are_written_short_and_rounded_down() {
        assert_eq!(tokens_text(999), "999");
        assert_eq!(tokens_text(1_000), "1K");
        assert_eq!(tokens_text(1_999_999), "1.9M");
        assert_eq!(tokens_text(2_000_000), "2M");
        assert_eq!(tokens_text(3_250_000_000), "3.2B");
        assert_eq!(tokens_text(1_000_000_000_000), "1000B");
    }

    #[test]
    fn a_release_holds_until_its_moment_and_only_a_reached_budget_shows_it() {
        let released = budget(Some(10.0), None).released(at(1000), at(5));
        assert_eq!(
            state_of(&released, 10.0, 0, 999),
            (100, BudgetState::Released)
        );
        assert_eq!(
            state_of(&released, 10.0, 0, 1000),
            (100, BudgetState::Reached)
        );
        assert_eq!(
            state_of(&released, 10.0, 0, 5000),
            (100, BudgetState::Reached)
        );
        assert_eq!(state_of(&released, 8.0, 0, 0), (80, BudgetState::Warning));
        assert_eq!(state_of(&released, 1.0, 0, 0), (10, BudgetState::Ok));
    }

    #[test]
    fn a_change_bumps_the_version_and_keeps_the_time_moving_forward() {
        let first = budget(Some(10.0), None);
        let record = first.record();
        assert_eq!(
            (record.version, record.created_at, record.updated_at),
            (Version::INITIAL, at(1), at(1))
        );
        assert_eq!(first.limits_changed(limits(Some(10.0), None), at(9)), None);
        let raised = first
            .limits_changed(limits(Some(20.0), Some(5)), at(9))
            .unwrap();
        assert_eq!(raised.record().version, Version::from_stored(2));
        assert_eq!(raised.record().updated_at, at(9));
        assert_eq!(raised.record().limits.cents(), Some(2000));
        let released = raised.released(at(100), at(3));
        assert_eq!(released.record().version, Version::from_stored(3));
        assert_eq!(released.record().updated_at, at(9));
        assert_eq!(released.record().released_until, Some(at(100)));
        assert_eq!(released.record().created_at, at(1));
        assert_eq!(Budget::restore(released.record().clone()), released);
    }

    fn day(text: &str) -> i64 {
        Timestamp::parse_rfc3339(&format!("{text}T00:00:00Z"))
            .unwrap()
            .as_millis()
            / 86_400_000
    }

    #[test]
    fn a_day_is_one_local_day() {
        let today = day("2026-03-10");
        assert_eq!(period_days(BudgetPeriod::Day, today), (today, today + 1));
    }

    #[test]
    fn a_month_runs_from_its_first_day_to_the_first_of_the_next() {
        for (today, first, after) in [
            ("2026-01-31", "2026-01-01", "2026-02-01"),
            ("2026-01-01", "2026-01-01", "2026-02-01"),
            ("2026-02-28", "2026-02-01", "2026-03-01"),
            ("2028-02-10", "2028-02-01", "2028-03-01"),
            ("2028-02-29", "2028-02-01", "2028-03-01"),
            ("2026-12-08", "2026-12-01", "2027-01-01"),
            ("2026-12-31", "2026-12-01", "2027-01-01"),
            ("2026-06-30", "2026-06-01", "2026-07-01"),
        ] {
            assert_eq!(
                period_days(BudgetPeriod::Month, day(today)),
                (day(first), day(after)),
                "{today}"
            );
        }
        let (first, after) = period_days(BudgetPeriod::Month, day("2028-02-14"));
        assert_eq!(after - first, 29);
        let (first, after) = period_days(BudgetPeriod::Month, day("2026-02-14"));
        assert_eq!(after - first, 28);
    }

    #[test]
    fn a_summed_cost_is_rounded_to_the_nanodollar() {
        let sum = Spend {
            cost_usd: 0.1 + 0.2,
            tokens: 0,
        };
        assert_eq!(sum.cost_usd.to_string(), "0.30000000000000004");
        assert_eq!(sum.cost_usd_rounded().to_string(), "0.3");
        let tiny = Spend {
            cost_usd: 0.000_000_000_4,
            tokens: 0,
        };
        assert_eq!(tiny.cost_usd_rounded().to_string(), "0");
    }
}
