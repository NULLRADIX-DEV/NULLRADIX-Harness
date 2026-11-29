use std::collections::{BTreeMap, HashMap, HashSet};

use super::{OptimizerBasis, OptimizerFacts, ProfileFacts, RuleFacts, StartNote, StartSource};
use crate::{AbortCategory, DispatchOutcome, DispatcherConfig, ProfileReason, Timestamp};

/// A work run as the optimizer reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptimizerRun {
    /// Ticket key.
    pub subject: String,
    pub profile: String,
    pub max_turns: i64,
    pub timeout_minutes: i64,
    pub outcome: Option<DispatchOutcome>,
    pub abort_category: Option<AbortCategory>,
    pub num_turns: Option<i64>,
    pub started_at: Timestamp,
    pub config_hash: Option<String>,
    /// An earlier run of the subject was aborted after its last success.
    pub retried: bool,
    /// Read from the start comment; none when the run has none.
    pub note: Option<StartNote>,
}

impl OptimizerRun {
    fn escalated_from(&self) -> Option<&str> {
        self.note.as_ref()?.escalated_from.as_deref()
    }

    /// The first attempt of a ticket on its base profile.
    fn is_start(&self) -> bool {
        !self.retried
            && self
                .note
                .as_ref()
                .is_none_or(|note| note.escalated_from.is_none() && note.attempt <= 1)
    }

    fn reason(&self) -> Option<ProfileReason> {
        self.note.as_ref().map(|note| note.reason)
    }

    fn rule(&self) -> Option<usize> {
        self.note.as_ref().and_then(|note| note.rule)
    }

    fn project(&self) -> &str {
        self.subject
            .rsplit_once('-')
            .map_or(self.subject.as_str(), |(project, _)| project)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct FactsInput<'a> {
    /// Work runs, oldest first.
    pub runs: &'a [OptimizerRun],
    pub config: &'a DispatcherConfig,
    /// Per rule of the configuration: the hashes of versions with the same rule at its place.
    pub same_rule: &'a [HashSet<String>],
    pub since: Timestamp,
}

fn count(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

const fn succeeded(outcome: Option<DispatchOutcome>) -> bool {
    matches!(
        outcome,
        Some(DispatchOutcome::Done | DispatchOutcome::Review)
    )
}

/// Base profile to the tickets escalated away from it.
fn escalated_subjects(runs: &[OptimizerRun]) -> HashMap<&str, HashSet<&str>> {
    let mut out: HashMap<&str, HashSet<&str>> = HashMap::new();
    for run in runs {
        if let Some(from) = run.escalated_from() {
            out.entry(from).or_default().insert(run.subject.as_str());
        }
    }
    out
}

/// The most frequent value; the alphabetically first on a tie.
fn top<'a>(values: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut counts: BTreeMap<&str, i64> = BTreeMap::new();
    for value in values {
        *counts.entry(value).or_insert(0) += 1;
    }
    let best = counts.values().copied().max()?;
    counts
        .into_iter()
        .find(|(_, found)| *found == best)
        .map(|(value, _)| value.to_owned())
}

fn reason_order(reason: Option<ProfileReason>) -> &'static str {
    reason.map_or("null", ProfileReason::as_str)
}

fn sources(starts: &[&OptimizerRun]) -> Vec<StartSource> {
    let mut out: Vec<StartSource> = Vec::new();
    for run in starts {
        let (reason, rule) = (run.reason(), run.rule());
        match out
            .iter_mut()
            .find(|source| source.reason == reason && source.rule == rule)
        {
            Some(source) => source.count += 1,
            None => out.push(StartSource {
                reason,
                rule,
                count: 1,
            }),
        }
    }
    out.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| reason_order(a.reason).cmp(reason_order(b.reason)))
    });
    out
}

/// The 90th percentile, rounded up to a stored value.
fn p90(mut values: Vec<i64>) -> Option<i64> {
    if values.is_empty() {
        return None;
    }
    values.sort_unstable();
    let rank = (values.len() * 9).div_ceil(10);
    values.get(rank.saturating_sub(1)).copied()
}

