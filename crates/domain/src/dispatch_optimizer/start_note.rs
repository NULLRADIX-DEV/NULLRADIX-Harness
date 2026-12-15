use crate::ProfileReason;
use crate::dispatch_pass::ESTIMATE_WHY;

/// How the dispatcher chose the profile of a run, read back from its start comment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartNote {
    pub reason: ProfileReason,
    /// One-based place of the rule.
    pub rule: Option<usize>,
    /// The base profile when the ladder lifted the run.
    pub escalated_from: Option<String>,
    /// One-based; 1 when the comment names no attempt.
    pub attempt: usize,
}

/// What the start comment of a run says about it.
#[derive(Debug, Clone, Copy)]
pub struct StartText<'a> {
    pub agent: &'a str,
    pub branch: &'a str,
    pub profile: &'a str,
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
    pub max_turns: u32,
    pub timeout_minutes: u32,
    /// Why the profile was chosen, as `choose_profile` and `escalate` word it.
    pub why: &'a str,
    pub account: &'a str,
    pub account_why: &'a str,
    /// What the confirmed estimate says: the minutes, the level and the budget.
    pub estimate: Option<&'a str>,
    pub notes: &'a [String],
}

/// The start comment the dispatcher writes; [`parse_start_note`] reads it back.
#[must_use]
pub fn start_comment(text: &StartText<'_>) -> String {
    let mut body = format!(
        "[dispatch] start: handed to {}. Branch {}, profile {} (model {}, effort {}, max {} turns, {} min{REASON}{}.\nAccount: {} ({}).",
        text.agent,
        text.branch,
        text.profile,
        text.model.unwrap_or("default"),
        text.effort.unwrap_or("default"),
        text.max_turns,
        text.timeout_minutes,
        text.why,
        text.account,
        text.account_why,
    );
    if let Some(estimate) = text.estimate {
        body.push_str("\nEstimate: ");
        body.push_str(estimate);
    }
    if !text.notes.is_empty() {
        body.push_str("\nNote: ");
        body.push_str(&text.notes.join(" "));
    }
    body
}

const REASON: &str = "). Reason: ";
const ATTEMPT: &str = ", attempt ";
const ESCALATED: &str = ": escalated to ";
const PLAN_NOTE: &str = " (effort \"";
const OVERRIDES: [&str; 2] = [", label effort:", ", label model:"];

/// Drops the label overrides the start appends behind the reason.
fn without_overrides(mut why: &str) -> &str {
    for marker in OVERRIDES {
        if let Some(at) = why.rfind(marker) {
            why = &why[..at];
        }
    }
    why
}

/// Drops the note about a plan estimate naming no profile.
fn without_plan_note(text: &str) -> &str {
    match text.rfind(PLAN_NOTE) {
        Some(at) if text.ends_with(" is no profile)") => &text[..at],
        _ => text,
    }
}

/// The attempt and the base reason when the ladder lifted the run to `profile`.
fn escalation<'a>(why: &'a str, profile: &str) -> Option<(usize, &'a str)> {
    let at = why.rfind(ATTEMPT)?;
    let rest = &why[at + ATTEMPT.len()..];
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let attempt = rest[..digits].parse().ok()?;
    let target = rest[digits..].strip_prefix(ESCALATED)?;
    (target == profile).then_some((attempt, &why[..at]))
}

