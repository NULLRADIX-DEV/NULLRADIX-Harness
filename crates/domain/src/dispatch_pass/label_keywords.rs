use crate::{AccountSlug, AgentKind, DispatcherConfig, EFFORT_LEVELS, Level, allowed_models};

use super::account_choice::ACCOUNT_LABEL_PREFIX;
use super::escalation::{AGENT_LABEL_PREFIX, EFFORT_LABEL, MODEL_LABEL};
use super::profile_choice::PROFILE_LABEL_PREFIX;

/// Labels the dispatcher reads, each once; Codex model slugs follow the Claude aliases.
#[must_use]
pub fn label_keywords(
    config: &DispatcherConfig,
    accounts: &[AccountSlug],
    codex_models: &[String],
) -> Vec<String> {
    let plain = [
        config.opt_in_label.as_deref(),
        config.opt_out_label.as_deref(),
        config.autopilot.except_label.as_deref(),
    ]
    .into_iter()
    .flatten()
    .map(str::to_owned);
    let profiles = config
        .profiles
        .iter()
        .map(|profile| format!("{PROFILE_LABEL_PREFIX}{}", profile.name));
    let agents = AgentKind::ALL
        .iter()
        .map(|agent| format!("{AGENT_LABEL_PREFIX}{agent}"));
    let models = allowed_models(config.allow_fable)
        .into_iter()
        .chain(codex_models.iter().map(String::as_str))
        .map(|model| format!("{MODEL_LABEL}{model}"));
    let efforts = EFFORT_LEVELS
        .into_iter()
        .filter(|effort| effort.parse::<Level>().is_err())
        .chain(Level::ALL.map(Level::as_str))
        .map(|effort| format!("{EFFORT_LABEL}{effort}"));
    let accounts = accounts
        .iter()
        .map(|slug| format!("{ACCOUNT_LABEL_PREFIX}{slug}"));
    let mut keywords: Vec<String> = Vec::new();
    for keyword in plain
        .chain(profiles)
        .chain(agents)
        .chain(models)
        .chain(efforts)
        .chain(accounts)
    {
        if !keywords.contains(&keyword) {
            keywords.push(keyword);
        }
    }
    keywords
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dispatch_pass::{
        account_label, label_agent, label_level, label_overrides, label_problem,
    };

    fn slugs(names: &[&str]) -> Vec<AccountSlug> {
        names
            .iter()
            .map(|name| AccountSlug::parse(name).unwrap())
            .collect()
    }

    #[test]
    fn keywords_name_the_switch_labels_profiles_models_efforts_and_accounts() {
        let config = DispatcherConfig::default();
        let keywords = label_keywords(&config, &slugs(&["max", "work"]), &[]);
        let switches = [
            config.opt_in_label.clone().unwrap(),
            config.opt_out_label.clone().unwrap(),
            config.autopilot.except_label.clone().unwrap(),
        ];
        assert_eq!(keywords[..3], switches);
        for profile in &config.profiles {
            assert!(keywords.contains(&format!("profile:{}", profile.name)));
        }
        assert!(keywords.contains(&String::from("model:opus[1m]")));
        assert!(keywords.contains(&String::from("effort:xhigh")));
        assert_eq!(
            keywords[keywords.len() - 2..],
            ["account:max", "account:work"]
        );
    }

    #[test]
    fn the_agent_labels_are_listed_for_the_dropdown() {
        let keywords = label_keywords(&DispatcherConfig::default(), &[], &[]);
        let at = |keyword: &str| keywords.iter().position(|found| found == keyword);
        assert!(at("agent:claude").is_some());
        assert!(at("agent:codex").is_some());
        assert!(at("agent:codex") > at("profile:large"));
        assert!(at("agent:codex") < at("model:opus"));
    }

    #[test]
    fn the_efforts_come_first_then_the_levels_and_none_is_a_problem() {
        let config = DispatcherConfig::default();
        let keywords = label_keywords(&config, &[], &[]);
        let efforts: Vec<&str> = keywords
            .iter()
            .filter_map(|keyword| keyword.strip_prefix(EFFORT_LABEL))
            .collect();
        assert_eq!(
            efforts,
            ["low", "high", "xhigh", "max", "light", "medium", "strong"]
        );
        for keyword in keywords
            .iter()
            .filter(|word| word.starts_with(EFFORT_LABEL))
        {
            assert_eq!(
                label_problem(&config, std::slice::from_ref(keyword)),
                None,
                "{keyword}"
            );
        }
    }

    #[test]
    fn fable_is_offered_only_once_it_is_allowed() {
        let mut config = DispatcherConfig::default();
        let refused = label_keywords(&config, &[], &[]);
        assert!(
            !refused
                .iter()
                .any(|keyword| keyword.contains("fable") || keyword == "model:best")
        );
        config.allow_fable = true;
        let allowed = label_keywords(&config, &[], &[]);
        assert!(allowed.contains(&String::from("model:fable")));
        assert!(allowed.contains(&String::from("model:best")));
    }

    #[test]
    fn codex_models_are_listed_after_the_claude_aliases_and_once() {
        let config = DispatcherConfig::default();
        let codex = [String::from("gpt-6.2-sol"), String::from("opus")];
        let keywords = label_keywords(&config, &[], &codex);
        let at = |keyword: &str| keywords.iter().position(|found| found == keyword);
        assert!(at("model:gpt-6.2-sol") > at("model:opus[1m]"));
        assert!(at("model:gpt-6.2-sol") < at("effort:low"));
        assert_eq!(
            keywords.iter().filter(|word| *word == "model:opus").count(),
            1
        );
        assert!(!label_keywords(&config, &[], &[]).contains(&String::from("model:gpt-6.2-sol")));
    }

    #[test]
    fn a_label_set_twice_is_offered_once() {
        let mut config = DispatcherConfig::default();
        config.opt_out_label.clone_from(&config.opt_in_label);
        let keywords = label_keywords(&config, &[], &[]);
        let opt_in = config.opt_in_label.clone().unwrap();
        assert_eq!(
            keywords
                .iter()
                .filter(|keyword| **keyword == opt_in)
                .count(),
            1
        );
    }

    #[test]
    fn every_keyword_reads_back_as_what_it_names() {
        let config = DispatcherConfig::default();
        let codex = ["gpt-6.2-sol", "codex-mini", "o3"].map(String::from);
        for keyword in label_keywords(&config, &slugs(&["max"]), &codex) {
            let labels = vec![keyword.clone()];
            let agent = match keyword.strip_prefix(MODEL_LABEL) {
                Some(model) if codex.iter().any(|slug| slug == model) => AgentKind::Codex,
                _ => AgentKind::Claude,
            };
            let read = label_overrides(&config, &labels, agent);
            let named = keyword
                .strip_prefix(MODEL_LABEL)
                .is_none_or(|model| read.model.as_deref() == Some(model))
                && keyword.strip_prefix(EFFORT_LABEL).is_none_or(|effort| {
                    match effort.parse::<Level>() {
                        Ok(level) => label_level(&labels) == Some(level) && read.effort.is_none(),
                        Err(_) => read.effort.as_deref() == Some(effort),
                    }
                })
                && keyword
                    .strip_prefix(AGENT_LABEL_PREFIX)
                    .is_none_or(|name| label_agent(&labels).is_some_and(|a| a.as_str() == name))
                && keyword
                    .strip_prefix(PROFILE_LABEL_PREFIX)
                    .is_none_or(|name| config.profile(name).is_some())
                && keyword
                    .strip_prefix(ACCOUNT_LABEL_PREFIX)
                    .is_none_or(|slug| account_label(&labels) == Some(slug));
            assert!(named, "{keyword}");
        }
    }
}
