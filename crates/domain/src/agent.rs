use strum::{Display, EnumIter, EnumString, IntoStaticStr};

use crate::AccountKind;

/// The coding agent CLI that runs a ticket.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Display, EnumIter, EnumString, IntoStaticStr,
)]
#[strum(serialize_all = "kebab-case")]
pub enum AgentKind {
    #[default]
    Claude,
    Codex,
}

impl AgentKind {
    pub const ALL: [Self; 2] = [Self::Claude, Self::Codex];

    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }

    /// Name for people, such as in the editor.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Codex => "Codex",
        }
    }

    /// The kind of account this agent logs in with.
    #[must_use]
    pub const fn account_kind(self) -> AccountKind {
        match self {
            Self::Claude => AccountKind::Claude,
            Self::Codex => AccountKind::Codex,
        }
    }

    /// The effort level as the CLI of this agent names it; `model` is the Codex model of the run.
    #[must_use]
    pub fn effort<'a>(self, level: &'a str, model: Option<&CodexModel>) -> &'a str {
        match (self, level) {
            (Self::Codex, "max") if !model.is_some_and(|model| model.lists("max")) => "xhigh",
            _ => level,
        }
    }
}

/// A model Codex offers an account, read from its own model list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexModel {
    pub slug: String,
    pub name: String,
    /// The effort levels the model takes, as Codex names them.
    pub efforts: Vec<String>,
    pub default_effort: Option<String>,
    /// Codex offers it for picking; a hidden model still runs when named.
    pub listed: bool,
}

impl CodexModel {
    #[must_use]
    pub fn lists(&self, effort: &str) -> bool {
        self.efforts.iter().any(|listed| listed == effort)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn names_are_kebab_case_both_ways() {
        for (agent, name) in [(AgentKind::Claude, "claude"), (AgentKind::Codex, "codex")] {
            assert_eq!(agent.as_str(), name);
            assert_eq!(agent.to_string(), name);
            assert_eq!(AgentKind::from_str(name), Ok(agent));
        }
        assert!(AgentKind::from_str("opencode").is_err());
        assert!(AgentKind::from_str("Claude").is_err());
        assert_eq!(AgentKind::default(), AgentKind::Claude);
    }

    #[test]
    fn each_agent_logs_in_with_its_own_kind_of_account() {
        assert_eq!(AgentKind::Claude.account_kind(), AccountKind::Claude);
        assert_eq!(AgentKind::Codex.account_kind(), AccountKind::Codex);
    }

    fn model(slug: &str, efforts: &[&str]) -> CodexModel {
        CodexModel {
            slug: slug.to_owned(),
            name: slug.to_owned(),
            efforts: efforts.iter().map(|effort| (*effort).to_owned()).collect(),
            default_effort: None,
            listed: true,
        }
    }

    #[test]
    fn codex_runs_max_as_max_only_for_a_model_that_lists_it() {
        let with_max = model("gpt-6.2-sol", &["low", "high", "xhigh", "max"]);
        let without = model("gpt-6.1", &["low", "high", "xhigh"]);
        assert_eq!(AgentKind::Codex.effort("max", Some(&with_max)), "max");
        assert_eq!(AgentKind::Codex.effort("max", Some(&without)), "xhigh");
        assert_eq!(AgentKind::Codex.effort("max", None), "xhigh");
        assert_eq!(AgentKind::Claude.effort("max", None), "max");
        for level in ["low", "medium", "high", "xhigh"] {
            assert_eq!(AgentKind::Codex.effort(level, None), level);
            assert_eq!(AgentKind::Claude.effort(level, None), level);
        }
    }
}
