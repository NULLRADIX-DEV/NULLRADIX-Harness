use std::fmt::Write as _;
use std::process::ExitCode;

use clap::{Args, ValueEnum};
use nullradix_api::{CostGroupByDto, CostReportDto, CostTotalsDto};
use nullradix_client::{Client, CostsFilter};
use nullradix_domain::tokens_text;

use crate::table::{Column, ascii, render};

#[derive(Args)]
pub(crate) struct CostsArgs {
    /// First day as YYYY-MM-DD in local time; the first of the month of --to when left out
    #[arg(long, value_name = "DAY")]
    from: Option<String>,
    /// Last day as YYYY-MM-DD in local time; today when left out
    #[arg(long, value_name = "DAY")]
    to: Option<String>,
    /// What to group by, day when left out
    #[arg(long, value_enum)]
    by: Option<By>,
    /// Only the runs of this ticket; without --from and --to its whole history
    #[arg(long, value_name = "KEY")]
    ticket: Option<String>,
    /// Print the JSON of the daemon instead of text
    #[arg(long)]
    json: bool,
}

#[derive(Clone, Copy, ValueEnum)]
enum By {
    Day,
    Project,
    Account,
    Model,
    Ticket,
    Team,
}

impl By {
    const fn name(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Project => "project",
            Self::Account => "account",
            Self::Model => "model",
            Self::Ticket => "ticket",
            Self::Team => "team",
        }
    }
}

pub(crate) fn run(args: &CostsArgs, client: &Client) -> anyhow::Result<ExitCode> {
    let report = client.costs(&CostsFilter {
        from: args.from.as_deref(),
        to: args.to.as_deref(),
        group_by: args.by.map(By::name),
        ticket_key: args.ticket.as_deref(),
    })?;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print!("{}", describe(&report));
    }
    Ok(ExitCode::SUCCESS)
}

const fn group_name(group_by: CostGroupByDto) -> &'static str {
    match group_by {
        CostGroupByDto::Day => "day",
        CostGroupByDto::Project => "project",
        CostGroupByDto::Account => "account",
        CostGroupByDto::Model => "model",
        CostGroupByDto::Ticket => "ticket",
        CostGroupByDto::Team => "team",
    }
}

const fn heads(group_by: CostGroupByDto) -> (&'static str, &'static str) {
    match group_by {
        CostGroupByDto::Day => ("DAY", "NAME"),
        CostGroupByDto::Project => ("PROJECT", "NAME"),
        CostGroupByDto::Account => ("ACCOUNT", "NAME"),
        CostGroupByDto::Model => ("MODEL", "NAME"),
        CostGroupByDto::Ticket => ("TICKET", "TITLE"),
        CostGroupByDto::Team => ("TEAM", "TICKET"),
    }
}

/// Input, output and cache write tokens: the ones a token budget counts.
fn counted_tokens(totals: &CostTotalsDto) -> i64 {
    totals
        .input_tokens
        .saturating_add(totals.output_tokens)
        .saturating_add(totals.cache_write_tokens)
}

fn runs_text(count: u32) -> String {
    if count == 1 {
        String::from("1 run")
    } else {
        format!("{count} runs")
    }
}

fn totals_line(total: &CostTotalsDto) -> String {
    let mut out = format!(
        "{}, {:.2} USD, {} tokens (input {}, output {}, cache write {}), cache read {}",
        runs_text(total.runs),
        total.cost_usd,
        tokens_text(counted_tokens(total)),
        tokens_text(total.input_tokens),
        tokens_text(total.output_tokens),
        tokens_text(total.cache_write_tokens),
        tokens_text(total.cache_read_tokens),
    );
    if total.runs_without_cost > 0 {
        let _ = write!(out, ", {} without cost", runs_text(total.runs_without_cost));
    }
    out
}

