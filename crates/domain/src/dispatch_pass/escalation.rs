use super::profile_choice::ProfileChoice;
use super::readiness::profile_label;
use crate::{
    AgentKind, DispatcherConfig, EFFORT_LEVELS, Level, agent_effort_problem, agent_model_problem,
};

/// Label prefix choosing the agent of a run, such as `agent:codex`.
pub const AGENT_LABEL_PREFIX: &str = "agent:";
pub(super) const MODEL_LABEL: &str = "model:";
pub(super) const EFFORT_LABEL: &str = "effort:";

/// Model and effort a ticket asks for with its labels; they override the profile.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LabelOverrides {
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Labels that name a value of another agent and so were left out.
    pub ignored: Vec<String>,
}

pub(super) fn first_value<'a>(labels: &'a [String], prefix: &str) -> Option<&'a str> {
    labels
        .iter()
        .find_map(|label| label.strip_prefix(prefix))
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn effort_values(labels: &[String]) -> impl Iterator<Item = &str> {
    labels
        .iter()
        .filter_map(|label| label.strip_prefix(EFFORT_LABEL))
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// The level of the first `effort:` label that names one; `medium` is a level, no Claude effort.
#[must_use]
pub fn label_level(labels: &[String]) -> Option<Level> {
    effort_values(labels).find_map(|value| value.parse().ok())
}

/// The first `effort:` label that names no level; those are Claude efforts.
fn label_effort(labels: &[String]) -> Option<&str> {
    effort_values(labels).find(|value| value.parse::<Level>().is_err())
}

/// The text of the first `agent:` label, valid or not.
pub(super) fn label_agent_text(labels: &[String]) -> Option<&str> {
    first_value(labels, AGENT_LABEL_PREFIX)
}

/// The agent of the first `agent:` label; readiness refuses an unknown name.
#[must_use]
pub fn label_agent(labels: &[String]) -> Option<AgentKind> {
    label_agent_text(labels).and_then(|name| name.parse().ok())
}

/// The valid `model:` and `effort:` labels for the agent of the run; readiness refuses others.
#[must_use]
pub fn label_overrides(
    config: &DispatcherConfig,
    labels: &[String],
    agent: AgentKind,
) -> LabelOverrides {
    let model = first_value(labels, MODEL_LABEL);
    let effort = label_effort(labels);
    let fits_model = |value: &str| agent_model_problem(agent, value, config.allow_fable).is_none();
    let fits_other = |value: &str| {
        AgentKind::ALL
            .into_iter()
            .any(|other| agent_model_problem(other, value, config.allow_fable).is_none())
    };
    let ignored = model
        .filter(|value| !fits_model(value) && fits_other(value))
        .map(|value| format!("label {MODEL_LABEL}{value} ignored, not a {agent} model"));
    LabelOverrides {
        model: model.filter(|value| fits_model(value)).map(str::to_owned),
        effort: effort
            .filter(|value| agent_effort_problem(agent, value).is_none())
            .map(str::to_owned),
        ignored: ignored.into_iter().collect(),
    }
}

/// The agent a readiness check can name: the label's, the profile label's, else the only one.
fn known_agent(config: &DispatcherConfig, labels: &[String]) -> Option<AgentKind> {
    label_agent(labels)
        .or_else(|| Some(config.profile(profile_label(labels)?)?.agent))
        .or_else(|| {
            let first = config.profiles.first()?.agent;
            let shared = config.profiles.iter().all(|profile| profile.agent == first);
            shared.then_some(first)
        })
}

/// The problem of a model no agent takes; with the agent unknown, any agent's take counts.
fn model_label_problem(
    config: &DispatcherConfig,
    model: &str,
    agent: Option<AgentKind>,
) -> Option<String> {
    let allow = config.allow_fable;
    if let Some(agent) = agent {
        return agent_model_problem(agent, model, allow);
    }
    let problems = AgentKind::ALL.map(|agent| agent_model_problem(agent, model, allow));
    if problems.iter().any(Option::is_none) {
        return None;
    }
    problems.into_iter().next().flatten()
}

/// An `agent:`, `model:` or `effort:` label the dispatcher cannot start with.
#[must_use]
pub fn label_problem(config: &DispatcherConfig, labels: &[String]) -> Option<String> {
    if let Some(name) = label_agent_text(labels)
        && label_agent(labels).is_none()
    {
        let known: Vec<&str> = AgentKind::ALL.map(AgentKind::as_str).to_vec();
        return Some(format!(
            "label {AGENT_LABEL_PREFIX}{name} - unknown agent ({})",
            known.join(", ")
        ));
    }
    let agent = known_agent(config, labels);
    if let Some(model) = first_value(labels, MODEL_LABEL)
        && let Some(problem) = model_label_problem(config, model, agent)
    {
        return Some(format!("label {MODEL_LABEL}{model} - {problem}"));
    }
    if let Some(effort) = label_effort(labels)
        && agent_effort_problem(agent.unwrap_or_default(), effort).is_some()
    {
        // a level name is never read as an effort, so it is not offered as one
        let efforts: Vec<&str> = EFFORT_LEVELS
            .into_iter()
            .filter(|name| name.parse::<Level>().is_err())
            .collect();
        let levels: Vec<&str> = Level::ALL.map(Level::as_str).to_vec();
        return Some(format!(
            "label {EFFORT_LABEL}{effort} - unknown effort \"{effort}\" ({}), or a level ({})",
            efforts.join(", "),
            levels.join(", ")
        ));
    }
    None
}

impl LabelOverrides {
    /// What the labels add to the reason of the profile choice.
    #[must_use]
    pub fn note(&self) -> String {
        let model = self
            .model
            .as_ref()
            .map(|model| format!(", label {MODEL_LABEL}{model}"));
        let effort = self
            .effort
            .as_ref()
            .map(|effort| format!(", label {EFFORT_LABEL}{effort}"));
        let ignored = self.ignored.iter().map(|text| format!(", {text}"));
        model.into_iter().chain(effort).chain(ignored).collect()
    }
}

/// Lifts the profile one ladder step per earlier abort; the top step repeats.
#[must_use]
pub fn escalate(
    config: &DispatcherConfig,
    mut choice: ProfileChoice,
    attempt: usize,
) -> ProfileChoice {
    if !config.escalate || attempt <= 1 {
        return choice;
    }
    let Some(at) = config
        .ladder
        .iter()
        .position(|name| *name == choice.profile)
    else {
        return choice;
    };
    let top = config.ladder.len() - 1;
    let target = &config.ladder[at.saturating_add(attempt - 1).min(top)];
    if *target == choice.profile || config.profile(target).is_none() {
        return choice;
    }
    choice.why = format!("{}, attempt {attempt}: escalated to {target}", choice.why);
    choice.escalated_from = Some(std::mem::replace(&mut choice.profile, target.clone()));
    choice
}

#[cfg(test)]
mod tests {
    use super::super::profile_choice::choose_profile;
    use super::*;
    use crate::Priority;

    fn choice(labels: &[&str]) -> (DispatcherConfig, ProfileChoice) {
        let config = DispatcherConfig::default();
        let labels: Vec<String> = labels.iter().map(|label| (*label).to_owned()).collect();
        let choice = choose_profile(&config, &labels, Priority::Normal, "", None);
        (config, choice)
    }

    fn strings(labels: &[&str]) -> Vec<String> {
        labels.iter().map(|label| (*label).to_owned()).collect()
    }

    #[test]
    fn each_earlier_abort_climbs_one_step_and_the_top_repeats() {
        let (config, base) = choice(&["docs"]);
        assert_eq!(base.profile, "small");
        let first = escalate(&config, base.clone(), 1);
        assert_eq!(
            (first.profile.as_str(), first.escalated_from),
            ("small", None)
        );
        let second = escalate(&config, base.clone(), 2);
        assert_eq!(second.profile, "medium");
        assert_eq!(second.escalated_from.as_deref(), Some("small"));
        assert_eq!(
            second.why,
            "rule 1 -> small, attempt 2: escalated to medium"
        );
        assert_eq!(escalate(&config, base.clone(), 3).profile, "large");
        assert_eq!(escalate(&config, base, 9).profile, "large");
    }

    #[test]
    fn the_top_step_is_not_an_escalation_and_a_switch_turns_it_off() {
        let (mut config, base) = choice(&["architecture"]);
        assert_eq!(base.profile, "large");
        let top = escalate(&config, base.clone(), 3);
        assert_eq!((top.profile.as_str(), top.escalated_from), ("large", None));
        assert_eq!(top.why, base.why);
        let (_, small) = choice(&["docs"]);
        config.escalate = false;
        assert_eq!(escalate(&config, small, 3).profile, "small");
    }

    #[test]
    fn a_profile_off_the_ladder_stays() {
        let (mut config, base) = choice(&["docs"]);
        config.ladder = vec![String::from("medium"), String::from("large")];
        assert_eq!(escalate(&config, base, 2).profile, "small");
    }

    #[test]
    fn valid_labels_override_and_say_so() {
        let config = DispatcherConfig::default();
        let labels = strings(&["auto", "model:haiku", "effort: low", "model:opus"]);
        let overrides = label_overrides(&config, &labels, AgentKind::Claude);
        assert_eq!(overrides.model.as_deref(), Some("haiku"));
        assert_eq!(overrides.effort.as_deref(), Some("low"));
        assert_eq!(overrides.note(), ", label model:haiku, label effort:low");
        assert_eq!(label_problem(&config, &labels), None);
    }

    #[test]
    fn an_agent_label_names_a_known_agent_or_stops_readiness() {
        let config = DispatcherConfig::default();
        assert_eq!(
            label_agent(&strings(&["agent:codex"])),
            Some(AgentKind::Codex)
        );
        assert_eq!(
            label_agent(&strings(&["agent: claude "])),
            Some(AgentKind::Claude)
        );
        assert_eq!(label_agent(&strings(&["agent:", "docs"])), None);
        assert_eq!(label_agent(&strings(&["agent:opencode"])), None);
        assert_eq!(label_problem(&config, &strings(&["agent:codex"])), None);
        assert_eq!(label_problem(&config, &strings(&["agent:"])), None);
        assert_eq!(
            label_problem(&config, &strings(&["agent:opencode"])).as_deref(),
            Some("label agent:opencode - unknown agent (claude, codex)")
        );
    }

    #[test]
    fn model_and_effort_labels_are_checked_against_the_agent_of_the_run() {
        let config = DispatcherConfig::default();
        let codex = |labels: &[&str]| label_problem(&config, &strings(labels));
        assert_eq!(
            codex(&["agent:codex", "model:gpt-6.2-sol", "effort:max"]),
            None
        );
        let refused = codex(&["agent:codex", "model:sonnet"]).unwrap();
        assert!(refused.starts_with("label model:sonnet - unknown Codex model"));
        assert!(codex(&["agent:claude", "model:gpt-6.2-sol"]).is_some());
        // a Claude-only config refuses a Codex model as before
        assert!(codex(&["model:gpt-6.2-sol"]).is_some());
        assert!(codex(&["model:gpt"]).is_some());
        // with mixed agents and none named, any agent's model passes
        let mut mixed = config.clone();
        mixed.profiles[0].agent = AgentKind::Codex;
        assert!(label_problem(&mixed, &strings(&["model:gpt-6.2-sol"])).is_none());
        assert!(label_problem(&mixed, &strings(&["model:opus"])).is_none());
        assert!(label_problem(&mixed, &strings(&["model:gpt"])).is_some());
        let mut with_codex = config.clone();
        with_codex.profiles[0].agent = AgentKind::Codex;
        let by_profile = label_problem(&with_codex, &strings(&["profile:small", "model:opus"]));
        assert!(by_profile.is_some());
        assert_eq!(
            label_problem(&with_codex, &strings(&["profile:small", "model:gpt-5"])),
            None
        );
        // the label of the agent beats the profile's
        let by_label = &strings(&["profile:small", "agent:claude", "model:opus"]);
        assert_eq!(label_problem(&with_codex, by_label), None);
    }

    #[test]
    fn overrides_follow_the_agent_and_name_what_they_left_out() {
        let config = DispatcherConfig::default();
        let labels = strings(&["model:gpt-6.2-sol", "effort:max"]);
        let claude = label_overrides(&config, &labels, AgentKind::Claude);
        assert_eq!(claude.model, None);
        assert_eq!(claude.effort.as_deref(), Some("max"));
        assert_eq!(
            claude.note(),
            ", label effort:max, label model:gpt-6.2-sol ignored, not a claude model"
        );
        let codex = label_overrides(&config, &labels, AgentKind::Codex);
        assert_eq!(codex.model.as_deref(), Some("gpt-6.2-sol"));
        assert_eq!(codex.note(), ", label model:gpt-6.2-sol, label effort:max");
    }

    #[test]
    fn level_labels_are_no_label_problem_and_no_claude_effort() {
        let config = DispatcherConfig::default();
        for level in Level::ALL {
            let labels = strings(&[&format!("effort:{level}")]);
            assert_eq!(label_problem(&config, &labels), None, "{level}");
            assert_eq!(label_level(&labels), Some(level));
            let claude = label_overrides(&config, &labels, AgentKind::Claude);
            assert_eq!(claude.effort, None, "{level}");
            assert_eq!(claude.note(), "");
            let with_codex = strings(&["agent:codex", &format!("effort: {level} ")]);
            assert_eq!(label_problem(&config, &with_codex), None, "{level}");
            assert_eq!(label_level(&with_codex), Some(level));
        }
    }

    #[test]
    fn the_claude_efforts_stay_and_live_next_to_a_level() {
        let config = DispatcherConfig::default();
        for effort in ["low", "high", "xhigh", "max"] {
            let labels = strings(&[&format!("effort:{effort}")]);
            assert_eq!(label_level(&labels), None, "{effort}");
            let read = label_overrides(&config, &labels, AgentKind::Claude);
            assert_eq!(read.effort.as_deref(), Some(effort));
        }
        let both = strings(&["effort:strong", "effort:max", "effort:light"]);
        assert_eq!(label_level(&both), Some(Level::Strong));
        let read = label_overrides(&config, &both, AgentKind::Claude);
        assert_eq!(read.effort.as_deref(), Some("max"));
        assert_eq!(label_problem(&config, &both), None);
    }

    #[test]
    fn a_wrong_effort_still_stops_readiness_beside_a_level() {
        let config = DispatcherConfig::default();
        let labels = strings(&["effort:light", "effort:extreme"]);
        let problem = label_problem(&config, &labels).unwrap();
        assert_eq!(
            problem,
            "label effort:extreme - unknown effort \"extreme\" (low, high, xhigh, max), or a level (light, medium, strong)"
        );
        assert_eq!(label_level(&labels), Some(Level::Light));
        // names are exact: a level in capitals is neither a level nor an effort
        let capital = strings(&["effort:Light"]);
        assert_eq!(label_level(&capital), None);
        assert!(label_problem(&config, &capital).is_some());
        assert_eq!(label_level(&strings(&["effort:", "effort:  "])), None);
    }

    #[test]
    fn invalid_labels_are_ignored_but_stop_readiness() {
        let config = DispatcherConfig::default();
        let labels = strings(&["model:gpt", "effort:extreme"]);
        assert_eq!(
            label_overrides(&config, &labels, AgentKind::Claude),
            LabelOverrides::default()
        );
        let model = label_problem(&config, &labels).unwrap();
        assert!(model.starts_with("label model:gpt - unknown model"));
        let effort = label_problem(&config, &strings(&["effort:extreme"])).unwrap();
        assert!(effort.starts_with("label effort:extreme - unknown effort"));
        assert_eq!(label_problem(&config, &strings(&["model:"])), None);
        assert!(label_problem(&config, &strings(&["model:fable"])).is_some());
    }
}
