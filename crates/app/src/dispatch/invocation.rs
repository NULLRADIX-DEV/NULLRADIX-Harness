//! Builds the `claude -p` call of a run from the configuration; the prompt goes over stdin.

use std::time::Duration;

use nullradix_domain::{
    AgentKind, ClaudeSettings, DispatcherConfig, Profile, RunAgent, RunKind, TeamRole,
    memory_denied_tools, memory_tools, team_tools,
};

use crate::hooks::{SESSION_VAR, TICKET_VAR};
use crate::runs::RunEnv;

/// Also allowed in a merge session.
pub const MERGE_SESSION_TOOLS: [&str; 2] = ["Bash(git merge:*)", "Bash(git checkout:*)"];

/// Permission mode of research and plan runs: only the listed tools pass, as `-p` cannot ask.
pub const RESTRICTED_PERMISSION_MODE: &str = "default";

/// The only tools of a research run; there is no `git grep`, as `-O` starts a program.
pub const RESEARCH_TOOLS: [&str; 12] = [
    "Read",
    "Glob",
    "Grep",
    "Write(./research.json)",
    "Edit(./research.json)",
    "Bash(nullradix question show:*)",
    "Bash(nullradix ticket show:*)",
    "Bash(nullradix ticket list:*)",
    "Bash(nullradix research submit:*)",
    "Bash(git log:*)",
    "Bash(git show:*)",
    "Bash(git diff:*)",
];

/// Denials beat every permission, including the user's own settings.
pub const RESEARCH_DENIED_TOOLS: [&str; 22] = [
    "MultiEdit",
    "NotebookEdit",
    "Bash(git commit:*)",
    "Bash(git push:*)",
    "Bash(git checkout:*)",
    "Bash(git reset:*)",
    "Bash(git switch:*)",
    "Bash(git merge:*)",
    "Bash(git rebase:*)",
    "Bash(npm:*)",
    "Bash(node:*)",
    "Bash(git diff --output:*)",
    "Bash(git log --output:*)",
    "Bash(git show --output:*)",
    // the option may follow other words or carry its value after `=`
    "Bash(git diff*--output*)",
    "Bash(git log*--output*)",
    "Bash(git show*--output*)",
    "Bash(nullradix dispatcher:*)",
    "Bash(nullradix research start:*)",
    "Bash(nullradix question answer:*)",
    "Bash(nullradix question discard:*)",
    "Bash(nullradix question reopen:*)",
];

/// The tools of an orchestrator or reviewer run, besides the one that carries its answer.
pub const TEAM_READ_TOOLS: [&str; 9] = [
    "Read",
    "Glob",
    "Grep",
    "Bash(nullradix ticket show:*)",
    "Bash(nullradix question show:*)",
    "Bash(nullradix ticket list:*)",
    "Bash(git log:*)",
    "Bash(git show:*)",
    "Bash(git diff:*)",
];

/// What every member of a team may run to read and write the channel.
pub const TEAM_CHANNEL_TOOLS: [&str; 2] =
    ["Bash(nullradix team show:*)", "Bash(nullradix team say:*)"];

/// The command that carries the answer of an orchestrator run.
pub const TEAM_SPLIT_TOOL: &str = "Bash(nullradix team split:*)";
/// The command that carries the answer of a reviewer run.
pub const TEAM_REVIEW_TOOL: &str = "Bash(nullradix team review:*)";
/// The command that carries the answer of a builder run.
pub const TEAM_REPORT_TOOL: &str = "Bash(nullradix team report:*)";

/// The commands that stop or resume a team; no member runs them.
pub const TEAM_STOP_TOOL: &str = "Bash(nullradix team stop:*)";
pub const TEAM_RESUME_TOOL: &str = "Bash(nullradix team resume:*)";
/// The switch that decides whether tickets get teams; only a person flips it.
pub const TEAM_BY_DEFAULT_TOOL: &str = "Bash(nullradix team by-default:*)";

/// What a seated builder never does: the ticket is not its own, so it only reports and asks.
pub const TEAM_BUILDER_DENIED_TOOLS: [&str; 8] = [
    "Bash(nullradix ticket set:*)",
    "Bash(nullradix ticket done:*)",
    "Bash(nullradix ticket move:*)",
    "Bash(nullradix ticket release:*)",
    "Bash(nullradix ticket claim:*)",
    "Bash(nullradix ticket start:*)",
    "Bash(nullradix ticket comment:*)",
    "Bash(nullradix plan write:*)",
];

/// Denied to orchestrator and reviewer runs on top of the work and plan denials.
pub const TEAM_READ_DENIED_TOOLS: [&str; 59] = [
    "Edit",
    "Write",
    "Bash(nullradix ticket comment:*)",
    "Bash(nullradix plan import:*)",
    "Bash(nullradix question add:*)",
    "Bash(nullradix question comment:*)",
    "Bash(nullradix research submit:*)",
    "Bash(nullradix note add:*)",
    "Bash(nullradix note seen:*)",
    "Bash(nullradix step:*)",
    "Bash(nullradix stop:*)",
    "Bash(nullradix doc:*)",
    "Bash(nullradix budget:*)",
    "Bash(nullradix project:*)",
    "Bash(nullradix backup:*)",
    "Bash(nullradix team stop:*)",
    "Bash(nullradix team resume:*)",
    "Bash(nullradix team by-default:*)",
    "Bash(git restore:*)",
    "Bash(git stash:*)",
    "Bash(git clean:*)",
    "Bash(git branch -D:*)",
    "Bash(git branch -d:*)",
    "Bash(git update-ref:*)",
    "Bash(git apply:*)",
    "Bash(git cherry-pick:*)",
    "Bash(git config:*)",
    // writes of the app that no other rule names
    "Bash(nullradix ticket create:*)",
    "Bash(nullradix note promote:*)",
    "Bash(nullradix note drop:*)",
    "Bash(nullradix question link:*)",
    "Bash(nullradix question depends:*)",
    "Bash(nullradix board create:*)",
    "Bash(nullradix board rename:*)",
    "Bash(nullradix board use:*)",
    "Bash(nullradix board repo:*)",
    "Bash(nullradix session favorite:*)",
    "Bash(nullradix session unfavorite:*)",
    // raw JSON-RPC would get past the MCP rules
    "Bash(nullradix mcp:*)",
    // any option before the subcommand hides it from every rule above
    "Bash(git -*)",
    "Bash(git branch:*)",
    "Bash(git remote:*)",
    "Bash(git update-index:*)",
    "Bash(git add:*)",
    "Bash(git rm:*)",
    "Bash(git mv:*)",
    "Bash(git tag:*)",
    "Bash(git worktree:*)",
    "Bash(git revert:*)",
    "Bash(git am:*)",
    "Bash(git pull:*)",
    "Bash(git fetch:*)",
    "Bash(git notes:*)",
    "Bash(git symbolic-ref:*)",
    "Bash(git gc:*)",
    "Bash(git reflog:*)",
    "Bash(git replace:*)",
    "Bash(git filter-branch:*)",
    "Bash(git prune:*)",
];

/// Denied in work and merge runs: what changes the machine, the app or a decision of the person.
pub const WORK_DENIED_TOOLS: [&str; 29] = [
    "Bash(nullradix run:*)",
    "Bash(nullradix run-supervisor:*)",
    "Bash(nullradix run-reaper:*)",
    "Bash(nullradix hook:*)",
    "Bash(nullradix serve:*)",
    "Bash(nullradix init:*)",
    // global flags hide the subcommand from the rules here, before it or after it
    "Bash(nullradix --profile:*)",
    "Bash(nullradix --profile=*)",
    "Bash(nullradix --home:*)",
    "Bash(nullradix --home=*)",
    "Bash(nullradix * --profile*)",
    "Bash(nullradix * --home*)",
    "Bash(nullradix theme:*)",
    "Bash(nullradix customize:*)",
    "Bash(nullradix install:*)",
    "Bash(nullradix dispatcher:*)",
    "Bash(nullradix account:*)",
    "Bash(nullradix open:*)",
    "Bash(nullradix confirm:*)",
    "Bash(nullradix ticket accept:*)",
    "Bash(nullradix ticket return:*)",
    "Bash(nullradix ticket merge:*)",
    "Bash(nullradix ticket delete:*)",
    "Bash(nullradix board delete:*)",
    "Bash(nullradix question answer:*)",
    "Bash(nullradix question discard:*)",
    "Bash(nullradix question reopen:*)",
    "Bash(nullradix review:*)",
    "Bash(nullradix research start:*)",
];

