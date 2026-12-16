use crate::{AccountKind, ActorKind, AgentKind};

use super::normalize::ConfigFieldError;
use super::values::{
    AccountStrategy, AutopilotSettings, CheckStep, ClaudeSettings, CodexSettings,
    DEFAULT_ALLOWED_TOOLS, EstimatorSettings, JoinWorktrees, LevelProfiles, MergeStrategy,
    PlanningSettings, Profile, PromptTemplates, ResearchSettings, Rule, RuleCondition, Thinking,
    TimeWindow, WorktreeSetupStep,
};

/// What a check runs and whether it gates the ticket; an agent must not relax its own gate.
fn commands(checks: &[CheckStep]) -> Vec<(&str, &str, bool)> {
    checks
        .iter()
        .map(|step| (step.cwd.as_str(), step.run.as_str(), step.required))
        .collect()
}

/// Name of the profile used when a configuration lists none.
pub const FALLBACK_PROFILE: &str = "medium";

/// The resolved configuration of the dispatcher; `normalized` turns a draft into one.
#[allow(
    clippy::struct_excessive_bools,
    reason = "one switch per stored setting"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DispatcherConfig {
    /// Off means nothing new starts; running runs are still evaluated.
    pub enabled: bool,
    pub wip: i64,
    pub window: Option<TimeWindow>,
    pub opt_in_label: Option<String>,
    pub opt_out_label: Option<String>,
    pub agent_prefix: String,
    pub stale_minutes: i64,
    pub max_attempts: i64,
    pub pause_minutes_on_limit: i64,
    pub prompt_extra: String,
    pub prompts: PromptTemplates,
    pub merge_strategy: MergeStrategy,
    pub review_before_merge: bool,
    pub join_worktrees: JoinWorktrees,
    pub worktree_setup: Vec<WorktreeSetupStep>,
    pub worktree_setup_timeout_minutes: i64,
    /// Run in order after a work run finished its ticket, before the review or the merge.
    pub checks: Vec<CheckStep>,
    pub claude: ClaudeSettings,
    pub codex: CodexSettings,
    /// In escalation order, cheapest first.
    pub profiles: Vec<Profile>,
    pub default_profile: String,
    pub rules: Vec<Rule>,
    pub escalate: bool,
    /// Profile names from cheap to expensive.
    pub ladder: Vec<String>,
    pub allow_fable: bool,
    pub research: ResearchSettings,
    pub planning: PlanningSettings,
    pub estimator: EstimatorSettings,
    pub levels: LevelProfiles,
    pub autopilot: AutopilotSettings,
    pub account_strategy: AccountStrategy,
    pub account_limit_percent: i64,
    pub account_reserve_five_hour: i64,
    pub account_reserve_week: i64,
    pub account_reset_grace_minutes: i64,
}

fn profile(name: &str, model: &str, effort: &str, turns: i64, minutes: i64) -> Profile {
    Profile {
        id: None,
        name: name.to_owned(),
        agent: AgentKind::Claude,
        model: Some(model.to_owned()),
        effort: Some(effort.to_owned()),
        max_turns: turns,
        timeout_minutes: minutes,
        accounts: Vec::new(),
        fallback: None,
        thinking: Thinking::Default,
    }
}

fn rule(when: RuleCondition, profile: &str) -> Rule {
    Rule {
        id: None,
        when,
        profile: profile.to_owned(),
        accounts: Vec::new(),
    }
}

fn labels(names: &[&str]) -> RuleCondition {
    RuleCondition {
        labels: Some(names.iter().map(|name| (*name).to_owned()).collect()),
        ..RuleCondition::default()
    }
}

impl Default for ClaudeSettings {
    fn default() -> Self {
        Self {
            command: String::from("claude"),
            model: Some(String::from("sonnet")),
            effort: None,
            max_turns: 80,
            timeout_minutes: 60,
            permission_mode: Some(String::from("acceptEdits")),
            allowed_tools: DEFAULT_ALLOWED_TOOLS.map(String::from).to_vec(),
            use_subscription: true,
            extra_args: Vec::new(),
            git_bash_path: None,
        }
    }
}

impl Default for EstimatorSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            agent: AgentKind::Claude,
            model: Some(String::from("haiku")),
            effort: None,
            timeout_minutes: 3,
            wip: 2,
            buffer_percent: 150,
            similar_min: 5,
        }
    }
}