fn profile_facts(
    name: &str,
    max_turns: i64,
    timeout_minutes: i64,
    runs: &[OptimizerRun],
    escalated: &HashMap<&str, HashSet<&str>>,
) -> ProfileFacts {
    let all: Vec<&OptimizerRun> = runs.iter().filter(|run| run.profile == name).collect();
    let current: Vec<&OptimizerRun> = all
        .iter()
        .copied()
        .filter(|run| run.max_turns == max_turns && run.timeout_minutes == timeout_minutes)
        .collect();
    let starts: Vec<&OptimizerRun> = current
        .iter()
        .copied()
        .filter(|run| run.is_start())
        .collect();
    let away = escalated.get(name);
    let mut aborts: HashMap<AbortCategory, i64> = HashMap::new();
    for category in current.iter().filter_map(|run| run.abort_category) {
        *aborts.entry(category).or_insert(0) += 1;
    }
    ProfileFacts {
        profile: name.to_owned(),
        max_turns,
        timeout_minutes,
        runs: count(current.len()),
        starts: count(starts.len()),
        escalated_starts: count(
            starts
                .iter()
                .filter(|run| away.is_some_and(|away| away.contains(run.subject.as_str())))
                .count(),
        ),
        via_escalation: count(
            current
                .iter()
                .filter(|run| run.escalated_from().is_some())
                .count(),
        ),
        top_origin: top(current.iter().filter_map(|run| run.escalated_from())),
        aborts,
        first_try_success: count(starts.iter().filter(|run| succeeded(run.outcome)).count()),
        turns_p90: p90(current.iter().filter_map(|run| run.num_turns).collect()),
        start_sources: sources(&starts),
        last_run_at: all.iter().map(|run| run.started_at).max(),
    }
}

fn rule_facts(input: &FactsInput<'_>, escalated: &HashMap<&str, HashSet<&str>>) -> Vec<RuleFacts> {
    let empty = HashSet::new();
    input
        .config
        .rules
        .iter()
        .enumerate()
        .map(|(at, rule)| {
            let index = at + 1;
            let same = input.same_rule.get(at).unwrap_or(&empty);
            let starts: Vec<&OptimizerRun> = input
                .runs
                .iter()
                .filter(|run| {
                    run.reason() == Some(ProfileReason::Rule)
                        && run.rule() == Some(index)
                        && run.is_start()
                        && run
                            .config_hash
                            .as_ref()
                            .is_some_and(|hash| same.contains(hash))
                })
                .collect();
            let failed = starts
                .iter()
                .filter(|run| {
                    run.outcome == Some(DispatchOutcome::AbortFinal)
                        || escalated
                            .get(run.profile.as_str())
                            .is_some_and(|away| away.contains(run.subject.as_str()))
                })
                .count();
            RuleFacts {
                index,
                profile: rule.profile.clone(),
                runs: count(starts.len()),
                failed: count(failed),
            }
        })
        .collect()
}