/// The only tools of a plan run.
pub const PLANNING_TOOLS: [&str; 16] = [
    "Read",
    "Glob",
    "Grep",
    "Write(./plan.json)",
    "Edit(./plan.json)",
    "Bash(nullradix ticket show:*)",
    "Bash(nullradix ticket list:*)",
    "Bash(nullradix plan import:*)",
    "Bash(nullradix ticket comment:*)",
    "Bash(nullradix note list:*)",
    "Bash(nullradix question show:*)",
    "Bash(nullradix question list:*)",
    "Bash(nullradix question add:*)",
    "Bash(git log:*)",
    "Bash(git show:*)",
    "Bash(git diff:*)",
];

/// Denied in plan runs on top of the research denials; `plan import` changes the ticket.
pub const PLANNING_ONLY_DENIED_TOOLS: [&str; 14] = [
    "Bash(nullradix ticket set:*)",
    "Bash(nullradix ticket claim:*)",
    "Bash(nullradix ticket start:*)",
    "Bash(nullradix ticket done:*)",
    "Bash(nullradix ticket delete:*)",
    "Bash(nullradix ticket move:*)",
    "Bash(nullradix ticket accept:*)",
    "Bash(nullradix ticket return:*)",
    "Bash(nullradix ticket release:*)",
    "Bash(nullradix plan start:*)",
    "Bash(nullradix plan write:*)",
    "Bash(nullradix plan claim:*)",
    "Bash(nullradix plan release:*)",
    "Bash(nullradix plan next:*)",
];

/// Denied in a draft run on top of `--tools ""`, as a second layer.
pub const DRAFT_DENIED_TOOLS: [&str; 10] = [
    "Bash",
    "Edit",
    "Write",
    "MultiEdit",
    "NotebookEdit",
    "WebFetch",
    "WebSearch",
    "Task",
    "Agent",
    "PowerShell",
];

/// A draft run answers in one turn; this is only a ceiling.
pub const DRAFT_TIMEOUT: Duration = Duration::from_mins(5);

/// Claude Code backgrounds long Bash calls and `-p` then ends early; raise the limits.
const BASH_DEFAULT_TIMEOUT_MS: &str = "900000";
const BASH_MAX_TIMEOUT_MS: &str = "1800000";

/// Environment variable naming the role of a team member run.
pub const TEAM_ROLE_VAR: &str = "NULLRADIX_TEAM_ROLE";
/// Environment variable naming the part a builder works on.
pub const TEAM_PART_VAR: &str = "NULLRADIX_TEAM_PART";

/// The seat of a team member run; it sets the team variables of the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TeamSeat<'a> {
    pub role: TeamRole,
    /// The part as its branch names it, such as `2` or `2-r2`; none for other roles.
    pub part: Option<&'a str>,
}

/// Everything one run's call depends on.
#[derive(Debug, Clone, Copy)]
pub struct InvocationInput<'a> {
    pub kind: RunKind,
    pub claude: &'a ClaudeSettings,
    pub profile: &'a Profile,
    /// Allowed in addition to the kind's own tools.
    pub extra_tools: &'a [String],
    /// The plugin serving the memory tools; runs get those of their kind.
    pub memory_plugin: &'a str,
    /// Ticket key for the ticket variable; research runs have none.
    pub ticket_key: Option<&'a str>,
    pub run_id: &'a str,
    /// Folder of the chosen account; none keeps Claude's own login.
    pub config_dir: Option<&'a str>,
    /// Git Bash on Windows; the runner looks it up when none is configured.
    pub git_bash: Option<&'a str>,
    /// Set for a member run of a team.
    pub team: Option<TeamSeat<'a>>,
}

/// Everything the call of a draft run depends on.
#[derive(Debug, Clone, Copy)]
pub struct DraftInvocationInput<'a> {
    pub claude: &'a ClaudeSettings,
    pub profile: &'a Profile,
    /// The plugin serving the memory tools; the run gets the denials of a plan run.
    pub memory_plugin: &'a str,
    pub run_id: &'a str,
    /// Folder of the chosen account; none keeps Claude's own login.
    pub config_dir: Option<&'a str>,
    /// Git Bash on Windows; the runner looks it up when none is configured.
    pub git_bash: Option<&'a str>,
}

/// The program, its arguments and the environment changes of a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invocation {
    pub program: String,
    pub args: Vec<String>,
    pub env: RunEnv,
    pub timeout: Duration,
}

/// The model of a run: the profile's, else the general one.
#[must_use]
pub fn effective_model(claude: &ClaudeSettings, profile: &Profile) -> Option<String> {
    profile.model.clone().or_else(|| claude.model.clone())
}

/// The effort of a run; Haiku knows none.
#[must_use]
pub fn effective_effort(claude: &ClaudeSettings, profile: &Profile) -> Option<String> {
    let haiku = effective_model(claude, profile)
        .is_some_and(|model| model.starts_with("haiku") || model.contains("-haiku"));
    if haiku {
        return None;
    }
    profile.effort.clone().or_else(|| claude.effort.clone())
}

/// The profile as one run uses it: the agent it resolved to, with the model and effort that fit.
#[must_use]
pub fn resolved_profile(profile: &Profile, resolved: &RunAgent) -> Profile {
    Profile {
        agent: resolved.agent,
        model: resolved.model.clone(),
        effort: resolved.effort.clone(),
        ..profile.clone()
    }
}

/// The model of a run in the settings of its agent; Codex's `default` names none.
#[must_use]
pub fn agent_model(config: &DispatcherConfig, profile: &Profile) -> Option<String> {
    match profile.agent {
        AgentKind::Claude => effective_model(&config.claude, profile),
        AgentKind::Codex => profile
            .model
            .clone()
            .or_else(|| config.codex.model.clone())
            .filter(|model| !model.is_empty() && model != "default"),
    }
}

/// The effort of a run in the settings of its agent.
#[must_use]
pub fn agent_effort(config: &DispatcherConfig, profile: &Profile) -> Option<String> {
    match profile.agent {
        AgentKind::Claude => effective_effort(&config.claude, profile),
        AgentKind::Codex => profile
            .effort
            .clone()
            .or_else(|| config.codex.effort.clone()),
    }
}

fn strings(tools: &[&str]) -> Vec<String> {
    tools.iter().map(|tool| (*tool).to_owned()).collect()
}

fn denied_tools(input: &InvocationInput<'_>) -> Vec<String> {
    let mut denied = match input.kind {
        RunKind::Work | RunKind::Merge => work_denied(input),
        RunKind::Research | RunKind::Manage => strings(&RESEARCH_DENIED_TOOLS),
        RunKind::Plan => {
            let mut denied = strings(&RESEARCH_DENIED_TOOLS);
            denied.extend(strings(&PLANNING_ONLY_DENIED_TOOLS));
            denied
        }
        RunKind::Orchestrate | RunKind::Review => team_read_denied(input.kind, input.memory_plugin),
    };
    denied.extend(memory_denied_tools(input.memory_plugin, input.kind));
    denied
}

/// The denials of a work or merge run; a seated member never answers as another role.
fn work_denied(input: &InvocationInput<'_>) -> Vec<String> {
    let mut denied = strings(&WORK_DENIED_TOOLS);
    if input.team.is_some() {
        denied.extend(strings(&[
            TEAM_SPLIT_TOOL,
            TEAM_REVIEW_TOOL,
            TEAM_STOP_TOOL,
            TEAM_RESUME_TOOL,
            TEAM_BY_DEFAULT_TOOL,
        ]));
        denied.extend(strings(&TEAM_BUILDER_DENIED_TOOLS));
        // a conflict merge answers nowhere, so the builder answer is denied to it as well
        if input.kind == RunKind::Merge {
            denied.push(TEAM_REPORT_TOOL.to_owned());
        }
        let others: &[TeamRole] = if input.kind == RunKind::Merge {
            &[
                TeamRole::Orchestrator,
                TeamRole::Reviewer,
                TeamRole::Builder,
            ]
        } else {
            &[TeamRole::Orchestrator, TeamRole::Reviewer]
        };
        denied.extend(
            others
                .iter()
                .filter_map(|role| mcp_answer(input.memory_plugin, *role)),
        );
    }
    denied
}

/// The MCP tool that carries the answer of a role.
fn mcp_answer(plugin: &str, role: TeamRole) -> Option<String> {
    team_tools(plugin, role).pop()
}