impl Default for LevelProfiles {
    fn default() -> Self {
        let name = |name: &str| Some(name.to_owned());
        Self {
            light: name("small"),
            medium: name("medium"),
            strong: name("large"),
        }
    }
}

impl Default for CodexSettings {
    fn default() -> Self {
        Self {
            command: String::from("codex"),
            model: Some(String::from("default")),
            effort: None,
            extra_args: Vec::new(),
        }
    }
}

/// What a fresh installation starts with: the dispatcher off, three profiles and four rules.
impl Default for DispatcherConfig {
    fn default() -> Self {
        let profiles = vec![
            profile("small", "sonnet", "high", 40, 45),
            profile("medium", "opus", "high", 80, 90),
            profile("large", "opus", "max", 150, 120),
        ];
        let ladder = profiles.iter().map(|found| found.name.clone()).collect();
        let urgent = RuleCondition {
            priorities: Some(vec![String::from("urgent")]),
            ..RuleCondition::default()
        };
        let many_files = RuleCondition {
            files_min: Some(6),
            ..RuleCondition::default()
        };
        Self {
            enabled: false,
            wip: 1,
            window: None,
            opt_in_label: Some(String::from("auto")),
            opt_out_label: Some(String::from("manual")),
            agent_prefix: String::from("worker-"),
            stale_minutes: 150,
            max_attempts: 2,
            pause_minutes_on_limit: 60,
            prompt_extra: String::new(),
            prompts: PromptTemplates::default(),
            merge_strategy: MergeStrategy::Merge,
            review_before_merge: true,
            join_worktrees: JoinWorktrees::None,
            worktree_setup: Vec::new(),
            worktree_setup_timeout_minutes: 15,
            checks: Vec::new(),
            claude: ClaudeSettings::default(),
            codex: CodexSettings::default(),
            profiles,
            default_profile: String::from(FALLBACK_PROFILE),
            rules: vec![
                rule(labels(&["docs", "typo", "small"]), "small"),
                rule(labels(&["architecture", "refactoring"]), "large"),
                rule(urgent, "large"),
                rule(many_files, "large"),
            ],
            escalate: true,
            ladder,
            allow_fable: false,
            research: ResearchSettings {
                auto: false,
                wip: 1,
                max_per_day: 10,
                profile: None,
            },
            planning: PlanningSettings {
                auto: false,
                wip: 1,
                acceptance: true,
                profile: None,
            },
            estimator: EstimatorSettings::default(),
            levels: LevelProfiles::default(),
            autopilot: AutopilotSettings {
                enabled: false,
                except_label: Some(String::from("interactive")),
                max_merge_sessions: 3,
            },
            account_strategy: AccountStrategy::MostFree,
            account_limit_percent: 90,
            account_reserve_five_hour: 10,
            account_reserve_week: 2,
            account_reset_grace_minutes: 30,
        }
    }
}

impl DispatcherConfig {
    /// Every account slug the profiles and rules name, with the field it stands in.
    #[must_use]
    pub fn account_references(&self) -> Vec<(String, &str)> {
        let profiles = self.profiles.iter().enumerate().flat_map(|(at, found)| {
            found.accounts.iter().enumerate().map(move |(index, slug)| {
                (format!("profiles[{at}].accounts[{index}]"), slug.as_str())
            })
        });
        let rules =
            self.rules.iter().enumerate().flat_map(|(at, found)| {
                found.accounts.iter().enumerate().map(move |(index, slug)| {
                    (format!("rules[{at}].accounts[{index}]"), slug.as_str())
                })
            });
        profiles.chain(rules).collect()
    }

    /// Accounts of a kind their profile cannot run with; unknown accounts are not judged here.
    #[must_use]
    pub fn account_kind_problems(
        &self,
        kind_of: impl Fn(&str) -> Option<AccountKind>,
    ) -> Vec<ConfigFieldError> {
        let kind_of = &kind_of;
        let profiles = self.profiles.iter().enumerate().map(|(at, found)| {
            (
                found.agent,
                format!("profiles[{at}].accounts"),
                &found.accounts,
            )
        });
        let rules = self.rules.iter().enumerate().filter_map(|(at, found)| {
            let agent = self.profile(&found.profile)?.agent;
            Some((agent, format!("rules[{at}].accounts"), &found.accounts))
        });
        profiles
            .chain(rules)
            .flat_map(|(agent, field, slugs)| {
                slugs.iter().enumerate().filter_map(move |(index, slug)| {
                    let kind = kind_of(slug).filter(|kind| *kind != agent.account_kind())?;
                    Some(ConfigFieldError {
                        field: format!("{field}[{index}]"),
                        message: format!(
                            "\"{slug}\" is a {} account, {agent} runs need a {} account",
                            kind.as_str(),
                            agent.account_kind().as_str()
                        ),
                    })
                })
            })
            .collect()
    }

