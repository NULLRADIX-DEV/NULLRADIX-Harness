use std::collections::HashSet;
use std::fmt::Write as _;

use sha2::{Digest, Sha256};

use super::{
    Advice, Evidence, InsufficientData, MIN_RUNS, OptimizerFacts, PatchOp, PatchTarget, PatchValue,
    ProfileFacts, ProfileField, RuleFacts, SUGGESTION_ID_LEN, StartSource, Suggestion,
    SuggestionKind,
};
use crate::{AbortCategory, DispatcherConfig, ProfileReason, Timestamp};

/// From this share of turn aborts on the turn limit is too tight.
const TURNS_RATE: f64 = 0.2;
const TIMEOUT_RATE: f64 = 0.2;
/// From this share of runs hitting the context window there is a hint.
const CONTEXT_RATE: f64 = 0.15;
/// From this share of escalated starts a profile counts as overtaken.
const OVERTAKEN_RATE: f64 = 0.5;
const RULE_FAIL_RATE: f64 = 0.5;
/// A profile this successful on the first try may be too big...
const OVERSIZED_SUCCESS: f64 = 0.9;
/// ...while its runs need at most this share of the turns.
const OVERSIZED_TURNS: f64 = 0.4;
/// A profile outside ladder and rules without a run this long counts as unused.
const UNUSED_DAYS: i64 = 30;
const DAY_MS: i64 = 86_400_000;