/// What an orchestrator or reviewer never does: change the app, the repository or its files.
fn team_read_denied(kind: RunKind, plugin: &str) -> Vec<String> {
    let mut denied = Vec::new();
    for tool in WORK_DENIED_TOOLS
        .iter()
        .chain(&RESEARCH_DENIED_TOOLS)
        .chain(&PLANNING_ONLY_DENIED_TOOLS)
        .chain(&TEAM_READ_DENIED_TOOLS)
    {
        if !denied.iter().any(|known| known == tool) {
            denied.push((*tool).to_owned());
        }
    }
    let (others, commands) = if kind == RunKind::Orchestrate {
        (
            [TeamRole::Reviewer, TeamRole::Builder],
            [TEAM_REVIEW_TOOL, TEAM_REPORT_TOOL],
        )
    } else {
        (
            [TeamRole::Orchestrator, TeamRole::Builder],
            [TEAM_SPLIT_TOOL, TEAM_REPORT_TOOL],
        )
    };
    denied.extend(strings(&commands));
    denied.extend(
        others
            .into_iter()
            .filter_map(|role| mcp_answer(plugin, role)),
    );
    denied
}

/// The tools of an orchestrator or reviewer run: reading ones, and its answer for a fitting seat.
fn team_read_allowed(kind: RunKind, fits: bool) -> Vec<String> {
    let mut tools = strings(&TEAM_READ_TOOLS);
    if fits {
        let answer = if kind == RunKind::Orchestrate {
            TEAM_SPLIT_TOOL
        } else {
            TEAM_REVIEW_TOOL
        };
        tools.push(answer.to_owned());
    }
    tools
}

/// Whether the seat of a run, if it has one, fits the kind of the run.
fn seat_ok(input: &InvocationInput<'_>) -> bool {
    input
        .team
        .is_none_or(|seat| seat_fits(seat.role, input.kind))
}

fn allowed_tools(input: &InvocationInput<'_>) -> Vec<String> {
    let fits = seat_ok(input);
    debug_assert!(
        fits,
        "the team seat {:?} does not fit a {:?} run",
        input.team, input.kind
    );
    allowed_tools_with(input, fits)
}

/// The allowed tools when the seat fits the run or not; a misfit seat has no answer tool.
fn allowed_tools_with(input: &InvocationInput<'_>, fits: bool) -> Vec<String> {
    let mut tools = match input.kind {
        RunKind::Research | RunKind::Manage => strings(&RESEARCH_TOOLS),
        RunKind::Orchestrate | RunKind::Review => team_read_allowed(input.kind, fits),
        RunKind::Plan => strings(&PLANNING_TOOLS),
        RunKind::Work => input.claude.allowed_tools.clone(),
        RunKind::Merge => {
            let mut tools = input.claude.allowed_tools.clone();
            tools.extend(strings(&MERGE_SESSION_TOOLS));
            tools
        }
    };
    let memory = memory_tools(input.memory_plugin, input.kind, &input.claude.allowed_tools);
    let team = member_tools(input, fits);
    for tool in input.extra_tools.iter().chain(&memory).chain(&team) {
        if !tools.contains(tool) {
            tools.push(tool.clone());
        }
    }
    tools
}

/// The team tools a member run takes besides its kind's own: the MCP tools of its role.
fn member_tools(input: &InvocationInput<'_>, fits: bool) -> Vec<String> {
    let by_kind = match input.kind {
        RunKind::Orchestrate => Some(TeamRole::Orchestrator),
        RunKind::Review => Some(TeamRole::Reviewer),
        _ => None,
    };
    let Some(role) = input.team.map(|seat| seat.role).or(by_kind) else {
        return Vec::new();
    };
    // a conflict merge of the orchestrator answers nowhere
    seat_tools(
        input.memory_plugin,
        role,
        fits && input.kind != RunKind::Merge,
    )
}

/// Whether a seat of `role` belongs in a run of `kind`.
fn seat_fits(role: TeamRole, kind: RunKind) -> bool {
    matches!(
        (role, kind),
        (
            TeamRole::Orchestrator,
            RunKind::Orchestrate | RunKind::Merge
        ) | (TeamRole::Reviewer, RunKind::Review)
            | (TeamRole::Builder, RunKind::Work)
    )
}

/// The channel tools of a seat, and its answer tools when the run is one that answers.
fn seat_tools(plugin: &str, role: TeamRole, answers: bool) -> Vec<String> {
    let mut tools = team_tools(plugin, role);
    let answer = tools.pop();
    tools.extend(strings(&TEAM_CHANNEL_TOOLS));
    if answers {
        tools.extend(answer);
        if role == TeamRole::Builder {
            tools.push(TEAM_REPORT_TOOL.to_owned());
        }
    }
    tools
}

/// The flags every run starts with, then its model and effort.
fn leading_args(claude: &ClaudeSettings, profile: &Profile, max_turns: i64) -> Vec<String> {
    let mut args = vec![
        String::from("-p"),
        String::from("--output-format"),
        String::from("stream-json"),
        String::from("--verbose"),
        String::from("--max-turns"),
        max_turns.to_string(),
    ];
    if let Some(model) = effective_model(claude, profile) {
        args.extend([String::from("--model"), model]);
    }
    if let Some(effort) = effective_effort(claude, profile) {
        args.extend([String::from("--effort"), effort]);
    }
    args
}

/// Both tool lists take every value up to the next option; they come last.
fn args(input: &InvocationInput<'_>) -> Vec<String> {
    let claude = input.claude;
    let restricted = input.kind.is_restricted();
    let mut args = leading_args(claude, input.profile, input.profile.max_turns);
    let mode = if restricted {
        Some(RESTRICTED_PERMISSION_MODE.to_owned())
    } else {
        claude.permission_mode.clone()
    };
    if let Some(mode) = mode {
        args.extend([String::from("--permission-mode"), mode]);
    }
    if !restricted {
        args.extend(
            claude
                .extra_args
                .iter()
                .filter(|arg| *arg != "--verbose")
                .cloned(),
        );
    }
    args.push(String::from("--disallowedTools"));
    args.extend(denied_tools(input));
    let tools = allowed_tools(input);
    if !tools.is_empty() {
        args.push(String::from("--allowedTools"));
        args.extend(tools);
    }
    args
}

/// What the environment of a run depends on; no ticket key removes the ticket variable.
struct EnvInput<'a> {
    claude: &'a ClaudeSettings,
    ticket_key: Option<&'a str>,
    team: Option<TeamSeat<'a>>,
    run_id: &'a str,
    config_dir: Option<&'a str>,
    git_bash: Option<&'a str>,
}

/// The team variables of a member run; a run of no team has none, whatever the daemon has.
pub(super) fn set_team_env(env: &mut RunEnv, team: Option<TeamSeat<'_>>) {
    if let Some(seat) = team {
        env.set
            .insert(TEAM_ROLE_VAR.to_owned(), seat.role.as_str().to_owned());
        match seat.part {
            Some(part) => {
                env.set.insert(TEAM_PART_VAR.to_owned(), part.to_owned());
            }
            None => env.remove.push(TEAM_PART_VAR.to_owned()),
        }
    } else {
        env.remove.push(TEAM_ROLE_VAR.to_owned());
        env.remove.push(TEAM_PART_VAR.to_owned());
    }
}

fn run_env(input: &EnvInput<'_>) -> RunEnv {
    let mut env = RunEnv::default();
    if let Some(dir) = input.config_dir.filter(|dir| !dir.is_empty()) {
        env.set
            .insert(String::from("CLAUDE_CONFIG_DIR"), dir.to_owned());
        // a token in the daemon env would override the login of the folder
        env.remove.push(String::from("CLAUDE_CODE_OAUTH_TOKEN"));
    }
    if input.claude.use_subscription {
        env.remove.push(String::from("ANTHROPIC_API_KEY"));
        env.remove.push(String::from("ANTHROPIC_AUTH_TOKEN"));
    }
    // the daemon may run inside a session; the run is a session of its own
    env.remove.push(SESSION_VAR.to_owned());
    env.remove.push(String::from("CLAUDECODE"));
    env.remove.push(String::from("CLAUDE_CODE_ENTRYPOINT"));
    match input.ticket_key {
        Some(key) => {
            env.set.insert(TICKET_VAR.to_owned(), key.to_owned());
        }
        None => env.remove.push(TICKET_VAR.to_owned()),
    }
    env.set
        .insert(String::from("NULLRADIX_RUN"), input.run_id.to_owned());
    set_team_env(&mut env, input.team);
    env.defaults.insert(
        String::from("BASH_DEFAULT_TIMEOUT_MS"),
        BASH_DEFAULT_TIMEOUT_MS.to_owned(),
    );
    env.defaults.insert(
        String::from("BASH_MAX_TIMEOUT_MS"),
        BASH_MAX_TIMEOUT_MS.to_owned(),
    );
    // without these Claude Code uses the PowerShell tool and the Bash rules do not cover it
    if let Some(path) = input.git_bash {
        env.set.insert(
            String::from("CLAUDE_CODE_USE_POWERSHELL_TOOL"),
            String::from("0"),
        );
        env.set
            .insert(String::from("CLAUDE_CODE_GIT_BASH_PATH"), path.to_owned());
    }
    env
}