    /// The profile a run of `name` falls back to when all its accounts are out; one hop only.
    #[must_use]
    pub fn fallback_profile(&self, name: &str) -> Option<&Profile> {
        let target = self.profile(name)?.fallback.as_deref()?;
        self.profile(target).filter(|found| found.name != name)
    }

    /// Command fields with a different value, named as the API names them.
    #[must_use]
    pub fn command_fields_changed(&self, other: &Self) -> Vec<&'static str> {
        let (own, theirs) = (&self.claude, &other.claude);
        [
            ("claude.command", own.command != theirs.command),
            ("claude.extraArgs", own.extra_args != theirs.extra_args),
            (
                "claude.permissionMode",
                own.permission_mode != theirs.permission_mode,
            ),
            (
                "claude.allowedTools",
                own.allowed_tools != theirs.allowed_tools,
            ),
            (
                "claude.gitBashPath",
                own.git_bash_path != theirs.git_bash_path,
            ),
            ("codex.command", self.codex.command != other.codex.command),
            (
                "codex.extraArgs",
                self.codex.extra_args != other.codex.extra_args,
            ),
            ("worktreeSetup", self.worktree_setup != other.worktree_setup),
            ("checks", commands(&self.checks) != commands(&other.checks)),
        ]
        .into_iter()
        .filter_map(|(field, changed)| changed.then_some(field))
        .collect()
    }

    /// The configuration without the row ids, to compare drafts with what is stored.
    #[must_use]
    pub fn without_ids(mut self) -> Self {
        self.profiles
            .iter_mut()
            .for_each(|profile| profile.id = None);
        self.rules.iter_mut().for_each(|rule| rule.id = None);
        self
    }

    #[must_use]
    pub fn profile(&self, name: &str) -> Option<&Profile> {
        self.profiles.iter().find(|found| found.name == name)
    }
}

fn has_label(labels: &[String], wanted: &str) -> bool {
    labels.iter().any(|label| label == wanted)
}

/// The opt-out label the ticket carries, if the configuration names one.
pub(crate) fn opted_out<'a>(config: &'a DispatcherConfig, labels: &[String]) -> Option<&'a str> {
    config
        .opt_out_label
        .as_deref()
        .filter(|label| has_label(labels, label))
}

/// The opt-in label the ticket lacks, if the configuration names one.
pub(crate) fn opt_in_missing<'a>(
    config: &'a DispatcherConfig,
    labels: &[String],
) -> Option<&'a str> {
    config
        .opt_in_label
        .as_deref()
        .filter(|label| !has_label(labels, label))
}

/// Whether the ticket is Auto: opted in, and not opted out.
#[must_use]
pub fn is_auto(config: &DispatcherConfig, labels: &[String]) -> bool {
    opted_out(config, labels).is_none() && opt_in_missing(config, labels).is_none()
}

/// Prefix of the agent planning a ticket.
pub const PLAN_AGENT_PREFIX: &str = "planner-";
/// Prefix of the agent researching a question.
pub const RESEARCH_AGENT_PREFIX: &str = "research-";

impl DispatcherConfig {
    /// Name of the agent of a work or merge run on a ticket.
    #[must_use]
    pub fn work_agent(&self, ticket_key: &str) -> String {
        format!("{}{ticket_key}", self.agent_prefix)
    }

    /// Name of the agent holding a ticket while its team works.
    #[must_use]
    pub fn team_agent(&self, ticket_key: &str) -> String {
        format!("{}{ticket_key}-team", self.agent_prefix)
    }

    /// Whether an agent of the dispatcher asked: not a person, and named as a work or plan agent.
    #[must_use]
    pub fn asked_by_dispatch_agent(&self, kind: ActorKind, name: &str) -> bool {
        if kind == ActorKind::Human {
            return false;
        }
        let work = !self.agent_prefix.is_empty() && name.starts_with(&self.agent_prefix);
        work || name.starts_with(PLAN_AGENT_PREFIX)
    }

