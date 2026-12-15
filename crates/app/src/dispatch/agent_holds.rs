//! Agents whose program is missing: runs of them wait for a while, in memory only.

use std::collections::HashMap;

use nullradix_domain::{AgentKind, DispatcherConfig, Timestamp};
use parking_lot::Mutex;

struct Hold {
    until: Timestamp,
    /// The command that was missing; a changed command ends the hold.
    command: String,
    text: String,
}

#[derive(Default)]
pub struct AgentHolds {
    held: Mutex<HashMap<AgentKind, Hold>>,
}

impl std::fmt::Debug for AgentHolds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentHolds").finish_non_exhaustive()
    }
}

/// The command a run of the agent starts.
#[must_use]
pub fn agent_command(config: &DispatcherConfig, agent: AgentKind) -> &str {
    match agent {
        AgentKind::Claude => &config.claude.command,
        AgentKind::Codex => &config.codex.command,
    }
}

impl AgentHolds {
    /// Keeps runs of the agent back until `until`; the text is the reason shown.
    pub fn hold(&self, agent: AgentKind, until: Timestamp, command: &str, text: String) {
        self.held.lock().insert(
            agent,
            Hold {
                until,
                command: command.to_owned(),
                text,
            },
        );
    }

    /// Why the agent cannot start now: its hold lasts and its command is still the same.
    #[must_use]
    pub fn active(&self, agent: AgentKind, now: Timestamp, command: &str) -> Option<String> {
        let mut all = self.held.lock();
        all.retain(|_, hold| hold.until > now);
        let found = all.get(&agent)?;
        if found.command == command {
            return Some(found.text.clone());
        }
        all.remove(&agent);
        None
    }

    /// Ends every hold, as a person resuming the dispatcher does.
    pub fn clear(&self) {
        self.held.lock().clear();
    }
}
