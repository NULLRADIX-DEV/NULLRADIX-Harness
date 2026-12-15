//! Whether the Codex CLI is installed and which version it is; probed rarely, kept in memory.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use nullradix_domain::{AccountKind, AgentKind, DispatcherConfig, Timestamp};
use parking_lot::Mutex;

use crate::accounts::AccountService;
use crate::dispatcher_config::DispatcherConfigService;
use crate::{AppError, Clock};

/// The oldest Codex version the runs are tested with; an older one only gets a note.
pub const MINIMUM_VERSION: (u32, u32, u32) = (0, 162, 0);
/// A probe result is used this long, unless the command changed.
pub const RECHECK_AFTER: Duration = Duration::from_mins(10);
/// Longest reason kept for a failed probe.
pub const REASON_MAX_CHARS: usize = 200;

/// What running `<command> --version` came to; the process side answers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeReply {
    /// What the command printed, capped.
    Output(String),
    /// The command does not exist.
    NotFound,
    /// It started and failed, or never answered.
    Failed(String),
}

#[async_trait]
pub trait CliProbe: Send + Sync {
    /// Runs `<command> --version` with a timeout and capped output, off the runtime.
    async fn version(&self, command: &str) -> ProbeReply;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodexCliState {
    /// No Codex account and no Codex profile exist, so nothing was probed.
    NotChecked,
    NotFound,
    Failed {
        reason: String,
    },
    Found {
        /// `major.minor.patch`.
        version: String,
        /// Older than [`MINIMUM_VERSION`].
        outdated: bool,
    },
}

impl CodexCliState {
    /// The text a ticket of a Codex run gets beside its readiness when the CLI is old.
    #[must_use]
    pub fn outdated_note(&self) -> Option<String> {
        match self {
            Self::Found {
                version,
                outdated: true,
            } => Some(format!(
                "Codex CLI {version} is older than {}; update it with `codex update`",
                version_text(MINIMUM_VERSION)
            )),
            _ => None,
        }
    }
}

fn version_text((major, minor, patch): (u32, u32, u32)) -> String {
    format!("{major}.{minor}.{patch}")
}

/// The first `x.y.z` in the output, as `codex-cli 0.162.1` or a bare `0.162.1` has it.
#[must_use]
pub fn parse_version(output: &str) -> Option<(u32, u32, u32)> {
    output.split_whitespace().find_map(|word| {
        let word = word.trim_start_matches('v');
        let core: &str = word
            .split(|c: char| !(c.is_ascii_digit() || c == '.'))
            .next()
            .unwrap_or_default();
        let mut parts = core.split('.').map(|part| part.parse::<u32>().ok());
        let found = (parts.next()??, parts.next()??, parts.next()??);
        parts.next().is_none().then_some(found)
    })
}

/// What the reply of a probe means.
#[must_use]
pub fn state_of(reply: &ProbeReply, command: &str) -> CodexCliState {
    match reply {
        ProbeReply::NotFound => CodexCliState::NotFound,
        ProbeReply::Failed(reason) => CodexCliState::Failed {
            reason: capped(reason),
        },
        ProbeReply::Output(text) => parse_version(text).map_or_else(
            || CodexCliState::Failed {
                reason: capped(&format!("no version in the output of {command} --version")),
            },
            |version| CodexCliState::Found {
                version: version_text(version),
                outdated: version < MINIMUM_VERSION,
            },
        ),
    }
}

fn capped(text: &str) -> String {
    let line: String = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(REASON_MAX_CHARS)
        .collect();
    if line.is_empty() {
        String::from("no reason given")
    } else {
        line
    }
}

/// Whether anything of the setup needs Codex: an account, a profile or the estimator.
#[must_use]
pub fn codex_in_use(
    kinds: impl IntoIterator<Item = AccountKind>,
    config: &DispatcherConfig,
) -> bool {
    kinds.into_iter().any(|kind| kind == AccountKind::Codex)
        || (config.estimator.enabled && config.estimator.agent == AgentKind::Codex)
        || config
            .profiles
            .iter()
            .any(|profile| profile.agent == AgentKind::Codex)
}

struct Cached {
    command: String,
    at: Timestamp,
    state: CodexCliState,
}

/// The probe with its cache; while one probe runs, other readers wait for it.
pub struct CachedProbe {
    probe: Arc<dyn CliProbe>,
    clock: Arc<dyn Clock>,
    cache: tokio::sync::Mutex<Option<Cached>>,
    last: Mutex<CodexCliState>,
}

impl CachedProbe {
    #[must_use]
    pub fn new(probe: Arc<dyn CliProbe>, clock: Arc<dyn Clock>) -> Self {
        Self {
            probe,
            clock,
            cache: tokio::sync::Mutex::new(None),
            last: Mutex::new(CodexCliState::NotChecked),
        }
    }