/// Numbers per profile and per rule.
#[must_use]
pub fn collect_facts(input: &FactsInput<'_>) -> OptimizerFacts {
    let escalated = escalated_subjects(input.runs);
    let projects: HashSet<&str> = input.runs.iter().map(OptimizerRun::project).collect();
    OptimizerFacts {
        basis: OptimizerBasis {
            runs: count(input.runs.len()),
            projects: count(projects.len()),
            since: input.since,
        },
        profiles: input
            .config
            .profiles
            .iter()
            .map(|profile| {
                profile_facts(
                    &profile.name,
                    profile.max_turns,
                    profile.timeout_minutes,
                    input.runs,
                    &escalated,
                )
            })
            .collect(),
        rules: rule_facts(input, &escalated),
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub(in super::super) fn run(subject: &str, profile: &str, at: i64) -> OptimizerRun {
        OptimizerRun {
            subject: subject.to_owned(),
            profile: profile.to_owned(),
            max_turns: 30,
            timeout_minutes: 30,
            outcome: Some(DispatchOutcome::Done),
            abort_category: None,
            num_turns: Some(10),
            started_at: Timestamp::from_millis(at),
            config_hash: Some(String::from("h1")),
            retried: false,
            note: None,
        }
    }

    pub(in super::super) fn noted(
        mut run: OptimizerRun,
        reason: ProfileReason,
        rule: Option<usize>,
    ) -> OptimizerRun {
        run.note = Some(StartNote {
            reason,
            rule,
            escalated_from: None,
            attempt: 1,
        });
        run
    }

    pub(in super::super) fn lifted(mut run: OptimizerRun, from: &str) -> OptimizerRun {
        run.retried = true;
        run.note = Some(StartNote {
            reason: ProfileReason::Rule,
            rule: Some(1),
            escalated_from: Some(from.to_owned()),
            attempt: 2,
        });
        run
    }

    pub(in super::super) fn config(profiles: &[(&str, i64)]) -> DispatcherConfig {
        let mut config = DispatcherConfig::default();
        for (name, turns) in profiles {
            if let Some(profile) = config.profiles.iter_mut().find(|p| p.name == *name) {
                profile.max_turns = *turns;
                profile.timeout_minutes = 30;
            }
        }
        config
    }

    #[test]
    fn profiles_count_only_runs_with_their_current_limits() {
        let config = config(&[("small", 30)]);
        let mut old = run("A-1", "small", 1);
        old.max_turns = 10;
        let mut aborted = run("A-2", "small", 2);
        aborted.abort_category = Some(AbortCategory::MaxTurns);
        aborted.outcome = Some(DispatchOutcome::Abort);
        aborted.num_turns = Some(30);
        let runs = [
            old,
            aborted,
            run("A-3", "small", 3),
            lifted(run("A-2", "medium", 4), "small"),
        ];
        let facts = collect_facts(&FactsInput {
            runs: &runs,
            config: &config,
            same_rule: &[],
            since: Timestamp::from_millis(0),
        });
        let small = facts
            .profiles
            .iter()
            .find(|p| p.profile == "small")
            .unwrap();
        assert_eq!(
            (small.runs, small.starts, small.escalated_starts),
            (2, 2, 1)
        );
        assert_eq!(small.aborted(AbortCategory::MaxTurns), 1);
        assert_eq!(small.first_try_success, 1);
        assert_eq!(small.turns_p90, Some(30));
        assert_eq!(small.last_run_at, Some(Timestamp::from_millis(3)));
        assert_eq!(facts.basis.runs, 4);
        assert_eq!(facts.basis.projects, 1);
    }

    #[test]
    fn rules_count_starts_of_the_same_rule_only() {
        let config = config(&[("small", 30), ("medium", 30)]);
        let mut other_version = noted(run("A-4", "small", 4), ProfileReason::Rule, Some(1));
        other_version.config_hash = Some(String::from("h0"));
        let runs = [
            noted(run("A-1", "small", 1), ProfileReason::Rule, Some(1)),
            noted(run("A-2", "small", 2), ProfileReason::Rule, Some(1)),
            noted(run("A-3", "small", 3), ProfileReason::Default, None),
            other_version,
            lifted(run("A-2", "medium", 5), "small"),
        ];
        let same = [HashSet::from([String::from("h1")])];
        let facts = collect_facts(&FactsInput {
            runs: &runs,
            config: &config,
            same_rule: &same,
            since: Timestamp::from_millis(0),
        });
        assert_eq!(facts.rules[0].runs, 2);
        assert_eq!(facts.rules[0].failed, 1);
        assert_eq!(facts.rules[0].index, 1);
        let small = facts
            .profiles
            .iter()
            .find(|p| p.profile == "small")
            .unwrap();
        assert_eq!(small.start_sources[0].reason, Some(ProfileReason::Rule));
        assert_eq!(small.start_sources[0].count, 3);
        let medium = facts
            .profiles
            .iter()
            .find(|p| p.profile == "medium")
            .unwrap();
        assert_eq!(medium.via_escalation, 1);
        assert_eq!(medium.top_origin.as_deref(), Some("small"));
    }

    #[test]
    fn the_percentile_rounds_up_to_a_value() {
        assert_eq!(p90(Vec::new()), None);
        assert_eq!(p90(vec![5]), Some(5));
        assert_eq!(p90((1..=10).collect()), Some(9));
        assert_eq!(p90((1..=11).collect()), Some(10));
        assert_eq!(top(["b", "a", "b", "a"].into_iter()).as_deref(), Some("a"));
    }
}
