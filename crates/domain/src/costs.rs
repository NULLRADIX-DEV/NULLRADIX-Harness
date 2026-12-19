//! Dollars and tokens of the runs over a range of days, grouped.

use std::collections::BTreeMap;

use thiserror::Error;

use crate::dispatch_stats::{day_label, local_day_of};
use crate::{Account, Id, ModelUsage, Timestamp};

/// Most ticket or team groups a report lists; the rest is cut and `more` says so.
pub const COST_TICKETS_MAX: usize = 200;
/// Key of the group of runs that have no project, account or ticket.
pub const COST_NONE_KEY: &str = "none";
/// Key of the model group of runs that name no model.
pub const COST_UNKNOWN_MODEL: &str = "unknown";

/// Why a grouping was refused.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CostsError {
    #[error("groupBy must be day, project, account, model, ticket or team")]
    BadGroup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CostGroupBy {
    Day,
    Project,
    Account,
    Model,
    Ticket,
    /// The member runs of each team; runs of no team form the group `none`.
    Team,
}

impl CostGroupBy {
    /// The grouping asked for; by day when left out.
    pub fn parse(text: Option<&str>) -> Result<Self, CostsError> {
        let Some(text) = text.map(str::trim).filter(|text| !text.is_empty()) else {
            return Ok(Self::Day);
        };
        [
            Self::Day,
            Self::Project,
            Self::Account,
            Self::Model,
            Self::Ticket,
            Self::Team,
        ]
        .into_iter()
        .find(|group| group.as_str() == text)
        .ok_or(CostsError::BadGroup)
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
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

/// Does a request without a range read the whole history of a ticket?
#[must_use]
pub fn wants_history(has_ticket: bool, from: Option<&str>, to: Option<&str>) -> bool {
    let blank = |text: Option<&str>| text.is_none_or(|text| text.trim().is_empty());
    has_ticket && blank(from) && blank(to)
}

/// What the store knows of one run for the cost report.
#[derive(Debug, Clone, PartialEq)]
pub struct CostRun {
    pub created_at: Timestamp,
    /// Minutes the local day was ahead of UTC when the run was created; the store leaves 0.
    pub offset_minutes: i32,
    /// Ticket or question key; its prefix before the first `-` is the project key.
    pub subject_key: Option<String>,
    /// Id of the team the run is a member of.
    pub team: Option<String>,
    pub account_id: Option<Id<Account>>,
    /// The costliest model of the run.
    pub model: Option<String>,
    pub model_usage: Vec<ModelUsage>,
    pub cost_usd: Option<f64>,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub cache_read_tokens: Option<i64>,
    pub cache_write_tokens: Option<i64>,
}

/// Dollars and tokens of a set of runs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CostTotals {
    pub runs: u32,
    pub cost_usd: f64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    /// Runs, or in a model group model entries, that report no cost.
    pub runs_without_cost: u32,
}

impl CostTotals {
    fn add(&mut self, share: &Share) {
        self.runs = self.runs.saturating_add(1);
        match share.cost_usd {
            Some(cost) => self.cost_usd += cost,
            None => self.runs_without_cost = self.runs_without_cost.saturating_add(1),
        }
        self.input_tokens = self.input_tokens.saturating_add(share.input.unwrap_or(0));
        self.output_tokens = self.output_tokens.saturating_add(share.output.unwrap_or(0));
        self.cache_read_tokens = self
            .cache_read_tokens
            .saturating_add(share.cache_read.unwrap_or(0));
        self.cache_write_tokens = self
            .cache_write_tokens
            .saturating_add(share.cache_write.unwrap_or(0));
    }
}

/// The part of a run that one group counts.
struct Share {
    cost_usd: Option<f64>,
    input: Option<i64>,
    output: Option<i64>,
    cache_read: Option<i64>,
    cache_write: Option<i64>,
}

impl Share {
    const fn of_run(run: &CostRun) -> Self {
        Self {
            cost_usd: run.cost_usd,
            input: run.input_tokens,
            output: run.output_tokens,
            cache_read: run.cache_read_tokens,
            cache_write: run.cache_write_tokens,
        }
    }