    /// The cached state of the command, probed again when old or for another command.
    pub async fn check(&self, command: &str) -> CodexCliState {
        let mut cache = self.cache.lock().await;
        let now = self.clock.now();
        if let Some(found) = cache.as_ref().filter(|found| {
            found.command == command
                && found
                    .at
                    .checked_add(RECHECK_AFTER)
                    .is_some_and(|until| until > now)
        }) {
            return found.state.clone();
        }
        let state = state_of(&self.probe.version(command).await, command);
        *cache = Some(Cached {
            command: command.to_owned(),
            at: now,
            state: state.clone(),
        });
        *self.last.lock() = state.clone();
        state
    }

    fn set(&self, state: CodexCliState) {
        *self.last.lock() = state;
    }

    fn last(&self) -> CodexCliState {
        self.last.lock().clone()
    }
}

pub struct CodexCli {
    config: Arc<DispatcherConfigService>,
    accounts: Arc<AccountService>,
    probe: CachedProbe,
}

impl std::fmt::Debug for CodexCli {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodexCli").finish_non_exhaustive()
    }
}

impl CodexCli {
    #[must_use]
    pub fn new(
        probe: Arc<dyn CliProbe>,
        config: Arc<DispatcherConfigService>,
        accounts: Arc<AccountService>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            config,
            accounts,
            probe: CachedProbe::new(probe, clock),
        }
    }

    /// What the last read found; memory only, so health can show it.
    #[must_use]
    pub fn last_known(&self) -> CodexCliState {
        self.probe.last()
    }

    /// The state for the configured command; reading never writes.
    pub async fn state(&self) -> Result<CodexCliState, AppError> {
        let config = self.config.get().await?.config;
        let kinds = self
            .accounts
            .list()
            .await?
            .into_iter()
            .map(|account| account.kind());
        if !codex_in_use(kinds, &config) {
            self.probe.set(CodexCliState::NotChecked);
            return Ok(CodexCliState::NotChecked);
        }
        Ok(self.probe.check(&config.codex.command).await)
    }
}

/// A probe that finds no command, for compositions that start no process.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoCli;

#[async_trait]
impl CliProbe for NoCli {
    async fn version(&self, _command: &str) -> ProbeReply {
        ProbeReply::NotFound
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};

    use super::*;

    struct Counting {
        calls: AtomicUsize,
        reply: Mutex<ProbeReply>,
    }

    #[async_trait]
    impl CliProbe for Counting {
        async fn version(&self, _command: &str) -> ProbeReply {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.reply.lock().clone()
        }
    }

    struct Manual(AtomicI64);

    impl Clock for Manual {
        fn now(&self) -> Timestamp {
            Timestamp::from_millis(self.0.load(Ordering::SeqCst))
        }
    }

    #[test]
    fn a_version_is_read_with_or_without_a_prefix() {
        assert_eq!(parse_version("codex-cli 0.162.1"), Some((0, 162, 1)));
        assert_eq!(parse_version("0.162.1\n"), Some((0, 162, 1)));
        assert_eq!(parse_version("codex 1.2.3-alpha.4 (abc)"), Some((1, 2, 3)));
        assert_eq!(parse_version("v0.9.10"), Some((0, 9, 10)));
    }

