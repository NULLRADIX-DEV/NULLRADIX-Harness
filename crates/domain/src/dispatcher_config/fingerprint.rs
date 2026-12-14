use std::collections::BTreeMap;
use std::fmt::Write;

use sha2::{Digest, Sha256};

use super::config::DispatcherConfig;
use super::values::{CodexSettings, LevelProfiles, PromptKind, Thinking};
use crate::{AgentKind, Level};

/// Hex characters of a hash: short enough to show, long enough against collisions.
pub const FINGERPRINT_HASH_LEN: usize = 16;

/// Canonical JSON with sorted keys; the order of keys never changes a hash.
enum Json {
    Null,
    Bool(bool),
    Int(i64),
    Text(String),
    List(Vec<Json>),
    Map(BTreeMap<String, Json>),
}

fn text(value: &str) -> Json {
    Json::Text(value.to_owned())
}

fn optional(value: Option<&str>) -> Json {
    value.map_or(Json::Null, text)
}

fn texts(values: &[String]) -> Json {
    Json::List(values.iter().map(|value| text(value)).collect())
}

fn map<'a>(entries: impl IntoIterator<Item = (&'a str, Json)>) -> Json {
    Json::Map(
        entries
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

impl Json {
    fn render(&self, out: &mut String) {
        match self {
            Self::Null => out.push_str("null"),
            Self::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
            Self::Int(value) => out.push_str(&value.to_string()),
            Self::Text(value) => quote(value, out),
            Self::List(items) => {
                out.push('[');
                for (at, item) in items.iter().enumerate() {
                    if at > 0 {
                        out.push(',');
                    }
                    item.render(out);
                }
                out.push(']');
            }
            Self::Map(entries) => {
                out.push('{');
                for (at, (key, value)) in entries.iter().enumerate() {
                    if at > 0 {
                        out.push(',');
                    }
                    quote(key, out);
                    out.push(':');
                    value.render(out);
                }
                out.push('}');
            }
        }
    }
}

fn quote(value: &str, out: &mut String) {
    out.push('"');
    for letter in value.chars() {
        match letter {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            control if u32::from(control) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(control));
            }
            other => out.push(other),
        }
    }
    out.push('"');
}

/// What a run is told by its configuration, and the short hash naming that version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fingerprint {
    pub hash: String,
    pub content: String,
}

fn with_accounts(mut entry: Json, accounts: &[String]) -> Json {
    if let (Json::Map(fields), false) = (&mut entry, accounts.is_empty()) {
        fields.insert(String::from("accounts"), texts(accounts));
    }
    entry
}

fn profiles_json(config: &DispatcherConfig) -> Json {
    let entries = config.profiles.iter().map(|profile| {
        let mut entry = map([
            ("model", optional(profile.model.as_deref())),
            ("effort", optional(profile.effort.as_deref())),
            ("maxTurns", Json::Int(profile.max_turns)),
            ("timeoutMinutes", Json::Int(profile.timeout_minutes)),
        ]);
        // Claude and no fallback keep the hash profiles had before agents existed
        if let Json::Map(fields) = &mut entry {
            if profile.agent != AgentKind::Claude {
                fields.insert(String::from("agent"), text(profile.agent.as_str()));
            }
            if let Some(fallback) = &profile.fallback {
                fields.insert(String::from("fallback"), text(fallback));
            }
        }
        (
            profile.name.clone(),
            with_thinking(with_accounts(entry, &profile.accounts), profile.thinking),
        )
    });
    Json::Map(entries.collect())
}

/// Only thinking turned off is named, so profiles without it keep the hash they had.
fn with_thinking(mut entry: Json, thinking: Thinking) -> Json {
    if let (Json::Map(fields), Thinking::Off) = (&mut entry, thinking) {
        fields.insert(String::from("thinking"), text(thinking.as_str()));
    }
    entry
}

fn levels_json(config: &DispatcherConfig) -> Json {
    map(Level::ALL.map(|level| (level.as_str(), optional(config.levels.get(level)))))
}

