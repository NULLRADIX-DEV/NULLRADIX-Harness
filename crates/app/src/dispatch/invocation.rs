//! Builds the `claude -p` call of a run from the configuration; the prompt goes over stdin.

use std::time::Duration;

use nullradix_domain::{
    AgentKind, ClaudeSettings, DispatcherConfig, Profile, RunAgent, RunKind, memory_denied_tools,
    memory_tools,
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
        RunKind::Work | RunKind::Merge => strings(&WORK_DENIED_TOOLS),
        RunKind::Research | RunKind::Orchestrate | RunKind::Review | RunKind::Manage => {
            strings(&RESEARCH_DENIED_TOOLS)
        }
        RunKind::Plan => {
            let mut denied = strings(&RESEARCH_DENIED_TOOLS);
            denied.extend(strings(&PLANNING_ONLY_DENIED_TOOLS));
            denied
        }
    };
    denied.extend(memory_denied_tools(input.memory_plugin, input.kind));
    denied
}

fn allowed_tools(input: &InvocationInput<'_>) -> Vec<String> {
    let mut tools = match input.kind {
        RunKind::Research | RunKind::Orchestrate | RunKind::Review | RunKind::Manage => {
            strings(&RESEARCH_TOOLS)
        }
        RunKind::Plan => strings(&PLANNING_TOOLS),
        RunKind::Work => input.claude.allowed_tools.clone(),
        RunKind::Merge => {
            let mut tools = input.claude.allowed_tools.clone();
            tools.extend(strings(&MERGE_SESSION_TOOLS));
            tools
        }
    };
    let memory = memory_tools(input.memory_plugin, input.kind, &input.claude.allowed_tools);
    for tool in input.extra_tools.iter().chain(&memory) {
        if !tools.contains(tool) {
            tools.push(tool.clone());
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
    run_id: &'a str,
    config_dir: Option<&'a str>,
    git_bash: Option<&'a str>,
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
}
