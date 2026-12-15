use strum::{EnumString, IntoStaticStr};

use crate::{
    AgentKind, DispatcherConfig, Level, Priority, Rule, agent_effort_problem, agent_model_problem,
};

use super::escalation::{AGENT_LABEL_PREFIX, EFFORT_LABEL, label_agent, label_level};
use super::readiness::profile_label;

/// Label prefix forcing a profile, such as `profile:large`.
pub const PROFILE_LABEL_PREFIX: &str = "profile:";

/// Start of the reason naming the level of the estimate; the start comment is read back by it.
pub(crate) const ESTIMATE_WHY: &str = "estimate level ";

/// Why a profile was picked for a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum ProfileReason {
    Default,
    Label,
    Level,
    /// The level of the ticket's confirmed estimate.
    Estimate,
    Plan,
    Rule,
}

impl ProfileReason {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// The base profile of a ticket before any escalation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileChoice {
    pub profile: String,
    pub reason: ProfileReason,
    /// One-based place of the matching rule.
    pub rule: Option<usize>,
    pub why: String,
    /// The profile before the ladder lifted it after aborts.
    pub escalated_from: Option<String>,
}

/// The agent of a run with the model and effort it starts from, before the labels of those.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunAgent {
    pub agent: AgentKind,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// What the `agent:` label and a dropped model or effort add to the reason of the choice.
    pub note: String,
}

/// The agent of a run: the `agent:` label, else the profile's; unfit model and effort drop.
#[must_use]
pub fn run_agent(config: &DispatcherConfig, profile: &str, labels: &[String]) -> RunAgent {
    let own = config.profile(profile);
    let label = label_agent(labels);
    let agent = label
        .or_else(|| own.map(|found| found.agent))
        .unwrap_or_default();
    let (default_model, default_effort) = match agent {
        AgentKind::Claude => (&config.claude.model, &config.claude.effort),
        AgentKind::Codex => (&config.codex.model, &config.codex.effort),
    };
    let own_model = own.and_then(|found| found.model.as_deref());
    let own_effort = own.and_then(|found| found.effort.as_deref());
    let dropped_model =
        own_model.filter(|model| agent_model_problem(agent, model, config.allow_fable).is_some());
    let dropped_effort = own_effort.filter(|effort| agent_effort_problem(agent, effort).is_some());
    let kept = |own: Option<&str>, dropped: Option<&str>, default: &Option<String>| {
        let own = own.filter(|_| dropped.is_none());
        own.map(str::to_owned).or_else(|| default.clone())
    };
    let notes = [
        ("model", dropped_model, default_model),
        ("effort", dropped_effort, default_effort),
    ]
    .into_iter()
    .filter_map(|(what, value, default)| {
        let using = default.as_deref().unwrap_or("none");
        Some(format!(
            ", {what} {} does not fit {agent}, using {using}",
            value?
        ))
    });
    let label_note = label.map(|label| format!(", label {AGENT_LABEL_PREFIX}{label}"));
    RunAgent {
        agent,
        model: kept(own_model, dropped_model, default_model),
        effort: kept(own_effort, dropped_effort, default_effort),
        note: label_note.into_iter().chain(notes).collect(),
    }
}

fn word(text: &str) -> &str {
    let end = text
        .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-'))
        .unwrap_or(text.len());
    &text[..end]
}

/// The planner's estimate: a line `Effort: <profile>` or the first word under `## Effort`.
#[must_use]
pub fn plan_estimate(plan: &str) -> Option<String> {
    for line in plan.lines() {
        let rest = line.trim_start().trim_start_matches('*');
        let Some(head) = rest.get(..6) else { continue };
        if !head.eq_ignore_ascii_case("effort") {
            continue;
        }
        let after = rest[6..].trim_start_matches('*').trim_start();
        if let Some(value) = after.strip_prefix(':') {
            let found = word(value.trim_start().trim_start_matches('*'));
            if !found.is_empty() {
                return Some(found.to_lowercase());
            }
        }
    }
    let mut lines = plan.lines();
    while let Some(line) = lines.next() {
        let heading = line.trim_end();
        let Some(rest) = heading.strip_prefix("##") else {
            continue;
        };
        if !rest.starts_with([' ', '\t']) || !rest.trim().eq_ignore_ascii_case("effort") {
            continue;
        }
        let below: String = lines.collect::<Vec<_>>().join("\n");
        let found = word(below.trim_start_matches(|c: char| c.is_whitespace() || c == '*'));
        return (!found.is_empty()).then(|| found.to_lowercase());
    }
    None
}