/// Short stable id of a suggestion from its fingerprint.
#[must_use]
pub(super) fn suggestion_id(fingerprint: &str) -> String {
    let digest = Sha256::digest(fingerprint.as_bytes());
    let mut hex = String::with_capacity(SUGGESTION_ID_LEN);
    for byte in digest.iter().take(SUGGESTION_ID_LEN / 2) {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

#[expect(clippy::cast_precision_loss, reason = "run counts stay far below 2^52")]
fn share(hits: i64, of: i64) -> f64 {
    hits as f64 / of as f64
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "a share times 100 is a small number"
)]
fn percent(rate: f64) -> String {
    format!("{}%", (rate * 100.0).round() as i64)
}

/// One and a half times, rounded up to a multiple of 5.
const fn raise(value: i64) -> i64 {
    (value.saturating_mul(3).saturating_add(9) / 10).saturating_mul(5)
}

fn limits(facts: &ProfileFacts) -> String {
    format!(
        "maxTurns={},timeoutMinutes={}",
        facts.max_turns, facts.timeout_minutes
    )
}

/// A suggestion before its id and weight; `values` names the hint in the fingerprint.
struct Draft {
    kind: SuggestionKind,
    title: String,
    reason: String,
    profile: Option<String>,
    rule: Option<usize>,
    patch: Option<Vec<PatchOp>>,
    evidence: Option<Evidence>,
    values: String,
}

impl Draft {
    fn about(kind: SuggestionKind, profile: &str, title: String, reason: String) -> Self {
        Self {
            kind,
            title,
            reason,
            profile: Some(profile.to_owned()),
            rule: None,
            patch: None,
            evidence: None,
            values: String::new(),
        }
    }
}

fn limit_raise(facts: &ProfileFacts, field: ProfileField, current: i64) -> Vec<PatchOp> {
    vec![PatchOp {
        target: PatchTarget::Profile {
            name: facts.profile.clone(),
            field,
        },
        from: PatchValue::Number(current),
        to: PatchValue::Number(raise(current)),
    }]
}

fn limit_drafts(facts: &ProfileFacts) -> Vec<Draft> {
    let mut out = Vec::new();
    let name = &facts.profile;
    let turns = facts.aborted(AbortCategory::MaxTurns);
    let rate = share(turns, facts.runs);
    if rate >= TURNS_RATE {
        let mut draft = Draft::about(
            SuggestionKind::TurnsTooLow,
            name,
            format!("Turn limit too tight: {name}"),
            format!(
                "{turns} of {} runs ({}) with \"{name}\" stopped because {} turns were not enough.",
                facts.runs,
                percent(rate),
                facts.max_turns
            ),
        );
        draft.patch = Some(limit_raise(facts, ProfileField::MaxTurns, facts.max_turns));
        draft.evidence = Some(Evidence {
            runs: facts.runs,
            hits: turns,
            rate,
        });
        draft.values = limits(facts);
        out.push(draft);
    }
    let timeouts = facts.aborted(AbortCategory::Timeout);
    let rate = share(timeouts, facts.runs);
    if rate >= TIMEOUT_RATE {
        let mut draft = Draft::about(
            SuggestionKind::TimeoutTooLow,
            name,
            format!("Time limit too tight: {name}"),
            format!(
                "{timeouts} of {} runs ({}) with \"{name}\" hit the time limit after {} minutes.",
                facts.runs,
                percent(rate),
                facts.timeout_minutes
            ),
        );
        draft.patch = Some(limit_raise(
            facts,
            ProfileField::TimeoutMinutes,
            facts.timeout_minutes,
        ));
        draft.evidence = Some(Evidence {
            runs: facts.runs,
            hits: timeouts,
            rate,
        });
        draft.values = limits(facts);
        out.push(draft);
    }
    let context = facts.aborted(AbortCategory::Context);
    let rate = share(context, facts.runs);
    if rate >= CONTEXT_RATE {
        let mut draft = Draft::about(
            SuggestionKind::ContextFull,
            name,
            format!("Context runs full: {name}"),
            format!(
                "{context} of {} runs ({}) with \"{name}\" reached the end of the context window. \
A model with a larger context or smaller tickets help.",
                facts.runs,
                percent(rate)
            ),
        );
        draft.evidence = Some(Evidence {
            runs: facts.runs,
            hits: context,
            rate,
        });
        draft.values = limits(facts);
        out.push(draft);
    }
    out
}

fn next_step(config: &DispatcherConfig, profile: &str) -> Option<String> {
    let at = config.ladder.iter().position(|name| name == profile)?;
    config.ladder.get(at + 1).cloned()
}

/// A change steering the choice of `from` to `to`, and the rule it goes through.
struct Redirect {
    patch: Vec<PatchOp>,
    rule: Option<usize>,
}

/// Through the rule most starts came from, else through the default profile.
fn redirect(
    sources: &[StartSource],
    from: &str,
    to: &str,
    config: &DispatcherConfig,
) -> Option<Redirect> {
    if let Some(StartSource {
        reason: Some(ProfileReason::Rule),
        rule: Some(rule),
        ..
    }) = sources.first()
    {
        let index = rule.checked_sub(1)?;
        if config.rules.get(index).map(|found| found.profile.as_str()) != Some(from) {
            return None;
        }
        return Some(Redirect {
            patch: vec![PatchOp {
                target: PatchTarget::RuleProfile(index),
                from: PatchValue::Text(from.to_owned()),
                to: PatchValue::Text(to.to_owned()),
            }],
            rule: Some(*rule),
        });
    }
    (config.default_profile == from).then(|| Redirect {
        patch: vec![PatchOp {
            target: PatchTarget::DefaultProfile,
            from: PatchValue::Text(from.to_owned()),
            to: PatchValue::Text(to.to_owned()),
        }],
        rule: None,
    })
}

fn overtaken(facts: &ProfileFacts, config: &DispatcherConfig) -> Option<Draft> {
    if facts.starts < MIN_RUNS {
        return None;
    }
    let rate = share(facts.escalated_starts, facts.starts);
    if rate < OVERTAKEN_RATE {
        return None;
    }
    let name = &facts.profile;
    let next = next_step(config, name);
    let way = next
        .as_deref()
        .and_then(|next| redirect(&facts.start_sources, name, next, config));
    let mut reason = format!(
        "{} of {} tickets ({}) starting with \"{name}\" had to be escalated.",
        facts.escalated_starts,
        facts.starts,
        percent(rate)
    );
    match (&next, &way) {
        (None, _) => {
            let _ = write!(reason, " The ladder has no step above \"{name}\".");
        }
        (
            Some(next),
            Some(Redirect {
                rule: Some(rule), ..
            }),
        ) => {
            let _ = write!(
                reason,
                " They mostly came through rule {rule}, which could pick \"{next}\" right away."
            );
        }
        (Some(next), Some(_)) => {
            let _ = write!(
                reason,
                " \"{name}\" is the default profile; \"{next}\" as the default saves the detours."
            );
        }
        (Some(_), None) => {}
    }
    let mut draft = Draft::about(
        SuggestionKind::ProfileOvertaken,
        name,
        format!("Profile mostly overtaken: {name}"),
        reason,
    );
    draft.rule = way.as_ref().and_then(|way| way.rule);
    draft.patch = way.map(|way| way.patch);
    draft.evidence = Some(Evidence {
        runs: facts.starts,
        hits: facts.escalated_starts,
        rate,
    });
    draft.values = limits(facts);
    Some(draft)
}

fn dominates(
    facts: &ProfileFacts,
    all: &OptimizerFacts,
    config: &DispatcherConfig,
) -> Option<Draft> {
    let origin_name = facts.top_origin.as_deref()?;
    if facts.via_escalation < MIN_RUNS || facts.via_escalation <= facts.starts {
        return None;
    }
    let name = &facts.profile;
    let way = all
        .profiles
        .iter()
        .find(|profile| profile.profile == origin_name)
        .and_then(|origin| redirect(&origin.start_sources, &origin.profile, name, config));
    let total = facts.via_escalation + facts.starts;
    let rate = share(facts.via_escalation, total);
    let mut reason = format!(
        "\"{name}\" was reached {} times by escalation but chosen directly only {} times, mostly from \"{origin_name}\".",
        facts.via_escalation, facts.starts
    );
    match &way {
        Some(Redirect {
            rule: Some(rule), ..
        }) => {
            let _ = write!(reason, " Rule {rule} could pick \"{name}\" right away.");
        }
        Some(_) => {
            let _ = write!(
                reason,
                " \"{name}\" as the default profile saves the detours."
            );
        }
        None => {}
    }
    let mut draft = Draft::about(
        SuggestionKind::EscalationTargetDominates,
        name,
        format!("Escalation target used more than chosen: {name}"),
        reason,
    );
    draft.rule = way.as_ref().and_then(|way| way.rule);
    draft.patch = way.map(|way| way.patch);
    draft.evidence = Some(Evidence {
        runs: total,
        hits: facts.via_escalation,
        rate,
    });
    draft.values = format!("origin={origin_name}");
    Some(draft)
}

#[expect(clippy::cast_precision_loss, reason = "turn counts are small")]
fn oversized(facts: &ProfileFacts, config: &DispatcherConfig) -> Option<Draft> {
    let at = config
        .ladder
        .iter()
        .position(|name| *name == facts.profile)?;
    let turns_p90 = facts.turns_p90?;
    if at == 0 || facts.starts < MIN_RUNS {
        return None;
    }
    let rate = share(facts.first_try_success, facts.starts);
    if rate < OVERSIZED_SUCCESS || turns_p90 as f64 > facts.max_turns as f64 * OVERSIZED_TURNS {
        return None;
    }
    let name = &facts.profile;
    let mut draft = Draft::about(
        SuggestionKind::ProfileOversized,
        name,
        format!("Profile may be too big: {name}"),
        format!(
            "{} of the tickets with \"{name}\" succeed on the first try and 90% of the runs need at most {turns_p90} of {} turns. \
A try with \"{}\" or fewer turns could save cost.",
            percent(rate),
            facts.max_turns,
            config.ladder[at - 1]
        ),
    );
    draft.evidence = Some(Evidence {
        runs: facts.starts,
        hits: facts.first_try_success,
        rate,
    });
    draft.values = limits(facts);
    Some(draft)
}

fn rule_fails(facts: &RuleFacts, config: &DispatcherConfig) -> Option<Draft> {
    if facts.runs < MIN_RUNS {
        return None;
    }
    let rate = share(facts.failed, facts.runs);
    if rate < RULE_FAIL_RATE {
        return None;
    }
    let (index, profile) = (facts.index, &facts.profile);
    let next = next_step(config, profile);
    let tail = next.as_ref().map_or_else(
        || format!(" The ladder has no step above \"{profile}\"."),
        |next| format!(" The next step \"{next}\" would be a better start."),
    );
    let mut draft = Draft::about(
        SuggestionKind::RuleFails,
        profile,
        format!("Rule {index} leads into aborts"),
        format!(
            "{} of {} tickets ({}) from rule {index} (\"{profile}\") were escalated or failed for good.{tail}",
            facts.failed,
            facts.runs,
            percent(rate)
        ),
    );
    draft.rule = Some(index);
    draft.patch = next.map(|next| {
        vec![PatchOp {
            target: PatchTarget::RuleProfile(index - 1),
            from: PatchValue::Text(profile.clone()),
            to: PatchValue::Text(next),
        }]
    });
    draft.evidence = Some(Evidence {
        runs: facts.runs,
        hits: facts.failed,
        rate,
    });
    draft.values = format!("profile={profile}");
    Some(draft)
}

/// Profiles the dispatcher picks by itself; research and planning apply without a setting.
fn used(config: &DispatcherConfig) -> HashSet<&str> {
    let mut out: HashSet<&str> =
        HashSet::from([config.default_profile.as_str(), "research", "planning"]);
    out.extend(config.ladder.iter().map(String::as_str));
    out.extend(config.rules.iter().map(|rule| rule.profile.as_str()));
    out.extend(config.research.profile.as_deref());
    out.extend(config.planning.profile.as_deref());
    out.remove("");
    out
}

fn unused(facts: &ProfileFacts, used: &HashSet<&str>, today: Timestamp) -> Option<Draft> {
    if used.contains(facts.profile.as_str()) {
        return None;
    }
    if facts.last_run_at.is_some_and(|last| {
        today.as_millis().saturating_sub(last.as_millis()) < UNUSED_DAYS * DAY_MS
    }) {
        return None;
    }
    let name = &facts.profile;
    Some(Draft::about(
        SuggestionKind::ProfileUnused,
        name,
        format!("Profile unused: {name}"),
        format!(
            "\"{name}\" is neither in the ladder nor in a rule and has not run for over {UNUSED_DAYS} days. It can go."
        ),
    ))
}

#[expect(clippy::cast_precision_loss, reason = "hit counts are small")]
fn weight(evidence: Evidence) -> f64 {
    evidence.hits as f64 * evidence.rate
}

fn finish(draft: Draft) -> Suggestion {
    let mut target = draft.profile.clone().unwrap_or_default();
    if let Some(rule) = draft.rule {
        let _ = write!(target, "#{rule}");
    }
    let values = draft.patch.as_ref().map_or_else(
        || draft.values.clone(),
        |ops| {
            ops.iter()
                .map(|op| format!("{}={}", op.target.path(), op.from.json()))
                .collect::<Vec<_>>()
                .join(",")
        },
    );
    let fingerprint = format!("rule:{}:{target}:{values}", draft.kind.as_str());
    Suggestion {
        id: suggestion_id(&fingerprint),
        fingerprint,
        kind: draft.kind,
        title: draft.title,
        reason: draft.reason,
        profile: draft.profile,
        rule: draft.rule,
        patch: draft.patch,
        weight: draft.evidence.map_or(0.0, weight),
        evidence: draft.evidence,
    }
}

/// Two checks with the same change: only the heavier stays; hints stay as they are.
fn dedupe(list: Vec<Suggestion>) -> Vec<Suggestion> {
    let mut changes: Vec<Suggestion> = Vec::new();
    let mut hints = Vec::new();
    for suggestion in list {
        match &suggestion.patch {
            None => hints.push(suggestion),
            Some(patch) => match changes
                .iter_mut()
                .find(|kept| kept.patch.as_ref() == Some(patch))
            {
                Some(kept) if suggestion.weight > kept.weight => *kept = suggestion,
                Some(_) => {}
                None => changes.push(suggestion),
            },
        }
    }
    changes.extend(hints);
    changes
}

/// Changes first, then by weight, then by title.
fn sort(list: &mut [Suggestion]) {
    list.sort_by(|a, b| {
        b.patch
            .is_some()
            .cmp(&a.patch.is_some())
            .then_with(|| b.weight.total_cmp(&a.weight))
            .then_with(|| a.title.cmp(&b.title))
    });
}

/// Runs the checks over the numbers; `today` is the start of the UTC day the advice is for,
/// so a profile counts as unused by the day and the advice holds all day.
#[must_use]
pub fn advise(facts: &OptimizerFacts, config: &DispatcherConfig, today: Timestamp) -> Advice {
    let used = used(config);
    let mut drafts = Vec::new();
    let mut insufficient = Vec::new();
    for profile in &facts.profiles {
        drafts.extend(unused(profile, &used, today));
        if profile.runs < MIN_RUNS {
            if used.contains(profile.profile.as_str()) {
                insufficient.push(InsufficientData {
                    profile: profile.profile.clone(),
                    runs: profile.runs,
                    needed: MIN_RUNS,
                });
            }
            continue;
        }
        drafts.extend(limit_drafts(profile));
        drafts.extend(overtaken(profile, config));
        drafts.extend(dominates(profile, facts, config));
        drafts.extend(oversized(profile, config));
    }
    for rule in &facts.rules {
        drafts.extend(rule_fails(rule, config));
    }
    let mut suggestions = dedupe(drafts.into_iter().map(finish).collect());
    sort(&mut suggestions);
    Advice {
        suggestions,
        insufficient,
    }
}

#[cfg(test)]
mod tests {
    use super::super::facts::tests::{config, lifted, noted, run};
    use super::super::{FactsInput, collect_facts};
    use super::*;
    use crate::DispatchOutcome;

    const NOW: i64 = 100 * DAY_MS;

    fn advice(config: &DispatcherConfig, runs: &[super::super::OptimizerRun]) -> Advice {
        let same = vec![HashSet::from([String::from("h1")]); config.rules.len()];
        let facts = collect_facts(&FactsInput {
            runs,
            config,
            same_rule: &same,
            since: Timestamp::from_millis(0),
        });
        advise(&facts, config, Timestamp::from_millis(NOW))
    }

    fn kinds(advice: &Advice) -> Vec<SuggestionKind> {
        advice.suggestions.iter().map(|s| s.kind).collect()
    }

    fn recent(subject: &str, profile: &str) -> super::super::OptimizerRun {
        run(subject, profile, NOW - DAY_MS)
    }

    #[test]
    fn raising_goes_up_by_half_to_a_multiple_of_five() {
        assert_eq!(raise(30), 45);
        assert_eq!(raise(31), 50);
        assert_eq!(raise(1), 5);
        assert_eq!(percent(0.25), "25%");
    }

    #[test]
    fn turn_and_time_aborts_raise_the_limit_and_full_context_is_a_hint() {
        let config = config(&[("small", 30)]);
        let runs: Vec<_> = (0..10)
            .map(|n| {
                let mut run = recent(&format!("A-{n}"), "small");
                run.abort_category = match n {
                    0 | 1 => Some(AbortCategory::MaxTurns),
                    2 | 3 => Some(AbortCategory::Timeout),
                    4 | 5 => Some(AbortCategory::Context),
                    _ => None,
                };
                run
            })
            .collect();
        let advice = advice(&config, &runs);
        let turns = advice
            .suggestions
            .iter()
            .find(|s| s.kind == SuggestionKind::TurnsTooLow)
            .unwrap();
        assert_eq!(
            turns.patch.as_ref().unwrap()[0],
            PatchOp {
                target: PatchTarget::Profile {
                    name: "small".into(),
                    field: ProfileField::MaxTurns
                },
                from: PatchValue::Number(30),
                to: PatchValue::Number(45),
            }
        );
        assert_eq!(
            turns.fingerprint,
            "rule:turns-too-low:small:profiles.small.maxTurns=30"
        );
        assert_eq!(turns.id, suggestion_id(&turns.fingerprint));
        assert!(kinds(&advice).contains(&SuggestionKind::TimeoutTooLow));
        let context = advice
            .suggestions
            .iter()
            .find(|s| s.kind == SuggestionKind::ContextFull)
            .unwrap();
        assert!(context.patch.is_none());
        assert_eq!(
            advice.suggestions.last().map(|s| s.kind),
            Some(SuggestionKind::ContextFull)
        );
    }

    #[test]
    fn below_five_runs_a_used_profile_counts_as_too_little_data() {
        let config = config(&[("small", 30)]);
        let runs: Vec<_> = (0..4)
            .map(|n| {
                let mut run = recent(&format!("A-{n}"), "small");
                run.abort_category = Some(AbortCategory::MaxTurns);
                run
            })
            .collect();
        let advice = advice(&config, &runs);
        assert!(!kinds(&advice).contains(&SuggestionKind::TurnsTooLow));
        assert!(
            advice
                .insufficient
                .iter()
                .any(|i| i.profile == "small" && i.runs == 4 && i.needed == MIN_RUNS)
        );
    }

    #[test]
    fn an_overtaken_rule_start_points_the_rule_to_the_next_step() {
        let config = config(&[("small", 30)]);
        let mut runs = Vec::new();
        for n in 0..6 {
            runs.push(noted(
                recent(&format!("A-{n}"), "small"),
                ProfileReason::Rule,
                Some(1),
            ));
            if n < 4 {
                runs.push(lifted(recent(&format!("A-{n}"), "medium"), "small"));
            }
        }
        let advice = advice(&config, &runs);
        let overtaken = advice
            .suggestions
            .iter()
            .find(|s| {
                s.patch
                    .as_ref()
                    .is_some_and(|patch| patch[0].target == PatchTarget::RuleProfile(0))
            })
            .unwrap();
        assert_eq!(overtaken.rule, Some(1));
        assert_eq!(
            overtaken.patch.as_ref().unwrap()[0].to,
            PatchValue::Text("medium".into())
        );
        let same: Vec<_> = advice
            .suggestions
            .iter()
            .filter(|s| s.patch == overtaken.patch)
            .collect();
        assert_eq!(same.len(), 1, "two checks with the same change keep one");
    }

    #[test]
    fn a_failing_rule_suggests_the_next_step() {
        let config = config(&[("small", 30)]);
        let mut runs = Vec::new();
        for n in 0..5 {
            let mut start = noted(
                recent(&format!("A-{n}"), "small"),
                ProfileReason::Rule,
                Some(1),
            );
            if n < 3 {
                start.outcome = Some(DispatchOutcome::AbortFinal);
            }
            runs.push(start);
        }
        let advice = advice(&config, &runs);
        let rule = advice
            .suggestions
            .iter()
            .find(|s| s.kind == SuggestionKind::RuleFails)
            .unwrap();
        assert_eq!(rule.title, "Rule 1 leads into aborts");
        assert_eq!(rule.evidence.map(|e| (e.runs, e.hits)), Some((5, 3)));
    }

    #[test]
    fn a_profile_outside_ladder_and_rules_without_runs_is_unused() {
        let mut config = config(&[]);
        let mut extra = config.profiles[0].clone();
        extra.name = String::from("spare");
        extra.id = None;
        config.profiles.push(extra);
        let advice = advice(&config, &[]);
        let unused: Vec<_> = advice
            .suggestions
            .iter()
            .filter(|s| s.kind == SuggestionKind::ProfileUnused)
            .collect();
        assert_eq!(unused.len(), 1);
        assert_eq!(unused[0].profile.as_deref(), Some("spare"));
        let mut lately = run("A-1", "spare", NOW - DAY_MS);
        lately.max_turns = 1;
        assert!(!kinds(&advice_with(&config, &[lately])).contains(&SuggestionKind::ProfileUnused));
    }

    fn advice_with(config: &DispatcherConfig, runs: &[super::super::OptimizerRun]) -> Advice {
        advice(config, runs)
    }

    #[test]
    fn a_big_profile_winning_with_few_turns_is_a_hint() {
        let config = config(&[("medium", 50)]);
        let runs: Vec<_> = (0..10)
            .map(|n| {
                let mut run = recent(&format!("A-{n}"), "medium");
                run.max_turns = 50;
                run
            })
            .collect();
        let advice = advice(&config, &runs);
        let oversized = advice
            .suggestions
            .iter()
            .find(|s| s.kind == SuggestionKind::ProfileOversized);
        assert!(oversized.is_some_and(|s| s.patch.is_none()));
    }
}