fn env(input: &InvocationInput<'_>) -> RunEnv {
    run_env(&EnvInput {
        claude: input.claude,
        ticket_key: input.ticket_key.filter(|_| input.kind != RunKind::Research),
        // a seat that does not fit is as good as none
        team: input.team.filter(|_| seat_ok(input)),
        run_id: input.run_id,
        config_dir: input.config_dir,
        git_bash: input.git_bash,
    })
}

/// The call of a run; pure and tested rule by rule.
#[must_use]
pub fn build(input: &InvocationInput<'_>) -> Invocation {
    Invocation {
        program: input.claude.command.clone(),
        args: args(input),
        env: env(input),
        timeout: Duration::from_secs(
            u64::try_from(input.profile.timeout_minutes).unwrap_or(0) * 60,
        ),
    }
}

/// The call of a draft run: one turn, no built-in tool, no MCP server, answered in the output.
#[must_use]
pub fn draft(input: &DraftInvocationInput<'_>) -> Invocation {
    let mut args = leading_args(input.claude, input.profile, 1);
    args.extend([
        String::from("--tools"),
        String::new(),
        String::from("--strict-mcp-config"),
        String::from("--permission-mode"),
        RESTRICTED_PERMISSION_MODE.to_owned(),
        String::from("--disallowedTools"),
    ]);
    args.extend(strings(&DRAFT_DENIED_TOOLS));
    args.extend(memory_denied_tools(input.memory_plugin, RunKind::Plan));
    Invocation {
        program: input.claude.command.clone(),
        args,
        env: run_env(&EnvInput {
            claude: input.claude,
            ticket_key: None,
            team: None,
            run_id: input.run_id,
            config_dir: input.config_dir,
            git_bash: input.git_bash,
        }),
        timeout: DRAFT_TIMEOUT,
    }
}

#[cfg(test)]
mod tests {
    use nullradix_domain::{DispatcherConfig, Thinking};

    use super::*;

