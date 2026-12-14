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

    /// The effort level as the CLI of this agent names it.
    #[must_use]
    pub fn effort(self, level: &str) -> &str {
        match (self, level) {
            (Self::Codex, "max") => "xhigh",
            _ => level,
        }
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

    #[test]
    fn codex_has_no_max_effort_and_runs_it_as_xhigh() {
        assert_eq!(AgentKind::Codex.effort("max"), "xhigh");
        assert_eq!(AgentKind::Claude.effort("max"), "max");
        for level in ["low", "medium", "high", "xhigh"] {
            assert_eq!(AgentKind::Codex.effort(level), level);
            assert_eq!(AgentKind::Claude.effort(level), level);
        }
    }
}