/// Rows of the table under `## Integration`, without header and separator.
#[must_use]
pub fn plan_file_count(plan: &str) -> usize {
    let mut lines = plan.lines().map(str::trim);
    let in_section = lines.by_ref().any(|line| {
        line.strip_prefix("##").is_some_and(|rest| {
            rest.starts_with([' ', '\t']) && rest.trim().to_lowercase().starts_with("integration")
        })
    });
    if !in_section {
        return 0;
    }
    let mut rows = 0;
    let mut separator = false;
    for line in lines {
        if line.starts_with("##") {
            break;
        }
        if !line.starts_with('|') {
            continue;
        }
        if line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')) {
            separator = true;
        } else if separator {
            rows += 1;
        }
    }
    rows
}

fn matches(rule: &Rule, labels: &[String], priority: Priority, plan: &str) -> bool {
    let when = &rule.when;
    when.labels
        .as_ref()
        .is_none_or(|wanted| wanted.iter().any(|label| labels.contains(label)))
        && when
            .priorities
            .as_ref()
            .is_none_or(|wanted| wanted.iter().any(|found| found == priority.as_str()))
        && when
            .files_min
            .is_none_or(|min| i64::try_from(plan_file_count(plan)).is_ok_and(|count| count >= min))
        && when
            .plan_min_chars
            .is_none_or(|min| i64::try_from(plan.chars().count()).is_ok_and(|count| count >= min))
}