    fn input<'a>(
        claude: &'a ClaudeSettings,
        profile: &'a Profile,
        kind: RunKind,
        ticket_key: Option<&'a str>,
        config_dir: Option<&'a str>,
        git_bash: Option<&'a str>,
    ) -> InvocationInput<'a> {
        InvocationInput {
            kind,
            claude,
            profile,
            extra_tools: &[],
            memory_plugin: "nullradix",
            ticket_key,
            run_id: "run-1",
            config_dir,
            git_bash,
            team: None,
        }
    }

    fn config() -> DispatcherConfig {
        let mut config = DispatcherConfig::default();
        config.claude.allowed_tools = vec![String::from("Read"), String::from("Bash(nullradix:*)")];
        config.claude.extra_args = vec![String::from("--verbose"), String::from("--add-dir=x")];
        config
    }

    fn call(kind: RunKind, config: &DispatcherConfig, extra: &[String]) -> Invocation {
        let profile = config.profile("medium").unwrap();
        build(&InvocationInput {
            kind,
            claude: &config.claude,
            profile,
            extra_tools: extra,
            memory_plugin: "nullradix",
            ticket_key: Some("ARC-0001"),
            run_id: "run-1",
            config_dir: None,
            git_bash: None,
            team: None,
        })
    }

    fn position(args: &[String], value: &str) -> usize {
        args.iter().position(|arg| arg == value).unwrap()
    }

    #[test]
    fn a_work_run_starts_with_the_fixed_flags_and_ends_with_the_allowed_tools() {
        let call = call(RunKind::Work, &config(), &[]);
        assert_eq!(call.program, "claude");
        assert_eq!(
            call.args[..6],
            [
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--max-turns",
                "80"
            ]
        );
        assert_eq!(call.args[position(&call.args, "--model") + 1], "opus");
        assert_eq!(call.args[position(&call.args, "--effort") + 1], "high");
        assert_eq!(
            call.args[position(&call.args, "--permission-mode") + 1],
            "acceptEdits"
        );
        let tools = position(&call.args, "--allowedTools");
        assert_eq!(
            call.args[tools..],
            ["--allowedTools", "Read", "Bash(nullradix:*)"]
        );
        assert_eq!(call.timeout, Duration::from_mins(90));
    }

    #[test]
    fn work_and_merge_runs_deny_what_changes_the_machine_or_a_decision() {
        for kind in [RunKind::Work, RunKind::Merge] {
            let call = call(kind, &config(), &[]);
            let denied = position(&call.args, "--disallowedTools");
            let allowed = position(&call.args, "--allowedTools");
            assert!(position(&call.args, "--add-dir=x") < denied, "{kind:?}");
            assert_eq!(
                call.args[denied + 1..allowed],
                WORK_DENIED_TOOLS,
                "{kind:?}"
            );
        }
        for rule in [
            "Bash(nullradix run:*)",
            "Bash(nullradix theme:*)",
            "Bash(nullradix customize:*)",
            "Bash(nullradix install:*)",
            "Bash(nullradix dispatcher:*)",
            "Bash(nullradix account:*)",
            "Bash(nullradix open:*)",
            "Bash(nullradix confirm:*)",
            "Bash(nullradix ticket accept:*)",
            "Bash(nullradix ticket delete:*)",
            "Bash(nullradix board delete:*)",
            "Bash(nullradix question answer:*)",
            "Bash(nullradix question discard:*)",
            "Bash(nullradix question reopen:*)",
            "Bash(nullradix review:*)",
            "Bash(nullradix run-supervisor:*)",
            "Bash(nullradix run-reaper:*)",
            "Bash(nullradix hook:*)",
            "Bash(nullradix * --profile*)",
            "Bash(nullradix * --home*)",
            "Bash(nullradix serve:*)",
            "Bash(nullradix init:*)",
            "Bash(nullradix --profile:*)",
            "Bash(nullradix --home:*)",
        ] {
            assert!(WORK_DENIED_TOOLS.contains(&rule), "{rule}");
        }
    }

    #[test]
    fn the_default_work_tools_name_the_nullradix_commands_a_run_needs() {
        use nullradix_domain::DEFAULT_ALLOWED_TOOLS;
        for gone in ["Bash(nullradix:*)", "Bash(node:*)", "Bash(harness:*)"] {
            assert!(!DEFAULT_ALLOWED_TOOLS.contains(&gone), "{gone}");
        }
        // every allowed nullradix command is one a run needs and none is denied
        for tool in DEFAULT_ALLOWED_TOOLS {
            if let Some(command) = tool.strip_prefix("Bash(nullradix ") {
                assert!(command.ends_with(":*)"), "{tool}");
                assert!(
                    !WORK_DENIED_TOOLS.iter().any(|denied| {
                        let word = denied.trim_start_matches("Bash(").trim_end_matches(":*)");
                        tool.trim_start_matches("Bash(").starts_with(word)
                    }),
                    "{tool}"
                );
            }
        }
        for needed in [
            "ticket show",
            "ticket comment",
            "ticket done",
            "ticket set",
            "step check",
            "note add",
            "question add",
        ] {
            let rule = format!("Bash(nullradix {needed}:*)");
            assert!(DEFAULT_ALLOWED_TOOLS.contains(&rule.as_str()), "{rule}");
        }
    }

    #[test]
    fn extra_arguments_lose_a_second_verbose_and_come_before_the_tools() {
        let call = call(RunKind::Work, &config(), &[]);
        assert_eq!(
            call.args.iter().filter(|arg| *arg == "--verbose").count(),
            1
        );
        assert!(position(&call.args, "--add-dir=x") < position(&call.args, "--allowedTools"));
    }

    #[test]
    fn a_merge_session_may_also_merge_and_extra_tools_are_not_repeated() {
        let extra = vec![String::from("Read"), String::from("Bash(make:*)")];
        let call = call(RunKind::Merge, &config(), &extra);
        let tools = &call.args[position(&call.args, "--allowedTools") + 1..];
        assert_eq!(
            tools,
            [
                "Read",
                "Bash(nullradix:*)",
                "Bash(git merge:*)",
                "Bash(git checkout:*)",
                "Bash(make:*)"
            ]
        );
    }

    #[test]
    fn a_research_run_may_submit_its_research_and_diff_but_not_write_with_it() {
        let call = call(RunKind::Research, &config(), &[]);
        let allowed = position(&call.args, "--allowedTools");
        let end = call.args[allowed + 1..]
            .iter()
            .position(|arg| arg.starts_with("--"))
            .map_or(call.args.len(), |at| allowed + 1 + at);
        let tools = &call.args[allowed + 1..end];
        for tool in ["Bash(nullradix research submit:*)", "Bash(git diff:*)"] {
            assert!(tools.iter().any(|allowed| allowed == tool), "{tool}");
        }
        assert!(RESEARCH_DENIED_TOOLS.contains(&"Bash(git diff --output:*)"));
        assert!(RESEARCH_DENIED_TOOLS.contains(&"Bash(git diff*--output*)"));
    }

    #[test]
    fn research_and_plan_runs_ignore_the_general_settings() {
        let mut risky = config();
        risky.claude.permission_mode = Some(String::from("bypassPermissions"));
        risky.claude.extra_args = vec![String::from("--dangerously-skip-permissions")];
        risky.claude.allowed_tools = vec![String::from("Bash(*)")];
        for kind in [RunKind::Research, RunKind::Plan] {
            let call = call(kind, &risky, &[]);
            assert!(
                !call
                    .args
                    .contains(&String::from("--dangerously-skip-permissions"))
            );
            assert!(!call.args.contains(&String::from("Bash(*)")));
            assert_eq!(
                call.args[position(&call.args, "--permission-mode") + 1],
                "default"
            );
            assert!(
                position(&call.args, "--disallowedTools") < position(&call.args, "--allowedTools")
            );
        }
        let research = call(RunKind::Research, &risky, &[]);
        let plan = call(RunKind::Plan, &risky, &[]);
        assert!(
            research
                .args
                .contains(&String::from("Write(./research.json)"))
        );
        assert!(plan.args.contains(&String::from("Write(./plan.json)")));
        assert!(
            !research
                .args
                .contains(&String::from("Bash(nullradix ticket done:*)"))
        );
        assert!(
            plan.args
                .contains(&String::from("Bash(nullradix ticket done:*)"))
        );
    }

    #[test]
    fn plan_runs_deny_status_changers_and_both_deny_the_dispatcher_and_decisions() {
        let config = config();
        let denied = |kind| {
            let call = call(kind, &config, &[]);
            let at = position(&call.args, "--disallowedTools");
            call.args[at + 1..position(&call.args, "--allowedTools")].to_vec()
        };
        let plan = denied(RunKind::Plan);
        let research = denied(RunKind::Research);
        for tool in [
            "Bash(nullradix dispatcher:*)",
            "Bash(nullradix research start:*)",
            "Bash(nullradix question answer:*)",
            "Bash(nullradix question discard:*)",
            "Bash(nullradix question reopen:*)",
        ] {
            assert!(plan.contains(&tool.to_owned()), "plan {tool}");
            assert!(research.contains(&tool.to_owned()), "research {tool}");
        }
        for tool in [
            "Bash(nullradix ticket move:*)",
            "Bash(nullradix ticket accept:*)",
            "Bash(nullradix ticket return:*)",
            "Bash(nullradix ticket release:*)",
            "Bash(nullradix plan start:*)",
            "Bash(nullradix plan write:*)",
            "Bash(nullradix plan claim:*)",
            "Bash(nullradix plan release:*)",
            "Bash(nullradix plan next:*)",
        ] {
            assert!(plan.contains(&tool.to_owned()), "plan {tool}");
            assert!(!research.contains(&tool.to_owned()), "research {tool}");
        }
    }

    #[test]
    fn a_plan_run_saves_with_plan_import_and_reads_questions_and_diffs() {
        for tool in [
            "Bash(nullradix plan import:*)",
            "Bash(nullradix question list:*)",
            "Bash(nullradix question show:*)",
            "Bash(nullradix ticket comment:*)",
            "Bash(git diff:*)",
        ] {
            assert!(PLANNING_TOOLS.contains(&tool), "{tool}");
        }
        assert!(!PLANNING_TOOLS.contains(&"Bash(nullradix plan write:*)"));
        assert!(!PLANNING_TOOLS.contains(&"Bash(nullradix comment:*)"));
    }

    #[test]
    fn a_stored_thinking_off_changes_nothing_in_the_call() {
        let mut config = config();
        let plain = call(RunKind::Work, &config, &[]);
        config.profiles[1].thinking = Thinking::Off;
        let stored = call(RunKind::Work, &config, &[]);
        assert_eq!(stored.env, plain.env);
        assert_eq!(stored.args, plain.args);
        assert!(!stored.env.set.contains_key("MAX_THINKING_TOKENS"));
    }

    #[test]
    fn the_profile_model_wins_over_the_general_one() {
        let mut config = config();
        config.claude.model = Some(String::from("haiku"));
        let mut profile = config.profile("medium").unwrap().clone();
        profile.model = None;
        profile.effort = None;
        assert_eq!(
            effective_model(&config.claude, &profile).as_deref(),
            Some("haiku")
        );
        assert_eq!(effective_effort(&config.claude, &profile), None);
        profile.model = Some(String::from("opus"));
        assert_eq!(
            effective_model(&config.claude, &profile).as_deref(),
            Some("opus")
        );
    }

    #[test]
    fn haiku_gets_no_effort_even_when_the_profile_names_one() {
        let mut config = config();
        let mut profile = config.profile("medium").unwrap().clone();
        profile.effort = Some(String::from("high"));
        profile.model = Some(String::from("opus"));
        assert_eq!(
            effective_effort(&config.claude, &profile).as_deref(),
            Some("high")
        );
        for model in ["haiku", "claude-haiku-4-5"] {
            profile.model = Some(String::from(model));
            assert_eq!(effective_effort(&config.claude, &profile), None, "{model}");
            let args = build(&input(
                &config.claude,
                &profile,
                RunKind::Work,
                Some("ARC-0001"),
                None,
                None,
            ))
            .args;
            assert!(args.contains(&String::from(model)), "{args:?}");
            assert!(!args.contains(&String::from("--effort")), "{args:?}");
        }
        // the general model counts when the profile names none
        profile.model = None;
        config.claude.model = Some(String::from("haiku"));
        assert_eq!(effective_effort(&config.claude, &profile), None);
    }

    #[test]
    fn the_environment_follows_the_subscription_account_and_ticket() {
        let mut config = config();
        let profile = config.profile("medium").unwrap().clone();
        let env = build(&input(
            &config.claude,
            &profile,
            RunKind::Work,
            Some("ARC-0001"),
            Some("/accounts/a"),
            Some("C:/Git/bin/bash.exe"),
        ))
        .env;
        assert_eq!(env.set["NULLRADIX_TICKET"], "ARC-0001");
        assert_eq!(env.set["NULLRADIX_RUN"], "run-1");
        assert_eq!(env.set["CLAUDE_CONFIG_DIR"], "/accounts/a");
        assert!(
            env.remove
                .contains(&String::from("CLAUDE_CODE_OAUTH_TOKEN"))
        );
        assert_eq!(env.set["CLAUDE_CODE_USE_POWERSHELL_TOOL"], "0");
        assert_eq!(env.set["CLAUDE_CODE_GIT_BASH_PATH"], "C:/Git/bin/bash.exe");
        for name in [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "NULLRADIX_SESSION",
            "CLAUDECODE",
        ] {
            assert!(env.remove.contains(&String::from(name)), "{name}");
        }
        assert_eq!(env.defaults["BASH_DEFAULT_TIMEOUT_MS"], "900000");
        assert_eq!(env.defaults["BASH_MAX_TIMEOUT_MS"], "1800000");

        let research = build(&input(
            &config.claude,
            &profile,
            RunKind::Research,
            Some("ARC-0001"),
            None,
            None,
        ))
        .env;
        assert!(!research.set.contains_key("NULLRADIX_TICKET"));
        assert!(research.remove.contains(&String::from("NULLRADIX_TICKET")));
        assert!(!research.set.contains_key("CLAUDE_CONFIG_DIR"));
        assert!(
            !research
                .remove
                .contains(&String::from("CLAUDE_CODE_OAUTH_TOKEN"))
        );
        assert!(!research.set.contains_key("CLAUDE_CODE_GIT_BASH_PATH"));

        config.claude.use_subscription = false;
        let api_key = build(&input(
            &config.claude,
            &profile,
            RunKind::Work,
            None,
            None,
            None,
        ))
        .env;
        assert!(!api_key.remove.contains(&String::from("ANTHROPIC_API_KEY")));
    }

    fn draft_call(
        config: &DispatcherConfig,
        profile: &Profile,
        config_dir: Option<&str>,
    ) -> Invocation {
        draft(&DraftInvocationInput {
            claude: &config.claude,
            profile,
            memory_plugin: "nullradix",
            run_id: "run-9",
            config_dir,
            git_bash: None,
        })
    }

    #[test]
    fn a_draft_run_answers_in_one_turn_without_tools_in_the_fixed_order() {
        let mut config = config();
        config.claude.permission_mode = Some(String::from("bypassPermissions"));
        let profile = config.profile("medium").unwrap();
        let call = draft_call(&config, profile, None);
        assert_eq!(call.program, "claude");
        let mut expected: Vec<String> = [
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--max-turns",
            "1",
            "--model",
            "opus",
            "--effort",
            "high",
            "--tools",
            "",
            "--strict-mcp-config",
            "--permission-mode",
            "default",
            "--disallowedTools",
            "Bash",
            "Edit",
            "Write",
            "MultiEdit",
            "NotebookEdit",
            "WebFetch",
            "WebSearch",
            "Task",
            "Agent",
            "PowerShell",
        ]
        .map(String::from)
        .into();
        expected.extend(memory_denied_tools("nullradix", RunKind::Plan));
        assert_eq!(call.args, expected);
        assert_eq!(call.timeout, Duration::from_mins(5));
    }

    #[test]
    fn a_draft_run_has_no_built_in_tool_and_no_mcp_server() {
        let config = config();
        let profile = config.profile("medium").unwrap();
        let args = draft_call(&config, profile, None).args;
        let tools = args.iter().position(|arg| arg == "--tools").unwrap();
        assert_eq!(args[tools + 1], "", "{args:?}");
        assert_eq!(args.iter().filter(|arg| *arg == "--tools").count(), 1);
        assert!(
            args.contains(&String::from("--strict-mcp-config")),
            "{args:?}"
        );
        assert!(!args.contains(&String::from("--mcp-config")), "{args:?}");
        let denied = args
            .iter()
            .position(|arg| arg == "--disallowedTools")
            .unwrap();
        assert!(tools < denied, "{args:?}");
        for tool in ["Agent", "PowerShell", "Task", "Bash"] {
            assert!(args[denied..].contains(&String::from(tool)), "{tool}");
        }
    }

    #[test]
    fn a_draft_run_allows_no_tool_and_ignores_the_general_settings() {
        let config = config();
        let profile = config.profile("medium").unwrap();
        let args = draft_call(&config, profile, None).args;
        assert!(!args.contains(&String::from("--allowedTools")), "{args:?}");
        assert!(!args.contains(&String::from("--add-dir=x")), "{args:?}");
        assert!(!args.contains(&String::from("acceptEdits")), "{args:?}");
        assert!(!args.contains(&String::from("Read")), "{args:?}");
    }

    #[test]
    fn a_draft_run_takes_the_model_and_effort_of_its_profile() {
        let mut config = config();
        let mut profile = config.profile("medium").unwrap().clone();
        profile.model = Some(String::from("sonnet"));
        profile.effort = Some(String::from("low"));
        let args = draft_call(&config, &profile, None).args;
        assert_eq!(args[position(&args, "--model") + 1], "sonnet");
        assert_eq!(args[position(&args, "--effort") + 1], "low");
        profile.model = None;
        profile.effort = None;
        config.claude.model = Some(String::from("opus"));
        config.claude.effort = Some(String::from("max"));
        let args = draft_call(&config, &profile, None).args;
        assert_eq!(args[position(&args, "--model") + 1], "opus");
        assert_eq!(args[position(&args, "--effort") + 1], "max");
    }

    #[test]
    fn a_draft_run_on_haiku_gets_no_effort() {
        let config = config();
        let mut profile = config.profile("medium").unwrap().clone();
        profile.model = Some(String::from("haiku"));
        profile.effort = Some(String::from("high"));
        let args = draft_call(&config, &profile, None).args;
        assert_eq!(args[position(&args, "--model") + 1], "haiku");
        assert!(!args.contains(&String::from("--effort")), "{args:?}");
    }

    #[test]
    fn a_draft_run_environment_has_the_account_the_run_and_no_ticket() {
        let mut config = config();
        let profile = config.profile("medium").unwrap().clone();
        let env = draft_call(&config, &profile, Some("/accounts/a")).env;
        assert_eq!(env.set["CLAUDE_CONFIG_DIR"], "/accounts/a");
        assert_eq!(env.set["NULLRADIX_RUN"], "run-9");
        for name in [
            "CLAUDE_CODE_OAUTH_TOKEN",
            "NULLRADIX_TICKET",
            "NULLRADIX_SESSION",
            "CLAUDECODE",
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
        ] {
            assert!(env.remove.contains(&String::from(name)), "{name}");
        }
        assert!(!env.set.contains_key("NULLRADIX_TICKET"));

        let none = draft_call(&config, &profile, None).env;
        assert!(!none.set.contains_key("CLAUDE_CONFIG_DIR"));
        assert!(
            !none
                .remove
                .contains(&String::from("CLAUDE_CODE_OAUTH_TOKEN"))
        );

        config.claude.use_subscription = false;
        let api_key = draft_call(&config, &profile, None).env;
        assert!(!api_key.remove.contains(&String::from("ANTHROPIC_API_KEY")));
    }

    #[test]
    fn a_draft_run_and_a_work_run_share_one_environment() {
        let config = config();
        let profile = config.profile("medium").unwrap().clone();
        let work = build(&input(
            &config.claude,
            &profile,
            RunKind::Work,
            None,
            Some("/accounts/a"),
            Some("C:/Git/bin/bash.exe"),
        ))
        .env;
        let draft = draft(&DraftInvocationInput {
            claude: &config.claude,
            profile: &profile,
            memory_plugin: "nullradix",
            run_id: "run-1",
            config_dir: Some("/accounts/a"),
            git_bash: Some("C:/Git/bin/bash.exe"),
        })
        .env;
        assert_eq!(draft, work);
    }

    fn team_input<'a>(
        kind: RunKind,
        config: &'a DispatcherConfig,
        team: Option<TeamSeat<'a>>,
    ) -> InvocationInput<'a> {
        InvocationInput {
            kind,
            claude: &config.claude,
            profile: config.profile("medium").unwrap(),
            extra_tools: &[],
            memory_plugin: "nullradix",
            ticket_key: Some("ARC-0001"),
            run_id: "run-1",
            config_dir: None,
            git_bash: None,
            team,
        }
    }

    fn team_call(
        kind: RunKind,
        config: &DispatcherConfig,
        team: Option<TeamSeat<'_>>,
    ) -> Invocation {
        build(&team_input(kind, config, team))
    }

    fn seat(role: TeamRole, part: Option<&str>) -> TeamSeat<'_> {
        TeamSeat { role, part }
    }

    /// The tools after `option`, up to the next option.
    fn listed<'a>(call: &'a Invocation, option: &str) -> &'a [String] {
        let start = position(&call.args, option) + 1;
        let end = call.args[start..]
            .iter()
            .position(|arg| arg.starts_with("--"))
            .map_or(call.args.len(), |at| start + at);
        &call.args[start..end]
    }

    fn mcp(tool: &str) -> String {
        format!("mcp__plugin_nullradix_memory__{tool}")
    }

    #[test]
    fn review_and_orchestrate_runs_get_no_edit_and_no_write() {
        let defaults = DispatcherConfig::default();
        for (kind, role, answer, other) in [
            (
                RunKind::Orchestrate,
                TeamRole::Orchestrator,
                TEAM_SPLIT_TOOL,
                TEAM_REVIEW_TOOL,
            ),
            (
                RunKind::Review,
                TeamRole::Reviewer,
                TEAM_REVIEW_TOOL,
                TEAM_SPLIT_TOOL,
            ),
        ] {
            // the user's own list allows everything; the denials still hold
            let mut loose = defaults.clone();
            loose.claude.allowed_tools = vec![String::from("Edit"), String::from("Write")];
            let call = team_call(kind, &loose, Some(seat(role, None)));
            let allowed = listed(&call, "--allowedTools");
            let denied = listed(&call, "--disallowedTools");
            for tool in [
                "Edit",
                "Write",
                "MultiEdit",
                "NotebookEdit",
                "Write(./research.json)",
                "Edit(./research.json)",
                "Bash(nullradix research submit:*)",
            ] {
                assert!(!allowed.contains(&tool.to_owned()), "{kind:?} {tool}");
            }
            for tool in ["Edit", "Write", "MultiEdit", "Bash(git commit:*)"] {
                assert!(denied.contains(&tool.to_owned()), "{kind:?} {tool}");
            }
            for tool in ["Read", "Grep", "Bash(git diff:*)", answer] {
                assert!(allowed.contains(&tool.to_owned()), "{kind:?} {tool}");
            }
            assert!(allowed.contains(&mcp("team_read")), "{kind:?}");
            // another role's answer is denied, and so are ticket and memory writes
            for tool in [other, TEAM_REPORT_TOOL, "Bash(nullradix ticket set:*)"] {
                assert!(denied.contains(&tool.to_owned()), "{kind:?} {tool}");
            }
            for tool in [
                "Bash(nullradix ticket done:*)",
                "Bash(nullradix ticket comment:*)",
            ] {
                assert!(denied.contains(&tool.to_owned()), "{kind:?} {tool}");
            }
            for tool in ["memory_propose", "memory_journal_append"] {
                assert!(denied.contains(&mcp(tool)), "{kind:?} {tool}");
                assert!(!allowed.contains(&mcp(tool)), "{kind:?} {tool}");
            }
            assert_eq!(
                call.args[position(&call.args, "--permission-mode") + 1],
                RESTRICTED_PERMISSION_MODE
            );
        }
    }

    #[test]
    fn builders_keep_the_full_tools_of_a_work_run() {
        let config = DispatcherConfig::default();
        let plain = team_call(RunKind::Work, &config, None);
        let builder = team_call(
            RunKind::Work,
            &config,
            Some(seat(TeamRole::Builder, Some("2"))),
        );
        let denied = listed(&builder, "--disallowedTools");
        // the denials of a work run, and the answers of the other roles on top
        assert_eq!(denied[..WORK_DENIED_TOOLS.len()], WORK_DENIED_TOOLS);
        for tool in [
            TEAM_SPLIT_TOOL.to_owned(),
            TEAM_REVIEW_TOOL.to_owned(),
            TEAM_STOP_TOOL.to_owned(),
            TEAM_RESUME_TOOL.to_owned(),
            TEAM_BY_DEFAULT_TOOL.to_owned(),
            mcp("team_split"),
            mcp("team_review"),
        ] {
            assert!(denied.contains(&tool), "{tool}");
        }
        assert!(!denied.contains(&TEAM_REPORT_TOOL.to_owned()));
        assert!(!denied.contains(&mcp("team_report")));
        assert_eq!(listed(&plain, "--disallowedTools"), WORK_DENIED_TOOLS);
        // the ticket is not the builder's: it never changes status, plan, owner or comments
        for tool in TEAM_BUILDER_DENIED_TOOLS {
            assert!(denied.contains(&tool.to_owned()), "{tool}");
        }
        assert!(!denied.contains(&String::from("Bash(nullradix question add:*)")));
        assert!(!denied.contains(&String::from("Bash(nullradix ticket show:*)")));
        assert!(!denied.contains(&String::from("Edit")));
        assert!(!denied.contains(&String::from("Write")));
        let allowed = listed(&builder, "--allowedTools");
        for tool in ["Edit", "Write", &mcp("memory_propose")] {
            assert!(allowed.contains(&tool.to_owned()), "{tool}");
        }
        // what the plain work run has, and the team tools of a builder on top
        for tool in listed(&plain, "--allowedTools") {
            assert!(allowed.contains(tool), "{tool}");
        }
        for tool in [
            mcp("team_report"),
            mcp("team_post"),
            TEAM_REPORT_TOOL.to_owned(),
        ] {
            assert!(allowed.contains(&tool), "{tool}");
        }
        assert!(!allowed.contains(&mcp("team_split")));
        assert!(!allowed.contains(&mcp("team_review")));
        assert_eq!(
            builder.args[position(&builder.args, "--permission-mode") + 1],
            "acceptEdits"
        );
    }

    #[test]
    fn a_conflict_merge_of_the_orchestrator_stays_a_merge_run_with_the_channel() {
        let config = DispatcherConfig::default();
        let plain = team_call(RunKind::Merge, &config, None);
        let merge = team_call(
            RunKind::Merge,
            &config,
            Some(seat(TeamRole::Orchestrator, Some("2"))),
        );
        assert_eq!(listed(&plain, "--disallowedTools"), WORK_DENIED_TOOLS);
        // the ticket is not the resolver's: no status, plan or comment commands, no other answer
        let denied = listed(&merge, "--disallowedTools");
        assert_eq!(denied[..WORK_DENIED_TOOLS.len()], WORK_DENIED_TOOLS);
        for tool in TEAM_BUILDER_DENIED_TOOLS {
            assert!(denied.contains(&tool.to_owned()), "{tool}");
        }
        for tool in [
            TEAM_SPLIT_TOOL.to_owned(),
            TEAM_REVIEW_TOOL.to_owned(),
            TEAM_REPORT_TOOL.to_owned(),
            TEAM_STOP_TOOL.to_owned(),
            TEAM_RESUME_TOOL.to_owned(),
            mcp("team_split"),
            mcp("team_review"),
            mcp("team_report"),
        ] {
            assert!(denied.contains(&tool), "{tool}");
        }
        // it still edits and commits in the ticket folder
        for tool in ["Edit", "Write", "Bash(git commit:*)"] {
            assert!(!denied.contains(&tool.to_owned()), "{tool}");
        }
        let allowed = listed(&merge, "--allowedTools");
        for tool in listed(&plain, "--allowedTools") {
            assert!(allowed.contains(tool), "{tool}");
        }
        assert!(allowed.contains(&String::from("Edit")));
        assert!(allowed.contains(&String::from("Bash(git merge:*)")));
        assert!(allowed.contains(&mcp("team_post")));
        assert!(allowed.contains(&mcp("team_read")));
        // the conflict merge answers nowhere
        for tool in [
            mcp("team_split"),
            mcp("team_review"),
            mcp("team_report"),
            TEAM_SPLIT_TOOL.to_owned(),
            TEAM_REVIEW_TOOL.to_owned(),
            TEAM_REPORT_TOOL.to_owned(),
        ] {
            assert!(!allowed.contains(&tool), "{tool}");
        }
    }

    const TEAM_READ_RUNS: [(RunKind, TeamRole); 2] = [
        (RunKind::Orchestrate, TeamRole::Orchestrator),
        (RunKind::Review, TeamRole::Reviewer),
    ];

    /// Every rule `Bash(<program> <command>:*)` is denied to the orchestrate and review runs.
    fn assert_team_read_denies(program: &str, commands: &[&str]) {
        let config = DispatcherConfig::default();
        for (kind, role) in TEAM_READ_RUNS {
            let call = team_call(kind, &config, Some(seat(role, None)));
            let denied = listed(&call, "--disallowedTools");
            for command in commands {
                let tool = format!("Bash({program} {command}:*)");
                assert!(denied.contains(&tool), "{kind:?} {tool}");
            }
        }
    }

    #[test]
    fn orchestrate_and_review_runs_deny_the_work_run_denials() {
        let config = DispatcherConfig::default();
        for (kind, role) in TEAM_READ_RUNS {
            let call = team_call(kind, &config, Some(seat(role, None)));
            let denied = listed(&call, "--disallowedTools");
            for tool in WORK_DENIED_TOOLS {
                assert!(denied.contains(&tool.to_owned()), "{kind:?} {tool}");
            }
            // global flags before or after the subcommand
            for tool in [
                "Bash(nullradix --home:*)",
                "Bash(nullradix --home=*)",
                "Bash(nullradix --profile:*)",
                "Bash(nullradix --profile=*)",
                "Bash(nullradix * --home*)",
                "Bash(nullradix * --profile*)",
            ] {
                assert!(denied.contains(&tool.to_owned()), "{kind:?} {tool}");
            }
        }
    }

    #[test]
    fn orchestrate_and_review_runs_deny_the_commands_of_the_app_that_write() {
        assert_team_read_denies(
            "nullradix",
            &[
                "step",
                "question comment",
                "ticket merge",
                "stop",
                "doc",
                "budget",
                "project",
                "backup",
                "team stop",
                "team resume",
                "team by-default",
            ],
        );
        // writes of the subcommand families that are no family of their own
        assert_team_read_denies(
            "nullradix",
            &[
                "ticket create",
                "note promote",
                "note drop",
                "question link",
                "question depends",
                "board create",
                "board rename",
                "board use",
                "board repo",
                "session favorite",
                "session unfavorite",
                "mcp",
            ],
        );
    }

    #[test]
    fn orchestrate_and_review_runs_deny_the_git_commands_that_write() {
        // what changes the repository, its refs or its configuration
        assert_team_read_denies(
            "git",
            &[
                "restore",
                "stash",
                "clean",
                "branch -D",
                "branch -d",
                "update-ref",
                "apply",
                "cherry-pick",
                "config",
                "checkout",
                "switch",
                "reset",
                "commit",
                "push",
                "merge",
                "rebase",
            ],
        );
        // what moves refs, the index, the tree or the remote state
        assert_team_read_denies(
            "git",
            &[
                "branch",
                "remote",
                "update-index",
                "add",
                "rm",
                "mv",
                "tag",
                "worktree",
                "revert",
                "am",
                "pull",
                "fetch",
                "notes",
                "symbolic-ref",
                "gc",
                "reflog",
                "replace",
                "filter-branch",
                "prune",
            ],
        );
    }

    #[test]
    fn orchestrate_and_review_runs_deny_the_global_options_of_git() {
        let config = DispatcherConfig::default();
        for (kind, role) in TEAM_READ_RUNS {
            let call = team_call(kind, &config, Some(seat(role, None)));
            let denied = listed(&call, "--disallowedTools");
            assert!(denied.contains(&"Bash(git -*)".to_owned()), "{kind:?}");
        }
    }

    #[test]
    fn orchestrate_and_review_runs_list_no_rule_twice_and_keep_the_reads_open() {
        let config = DispatcherConfig::default();
        for (kind, role) in TEAM_READ_RUNS {
            let call = team_call(kind, &config, Some(seat(role, None)));
            let denied = listed(&call, "--disallowedTools");
            let allowed = listed(&call, "--allowedTools");
            let mut sorted = denied.to_vec();
            sorted.sort();
            sorted.dedup();
            assert_eq!(sorted.len(), denied.len(), "{kind:?}");
            for tool in [
                "Bash(nullradix question show:*)",
                "Bash(nullradix ticket show:*)",
                "Bash(nullradix team say:*)",
                "Bash(git log:*)",
                "Bash(git show:*)",
                "Bash(git diff:*)",
            ] {
                assert!(allowed.contains(&tool.to_owned()), "{kind:?} {tool}");
                assert!(!denied.contains(&tool.to_owned()), "{kind:?} {tool}");
            }
        }
    }

    #[test]
    fn orchestrate_and_review_runs_deny_the_mcp_answers_of_the_other_roles() {
        let config = DispatcherConfig::default();
        let cases = [
            (
                RunKind::Orchestrate,
                TeamRole::Orchestrator,
                ["team_split"],
                ["team_review", "team_report"],
            ),
            (
                RunKind::Review,
                TeamRole::Reviewer,
                ["team_review"],
                ["team_split", "team_report"],
            ),
        ];
        for (kind, role, own, others) in cases {
            let call = team_call(kind, &config, Some(seat(role, None)));
            let denied = listed(&call, "--disallowedTools");
            let allowed = listed(&call, "--allowedTools");
            for tool in own {
                assert!(allowed.contains(&mcp(tool)), "{kind:?} {tool}");
                assert!(!denied.contains(&mcp(tool)), "{kind:?} {tool}");
            }
            for tool in others {
                assert!(denied.contains(&mcp(tool)), "{kind:?} {tool}");
                assert!(!allowed.contains(&mcp(tool)), "{kind:?} {tool}");
            }
        }
    }

    #[test]
    fn a_seat_fits_its_kind_of_run() {
        let fits = [
            (TeamRole::Orchestrator, RunKind::Orchestrate),
            (TeamRole::Orchestrator, RunKind::Merge),
            (TeamRole::Reviewer, RunKind::Review),
            (TeamRole::Builder, RunKind::Work),
        ];
        let roles = [
            TeamRole::Orchestrator,
            TeamRole::Builder,
            TeamRole::Reviewer,
        ];
        let kinds = [
            RunKind::Work,
            RunKind::Merge,
            RunKind::Research,
            RunKind::Plan,
            RunKind::Orchestrate,
            RunKind::Review,
            RunKind::Manage,
        ];
        for role in roles {
            for kind in kinds {
                assert_eq!(
                    seat_fits(role, kind),
                    fits.contains(&(role, kind)),
                    "{role:?} {kind:?}"
                );
            }
        }
    }

    #[test]
    fn a_seat_that_does_not_fit_gets_the_channel_and_no_answer() {
        for role in [
            TeamRole::Orchestrator,
            TeamRole::Builder,
            TeamRole::Reviewer,
        ] {
            let tools = seat_tools("nullradix", role, false);
            assert_eq!(tools.len(), 4, "{role:?}");
            for tool in [mcp("team_read"), mcp("team_post")] {
                assert!(tools.contains(&tool), "{role:?} {tool}");
            }
            for tool in [mcp("team_split"), mcp("team_review"), mcp("team_report")] {
                assert!(!tools.contains(&tool), "{role:?} {tool}");
            }
            assert!(!tools.contains(&TEAM_REPORT_TOOL.to_owned()), "{role:?}");
        }
    }

    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "does not fit")]
    fn a_seat_that_does_not_fit_is_a_programming_error() {
        let config = DispatcherConfig::default();
        let _ = team_call(
            RunKind::Review,
            &config,
            Some(seat(TeamRole::Orchestrator, None)),
        );
    }

    #[test]
    fn a_seat_that_does_not_fit_leaves_a_run_without_its_answer_tool_in_any_build() {
        let config = DispatcherConfig::default();
        for (kind, role) in [
            (RunKind::Review, TeamRole::Orchestrator),
            (RunKind::Orchestrate, TeamRole::Builder),
            (RunKind::Work, TeamRole::Reviewer),
            (RunKind::Merge, TeamRole::Builder),
        ] {
            let input = team_input(kind, &config, Some(seat(role, None)));
            assert!(!seat_ok(&input), "{kind:?} {role:?}");
            let allowed = allowed_tools_with(&input, false);
            for tool in [
                mcp("team_split"),
                mcp("team_review"),
                mcp("team_report"),
                TEAM_SPLIT_TOOL.to_owned(),
                TEAM_REVIEW_TOOL.to_owned(),
                TEAM_REPORT_TOOL.to_owned(),
            ] {
                assert!(!allowed.contains(&tool), "{kind:?} {role:?} {tool}");
            }
            // the same run with a fitting seat does answer
            let fitting = allowed_tools_with(&team_input(kind, &config, None), true);
            assert_eq!(
                fitting.contains(&mcp("team_split")),
                kind == RunKind::Orchestrate
            );
        }
    }

    #[test]
    fn a_seat_that_does_not_fit_exports_no_team_variables() {
        let config = DispatcherConfig::default();
        let input = team_input(
            RunKind::Review,
            &config,
            Some(seat(TeamRole::Builder, Some("2"))),
        );
        let env = env(&input);
        assert!(!env.set.contains_key("NULLRADIX_TEAM_ROLE"));
        assert!(!env.set.contains_key("NULLRADIX_TEAM_PART"));
        assert!(env.remove.contains(&String::from("NULLRADIX_TEAM_ROLE")));
        assert!(env.remove.contains(&String::from("NULLRADIX_TEAM_PART")));
    }

    #[cfg(not(debug_assertions))]
    #[test]
    fn a_seat_that_does_not_fit_leaves_a_run_without_its_answer_tool() {
        let config = DispatcherConfig::default();
        for (kind, role) in [
            (RunKind::Review, TeamRole::Orchestrator),
            (RunKind::Orchestrate, TeamRole::Builder),
            (RunKind::Work, TeamRole::Reviewer),
        ] {
            let call = team_call(kind, &config, Some(seat(role, None)));
            let allowed = listed(&call, "--allowedTools");
            for tool in [
                mcp("team_split"),
                mcp("team_review"),
                mcp("team_report"),
                TEAM_SPLIT_TOOL.to_owned(),
                TEAM_REVIEW_TOOL.to_owned(),
                TEAM_REPORT_TOOL.to_owned(),
            ] {
                assert!(!allowed.contains(&tool), "{kind:?} {role:?} {tool}");
            }
        }
    }

    #[test]
    fn member_runs_carry_the_team_environment() {
        let config = DispatcherConfig::default();
        let cases = [
            (
                RunKind::Orchestrate,
                TeamRole::Orchestrator,
                None,
                "orchestrator",
            ),
            (RunKind::Review, TeamRole::Reviewer, None, "reviewer"),
            (RunKind::Work, TeamRole::Builder, Some("3-r2"), "builder"),
        ];
        for (kind, role, part, name) in cases {
            let env = team_call(kind, &config, Some(seat(role, part))).env;
            assert_eq!(
                env.set.get("NULLRADIX_TEAM_ROLE").map(String::as_str),
                Some(name)
            );
            assert_eq!(env.set.get("NULLRADIX_TEAM_PART").map(String::as_str), part);
            assert_eq!(
                part.is_none(),
                env.remove.contains(&String::from("NULLRADIX_TEAM_PART"))
            );
            assert!(!env.remove.contains(&String::from("NULLRADIX_TEAM_ROLE")));
        }
        // a run of no team never inherits the variables of the daemon
        let env = team_call(RunKind::Work, &config, None).env;
        assert!(!env.set.contains_key("NULLRADIX_TEAM_ROLE"));
        assert!(!env.set.contains_key("NULLRADIX_TEAM_PART"));
        assert!(env.remove.contains(&String::from("NULLRADIX_TEAM_ROLE")));
        assert!(env.remove.contains(&String::from("NULLRADIX_TEAM_PART")));
    }
}