fn rules_json(config: &DispatcherConfig) -> Json {
    let rules = config.rules.iter().map(|rule| {
        let when = &rule.when;
        let mut conditions = BTreeMap::new();
        if let Some(labels) = &when.labels {
            conditions.insert(String::from("labels"), texts(labels));
        }
        if let Some(priorities) = &when.priorities {
            conditions.insert(String::from("priority"), texts(priorities));
        }
        if let Some(files) = when.files_min {
            conditions.insert(String::from("filesMin"), Json::Int(files));
        }
        if let Some(chars) = when.plan_min_chars {
            conditions.insert(String::from("planMinChars"), Json::Int(chars));
        }
        let entry = map([
            ("profile", text(&rule.profile)),
            ("when", Json::Map(conditions)),
        ]);
        with_accounts(entry, &rule.accounts)
    });
    Json::List(rules.collect())
}

fn claude_json(config: &DispatcherConfig) -> Json {
    let claude = &config.claude;
    map([
        ("model", optional(claude.model.as_deref())),
        ("effort", optional(claude.effort.as_deref())),
        ("maxTurns", Json::Int(claude.max_turns)),
        ("timeoutMinutes", Json::Int(claude.timeout_minutes)),
        (
            "permissionMode",
            optional(claude.permission_mode.as_deref()),
        ),
        ("allowedTools", texts(&claude.allowed_tools)),
        ("extraArgs", texts(&claude.extra_args)),
    ])
}

/// The Codex values a run feels; the command stays out like the Claude command.
fn codex_json(config: &DispatcherConfig) -> Json {
    let codex = &config.codex;
    map([
        ("model", optional(codex.model.as_deref())),
        ("effort", optional(codex.effort.as_deref())),
        ("extraArgs", texts(&codex.extra_args)),
    ])
}

fn checks_json(config: &DispatcherConfig) -> Json {
    Json::List(
        config
            .checks
            .iter()
            .map(|step| {
                map([
                    ("cwd", text(&step.cwd)),
                    ("run", text(&step.run)),
                    ("required", Json::Bool(step.required)),
                    ("timeoutMinutes", Json::Int(step.timeout_minutes)),
                ])
            })
            .collect(),
    )
}

impl DispatcherConfig {
    /// The values changing what a run does; window, wip and labels leave the hash alone.
    #[must_use]
    pub fn fingerprint(&self) -> Fingerprint {
        let prompts = [
            PromptKind::Work,
            PromptKind::Plan,
            PromptKind::Research,
            PromptKind::Merge,
        ]
        .into_iter()
        .map(|kind| (kind.as_str().to_owned(), optional(self.prompts.get(kind))));
        let setup = self
            .worktree_setup
            .iter()
            .map(|step| map([("cwd", text(&step.cwd)), ("run", text(&step.run))]));
        let mut parts = vec![
            ("profiles", profiles_json(self)),
            ("defaultProfile", text(&self.default_profile)),
            ("rules", rules_json(self)),
            ("escalate", Json::Bool(self.escalate)),
            ("ladder", texts(&self.ladder)),
            ("maxAttempts", Json::Int(self.max_attempts)),
            ("allowFable", Json::Bool(self.allow_fable)),
            ("promptExtra", text(&self.prompt_extra)),
            ("prompts", Json::Map(prompts.collect())),
            ("mergeStrategy", text(self.merge_strategy.as_str())),
            ("reviewBeforeMerge", Json::Bool(self.review_before_merge)),
            ("joinWorktrees", text(self.join_worktrees.as_str())),
            ("worktreeSetup", Json::List(setup.collect())),
            (
                "worktreeSetupTimeoutMinutes",
                Json::Int(self.worktree_setup_timeout_minutes),
            ),
            ("claude", claude_json(self)),
            (
                "research",
                map([("profile", optional(self.research.profile.as_deref()))]),
            ),
            (
                "planning",
                map([("profile", optional(self.planning.profile.as_deref()))]),
            ),
        ];
        // configurations without checks keep the hash they had before checks existed
        if !self.checks.is_empty() {
            parts.push(("checks", checks_json(self)));
        }
        // so do configurations whose levels name the default profiles that exist
        let names = self.profiles.iter().map(|profile| profile.name.as_str());
        if self.levels != LevelProfiles::for_profiles(names) {
            parts.push(("levels", levels_json(self)));
        }
        // the same holds for configurations that keep the Codex defaults
        let codex_default = CodexSettings::default();
        if self.codex.model != codex_default.model
            || self.codex.effort != codex_default.effort
            || self.codex.extra_args != codex_default.extra_args
        {
            parts.push(("codex", codex_json(self)));
        }
        let whole = map(parts);
        let mut content = String::new();
        whole.render(&mut content);
        let mut hash = String::with_capacity(64);
        for byte in Sha256::digest(content.as_bytes()) {
            let _ = write!(hash, "{byte:02x}");
        }
        hash.truncate(FINGERPRINT_HASH_LEN);
        Fingerprint { hash, content }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CheckStep, JoinWorktrees, MergeStrategy, WorktreeSetupStep};

