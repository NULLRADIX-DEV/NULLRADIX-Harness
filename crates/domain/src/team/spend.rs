use crate::Spend;
use crate::budget::{
    BUDGET_REACHED_PERCENT, BUDGET_WARNING_PERCENT, NANOS_PER_CENT, dollar_nanos, share,
};

/// The limits of a team; none set means the project and day budgets are all that apply.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TeamBudget {
    pub cents: Option<i64>,
    pub tokens: Option<i64>,
}

/// What the spend of a team means for its next member run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamBudgetCheck {
    Within,
    /// 80 % is reached and no warning went out yet.
    Warn,
    /// 100 % is reached: no new member run, the running ones finish.
    Hold,
}

fn limit(value: i64) -> u128 {
    u128::try_from(value).unwrap_or(0)
}

/// How far the spend is along the furthest limit, rounded down; none without limits.
#[must_use]
pub fn spend_percent(budget: TeamBudget, spend: Spend) -> Option<u32> {
    let by_cost = budget
        .cents
        .map(|cents| share(dollar_nanos(spend.cost_usd), limit(cents) * NANOS_PER_CENT));
    let by_tokens = budget
        .tokens
        .map(|tokens| share(limit(spend.tokens), limit(tokens)));
    by_cost.into_iter().chain(by_tokens).max()
}

/// The cost in whole cents, rounded down.
#[must_use]
pub fn spend_cents(spend: Spend) -> i64 {
    i64::try_from(dollar_nanos(spend.cost_usd) / NANOS_PER_CENT).unwrap_or(i64::MAX)
}

/// The warning comes once, `warned` tells that it did; the hold comes at every check.
#[must_use]
pub fn check_budget(budget: TeamBudget, spend: Spend, warned: bool) -> TeamBudgetCheck {
    match spend_percent(budget, spend) {
        Some(percent) if percent >= BUDGET_REACHED_PERCENT => TeamBudgetCheck::Hold,
        Some(percent) if percent >= BUDGET_WARNING_PERCENT && !warned => TeamBudgetCheck::Warn,
        _ => TeamBudgetCheck::Within,
    }
}

/// The reason on the held team and its ticket.
#[must_use]
pub fn hold_text(percent: u32) -> String {
    format!("Team: budget reached ({percent} %)")
}

/// The status message of the warning.
#[must_use]
pub fn warning_text(percent: u32) -> String {
    format!("Team: {percent} % of the budget is spent")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spend(usd: f64, tokens: i64) -> Spend {
        Spend {
            cost_usd: usd,
            tokens,
        }
    }

    const CAPPED: TeamBudget = TeamBudget {
        cents: Some(1000),
        tokens: None,
    };

    #[test]
    fn the_cost_in_cents_rounds_down() {
        assert_eq!(spend_cents(spend(0.0, 0)), 0);
        assert_eq!(spend_cents(spend(1.239, 5)), 123);
        assert_eq!(spend_cents(spend(-3.0, 0)), 0);
    }

    #[test]
    fn no_limit_never_warns_or_holds() {
        let none = TeamBudget::default();
        assert_eq!(spend_percent(none, spend(999.0, 1 << 40)), None);
        assert_eq!(
            check_budget(none, spend(999.0, 1 << 40), false),
            TeamBudgetCheck::Within
        );
    }

    #[test]
    fn eighty_percent_warns_once() {
        assert_eq!(
            check_budget(CAPPED, spend(7.99, 0), false),
            TeamBudgetCheck::Within
        );
        assert_eq!(spend_percent(CAPPED, spend(8.0, 0)), Some(80));
        assert_eq!(
            check_budget(CAPPED, spend(8.0, 0), false),
            TeamBudgetCheck::Warn
        );
        assert_eq!(
            check_budget(CAPPED, spend(9.5, 0), true),
            TeamBudgetCheck::Within
        );
    }

    #[test]
    fn one_hundred_percent_holds_even_after_the_warning() {
        for warned in [false, true] {
            assert_eq!(
                check_budget(CAPPED, spend(10.0, 0), warned),
                TeamBudgetCheck::Hold
            );
        }
        assert_eq!(hold_text(104), "Team: budget reached (104 %)");
        assert_eq!(warning_text(80), "Team: 80 % of the budget is spent");
    }

    #[test]
    fn the_furthest_limit_decides() {
        let both = TeamBudget {
            cents: Some(10_000),
            tokens: Some(1000),
        };
        assert_eq!(spend_percent(both, spend(1.0, 900)), Some(90));
        assert_eq!(
            check_budget(both, spend(1.0, 1000), false),
            TeamBudgetCheck::Hold
        );
        assert_eq!(spend_percent(both, spend(50.0, 100)), Some(50));
    }
}