fn describe(report: &CostReportDto) -> String {
    let mut out = format!(
        "costs {} to {}, by {}\n{}\n",
        report.from,
        report.to,
        group_name(report.group_by),
        totals_line(&report.total)
    );
    if report.total.runs == 0 {
        out.push_str("no runs in this range\n");
        return out;
    }
    let (key_head, name_head) = heads(report.group_by);
    let named = report.items.iter().any(|group| group.label != group.key);
    let mut columns = vec![Column::left(key_head)];
    if named {
        columns.push(Column::left(name_head));
    }
    columns.extend([
        Column::right("COST USD"),
        Column::right("TOKENS"),
        Column::right("RUNS"),
    ]);
    let rows: Vec<Vec<String>> = report
        .items
        .iter()
        .map(|group| {
            let mut row = vec![ascii(&group.key)];
            if named {
                row.push(ascii(&group.label));
            }
            row.extend([
                format!("{:.2}", group.totals.cost_usd),
                tokens_text(counted_tokens(&group.totals)),
                group.totals.runs.to_string(),
            ]);
            row
        })
        .collect();
    out.push('\n');
    out.push_str(&render(&columns, &rows));
    if report.more {
        out.push_str("more tickets than listed, the totals above still count them\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use nullradix_api::CostGroupDto;

    use super::*;

    fn totals(
        runs: u32,
        cost_usd: f64,
        input: i64,
        output: i64,
        read: i64,
        write: i64,
    ) -> CostTotalsDto {
        CostTotalsDto {
            runs,
            cost_usd,
            input_tokens: input,
            output_tokens: output,
            cache_read_tokens: read,
            cache_write_tokens: write,
            runs_without_cost: 0,
        }
    }

    fn group(key: &str, label: &str, totals: CostTotalsDto) -> CostGroupDto {
        CostGroupDto {
            key: key.to_owned(),
            label: label.to_owned(),
            totals,
        }
    }

    fn report(group_by: CostGroupByDto, items: Vec<CostGroupDto>) -> CostReportDto {
        let mut total = totals(0, 0.0, 0, 0, 0, 0);
        for item in &items {
            total.runs += item.totals.runs;
            total.cost_usd += item.totals.cost_usd;
            total.input_tokens += item.totals.input_tokens;
            total.output_tokens += item.totals.output_tokens;
            total.cache_read_tokens += item.totals.cache_read_tokens;
            total.cache_write_tokens += item.totals.cache_write_tokens;
        }
        CostReportDto {
            from: String::from("2026-12-01"),
            to: String::from("2026-12-09"),
            group_by,
            total,
            items,
            more: false,
        }
    }

    #[test]
    fn a_table_lines_up_cost_with_two_decimals_and_tokens_short() {
        let text = describe(&report(
            CostGroupByDto::Project,
            vec![
                group(
                    "ARC",
                    "Arches",
                    totals(12, 123.456, 1_200_000, 34_000, 9_000, 150),
                ),
                group("none", "No project", totals(1, 0.5, 900, 40, 0, 0)),
            ],
        ));
        assert_eq!(
            text,
            "costs 2026-12-01 to 2026-12-09, by project\n\
             13 runs, 123.96 USD, 1.2M tokens (input 1.2M, output 34K, cache write 150), cache read 9K\n\
             \n\
             PROJECT  NAME        COST USD  TOKENS  RUNS\n\
             ARC      Arches        123.46    1.2M    12\n\
             none     No project      0.50     940     1\n"
        );
    }

    #[test]
    fn a_grouping_whose_label_is_its_key_shows_one_column() {
        let text = describe(&report(
            CostGroupByDto::Day,
            vec![
                group("2026-12-01", "2026-12-01", totals(0, 0.0, 0, 0, 0, 0)),
                group("2026-12-02", "2026-12-02", totals(2, 1.0, 10, 5, 0, 0)),
            ],
        ));
        assert!(
            text.contains("DAY         COST USD  TOKENS  RUNS\n2026-12-01      0.00       0     0\n2026-12-02      1.00      15     2\n"),
            "{text}"
        );
    }

    #[test]
    fn no_runs_say_so_instead_of_listing_empty_groups() {
        let text = describe(&report(
            CostGroupByDto::Day,
            vec![group(
                "2026-12-01",
                "2026-12-01",
                totals(0, 0.0, 0, 0, 0, 0),
            )],
        ));
        assert_eq!(
            text,
            "costs 2026-12-01 to 2026-12-09, by day\n\
             0 runs, 0.00 USD, 0 tokens (input 0, output 0, cache write 0), cache read 0\n\
             no runs in this range\n"
        );
    }

    #[test]
    fn runs_without_cost_are_counted_in_the_totals_line() {
        let mut report = report(
            CostGroupByDto::Model,
            vec![group("fake-opus", "fake-opus", totals(3, 1.0, 10, 5, 0, 0))],
        );
        report.total.runs_without_cost = 1;
        let text = describe(&report);
        assert!(
            text.lines()
                .nth(1)
                .unwrap()
                .ends_with(", 1 run without cost"),
            "{text}"
        );
    }

    #[test]
    fn a_cut_ticket_list_says_the_totals_count_the_rest() {
        let mut report = report(
            CostGroupByDto::Ticket,
            vec![group(
                "ARC-0001",
                "Build the login",
                totals(1, 1.0, 10, 5, 0, 0),
            )],
        );
        report.more = true;
        let text = describe(&report);
        assert!(text.contains("TICKET    TITLE"), "{text}");
        assert!(text.ends_with("more tickets than listed, the totals above still count them\n"));
    }

    #[test]
    fn labels_cannot_bring_control_or_non_ascii_characters() {
        let text = describe(&report(
            CostGroupByDto::Ticket,
            vec![group(
                "ARC-0001",
                "Fix \u{1b}[31mthe\u{e9}",
                totals(1, 1.0, 10, 5, 0, 0),
            )],
        ));
        assert!(text.contains("Fix ?[31mthe?"), "{text}");
        assert!(text.is_ascii());
    }

    #[test]
    fn the_group_names_are_the_ones_the_command_line_takes_and_the_daemon_answers() {
        for by in By::value_variants() {
            let typed = by.to_possible_value().unwrap();
            assert_eq!(by.name(), typed.get_name());
        }
        for (by, group) in [
            (By::Day, CostGroupByDto::Day),
            (By::Project, CostGroupByDto::Project),
            (By::Account, CostGroupByDto::Account),
            (By::Model, CostGroupByDto::Model),
            (By::Ticket, CostGroupByDto::Ticket),
        ] {
            assert_eq!(by.name(), group_name(group));
        }
    }
}