    /// Whether autopilot applies to a ticket with these labels.
    #[must_use]
    pub fn autopilot_applies(&self, labels: &[String]) -> bool {
        if !self.autopilot.enabled {
            return false;
        }
        match self.autopilot.except_label.as_deref().map(str::trim) {
            Some(except) if !except.is_empty() => {
                !labels.iter().any(|label| crate::same_label(label, except))
            }
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn autopilot_follows_the_switch_and_the_except_label() {
        let mut config = DispatcherConfig::default();
        assert!(!config.autopilot_applies(&[]));
        config.autopilot.enabled = true;
        assert!(config.autopilot_applies(&labels(&["docs"])));
        assert!(!config.autopilot_applies(&labels(&["docs", " Interactive "])));
        config.autopilot.except_label = None;
        assert!(config.autopilot_applies(&labels(&["interactive"])));
    }

    #[test]
    fn a_ticket_is_auto_with_the_opt_in_label_and_without_the_opt_out_label() {
        let config = DispatcherConfig::default();
        assert!(is_auto(&config, &labels(&["auto"])));
        assert!(is_auto(&config, &labels(&["docs", "auto"])));
        assert!(!is_auto(&config, &labels(&["auto", "manual"])));
        assert!(!is_auto(&config, &labels(&["manual"])));
        assert!(!is_auto(&config, &labels(&[])));
        let open = DispatcherConfig {
            opt_in_label: None,
            ..config
        };
        assert!(is_auto(&open, &labels(&[])));
        assert!(is_auto(&open, &labels(&["docs"])));
        assert!(!is_auto(&open, &labels(&["manual"])));
    }

    #[test]
    fn only_agents_of_the_dispatcher_count_as_its_askers() {
        let mut config = DispatcherConfig::default();
        for name in ["worker-ARC-1", "planner-ARC-1"] {
            assert!(
                config.asked_by_dispatch_agent(ActorKind::Session, name),
                "{name}"
            );
        }
        assert!(!config.asked_by_dispatch_agent(ActorKind::Human, "worker-ARC-1"));
        for name in ["claude", "research-ARC-Q1", "workerARC-1"] {
            assert!(
                !config.asked_by_dispatch_agent(ActorKind::Session, name),
                "{name}"
            );
        }
        config.agent_prefix = String::new();
        assert!(!config.asked_by_dispatch_agent(ActorKind::Session, "claude"));
        assert!(config.asked_by_dispatch_agent(ActorKind::Session, "planner-ARC-1"));
    }

    fn check(cwd: &str, run: &str, required: bool) -> CheckStep {
        CheckStep {
            cwd: cwd.to_owned(),
            run: run.to_owned(),
            required,
            timeout_minutes: 10,
        }
    }

    #[test]
    fn only_the_time_limit_of_a_check_goes_without_the_step_up() {
        let base = DispatcherConfig {
            checks: vec![check(".", "cargo test", true)],
            ..DispatcherConfig::default()
        };
        let mut longer = base.clone();
        longer.checks[0].timeout_minutes = 30;
        assert_eq!(base.command_fields_changed(&longer), Vec::<&str>::new());
        for changed in [
            vec![check("web", "cargo test", true)],
            vec![check(".", "cargo build", true)],
            vec![check(".", "cargo test", false)],
            vec![
                check(".", "cargo test", true),
                check(".", "npm test", false),
            ],
            Vec::new(),
        ] {
            let mut other = base.clone();
            other.checks = changed;
            assert_eq!(base.command_fields_changed(&other), ["checks"]);
        }
    }

    #[test]
    fn the_codex_command_and_its_arguments_need_the_step_up_but_its_model_does_not() {
        let base = DispatcherConfig::default();
        let mut other = base.clone();
        other.codex.model = Some(String::from("gpt-6.2-sol"));
        other.codex.effort = Some(String::from("high"));
        assert_eq!(base.command_fields_changed(&other), Vec::<&str>::new());
        other.codex.command = String::from("codex-nightly");
        other.codex.extra_args = vec![String::from("--search")];
        assert_eq!(
            base.command_fields_changed(&other),
            ["codex.command", "codex.extraArgs"]
        );
    }

    #[test]
    fn agents_are_named_after_their_run() {
        let config = DispatcherConfig::default();
        assert_eq!(config.work_agent("ARC-9"), "worker-ARC-9");
        assert_eq!(config.team_agent("ARC-9"), "worker-ARC-9-team");
    }
}