    const fn of_model(usage: &ModelUsage) -> Self {
        Self {
            cost_usd: usage.cost_usd,
            input: usage.input_tokens,
            output: usage.output_tokens,
            cache_read: usage.cache_read_tokens,
            cache_write: usage.cache_write_tokens,
        }
    }
}

/// One group of the report; the label is the key until the caller knows a better name.
#[derive(Debug, Clone, PartialEq)]
pub struct CostGroup {
    pub key: String,
    pub label: String,
    pub totals: CostTotals,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CostReport {
    /// First and last day of the report, as day counts since 1970-01-01.
    pub first_day: i64,
    pub last_day: i64,
    pub group_by: CostGroupBy,
    pub total: CostTotals,
    pub items: Vec<CostGroup>,
    /// Ticket or team groups were cut at [`COST_TICKETS_MAX`].
    pub more: bool,
}

/// The day of the first run, or `today` without runs; the start of a whole history.
#[must_use]
pub fn history_first_day(runs: &[CostRun], today: i64) -> i64 {
    runs.iter()
        .map(|run| local_day_of(run.created_at, run.offset_minutes))
        .fold(today, i64::min)
}

fn project_key(subject: Option<&str>) -> &str {
    subject
        .and_then(|subject| subject.split_once('-'))
        .map(|(project, _)| project)
        .filter(|project| !project.is_empty())
        .unwrap_or(COST_NONE_KEY)
}

fn none_label(group_by: CostGroupBy) -> &'static str {
    match group_by {
        CostGroupBy::Project => "No project",
        CostGroupBy::Account => "No account",
        CostGroupBy::Ticket => "No ticket",
        CostGroupBy::Team => "No team",
        CostGroupBy::Day | CostGroupBy::Model => COST_NONE_KEY,
    }
}

/// The groups a run counts in, each with its share of the run.
fn placed(run: &CostRun, group_by: CostGroupBy) -> Vec<(String, Share)> {
    let whole = |key: String| vec![(key, Share::of_run(run))];
    match group_by {
        CostGroupBy::Day => whole(day_label(local_day_of(run.created_at, run.offset_minutes))),
        CostGroupBy::Project => whole(project_key(run.subject_key.as_deref()).to_owned()),
        CostGroupBy::Account => whole(
            run.account_id
                .map_or_else(|| COST_NONE_KEY.to_owned(), |id| id.to_string()),
        ),
        CostGroupBy::Ticket => whole(
            run.subject_key
                .clone()
                .unwrap_or_else(|| COST_NONE_KEY.to_owned()),
        ),
        CostGroupBy::Team => whole(run.team.clone().unwrap_or_else(|| COST_NONE_KEY.to_owned())),
        CostGroupBy::Model if run.model_usage.is_empty() => whole(
            run.model
                .clone()
                .unwrap_or_else(|| COST_UNKNOWN_MODEL.to_owned()),
        ),
        CostGroupBy::Model => run
            .model_usage
            .iter()
            .map(|usage| (usage.model.clone(), Share::of_model(usage)))
            .collect(),
    }
}

/// Adds the runs up, in total and per group; `day` lists every day from `first_day` to `last_day`.
#[must_use]
pub fn report(
    runs: &[CostRun],
    first_day: i64,
    last_day: i64,
    group_by: CostGroupBy,
) -> CostReport {
    let mut total = CostTotals::default();
    let mut groups: BTreeMap<String, CostTotals> = BTreeMap::new();
    if group_by == CostGroupBy::Day {
        for day in first_day..=last_day {
            groups.entry(day_label(day)).or_default();
        }
    }
    // a team is named by the ticket it builds
    let mut teams: BTreeMap<String, String> = BTreeMap::new();
    for run in runs {
        total.add(&Share::of_run(run));
        for (key, share) in placed(run, group_by) {
            if group_by == CostGroupBy::Team
                && let Some(subject) = &run.subject_key
            {
                teams.entry(key.clone()).or_insert_with(|| subject.clone());
            }
            groups.entry(key).or_default().add(&share);
        }
    }
    let mut items: Vec<CostGroup> = groups
        .into_iter()
        .map(|(key, totals)| CostGroup {
            label: if key == COST_NONE_KEY {
                none_label(group_by).to_owned()
            } else {
                teams.remove(&key).unwrap_or_else(|| key.clone())
            },
            key,
            totals,
        })
        .collect();
    if group_by != CostGroupBy::Day {
        // dearest first; the map already ordered the keys, and the sort is stable
        items.sort_by(|a, b| b.totals.cost_usd.total_cmp(&a.totals.cost_usd));
    }
    let cut = matches!(group_by, CostGroupBy::Ticket | CostGroupBy::Team);
    let more = cut && items.len() > COST_TICKETS_MAX;
    if more {
        items.truncate(COST_TICKETS_MAX);
    }
    CostReport {
        first_day,
        last_day,
        group_by,
        total,
        items,
        more,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StatsRange;
    use crate::timestamp::days_from_civil;

    const DAY_MS: i64 = 86_400_000;

    fn day(year: i64, month: i64, date: i64) -> i64 {
        days_from_civil(year, month, date)
    }

    fn run(day_count: i64, cost: Option<f64>) -> CostRun {
        CostRun {
            created_at: Timestamp::from_millis(day_count * DAY_MS + 3_600_000),
            offset_minutes: 0,
            subject_key: Some(String::from("ARC-0001")),
            team: None,
            account_id: None,
            model: Some(String::from("opus")),
            model_usage: Vec::new(),
            cost_usd: cost,
            input_tokens: Some(10),
            output_tokens: Some(20),
            cache_read_tokens: Some(30),
            cache_write_tokens: Some(40),
        }
    }

    fn usage(model: &str, cost: Option<f64>, tokens: i64) -> ModelUsage {
        ModelUsage {
            model: model.to_owned(),
            input_tokens: Some(tokens),
            output_tokens: Some(tokens * 2),
            cache_read_tokens: Some(tokens * 3),
            cache_write_tokens: Some(tokens * 4),
            cost_usd: cost,
        }
    }

    fn keys(report: &CostReport) -> Vec<&str> {
        report
            .items
            .iter()
            .map(|group| group.key.as_str())
            .collect()
    }

    #[test]
    fn a_grouping_is_parsed_and_day_is_the_default() {
        assert_eq!(CostGroupBy::parse(None), Ok(CostGroupBy::Day));
        assert_eq!(CostGroupBy::parse(Some(" ")), Ok(CostGroupBy::Day));
        for group in [
            CostGroupBy::Day,
            CostGroupBy::Project,
            CostGroupBy::Account,
            CostGroupBy::Model,
            CostGroupBy::Ticket,
            CostGroupBy::Team,
        ] {
            assert_eq!(CostGroupBy::parse(Some(group.as_str())), Ok(group));
        }
        assert_eq!(CostGroupBy::parse(Some("crew")), Err(CostsError::BadGroup));
    }

    #[test]
    fn the_whole_history_is_read_only_for_a_ticket_without_a_range() {
        assert!(wants_history(true, None, Some(" ")));
        assert!(!wants_history(false, None, None));
        assert!(!wants_history(true, Some("2026-12-01"), None));
        assert!(!wants_history(true, None, Some("2026-12-01")));
    }

    #[test]
    fn the_range_starts_with_the_month_of_its_last_day() {
        let today = day(2026, 12, 8);
        let range = StatsRange::resolve_month(None, None, today).unwrap();
        assert_eq!(range.first_day(), day(2026, 12, 1));
        assert_eq!(range.last_day(), today);
        let range = StatsRange::resolve_month(None, Some("2026-02-14"), today).unwrap();
        assert_eq!(range.first_day(), day(2026, 2, 1));
        assert_eq!(range.last_day(), day(2026, 2, 14));
        let range = StatsRange::resolve_month(Some("2026-11-20"), None, today).unwrap();
        assert_eq!(range.first_day(), day(2026, 11, 20));
        assert!(StatsRange::resolve_month(Some("config"), None, today).is_err());
        assert!(StatsRange::resolve_month(Some("2025-01-01"), None, today).is_err());
    }

    #[test]
    fn the_total_adds_runs_tokens_and_dollars_and_counts_runs_without_cost() {
        let today = day(2026, 12, 8);
        let runs = [
            run(today, Some(0.25)),
            run(today, None),
            run(today, Some(0.5)),
        ];
        let report = report(&runs, today, today, CostGroupBy::Project);
        assert_eq!(
            report.total,
            CostTotals {
                runs: 3,
                cost_usd: 0.75,
                input_tokens: 30,
                output_tokens: 60,
                cache_read_tokens: 90,
                cache_write_tokens: 120,
                runs_without_cost: 1,
            }
        );
    }

    #[test]
    fn days_are_listed_with_zeros_and_runs_land_on_their_local_day() {
        let first = day(2026, 12, 1);
        let mut late = run(first + 1, Some(1.0));
        // 23:30 UTC is already the next day two hours ahead of UTC
        late.created_at = Timestamp::from_millis((first + 1) * DAY_MS + 23 * 3_600_000 + 1_800_000);
        late.offset_minutes = 120;
        let report = report(
            &[run(first, Some(0.5)), late],
            first,
            first + 3,
            CostGroupBy::Day,
        );
        assert_eq!(
            keys(&report),
            ["2026-12-01", "2026-12-02", "2026-12-03", "2026-12-04"]
        );
        let costs: Vec<f64> = report
            .items
            .iter()
            .map(|group| group.totals.cost_usd)
            .collect();
        assert_eq!(costs, [0.5, 0.0, 1.0, 0.0]);
        assert_eq!(report.items[1].totals.runs, 0);
        assert_eq!(report.items[0].label, "2026-12-01");
        assert!(!report.more);
    }

    #[test]
    fn a_project_is_the_subject_prefix_and_ar_is_not_arc() {
        let today = day(2026, 12, 8);
        let mut ar = run(today, Some(1.0));
        ar.subject_key = Some(String::from("AR-0001"));
        let mut question = run(today, Some(2.0));
        question.subject_key = Some(String::from("ARC-Q0007"));
        let mut loose = run(today, Some(0.1));
        loose.subject_key = None;
        let report = report(
            &[ar, run(today, Some(0.5)), question, loose],
            today,
            today,
            CostGroupBy::Project,
        );
        assert_eq!(keys(&report), ["ARC", "AR", "none"]);
        assert_eq!(report.items[0].totals.runs, 2);
        assert_eq!(report.items[0].totals.cost_usd, 2.5);
        assert_eq!(report.items[1].totals.cost_usd, 1.0);
        assert_eq!(report.items[2].label, "No project");
    }

    #[test]
    fn a_team_group_adds_its_member_runs_and_names_the_ticket() {
        let today = day(2026, 12, 8);
        let member = |team: &str, subject: &str, cost: f64| {
            let mut each = run(today, Some(cost));
            each.team = Some(team.to_owned());
            each.subject_key = Some(subject.to_owned());
            each
        };
        let report = report(
            &[
                member("team-a", "ARC-0001", 0.25),
                member("team-a", "ARC-0001", 0.5),
                member("team-b", "ARC-0002", 1.0),
                run(today, Some(0.1)),
            ],
            today,
            today,
            CostGroupBy::Team,
        );
        assert_eq!(keys(&report), ["team-b", "team-a", "none"]);
        assert_eq!(report.items[0].label, "ARC-0002");
        assert_eq!(report.items[1].label, "ARC-0001");
        assert_eq!(report.items[1].totals.runs, 2);
        assert_eq!(report.items[1].totals.cost_usd, 0.75);
        assert_eq!(report.items[2].label, "No team");
        assert_eq!(report.total.runs, 4);
    }

    #[test]
    fn an_account_group_is_its_id_and_runs_without_one_are_none() {
        let today = day(2026, 12, 8);
        let id = Id::<Account>::from_uuid(uuid::Uuid::from_u128(7));
        let mut named = run(today, Some(0.2));
        named.account_id = Some(id);
        let report = report(
            &[named, run(today, Some(0.1))],
            today,
            today,
            CostGroupBy::Account,
        );
        assert_eq!(keys(&report), [id.to_string().as_str(), "none"]);
        assert_eq!(report.items[1].label, "No account");
    }

    #[test]
    fn a_model_split_adds_up_to_the_run_totals() {
        let today = day(2026, 12, 8);
        let mut split = run(today, Some(0.5));
        split.input_tokens = Some(3);
        split.output_tokens = Some(6);
        split.cache_read_tokens = Some(9);
        split.cache_write_tokens = Some(12);
        split.model_usage = vec![
            usage("haiku", Some(0.125), 1),
            usage("opus", Some(0.375), 2),
        ];
        let report = report(&[split], today, today, CostGroupBy::Model);
        assert_eq!(keys(&report), ["opus", "haiku"]);
        let (opus, haiku) = (&report.items[0].totals, &report.items[1].totals);
        assert_eq!(
            (opus.cost_usd, opus.input_tokens, opus.cache_write_tokens),
            (0.375, 2, 8)
        );
        assert_eq!(
            (haiku.cost_usd, haiku.output_tokens, haiku.cache_read_tokens),
            (0.125, 2, 3)
        );
        let sum = |pick: fn(&CostTotals) -> i64| pick(opus) + pick(haiku);
        assert_eq!(sum(|t| t.input_tokens), report.total.input_tokens);
        assert_eq!(sum(|t| t.output_tokens), report.total.output_tokens);
        assert_eq!(sum(|t| t.cache_read_tokens), report.total.cache_read_tokens);
        assert_eq!(
            sum(|t| t.cache_write_tokens),
            report.total.cache_write_tokens
        );
        assert_eq!(opus.cost_usd + haiku.cost_usd, report.total.cost_usd);
        assert_eq!(report.total.runs, 1);
    }

    #[test]
    fn a_run_without_model_usage_lands_under_its_model_or_unknown() {
        let today = day(2026, 12, 8);
        let mut nameless = run(today, Some(0.1));
        nameless.model = None;
        let report = report(
            &[run(today, Some(0.5)), nameless],
            today,
            today,
            CostGroupBy::Model,
        );
        assert_eq!(keys(&report), ["opus", "unknown"]);
        assert_eq!(report.items[0].totals.input_tokens, 10);
    }

    #[test]
    fn a_model_entry_without_cost_counts_as_a_run_without_cost() {
        let today = day(2026, 12, 8);
        let mut split = run(today, Some(0.5));
        split.model_usage = vec![usage("haiku", None, 1), usage("opus", Some(0.5), 2)];
        let report = report(&[split], today, today, CostGroupBy::Model);
        let haiku = report
            .items
            .iter()
            .find(|group| group.key == "haiku")
            .unwrap();
        assert_eq!(haiku.totals.runs_without_cost, 1);
        assert_eq!(report.total.runs_without_cost, 0);
    }

    #[test]
    fn tickets_are_cut_at_the_limit_dearest_first_with_the_key_breaking_ties() {
        let today = day(2026, 12, 8);
        let runs: Vec<CostRun> = (0..=COST_TICKETS_MAX)
            .map(|number| {
                let mut each = run(today, Some(1.0));
                each.subject_key = Some(format!("ARC-{number:04}"));
                each
            })
            .chain(std::iter::once({
                let mut dear = run(today, Some(9.0));
                dear.subject_key = Some(String::from("ARC-9999"));
                dear
            }))
            .collect();
        let report = report(&runs, today, today, CostGroupBy::Ticket);
        assert!(report.more);
        assert_eq!(report.items.len(), COST_TICKETS_MAX);
        assert_eq!(report.items[0].key, "ARC-9999");
        assert_eq!(report.items[1].key, "ARC-0000");
        assert_eq!(report.items[COST_TICKETS_MAX - 1].key, "ARC-0198");
        // the total still covers the cut tickets
        assert_eq!(report.total.runs, 202);
    }

    #[test]
    fn exactly_the_limit_of_tickets_is_not_cut() {
        let today = day(2026, 12, 8);
        let runs: Vec<CostRun> = (0..COST_TICKETS_MAX)
            .map(|number| {
                let mut each = run(today, Some(1.0));
                each.subject_key = Some(format!("ARC-{number:04}"));
                each
            })
            .collect();
        let report = report(&runs, today, today, CostGroupBy::Ticket);
        assert!(!report.more);
        assert_eq!(report.items.len(), COST_TICKETS_MAX);
    }

    #[test]
    fn a_history_starts_on_the_day_of_its_first_run() {
        let today = day(2026, 12, 8);
        assert_eq!(history_first_day(&[], today), today);
        let runs = [
            run(today - 3, None),
            run(today - 40, None),
            run(today - 1, None),
        ];
        assert_eq!(history_first_day(&runs, today), today - 40);
    }
}
