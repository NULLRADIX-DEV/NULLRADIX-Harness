use strum::{EnumIter, EnumString, IntoStaticStr};
use uuid::Uuid;

use crate::{AgentKind, Level};

/// Tools a work run may use without asking; `nullradix` only with the commands a run needs.
pub const DEFAULT_ALLOWED_TOOLS: [&str; 29] = [
    "Read",
    "Edit",
    "Write",
    "Glob",
    "Grep",
    "Bash(nullradix ticket show:*)",
    "Bash(nullradix ticket list:*)",
    "Bash(nullradix ticket comment:*)",
    "Bash(nullradix ticket set:*)",
    "Bash(nullradix ticket done:*)",
    "Bash(nullradix step check:*)",
    "Bash(nullradix step add:*)",
    "Bash(nullradix step edit:*)",
    "Bash(nullradix note add:*)",
    "Bash(nullradix note list:*)",
    "Bash(nullradix note seen:*)",
    "Bash(nullradix note show:*)",
    "Bash(nullradix question add:*)",
    "Bash(nullradix question show:*)",
    "Bash(nullradix question list:*)",
    "Bash(nullradix question comment:*)",
    "Bash(npm test:*)",
    "Bash(npm run:*)",
    "Bash(git status:*)",
    "Bash(git diff:*)",
    "Bash(git log:*)",
    "Bash(git branch:*)",
    "Bash(git add:*)",
    "Bash(git commit:*)",
];

/// Built-in tools of Claude Code, as `--allowedTools` names them.
pub const CLAUDE_TOOLS: [&str; 13] = [
    "Agent",
    "Bash",
    "Edit",
    "Glob",
    "Grep",
    "NotebookEdit",
    "Read",
    "Skill",
    "Task",
    "TodoWrite",
    "WebFetch",
    "WebSearch",
    "Write",
];

/// Effort levels of Claude Code; which ones a model can do is up to Claude Code.
pub const EFFORT_LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// Model aliases Claude Code knows; full names `claude-...` are accepted as well.
pub const MODEL_ALIASES: [&str; 11] = [
    "default",
    "sonnet",
    "opus",
    "haiku",
    "fable",
    "best",
    "opusplan",
    "sonnet[1m]",
    "opus[1m]",
    "opusplan[1m]",
    "fable[1m]",
];

/// Values of `--permission-mode` Claude Code knows; the setting takes others as well.
pub const PERMISSION_MODES: [&str; 6] = [
    "default",
    "acceptEdits",
    "plan",
    "auto",
    "dontAsk",
    "bypassPermissions",
];

pub const PROFILE_NAME_MAX: usize = 60;
pub const MAX_PARALLEL_AUTO_RUNS: i64 = 5;

/// How a finished ticket branch comes back: all commits or one squashed commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, EnumIter, EnumString, IntoStaticStr)]
#[strum(serialize_all = "kebab-case")]
pub enum MergeStrategy {
    #[default]
    Merge,
    Squash,
}

impl MergeStrategy {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// One worktree per ticket, or the tickets of one spec sharing a worktree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, EnumIter, EnumString, IntoStaticStr)]
#[strum(serialize_all = "kebab-case")]
pub enum JoinWorktrees {
    #[default]
    None,
    SameSpec,
}

impl JoinWorktrees {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// How an account is picked among the allowed ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, EnumIter, EnumString, IntoStaticStr)]
#[strum(serialize_all = "kebab-case")]
pub enum AccountStrategy {
    #[default]
    MostFree,
    Order,
}

impl AccountStrategy {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// Kind of run a prompt template is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, EnumIter, EnumString, IntoStaticStr)]
#[strum(serialize_all = "kebab-case")]
pub enum PromptKind {
    Work,
    Plan,
    Research,
    Merge,
}

impl PromptKind {
    pub const ALL: [Self; 4] = [Self::Work, Self::Plan, Self::Research, Self::Merge];

    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }

    /// Name for people, such as in the editor.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Work => "Work",
            Self::Plan => "Planning",
            Self::Research => "Research",
            Self::Merge => "Merge",
        }
    }
}

/// Role of a team member run a prompt template is for; the dispatcher config holds none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, EnumIter, EnumString, IntoStaticStr)]
#[strum(serialize_all = "kebab-case")]
pub enum RolePrompt {
    Orchestrate,
    MergeParts,
    Build,
    Review,
}

impl RolePrompt {
    pub const ALL: [Self; 4] = [
        Self::Orchestrate,
        Self::MergeParts,
        Self::Build,
        Self::Review,
    ];

    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }

    /// Name for people, such as in the editor.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Orchestrate => "Team split",
            Self::MergeParts => "Team merge",
            Self::Build => "Team build",
            Self::Review => "Team review",
        }
    }
}

/// Own prompt templates per kind of run; none means the built-in template.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PromptTemplates {
    pub work: Option<String>,
    pub plan: Option<String>,
    pub research: Option<String>,
    pub merge: Option<String>,
}

impl PromptTemplates {
    #[must_use]
    pub fn get(&self, kind: PromptKind) -> Option<&str> {
        match kind {
            PromptKind::Work => self.work.as_deref(),
            PromptKind::Plan => self.plan.as_deref(),
            PromptKind::Research => self.research.as_deref(),
            PromptKind::Merge => self.merge.as_deref(),
        }
    }

    pub fn set(&mut self, kind: PromptKind, template: Option<String>) {
        match kind {
            PromptKind::Work => self.work = template,
            PromptKind::Plan => self.plan = template,
            PromptKind::Research => self.research = template,
            PromptKind::Merge => self.merge = template,
        }
    }

    /// The set templates in the order work, plan, research, merge.
    #[must_use]
    pub fn entries(&self) -> Vec<(PromptKind, &str)> {
        [
            PromptKind::Work,
            PromptKind::Plan,
            PromptKind::Research,
            PromptKind::Merge,
        ]
        .into_iter()
        .filter_map(|kind| self.get(kind).map(|template| (kind, template)))
        .collect()
    }
}

/// Local time window for starting new runs; `to` before `from` wraps past midnight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeWindow {
    /// `HH:MM`, inclusive.
    pub from: String,
    /// `HH:MM`, exclusive.
    pub to: String,
}

/// How the dispatcher calls Claude Code and the limits it applies by default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeSettings {
    pub command: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub max_turns: i64,
    pub timeout_minutes: i64,
    pub permission_mode: Option<String>,
    pub allowed_tools: Vec<String>,
    pub use_subscription: bool,
    pub extra_args: Vec<String>,
    pub git_bash_path: Option<String>,
}

/// Longest Codex command, in characters.
pub const CODEX_COMMAND_MAX: usize = 400;
/// Longest Codex model name, in characters.
pub const CODEX_MODEL_MAX: usize = 100;
/// Most extra arguments of the Codex command.
pub const CODEX_EXTRA_ARGS_MAX: usize = 50;
/// Longest extra argument of the Codex command, in characters.
pub const CODEX_EXTRA_ARG_MAX: usize = 2000;

/// How the dispatcher calls Codex and the model and effort it uses without a profile's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexSettings {
    pub command: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub extra_args: Vec<String>,
}

/// Whether the model thinks before it answers; `off` is refused, no CLI can switch it off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, EnumIter, EnumString, IntoStaticStr)]
#[strum(serialize_all = "kebab-case")]
pub enum Thinking {
    #[default]
    Default,
    Off,
}

impl Thinking {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// Agent, model, effort and limits of a run; the order of profiles is the escalation order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    /// Set once stored; a draft without one is matched by name.
    pub id: Option<Uuid>,
    pub name: String,
    pub agent: AgentKind,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub max_turns: i64,
    pub timeout_minutes: i64,
    /// Account slugs the profile may use in this order; none means any enabled account.
    pub accounts: Vec<String>,
    /// Name of the profile a run starts with when every account of this one is out.
    pub fallback: Option<String>,
    pub thinking: Thinking,
}