/// Profile reason, rule and base profile of the start comment of a run with `profile`.
#[must_use]
pub fn parse_start_note(body: &str, profile: &str) -> Option<StartNote> {
    let line = body.lines().next()?;
    let why = &line[line.find(REASON)? + REASON.len()..];
    let why = without_overrides(why.strip_suffix('.').unwrap_or(why));
    let (attempt, base) =
        escalation(why, profile).map_or((1, why), |(attempt, base)| (attempt, base));
    let (reason, rule, name) = if let Some(rest) = base.strip_prefix("rule ") {
        let (number, name) = rest.split_once(" -> ")?;
        (
            ProfileReason::Rule,
            Some(number.parse().ok()?),
            without_plan_note(name),
        )
    } else if let Some(name) = base.strip_prefix("label profile:") {
        (ProfileReason::Label, None, name)
    } else if let Some(rest) = base.strip_prefix("label effort:") {
        let (_, name) = rest.split_once(" -> ")?;
        (ProfileReason::Level, None, name)
    } else if let Some(rest) = base.strip_prefix(ESTIMATE_WHY) {
        let (_, name) = rest.split_once(" -> ")?;
        (ProfileReason::Estimate, None, name)
    } else if let Some(name) = base.strip_prefix("effort from the plan: ") {
        (ProfileReason::Plan, None, name)
    } else {
        let name = base.strip_prefix("default profile ")?;
        (ProfileReason::Default, None, without_plan_note(name))
    };
    let escalated = base.len() < why.len();
    Some(StartNote {
        reason,
        rule,
        escalated_from: escalated.then(|| name.to_owned()),
        attempt,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        AgentKind, DispatcherConfig, Level, Priority, choose_profile, escalate, label_overrides,
    };

    fn note(why: &str) -> String {
        start_comment(&StartText {
            agent: "w-1",
            branch: "b",
            profile: "p",
            model: Some("m"),
            effort: None,
            max_turns: 3,
            timeout_minutes: 4,
            why,
            account: "a",
            account_why: "free",
            estimate: None,
            notes: &[String::from("Joined a. Worktree x.")],
        })
    }

    /// The comment the start writes, from the real choice.
    fn written(labels: &[&str], plan: &str, attempt: usize) -> (String, String) {
        written_at(labels, plan, attempt, None)
    }

    fn written_at(
        labels: &[&str],
        plan: &str,
        attempt: usize,
        level: Option<Level>,
    ) -> (String, String) {
        let config = DispatcherConfig::default();
        let labels: Vec<String> = labels.iter().map(|label| (*label).to_owned()).collect();
        let mut choice = escalate(
            &config,
            choose_profile(&config, &labels, Priority::Normal, plan, level),
            attempt,
        );
        choice
            .why
            .push_str(&label_overrides(&config, &labels, AgentKind::Claude).note());
        (note(&choice.why), choice.profile)
    }

    #[test]
    fn every_reason_the_start_writes_reads_back() {
        let (body, profile) = written(&["docs"], "", 1);
        assert_eq!(
            parse_start_note(&body, &profile),
            Some(StartNote {
                reason: ProfileReason::Rule,
                rule: Some(1),
                escalated_from: None,
                attempt: 1,
            })
        );
        let (body, profile) = written(&["docs", "model:opus", "effort:high"], "", 2);
        let read = parse_start_note(&body, &profile).unwrap();
        assert_eq!(read.reason, ProfileReason::Rule);
        assert_eq!(read.escalated_from.as_deref(), Some("small"));
        assert_eq!(read.attempt, 2);
        let (body, profile) = written(&["profile:large"], "", 1);
        assert_eq!(
            parse_start_note(&body, &profile).map(|n| n.reason),
            Some(ProfileReason::Label)
        );
        let (body, profile) = written(&["effort:light", "effort:high"], "Effort: large", 2);
        let read = parse_start_note(&body, &profile).unwrap();
        assert_eq!(read.reason, ProfileReason::Level);
        assert_eq!(read.escalated_from.as_deref(), Some("small"));
        assert_eq!(read.attempt, 2);
        let (body, profile) = written(&["effort:strong"], "", 1);
        assert_eq!(profile, "large");
        assert_eq!(
            parse_start_note(&body, &profile).map(|n| n.reason),
            Some(ProfileReason::Level)
        );
        let (body, profile) = written(&[], "Effort: medium", 1);
        assert_eq!(
            parse_start_note(&body, &profile).map(|n| n.reason),
            Some(ProfileReason::Plan)
        );
        let (body, profile) = written(&[], "Effort: huge", 3);
        let read = parse_start_note(&body, &profile).unwrap();
        assert_eq!(read.reason, ProfileReason::Default);
        assert_eq!(read.escalated_from.as_deref(), Some("medium"));
        assert_eq!(read.attempt, 3);
    }

    #[test]
    fn the_estimate_reason_reads_back_and_its_line_follows_the_account() {
        let (body, profile) = written_at(&["docs"], "Effort: small", 1, Some(Level::Strong));
        assert_eq!(profile, "large");
        let read = parse_start_note(&body, &profile).unwrap();
        assert_eq!(
            (read.reason, read.rule, read.escalated_from, read.attempt),
            (ProfileReason::Estimate, None, None, 1)
        );
        let (body, profile) = written_at(&["docs"], "", 2, Some(Level::Light));
        let read = parse_start_note(&body, &profile).unwrap();
        assert_eq!(read.reason, ProfileReason::Estimate);
        assert_eq!(read.escalated_from.as_deref(), Some("small"));
        let text = StartText {
            agent: "w-1",
            branch: "b",
            profile: "p",
            model: None,
            effort: None,
            max_turns: 3,
            timeout_minutes: 4,
            why: "rule 1 -> small",
            account: "a",
            account_why: "free",
            estimate: Some("25 min, level light, budget 50 min."),
            notes: &[String::from("Note.")],
        };
        assert!(start_comment(&text).ends_with(
            "Account: a (free).\nEstimate: 25 min, level light, budget 50 min.\nNote: Note."
        ));
    }

    #[test]
    fn the_comment_says_what_the_run_got() {
        let body = note("rule 1 -> small");
        assert!(body.starts_with(
            "[dispatch] start: handed to w-1. Branch b, profile p (model m, effort default, max 3 turns, 4 min). Reason: rule 1 -> small.\nAccount: a (free)."
        ));
        assert!(body.ends_with("\nNote: Joined a. Worktree x."));
    }

    #[test]
    fn other_comments_and_other_targets_read_as_nothing_or_no_escalation() {
        assert_eq!(parse_start_note("[dispatch] abort: x", "small"), None);
        assert_eq!(parse_start_note("", "small"), None);
        assert_eq!(parse_start_note(&note("something else"), "small"), None);
        let read = parse_start_note(
            &note("default profile small, attempt 2: escalated to large"),
            "medium",
        )
        .unwrap();
        assert_eq!((read.escalated_from, read.attempt), (None, 1));
        assert_eq!(parse_start_note(&note("rule x -> small"), "small"), None);
    }
}
