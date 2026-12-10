use std::process::ExitCode;

use clap::Subcommand;
use nullradix_api::{BudgetDto, BudgetPeriodDto, BudgetScopeDto, BudgetStateDto, ReleaseBudget};
use nullradix_client::Client;
use nullradix_domain::{Timestamp, tokens_text};
use uuid::Uuid;

use crate::table::{Column, ascii, render};

#[derive(Subcommand)]
pub(crate) enum BudgetCommand {
    /// List the budgets with what is spent of them; they are set on the costs page
    List {
        /// Print JSON instead of a table
        #[arg(long)]
        json: bool,
    },
    /// Let runs start under a reached budget until the end of its period
    Release {
        /// Budget id, as `nullradix budget list` shows it
        id: Uuid,
    },
}

pub(crate) fn run(command: &BudgetCommand, client: &Client) -> anyhow::Result<ExitCode> {
    match *command {
        BudgetCommand::List { json } => {
            let budgets = client.list_budgets()?.items;
            if json {
                println!("{}", serde_json::to_string_pretty(&budgets)?);
            } else {
                print!("{}", describe_list(&budgets));
            }
        }
        BudgetCommand::Release { id } => {
            let budget = client.get_budget(id)?;
            let released = client.release_budget(
                id,
                &ReleaseBudget {
                    version: budget.version,
                },
            )?;
            println!(
                "{} budget of {} is now {}",
                period_text(released.period),
                scope_text(&released),
                state_text(&released)
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

const fn period_text(period: BudgetPeriodDto) -> &'static str {
    match period {
        BudgetPeriodDto::Day => "day",
        BudgetPeriodDto::Month => "month",
    }
}

fn scope_text(budget: &BudgetDto) -> String {
    match budget.scope {
        BudgetScopeDto::All => String::from("all runs"),
        BudgetScopeDto::Project => format!(
            "project {}",
            ascii(budget.project_key.as_deref().unwrap_or("?"))
        ),
        BudgetScopeDto::Account => format!(
            "account {}",
            ascii(budget.account_name.as_deref().unwrap_or("?"))
        ),
    }
}

/// Spent against each set limit, such as `0.43/0.40 USD, 1.2M/2M tokens`.
fn spent_text(budget: &BudgetDto) -> String {
    let mut parts = Vec::new();
    if let Some(limit) = budget.limit_usd {
        parts.push(format!("{:.2}/{limit:.2} USD", budget.standing.spent_usd));
    }
    if let Some(limit) = budget.limit_tokens {
        parts.push(format!(
            "{}/{} tokens",
            tokens_text(budget.standing.spent_tokens),
            tokens_text(limit)
        ));
    }
    parts.join(", ")
}

fn state_text(budget: &BudgetDto) -> String {
    match (budget.standing.state, budget.released_until) {
        (BudgetStateDto::Ok, _) => String::from("ok"),
        (BudgetStateDto::Warning, _) => String::from("warning"),
        (BudgetStateDto::Reached, _) => String::from("reached"),
        (BudgetStateDto::Released, Some(until)) => {
            format!("released until {}", Timestamp::from_millis(until))
        }
        (BudgetStateDto::Released, None) => String::from("released"),
    }
}

fn describe_list(budgets: &[BudgetDto]) -> String {
    if budgets.is_empty() {
        return String::from("no budgets yet, set one on the costs page of the web UI\n");
    }
    let rows: Vec<Vec<String>> = budgets
        .iter()
        .map(|budget| {
            vec![
                budget.id.to_string(),
                scope_text(budget),
                period_text(budget.period).to_owned(),
                spent_text(budget),
                format!("{}%", budget.standing.percent),
                state_text(budget),
            ]
        })
        .collect();
    render(
        &[
            Column::left("ID"),
            Column::left("SCOPE"),
            Column::left("PERIOD"),
            Column::left("SPENT"),
            Column::right("PERCENT"),
            Column::left("STATE"),
        ],
        &rows,
    )
}

#[cfg(test)]
mod tests {
    use nullradix_api::BudgetStandingDto;

    use super::*;

    fn budget(scope: BudgetScopeDto, state: BudgetStateDto, percent: u32) -> BudgetDto {
        BudgetDto {
            id: Uuid::from_u128(1),
            scope,
            project_id: None,
            project_key: None,
            project_name: None,
            account_id: None,
            account_name: None,
            period: BudgetPeriodDto::Day,
            limit_usd: Some(0.4),
            limit_tokens: None,
            released_until: None,
            version: 1,
            created_at: 0,
            updated_at: 0,
            standing: BudgetStandingDto {
                period_starts_at: 0,
                period_ends_at: 0,
                spent_usd: 0.4321,
                spent_tokens: 1_200_000,
                percent,
                state,
            },
        }
    }

    #[test]
    fn a_line_per_budget_shows_scope_period_spent_percent_and_state() {
        let mut project = budget(BudgetScopeDto::Project, BudgetStateDto::Warning, 84);
        project.id = Uuid::from_u128(2);
        project.project_key = Some(String::from("ARC"));
        project.period = BudgetPeriodDto::Month;
        project.limit_usd = Some(500.0);
        project.limit_tokens = Some(2_000_000);
        project.standing.spent_usd = 420.0;
        let reached = budget(BudgetScopeDto::All, BudgetStateDto::Reached, 108);
        assert_eq!(
            describe_list(&[reached, project]),
            "ID                                    SCOPE        PERIOD  SPENT                              PERCENT  STATE\n\
             00000000-0000-0000-0000-000000000001  all runs     day     0.43/0.40 USD                         108%  reached\n\
             00000000-0000-0000-0000-000000000002  project ARC  month   420.00/500.00 USD, 1.2M/2M tokens      84%  warning\n"
        );
    }

    #[test]
    fn a_released_budget_says_until_when() {
        let mut released = budget(BudgetScopeDto::Account, BudgetStateDto::Released, 120);
        released.account_name = Some(String::from("Work"));
        released.released_until = Some(1_764_000_000_000);
        assert_eq!(scope_text(&released), "account Work");
        assert_eq!(
            state_text(&released),
            "released until 2025-11-24T16:00:00.000Z"
        );
    }

    #[test]
    fn no_budgets_point_to_the_place_to_set_one() {
        assert_eq!(
            describe_list(&[]),
            "no budgets yet, set one on the costs page of the web UI\n"
        );
    }

    #[test]
    fn a_token_only_budget_shows_no_dollars() {
        let mut tokens = budget(BudgetScopeDto::All, BudgetStateDto::Ok, 60);
        tokens.limit_usd = None;
        tokens.limit_tokens = Some(2_000_000);
        assert_eq!(spent_text(&tokens), "1.2M/2M tokens");
    }

    #[test]
    fn names_cannot_bring_control_characters() {
        let mut account = budget(BudgetScopeDto::Account, BudgetStateDto::Ok, 1);
        account.account_name = Some(String::from("Wo\u{1b}rk"));
        assert_eq!(scope_text(&account), "account Wo?rk");
    }
}