/// Conditions of a rule; all set ones must hold.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuleCondition {
    pub labels: Option<Vec<String>>,
    pub priorities: Option<Vec<String>>,
    pub files_min: Option<i64>,
    pub plan_min_chars: Option<i64>,
}

impl RuleCondition {
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.labels.is_none()
            && self.priorities.is_none()
            && self.files_min.is_none()
            && self.plan_min_chars.is_none()
    }
}

/// When `when` holds, `profile` applies; the first matching rule wins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    /// Set once stored; a draft without one is matched by position.
    pub id: Option<Uuid>,
    pub when: RuleCondition,
    pub profile: String,
    /// Replaces the accounts of the profile when set.
    pub accounts: Vec<String>,
}

/// Research runs on open questions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResearchSettings {
    pub auto: bool,
    pub wip: i64,
    pub max_per_day: i64,
    pub profile: Option<String>,
}

/// Planning runs on tickets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanningSettings {
    pub auto: bool,
    pub wip: i64,
    pub acceptance: bool,
    pub profile: Option<String>,
}

/// The cheap model run that estimates a planned ticket; it has its own agent, model and effort.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EstimatorSettings {
    pub enabled: bool,
    pub agent: AgentKind,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub timeout_minutes: i64,
    pub wip: i64,
    /// Share of the base minutes the budget allows, in percent.
    pub buffer_percent: i64,
    /// Similar finished tickets the blend with real minutes needs.
    pub similar_min: i64,
}

/// The profile each level builds with; none falls through to the next rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LevelProfiles {
    pub light: Option<String>,
    pub medium: Option<String>,
    pub strong: Option<String>,
}

impl LevelProfiles {
    /// The default of each level where a profile of that name exists, else none.
    #[must_use]
    pub fn for_profiles<'a>(names: impl IntoIterator<Item = &'a str>) -> Self {
        let names: Vec<&str> = names.into_iter().map(str::trim).collect();
        let mut levels = Self::default();
        for level in Level::ALL {
            let kept = levels
                .get(level)
                .filter(|name| names.contains(name))
                .map(str::to_owned);
            levels.set(level, kept);
        }
        levels
    }

    #[must_use]
    pub fn get(&self, level: Level) -> Option<&str> {
        match level {
            Level::Light => self.light.as_deref(),
            Level::Medium => self.medium.as_deref(),
            Level::Strong => self.strong.as_deref(),
        }
    }

    pub fn set(&mut self, level: Level, profile: Option<String>) {
        match level {
            Level::Light => self.light = profile,
            Level::Medium => self.medium = profile,
            Level::Strong => self.strong = profile,
        }
    }
}

/// Longest time limit of an estimate run, in minutes.
pub const ESTIMATOR_TIMEOUT_MAX_MINUTES: i64 = 30;

/// Autopilot: no approvals, research answers questions, Claude resolves merge conflicts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutopilotSettings {
    pub enabled: bool,
    pub except_label: Option<String>,
    pub max_merge_sessions: i64,
}

/// Command run in a fresh worktree before Claude starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeSetupStep {
    /// Folder relative to the worktree root; `.` is the root itself.
    pub cwd: String,
    pub run: String,
}

/// Longest command of a check step, in characters.
pub const CHECK_COMMAND_MAX: usize = 2000;
/// Longest folder of a check step, in characters.
pub const CHECK_FOLDER_MAX: usize = 400;
/// Most check steps a configuration holds.
pub const CHECK_STEPS_MAX: usize = 20;
/// Longest time limit of a check step, in minutes.
pub const CHECK_TIMEOUT_MAX_MINUTES: i64 = 240;

/// Build, test or lint command run in the worktree after a work run, before the review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckStep {
    /// Folder relative to the worktree root; `.` is the root itself.
    pub cwd: String,
    pub run: String,
    /// A failed required check sends the ticket back; an advisory one is only shown.
    pub required: bool,
    pub timeout_minutes: i64,
}