/// The profile of a first attempt: labels, estimate level, plan, rule, default.
#[must_use]
pub fn choose_profile(
    config: &DispatcherConfig,
    labels: &[String],
    priority: Priority,
    plan: &str,
    estimate_level: Option<Level>,
) -> ProfileChoice {
    if let Some(name) = profile_label(labels).filter(|name| config.profile(name).is_some()) {
        return ProfileChoice {
            profile: name.to_owned(),
            reason: ProfileReason::Label,
            rule: None,
            why: format!("label {PROFILE_LABEL_PREFIX}{name}"),
            escalated_from: None,
        };
    }
    let by_level = label_level(labels).and_then(|level| {
        let name = config.levels.get(level)?;
        config.profile(name)?;
        Some((level, name))
    });
    if let Some((level, name)) = by_level {
        return ProfileChoice {
            profile: name.to_owned(),
            reason: ProfileReason::Level,
            rule: None,
            why: format!("label {EFFORT_LABEL}{level} -> {name}"),
            escalated_from: None,
        };
    }
    let by_estimate = estimate_level.and_then(|level| {
        let name = config.levels.get(level)?;
        config.profile(name)?;
        Some((level, name))
    });
    if let Some((level, name)) = by_estimate {
        return ProfileChoice {
            profile: name.to_owned(),
            reason: ProfileReason::Estimate,
            rule: None,
            why: format!("{ESTIMATE_WHY}{} -> {name}", level.as_str()),
            escalated_from: None,
        };
    }
    let estimate = plan_estimate(plan);
    if let Some(name) = estimate
        .as_deref()
        .filter(|name| config.profile(name).is_some())
    {
        return ProfileChoice {
            profile: name.to_owned(),
            reason: ProfileReason::Plan,
            rule: None,
            why: format!("effort from the plan: {name}"),
            escalated_from: None,
        };
    }
    let note = estimate.map_or_else(String::new, |text| {
        format!(" (effort \"{text}\" in the plan is no profile)")
    });
    if let Some((index, rule)) = config
        .rules
        .iter()
        .enumerate()
        .find(|(_, rule)| matches(rule, labels, priority, plan))
    {
        return ProfileChoice {
            profile: rule.profile.clone(),
            reason: ProfileReason::Rule,
            rule: Some(index + 1),
            why: format!("rule {} -> {}{note}", index + 1, rule.profile),
            escalated_from: None,
        };
    }
    ProfileChoice {
        profile: config.default_profile.clone(),
        reason: ProfileReason::Default,
        rule: None,
        why: format!("default profile {}{note}", config.default_profile),
        escalated_from: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    fn choose(names: &[&str], priority: Priority, plan: &str) -> ProfileChoice {
        choose_profile(
            &DispatcherConfig::default(),
            &labels(names),
            priority,
            plan,
            None,
        )
    }

    #[test]
    fn the_estimate_is_a_line_or_the_section_below_the_heading() {
        assert_eq!(
            plan_estimate("Goal\nEffort: Large - big"),
            Some("large".into())
        );
        assert_eq!(plan_estimate("**Effort**: **small**"), Some("small".into()));
        assert_eq!(
            plan_estimate("Steps\n\n## Effort\n\n**Medium**, some reason"),
            Some("medium".into())
        );
        assert_eq!(plan_estimate("## Effort   \nsmall"), Some("small".into()));
        assert_eq!(plan_estimate("effort is high"), None);
        assert_eq!(plan_estimate("## Effort\n"), None);
        assert_eq!(plan_estimate(""), None);
    }

    #[test]
    fn files_are_the_rows_of_the_integration_table() {
        let plan = "## Integration\n| File | Change |\n|---|---|\n| a.rs | x |\n| b.rs | y |\n\n## Tests\n| c | d |\n|-|-|\n| e | f |";
        assert_eq!(plan_file_count(plan), 2);
        assert_eq!(plan_file_count("## Tests\n| a |\n|-|\n| b |"), 0);
        assert_eq!(plan_file_count("## Integration\nnothing"), 0);
    }

    #[test]
    fn a_label_beats_the_plan_the_plan_beats_the_rules() {
        let choice = choose(
            &["auto", "profile:large"],
            Priority::Normal,
            "Effort: small",
        );
        assert_eq!(
            (choice.profile.as_str(), choice.reason),
            ("large", ProfileReason::Label)
        );
        let choice = choose(&["docs"], Priority::Normal, "Effort: large");
        assert_eq!(
            (choice.profile.as_str(), choice.reason),
            ("large", ProfileReason::Plan)
        );
        assert_eq!(choice.why, "effort from the plan: large");
    }

    #[test]
    fn rules_match_in_order_and_the_default_is_the_last_resort() {
        let choice = choose(&["docs"], Priority::Normal, "");
        assert_eq!(
            (choice.profile.as_str(), choice.rule, choice.reason),
            ("small", Some(1), ProfileReason::Rule)
        );
        assert_eq!(choice.why, "rule 1 -> small");
        let urgent = choose(&["auto"], Priority::Urgent, "");
        assert_eq!((urgent.profile.as_str(), urgent.rule), ("large", Some(3)));
        let many = "## Integration\n| f |\n|-|\n| 1 |\n| 2 |\n| 3 |\n| 4 |\n| 5 |\n| 6 |\n";
        assert_eq!(choose(&["auto"], Priority::Low, many).rule, Some(4));
        let plain = choose(&["auto"], Priority::Normal, "Effort: huge");
        assert_eq!(
            (plain.profile.as_str(), plain.reason, plain.rule),
            ("medium", ProfileReason::Default, None)
        );
        assert_eq!(
            plain.why,
            "default profile medium (effort \"huge\" in the plan is no profile)"
        );
    }

    fn codex_config() -> DispatcherConfig {
        let mut config = DispatcherConfig::default();
        config.profiles[2].agent = AgentKind::Codex;
        config.profiles[2].model = Some(String::from("gpt-6.2-sol"));
        config.profiles[2].effort = Some(String::from("max"));
        config
    }

    #[test]
    fn the_agent_is_the_profiles_and_claude_without_one() {
        let config = codex_config();
        let large = run_agent(&config, "large", &labels(&["auto"]));
        assert_eq!(large.agent, AgentKind::Codex);
        assert_eq!(large.model.as_deref(), Some("gpt-6.2-sol"));
        assert_eq!(large.effort.as_deref(), Some("max"));
        assert_eq!(large.note, "");
        let small = run_agent(&config, "small", &[]);
        assert_eq!(small.agent, AgentKind::Claude);
        assert_eq!(small.model.as_deref(), Some("sonnet"));
        assert_eq!(run_agent(&config, "gone", &[]).agent, AgentKind::Claude);
    }

    #[test]
    fn the_agent_label_beats_the_profile() {
        let config = codex_config();
        let claude = run_agent(&config, "large", &labels(&["agent:claude"]));
        assert_eq!(claude.agent, AgentKind::Claude);
        assert_eq!(
            claude.note,
            ", label agent:claude, model gpt-6.2-sol does not fit claude, using sonnet"
        );
        assert_eq!(claude.model.as_deref(), Some("sonnet"));
        assert_eq!(claude.effort.as_deref(), Some("max"));
        let codex = run_agent(&config, "small", &labels(&["agent:codex"]));
        assert_eq!(codex.agent, AgentKind::Codex);
        assert_eq!(
            codex.note,
            ", label agent:codex, model sonnet does not fit codex, using default"
        );
        assert_eq!(codex.model.as_deref(), Some("default"));
        assert_eq!(codex.effort.as_deref(), Some("high"));
        let same = run_agent(&config, "large", &labels(&["agent:codex"]));
        assert_eq!(same.note, ", label agent:codex");
        assert_eq!(same.model.as_deref(), Some("gpt-6.2-sol"));
    }

    #[test]
    fn a_profile_without_model_or_effort_takes_the_defaults_of_its_agent() {
        let mut config = codex_config();
        config.profiles[2].model = None;
        config.profiles[2].effort = None;
        config.codex.model = Some(String::from("gpt-5"));
        config.codex.effort = Some(String::from("medium"));
        let run = run_agent(&config, "large", &[]);
        assert_eq!(run.model.as_deref(), Some("gpt-5"));
        assert_eq!(run.effort.as_deref(), Some("medium"));
    }

    #[test]
    fn a_ladder_may_mix_agents_and_the_label_keeps_one() {
        let config = codex_config();
        let base = choose_profile(&config, &labels(&["docs"]), Priority::Normal, "", None);
        assert_eq!(base.profile, "small");
        let lifted = super::super::escalation::escalate(&config, base.clone(), 3);
        assert_eq!(lifted.profile, "large");
        let own = |choice: &ProfileChoice, names: &[&str]| {
            run_agent(&config, &choice.profile, &labels(names)).agent
        };
        assert_eq!(own(&base, &["docs"]), AgentKind::Claude);
        assert_eq!(own(&lifted, &["docs"]), AgentKind::Codex);
        assert_eq!(own(&lifted, &["docs", "agent:claude"]), AgentKind::Claude);
    }

    #[test]
    fn a_level_label_picks_the_profile_of_its_level_before_plan_and_rules() {
        for (label, profile) in [
            ("effort:light", "small"),
            ("effort:medium", "medium"),
            ("effort:strong", "large"),
        ] {
            let choice = choose(&[label, "architecture"], Priority::Urgent, "Effort: small");
            assert_eq!(choice.profile, profile, "{label}");
            assert_eq!(choice.reason, ProfileReason::Level);
            assert_eq!(choice.rule, None);
            assert_eq!(choice.why, format!("label {label} -> {profile}"));
        }
        // the profile label stays first
        let both = choose(&["effort:light", "profile:large"], Priority::Normal, "");
        assert_eq!(
            (both.profile.as_str(), both.reason),
            ("large", ProfileReason::Label)
        );
    }

    #[test]
    fn a_level_without_an_existing_profile_falls_through() {
        let mut config = DispatcherConfig::default();
        let labels = labels(&["effort:light", "docs"]);
        config.levels.light = None;
        let none = choose_profile(&config, &labels, Priority::Normal, "", None);
        assert_eq!(
            (none.profile.as_str(), none.reason),
            ("small", ProfileReason::Rule)
        );
        config.levels.light = Some(String::from("gone"));
        let gone = choose_profile(&config, &labels, Priority::Normal, "Effort: large", None);
        assert_eq!(
            (gone.profile.as_str(), gone.reason),
            ("large", ProfileReason::Plan)
        );
        // a Claude effort label is no level
        let effort = choose(&["effort:high"], Priority::Normal, "");
        assert_eq!(effort.reason, ProfileReason::Default);
    }

    fn choose_at(names: &[&str], plan: &str, level: Option<Level>) -> ProfileChoice {
        choose_profile(
            &DispatcherConfig::default(),
            &labels(names),
            Priority::Normal,
            plan,
            level,
        )
    }

    #[test]
    fn the_estimate_level_beats_the_plan_and_the_rules_but_not_the_labels() {
        for (level, profile) in [
            (Level::Light, "small"),
            (Level::Medium, "medium"),
            (Level::Strong, "large"),
        ] {
            let choice = choose_at(&["docs"], "Effort: large", Some(level));
            assert_eq!(choice.profile, profile, "{level:?}");
            assert_eq!(choice.reason, ProfileReason::Estimate);
            assert_eq!(choice.rule, None);
            assert_eq!(
                choice.why,
                format!("estimate level {} -> {profile}", level.as_str())
            );
        }
        let by_label = choose_at(&["effort:light"], "", Some(Level::Strong));
        assert_eq!(
            (by_label.profile.as_str(), by_label.reason),
            ("small", ProfileReason::Level)
        );
        let by_profile = choose_at(&["profile:medium"], "", Some(Level::Strong));
        assert_eq!(
            (by_profile.profile.as_str(), by_profile.reason),
            ("medium", ProfileReason::Label)
        );
    }

    #[test]
    fn an_estimate_level_without_an_existing_profile_falls_through() {
        let mut config = DispatcherConfig::default();
        config.levels.strong = Some(String::from("gone"));
        let gone = choose_profile(
            &config,
            &[],
            Priority::Normal,
            "Effort: small",
            Some(Level::Strong),
        );
        assert_eq!(
            (gone.profile.as_str(), gone.reason),
            ("small", ProfileReason::Plan)
        );
        config.levels.strong = None;
        let none = choose_profile(&config, &[], Priority::Normal, "", Some(Level::Strong));
        assert_eq!(none.reason, ProfileReason::Default);
    }

    #[test]
    fn an_unknown_profile_label_falls_through_to_the_rest() {
        let choice = choose(&["profile:huge", "docs"], Priority::Normal, "");
        assert_eq!(choice.profile, "small");
    }
}