    type Change = Box<dyn Fn(&mut DispatcherConfig)>;

    fn hash(change: impl FnOnce(&mut DispatcherConfig)) -> String {
        let mut config = DispatcherConfig::default();
        change(&mut config);
        config.fingerprint().hash
    }

    #[test]
    fn the_hash_is_sixteen_lowercase_hex_characters_and_stable() {
        let first = DispatcherConfig::default().fingerprint();
        assert_eq!(first.hash.len(), FINGERPRINT_HASH_LEN);
        assert!(
            first
                .hash
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        assert_eq!(first, DispatcherConfig::default().fingerprint());
        assert!(
            first
                .content
                .starts_with("{\"allowFable\":false,\"claude\":{")
        );
    }

    #[test]
    fn what_a_run_feels_changes_the_hash() {
        let base = hash(|_| {});
        let own = |config: &mut DispatcherConfig| config.prompts.work = Some(String::from("own"));
        let changes: Vec<Change> = vec![
            Box::new(|config| config.profiles[0].max_turns = 41),
            Box::new(|config| config.profiles[0].accounts = vec![String::from("max")]),
            Box::new(|config| config.default_profile = String::from("large")),
            Box::new(|config| config.rules[0].profile = String::from("large")),
            Box::new(|config| config.rules[0].accounts = vec![String::from("max")]),
            Box::new(|config| config.escalate = false),
            Box::new(|config| config.ladder.reverse()),
            Box::new(|config| config.max_attempts = 3),
            Box::new(|config| config.allow_fable = true),
            Box::new(|config| config.prompt_extra = String::from("be brief")),
            Box::new(own),
            Box::new(|config| config.merge_strategy = MergeStrategy::Squash),
            Box::new(|config| config.review_before_merge = false),
            Box::new(|config| config.join_worktrees = JoinWorktrees::SameSpec),
            Box::new(|config| config.worktree_setup_timeout_minutes = 5),
            Box::new(|config| config.claude.model = None),
            Box::new(|config| config.claude.allowed_tools.truncate(3)),
            Box::new(|config| config.claude.extra_args = vec![String::from("--x")]),
            Box::new(|config| config.research.profile = Some(String::from("large"))),
            Box::new(|config| config.planning.profile = Some(String::from("large"))),
            Box::new(|config| config.profiles[0].thinking = Thinking::Off),
            Box::new(|config| config.levels.light = Some(String::from("large"))),
            Box::new(|config| config.profiles[0].agent = AgentKind::Codex),
            Box::new(|config| config.profiles[0].fallback = Some(String::from("large"))),
            Box::new(|config| config.codex.model = Some(String::from("gpt-6.2-sol"))),
            Box::new(|config| config.codex.effort = Some(String::from("high"))),
            Box::new(|config| config.codex.extra_args = vec![String::from("--x")]),
            Box::new(|config| {
                config.checks = vec![CheckStep {
                    cwd: String::from("."),
                    run: String::from("cargo test"),
                    required: true,
                    timeout_minutes: 10,
                }];
            }),
            Box::new(|config| {
                config.worktree_setup = vec![WorktreeSetupStep {
                    cwd: String::from("."),
                    run: String::from("npm ci"),
                }];
            }),
        ];
        for (at, change) in changes.iter().enumerate() {
            assert_ne!(hash(change), base, "change {at}");
        }
    }

    #[test]
    fn what_a_run_does_not_feel_leaves_the_hash_alone() {
        let base = hash(|_| {});
        let changes: Vec<Change> = vec![
            Box::new(|config| config.enabled = true),
            Box::new(|config| config.wip = 4),
            Box::new(|config| config.opt_in_label = None),
            Box::new(|config| config.agent_prefix = String::from("bot-")),
            Box::new(|config| config.stale_minutes = 999),
            Box::new(|config| config.account_limit_percent = 70),
            Box::new(|config| config.claude.command = String::from("/usr/bin/claude")),
            Box::new(|config| config.claude.use_subscription = false),
            Box::new(|config| config.codex.command = String::from("/usr/bin/codex")),
            Box::new(|config| config.research.auto = true),
            Box::new(|config| config.autopilot.enabled = true),
            Box::new(|config| config.estimator.model = Some(String::from("sonnet"))),
            Box::new(|config| config.estimator.buffer_percent = 200),
        ];
        for (at, change) in changes.iter().enumerate() {
            assert_eq!(hash(change), base, "change {at}");
        }
    }

    #[test]
    fn thinking_off_and_other_levels_change_the_hash_and_the_defaults_do_not() {
        let base = hash(|_| {});
        let off = hash(|config| config.profiles[0].thinking = Thinking::Off);
        assert_ne!(off, base);
        let other = hash(|config| config.levels.light = Some(String::from("large")));
        assert_ne!(other, base);
        let unset = hash(|config| config.levels.strong = None);
        assert_ne!(unset, base);
        assert_ne!(unset, other);
        let default = DispatcherConfig::default().fingerprint();
        assert!(!default.content.contains("thinking"));
        assert!(!default.content.contains("levels"));
        // profiles renamed away from the defaults leave no levels and keep their old hash
        let renamed = |levels: LevelProfiles| {
            let mut config = DispatcherConfig::default();
            for profile in &mut config.profiles {
                profile.name = format!("{}-x", profile.name);
            }
            config.levels = levels;
            config.fingerprint()
        };
        let cleared = renamed(LevelProfiles::for_profiles([]));
        assert!(!cleared.content.contains("levels"));
        assert!(renamed(LevelProfiles::default()).content.contains("levels"));
    }

    #[test]
    fn whether_a_check_is_required_and_its_limit_change_the_hash() {
        let with = |required: bool, timeout_minutes: i64| {
            hash(|config| {
                config.checks = vec![CheckStep {
                    cwd: String::from("."),
                    run: String::from("cargo test"),
                    required,
                    timeout_minutes,
                }];
            })
        };
        assert_ne!(with(true, 10), with(false, 10));
        assert_ne!(with(true, 10), with(true, 11));
        assert!(
            !DispatcherConfig::default()
                .fingerprint()
                .content
                .contains("checks")
        );
    }

    #[test]
    fn only_the_agent_or_only_the_fallback_of_one_profile_changes_the_hash() {
        let plain = hash(|_| {});
        let codex = hash(|config| config.profiles[0].agent = AgentKind::Codex);
        let fallback = hash(|config| config.profiles[0].fallback = Some(String::from("large")));
        let other = hash(|config| config.profiles[0].fallback = Some(String::from("medium")));
        let all = [plain, codex, fallback, other];
        for (at, first) in all.iter().enumerate() {
            for second in &all[at + 1..] {
                assert_ne!(first, second);
            }
        }
    }

    #[test]
    fn old_style_configurations_keep_their_content() {
        let content = DispatcherConfig::default().fingerprint().content;
        for word in ["agent", "fallback", "codex"] {
            assert!(!content.contains(word), "{word}");
        }
    }

    #[test]
    fn every_prompt_kind_is_rendered_and_null_when_unset() {
        let content = DispatcherConfig::default().fingerprint().content;
        assert!(
            content.contains(r#""prompts":{"merge":null,"plan":null,"research":null,"work":null}"#)
        );
    }

    #[test]
    fn row_ids_do_not_change_the_hash() {
        assert_eq!(
            hash(|config| config.profiles[0].id = Some(uuid::Uuid::from_u128(1))),
            hash(|_| {})
        );
    }

    #[test]
    fn the_order_of_profiles_does_not_change_the_hash() {
        assert_eq!(hash(|config| config.profiles.reverse()), hash(|_| {}));
    }

    #[test]
    fn text_is_escaped_like_json() {
        let mut out = String::new();
        quote("a\"b\\c\n\u{1}\u{e9}", &mut out);
        assert_eq!(out, "\"a\\\"b\\\\c\\n\\u0001\u{e9}\"");
    }
}