    #[test]
    fn output_without_a_version_is_not_one() {
        for text in [
            "",
            "garbage",
            "codex-cli",
            "1.2",
            "1.2.3.4",
            "a.b.c",
            "99999999999.1.1",
        ] {
            assert_eq!(parse_version(text), None, "{text}");
        }
    }

    #[test]
    fn a_version_below_the_minimum_is_outdated() {
        let reply = |text: &str| state_of(&ProbeReply::Output(text.to_owned()), "codex");
        assert_eq!(
            reply("codex-cli 0.162.0"),
            CodexCliState::Found {
                version: String::from("0.162.0"),
                outdated: false
            }
        );
        assert_eq!(
            reply("codex-cli 0.161.9"),
            CodexCliState::Found {
                version: String::from("0.161.9"),
                outdated: true
            }
        );
        assert_eq!(
            reply("codex-cli 1.0.0"),
            CodexCliState::Found {
                version: String::from("1.0.0"),
                outdated: false
            }
        );
        assert!(reply("codex-cli 0.150.0").outdated_note().is_some());
        assert_eq!(reply("codex-cli 0.162.0").outdated_note(), None);
    }

    #[test]
    fn other_replies_become_their_states() {
        assert_eq!(
            state_of(&ProbeReply::NotFound, "codex"),
            CodexCliState::NotFound
        );
        let long = format!("\n  {}\nmore", "x".repeat(500));
        let CodexCliState::Failed { reason } = state_of(&ProbeReply::Failed(long), "codex") else {
            panic!("not failed");
        };
        assert_eq!(reason.chars().count(), REASON_MAX_CHARS);
        let CodexCliState::Failed { reason } =
            state_of(&ProbeReply::Output(String::from("hello")), "codex")
        else {
            panic!("not failed");
        };
        assert!(reason.contains("no version"));
    }

    #[test]
    fn only_codex_accounts_or_profiles_need_the_cli() {
        let config = DispatcherConfig::default();
        assert!(!codex_in_use([AccountKind::Claude], &config));
        assert!(codex_in_use(
            [AccountKind::Claude, AccountKind::Codex],
            &config
        ));
        let mut with_profile = DispatcherConfig::default();
        if let Some(first) = with_profile.profiles.first_mut() {
            first.agent = AgentKind::Codex;
        }
        assert!(codex_in_use([], &with_profile));
        let mut with_estimator = DispatcherConfig::default();
        with_estimator.estimator.agent = AgentKind::Codex;
        with_estimator.estimator.enabled = false;
        assert!(!codex_in_use([], &with_estimator));
        with_estimator.estimator.enabled = true;
        assert!(codex_in_use([], &with_estimator));
    }

    #[tokio::test]
    async fn the_cache_lasts_ten_minutes_and_ends_with_a_new_command() {
        let probe = Arc::new(Counting {
            calls: AtomicUsize::new(0),
            reply: Mutex::new(ProbeReply::Output(String::from("codex-cli 0.162.1"))),
        });
        let clock = Arc::new(Manual(AtomicI64::new(1_000)));
        let cached = CachedProbe::new(probe.clone(), clock.clone());
        assert_eq!(cached.last(), CodexCliState::NotChecked);
        cached.check("codex").await;
        let found = cached.check("codex").await;
        assert_eq!(probe.calls.load(Ordering::SeqCst), 1);
        assert_eq!(cached.last(), found);
        cached.check("other").await;
        assert_eq!(probe.calls.load(Ordering::SeqCst), 2);
        clock.0.store(1_000 + 9 * 60_000, Ordering::SeqCst);
        cached.check("other").await;
        assert_eq!(probe.calls.load(Ordering::SeqCst), 2);
        clock.0.store(1_000 + 10 * 60_000 + 1, Ordering::SeqCst);
        *probe.reply.lock() = ProbeReply::NotFound;
        assert_eq!(cached.check("other").await, CodexCliState::NotFound);
        assert_eq!(probe.calls.load(Ordering::SeqCst), 3);
    }
}
