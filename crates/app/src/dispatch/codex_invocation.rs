//! Builds the `codex exec` call of a run from the configuration; the prompt goes over stdin.

use std::fmt::Write as _;
use std::path::Path;
use std::time::Duration;

use nullradix_domain::{AgentKind, CodexModel, CodexSettings, Profile, RunKind};

use super::invocation::{DRAFT_TIMEOUT, Invocation, TeamSeat, set_team_env};
use crate::hooks::{SESSION_VAR, TICKET_VAR};
use crate::runs::RunEnv;

/// The model name that leaves the choice to Codex.
const DEFAULT_MODEL: &str = "default";
const RUN_VAR: &str = "NULLRADIX_RUN";
const HOME_VAR: &str = "NULLRADIX_HOME";
const PROFILE_VAR: &str = "NULLRADIX_PROFILE";
/// The name the NULLRADIX memory server has in the Codex configuration.
const MCP_SERVER: &str = "nullradix";
/// What Codex must not take from the daemon's environment: the login of the folder wins.
const CREDENTIAL_VARS: [&str; 3] = ["OPENAI_API_KEY", "CODEX_API_KEY", "CODEX_ACCESS_TOKEN"];

/// What a Codex run may touch on the machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodexSandbox {
    ReadOnly,
    DangerFullAccess,
}

impl CodexSandbox {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::DangerFullAccess => "danger-full-access",
        }
    }

    /// Work and merge runs change the checkout; every other kind only reads it.
    #[must_use]
    pub const fn of_kind(kind: RunKind) -> Self {
        if kind.is_restricted() {
            Self::ReadOnly
        } else {
            Self::DangerFullAccess
        }
    }
}

/// Everything one run's Codex call depends on.
#[derive(Debug, Clone, Copy)]
pub struct CodexInvocationInput<'a> {
    pub kind: RunKind,
    pub codex: &'a CodexSettings,
    pub profile: &'a Profile,
    /// Program that serves the NULLRADIX memory tools as `<program> mcp`.
    pub mcp_program: &'a str,
    /// Ticket key for the ticket variable; research runs have none.
    pub ticket_key: Option<&'a str>,
    /// Data folder and profile of this daemon; Codex hides its own environment from the server.
    pub daemon_home: Option<&'a str>,
    pub daemon_profile: Option<&'a str>,
    pub run_id: &'a str,
    pub cwd: &'a Path,
    /// Folder of the chosen account (`CODEX_HOME`); none keeps Codex's own home.
    pub codex_home: Option<&'a str>,
    /// The models of the chosen account's home; the effort of the run follows its model.
    pub codex_models: &'a [CodexModel],
    /// The memory text a Claude session reads at its start; it opens the prompt.
    pub session_context: Option<&'a str>,
    /// Set for a member run of a team.
    pub team: Option<TeamSeat<'a>>,
    pub prompt: &'a str,
}

/// Everything the Codex call of a draft run depends on.
#[derive(Debug, Clone, Copy)]
pub struct CodexDraftInput<'a> {
    pub codex: &'a CodexSettings,
    pub profile: &'a Profile,
    pub run_id: &'a str,
    pub cwd: &'a Path,
    pub codex_home: Option<&'a str>,
    /// The models of the chosen account's home, as for any other run.
    pub codex_models: &'a [CodexModel],
    pub prompt: &'a str,
}

/// The call and the text written to its input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexCall {
    pub invocation: Invocation,
    pub stdin: String,
}

/// A TOML basic string, as `-c` reads its value.
fn toml_basic(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if ch.is_control() => {
                let _ = write!(out, "\\u{:04X}", u32::from(ch));
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// A TOML literal string: no escapes, and no `"` for a `cmd` shim to refuse.
fn toml_string(text: &str) -> String {
    if text.contains('\'') || text.chars().any(char::is_control) {
        return toml_basic(text);
    }
    format!("'{text}'")
}

fn config(args: &mut Vec<String>, key: &str, value: &str) {
    args.extend([String::from("-c"), format!("{key}={value}")]);
}

/// The memory server of a run; it gets its own environment, as Codex filters the inherited one.
#[derive(Clone, Copy)]
struct McpServer<'a> {
    program: &'a str,
    ticket_key: Option<&'a str>,
    home: Option<&'a str>,
    profile: Option<&'a str>,
}

fn mcp_keys(args: &mut Vec<String>, server: &McpServer<'_>, run_id: &str) {
    let prefix = format!("mcp_servers.{MCP_SERVER}");
    config(
        args,
        &format!("{prefix}.command"),
        &toml_string(server.program),
    );
    config(args, &format!("{prefix}.args"), "['mcp']");
    let mut env = format!("{RUN_VAR}={}", toml_string(run_id));
    for (name, value) in [
        (TICKET_VAR, server.ticket_key),
        (HOME_VAR, server.home),
        (PROFILE_VAR, server.profile),
    ] {
        if let Some(value) = value.filter(|value| !value.is_empty()) {
            let _ = write!(env, ", {name}={}", toml_string(value));
        }
    }
    config(args, &format!("{prefix}.env"), &format!("{{{env}}}"));
}

/// The model of a run: the profile's, else the general one; `default` names none.
fn model(codex: &CodexSettings, profile: &Profile) -> Option<String> {
    let model = profile.model.as_ref().or(codex.model.as_ref())?;
    (model != DEFAULT_MODEL && !model.is_empty()).then(|| model.clone())
}

/// The effort of a run in Codex's own names.
fn effort(parts: &Parts<'_>) -> Option<String> {
    let level = parts
        .profile
        .effort
        .as_ref()
        .or(parts.codex.effort.as_ref())?;
    let model = model(parts.codex, parts.profile)
        .and_then(|slug| parts.models.iter().find(|model| model.slug == slug));
    Some(AgentKind::Codex.effort(level, model).to_owned())
}

/// What one call is made of, whatever the kind of run.
struct Parts<'a> {
    codex: &'a CodexSettings,
    profile: &'a Profile,
    sandbox: CodexSandbox,
    cwd: &'a Path,
    mcp: Option<McpServer<'a>>,
    models: &'a [CodexModel],
    /// A folder that is no repository needs this.
    skip_repo_check: bool,
    run_id: &'a str,
}

/// Only a full-access run takes extra args; they come before `--`, which guards the prompt mark.
fn args(parts: &Parts<'_>) -> Vec<String> {
    let mut args = vec![
        String::from("--no-daemon"),
        String::from("exec"),
        String::from("--json"),
        String::from("-C"),
        parts.cwd.to_string_lossy().into_owned(),
        String::from("-s"),
        parts.sandbox.as_str().to_owned(),
        String::from("--ignore-user-config"),
    ];
    if parts.skip_repo_check {
        args.push(String::from("--skip-git-repo-check"));
    }
    config(&mut args, "approval_policy", "'never'");
    if let Some(effort) = effort(parts) {
        config(&mut args, "model_reasoning_effort", &toml_string(&effort));
    }
    config(&mut args, "model_reasoning_summary", "'concise'");
    config(&mut args, "project_doc_fallback_filenames", "['CLAUDE.md']");
    config(&mut args, "cli_auth_credentials_store", "'file'");
    if let Some(server) = &parts.mcp {
        mcp_keys(&mut args, server, parts.run_id);
    }
    if let Some(model) = model(parts.codex, parts.profile) {
        args.extend([String::from("-m"), model]);
    }
    if parts.sandbox == CodexSandbox::DangerFullAccess {
        args.extend(parts.codex.extra_args.iter().cloned());
    }
    args.extend([String::from("--"), String::from("-")]);
    args
}

fn env(
    codex_home: Option<&str>,
    run_id: &str,
    ticket_key: Option<&str>,
    team: Option<TeamSeat<'_>>,
) -> RunEnv {
    let mut env = RunEnv::default();
    if let Some(home) = codex_home.filter(|home| !home.is_empty()) {
        env.set.insert(String::from("CODEX_HOME"), home.to_owned());
    }
    env.remove
        .extend(CREDENTIAL_VARS.iter().map(|name| (*name).to_owned()));
    // the daemon may run inside a session; the run is a session of its own
    env.remove.push(SESSION_VAR.to_owned());
    env.remove.push(String::from("CLAUDECODE"));
    env.remove.push(String::from("CLAUDE_CODE_ENTRYPOINT"));
    match ticket_key {
        Some(key) => {
            env.set.insert(TICKET_VAR.to_owned(), key.to_owned());
        }
        None => env.remove.push(TICKET_VAR.to_owned()),
    }
    env.set.insert(RUN_VAR.to_owned(), run_id.to_owned());
    set_team_env(&mut env, team);
    env
}

/// The session context, a blank line, then the prompt.
fn stdin(session_context: Option<&str>, prompt: &str) -> String {
    match session_context
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        Some(context) => format!("{context}\n\n{prompt}"),
        None => prompt.to_owned(),
    }
}

/// The call of a run; pure and tested rule by rule.
#[must_use]
pub fn build(input: &CodexInvocationInput<'_>) -> CodexCall {
    let ticket_key = input.ticket_key.filter(|_| input.kind != RunKind::Research);
    let parts = Parts {
        codex: input.codex,
        profile: input.profile,
        sandbox: CodexSandbox::of_kind(input.kind),
        cwd: input.cwd,
        mcp: Some(McpServer {
            program: input.mcp_program,
            ticket_key,
            home: input.daemon_home,
            profile: input.daemon_profile,
        }),
        models: input.codex_models,
        skip_repo_check: false,
        run_id: input.run_id,
    };
    CodexCall {
        invocation: Invocation {
            program: input.codex.command.clone(),
            args: args(&parts),
            env: env(input.codex_home, input.run_id, ticket_key, input.team),
            timeout: Duration::from_secs(
                u64::try_from(input.profile.timeout_minutes).unwrap_or(0) * 60,
            ),
        },
        stdin: stdin(input.session_context, input.prompt),
    }
}

/// The call of a draft run: read-only, no memory server, answered in the output.
#[must_use]
pub fn draft(input: &CodexDraftInput<'_>) -> CodexCall {
    let parts = Parts {
        codex: input.codex,
        profile: input.profile,
        sandbox: CodexSandbox::ReadOnly,
        cwd: input.cwd,
        mcp: None,
        models: input.codex_models,
        // drafts run in the drafts folder, which is no repository
        skip_repo_check: true,
        run_id: input.run_id,
    };
    CodexCall {
        invocation: Invocation {
            program: input.codex.command.clone(),
            args: args(&parts),
            env: env(input.codex_home, input.run_id, None, None),
            timeout: DRAFT_TIMEOUT,
        },
        stdin: input.prompt.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use nullradix_domain::{
        DispatcherConfig, PromptKind, RolePrompt, TeamRole, Thinking, default_template,
        role_template,
    };
    use strum::IntoEnumIterator;

    use super::*;

    fn profile() -> Profile {
        Profile {
            id: None,
            name: String::from("codex"),
            agent: AgentKind::Codex,
            model: None,
            effort: None,
            max_turns: 80,
            timeout_minutes: 90,
            accounts: Vec::new(),
            fallback: None,
            thinking: Thinking::Default,
        }
    }

    fn config() -> DispatcherConfig {
        let mut config = DispatcherConfig::default();
        config.codex.extra_args = vec![String::from("--search"), String::from("--color=never")];
        config
    }

    fn base<'a>(config: &'a DispatcherConfig, profile: &'a Profile) -> CodexInvocationInput<'a> {
        CodexInvocationInput {
            kind: RunKind::Work,
            codex: &config.codex,
            profile,
            mcp_program: "C:\\bin\\nullradix.exe",
            ticket_key: Some("ARC-0001"),
            daemon_home: None,
            daemon_profile: None,
            run_id: "run-1",
            cwd: Path::new("/work/repo"),
            codex_home: Some("/accounts/codex-1"),
            codex_models: &[],
            session_context: None,
            team: None,
            prompt: "Do the ticket.",
        }
    }

    fn draft_of<'a>(config: &'a DispatcherConfig, profile: &'a Profile) -> CodexCall {
        draft(&CodexDraftInput {
            codex: &config.codex,
            profile,
            run_id: "run-2",
            cwd: Path::new("/drafts"),
            codex_home: Some("/accounts/codex-1"),
            codex_models: &[],
            prompt: "Answer.",
        })
    }

    fn call_with(
        kind: RunKind,
        config: &DispatcherConfig,
        context: Option<&str>,
        mutate: impl FnOnce(&mut Profile),
    ) -> CodexCall {
        let mut profile = profile();
        mutate(&mut profile);
        build(&CodexInvocationInput {
            kind,
            session_context: context,
            ..base(config, &profile)
        })
    }

    fn call(kind: RunKind) -> CodexCall {
        call_with(kind, &config(), None, |_| {})
    }

    fn position(args: &[String], value: &str) -> usize {
        args.iter().position(|arg| arg == value).unwrap()
    }

    fn value_of<'a>(args: &'a [String], key: &str) -> Option<&'a str> {
        args.windows(2)
            .filter(|pair| pair[0] == "-c")
            .find_map(|pair| pair[1].strip_prefix(&format!("{key}=")))
    }

    #[test]
    fn the_call_starts_with_the_fixed_flags_and_the_prompt_comes_over_stdin_last() {
        let call = call(RunKind::Work);
        let args = &call.invocation.args;
        assert_eq!(call.invocation.program, "codex");
        assert_eq!(
            args[..8],
            [
                "--no-daemon",
                "exec",
                "--json",
                "-C",
                "/work/repo",
                "-s",
                "danger-full-access",
                "--ignore-user-config"
            ]
        );
        assert_eq!(args[args.len() - 2..], ["--", "-"]);
        assert_eq!(args.iter().filter(|arg| *arg == "-").count(), 1);
        assert_eq!(call.stdin, "Do the ticket.");
        assert_eq!(call.invocation.timeout, Duration::from_mins(90));
    }

    #[test]
    fn the_account_folder_is_the_codex_home_and_no_api_key_gets_through() {
        let env = call(RunKind::Work).invocation.env;
        assert_eq!(env.set["CODEX_HOME"], "/accounts/codex-1");
        for name in [
            "OPENAI_API_KEY",
            "CODEX_API_KEY",
            "CODEX_ACCESS_TOKEN",
            "NULLRADIX_SESSION",
            "CLAUDECODE",
            "CLAUDE_CODE_ENTRYPOINT",
        ] {
            assert!(env.remove.iter().any(|var| var == name), "{name}");
        }
    }

    #[test]
    fn no_account_folder_or_an_empty_one_leaves_codex_home_alone() {
        let config = config();
        let profile = profile();
        for home in [None, Some("")] {
            let call = build(&CodexInvocationInput {
                codex_home: home,
                ticket_key: None,
                ..base(&config, &profile)
            });
            let env = call.invocation.env;
            assert!(!env.set.contains_key("CODEX_HOME"), "{home:?}");
            assert!(env.remove.contains(&String::from("NULLRADIX_TICKET")));
        }
    }

    #[test]
    fn the_model_default_or_an_empty_one_adds_no_model_flag_and_a_named_model_does() {
        let config = config();
        for model in ["default", ""] {
            let call = call_with(RunKind::Work, &config, None, |profile| {
                profile.model = Some(model.to_owned());
            });
            assert!(
                !call.invocation.args.contains(&String::from("-m")),
                "{model}"
            );
        }
        let named = call_with(RunKind::Work, &config, None, |profile| {
            profile.model = Some(String::from("gpt-6.2-sol"));
        });
        let args = &named.invocation.args;
        assert_eq!(args[position(args, "-m") + 1], "gpt-6.2-sol");
        let mut general = config.clone();
        general.codex.model = Some(String::from("gpt-6.3"));
        let args = call_with(RunKind::Work, &general, None, |_| {})
            .invocation
            .args;
        assert_eq!(args[position(&args, "-m") + 1], "gpt-6.3");
    }

    #[test]
    fn work_and_merge_runs_get_full_access_and_the_others_read_only() {
        for (kind, sandbox) in [
            (RunKind::Work, "danger-full-access"),
            (RunKind::Merge, "danger-full-access"),
            (RunKind::Research, "read-only"),
            (RunKind::Plan, "read-only"),
            (RunKind::Orchestrate, "read-only"),
            (RunKind::Review, "read-only"),
            (RunKind::Manage, "read-only"),
        ] {
            let args = call(kind).invocation.args;
            assert_eq!(args[position(&args, "-s") + 1], sandbox, "{kind:?}");
        }
        let draft = draft_of(&config(), &profile());
        let args = &draft.invocation.args;
        assert_eq!(args[position(args, "-s") + 1], "read-only");
    }

    #[test]
    fn the_memory_server_gets_the_run_and_ticket_in_its_own_environment() {
        let args = call(RunKind::Work).invocation.args;
        assert_eq!(
            value_of(&args, "mcp_servers.nullradix.command"),
            Some("'C:\\bin\\nullradix.exe'")
        );
        assert_eq!(
            value_of(&args, "mcp_servers.nullradix.args"),
            Some("['mcp']")
        );
        assert_eq!(
            value_of(&args, "mcp_servers.nullradix.env"),
            Some("{NULLRADIX_RUN='run-1', NULLRADIX_TICKET='ARC-0001'}")
        );
        let research = call(RunKind::Research);
        assert_eq!(
            value_of(&research.invocation.args, "mcp_servers.nullradix.env"),
            Some("{NULLRADIX_RUN='run-1'}")
        );
        assert!(!research.invocation.env.set.contains_key("NULLRADIX_TICKET"));
        assert_eq!(research.invocation.env.set["NULLRADIX_RUN"], "run-1");
    }

    #[test]
    fn the_daemon_home_and_profile_reach_the_memory_server_only_when_set() {
        let config = config();
        let profile = profile();
        let with = build(&CodexInvocationInput {
            daemon_home: Some("C:\\data\\nullradix"),
            daemon_profile: Some("dev"),
            ..base(&config, &profile)
        });
        assert_eq!(
            value_of(&with.invocation.args, "mcp_servers.nullradix.env"),
            Some(
                "{NULLRADIX_RUN='run-1', NULLRADIX_TICKET='ARC-0001', \
                 NULLRADIX_HOME='C:\\data\\nullradix', NULLRADIX_PROFILE='dev'}"
            )
        );
        let empty = build(&CodexInvocationInput {
            daemon_home: Some(""),
            ..base(&config, &profile)
        });
        let env = value_of(&empty.invocation.args, "mcp_servers.nullradix.env").unwrap();
        assert!(!env.contains("NULLRADIX_HOME") && !env.contains("NULLRADIX_PROFILE"));
    }

    #[test]
    fn a_draft_run_has_no_memory_server_and_its_own_timeout() {
        let draft = draft_of(&config(), &profile());
        let args = &draft.invocation.args;
        assert!(args.iter().all(|arg| !arg.contains("mcp_servers")));
        assert_eq!(draft.invocation.timeout, DRAFT_TIMEOUT);
        assert_eq!(draft.stdin, "Answer.");
        assert_eq!(args[args.len() - 2..], ["--", "-"]);
        let env = &draft.invocation.env;
        assert_eq!(env.set["CODEX_HOME"], "/accounts/codex-1");
        assert!(env.remove.contains(&String::from("NULLRADIX_TICKET")));
        assert!(!env.set.contains_key("NULLRADIX_TICKET"));
    }

    #[test]
    fn only_a_draft_run_skips_the_repository_check() {
        let flag = String::from("--skip-git-repo-check");
        let draft = draft_of(&config(), &profile());
        let args = &draft.invocation.args;
        assert_eq!(
            args[position(args, "--ignore-user-config") + 1],
            flag,
            "right after the config flag"
        );
        for kind in [
            RunKind::Work,
            RunKind::Merge,
            RunKind::Research,
            RunKind::Plan,
        ] {
            assert!(!call(kind).invocation.args.contains(&flag), "{kind:?}");
        }
    }

    #[test]
    fn the_user_config_is_ignored_and_claude_md_is_the_fallback_document() {
        let args = call(RunKind::Work).invocation.args;
        assert!(args.contains(&String::from("--ignore-user-config")));
        assert_eq!(
            value_of(&args, "project_doc_fallback_filenames"),
            Some("['CLAUDE.md']")
        );
        assert_eq!(value_of(&args, "approval_policy"), Some("'never'"));
        assert_eq!(
            value_of(&args, "model_reasoning_summary"),
            Some("'concise'")
        );
        assert_eq!(
            value_of(&args, "cli_auth_credentials_store"),
            Some("'file'")
        );
    }

    fn model_of(slug: &str, efforts: &[&str]) -> CodexModel {
        CodexModel {
            slug: slug.to_owned(),
            name: slug.to_owned(),
            efforts: efforts.iter().map(|effort| (*effort).to_owned()).collect(),
            default_effort: None,
            listed: true,
        }
    }

    fn effort_of(
        models: &[CodexModel],
        model: Option<&str>,
        effort: Option<&str>,
    ) -> Option<String> {
        let config = config();
        let mut profile = profile();
        profile.model = model.map(str::to_owned);
        profile.effort = effort.map(str::to_owned);
        let call = build(&CodexInvocationInput {
            codex_models: models,
            ..base(&config, &profile)
        });
        value_of(&call.invocation.args, "model_reasoning_effort")
            .map(|value| value.trim_matches('\'').to_owned())
    }

    #[test]
    fn max_effort_stays_max_for_a_model_that_lists_it_and_runs_as_xhigh_otherwise() {
        let models = [
            model_of("gpt-6.2-sol", &["low", "xhigh", "max"]),
            model_of("gpt-6-luna", &["low", "xhigh"]),
        ];
        let effort = |model, level| effort_of(&models, model, level);
        assert_eq!(
            effort(Some("gpt-6.2-sol"), Some("max")).as_deref(),
            Some("max")
        );
        assert_eq!(
            effort(Some("gpt-6-luna"), Some("max")).as_deref(),
            Some("xhigh")
        );
        assert_eq!(
            effort(Some("gpt-unknown"), Some("max")).as_deref(),
            Some("xhigh")
        );
        assert_eq!(
            effort(Some("default"), Some("max")).as_deref(),
            Some("xhigh")
        );
        assert_eq!(effort(None, Some("max")).as_deref(), Some("xhigh"));
        assert_eq!(
            effort_of(&[], Some("gpt-6.2-sol"), Some("max")).as_deref(),
            Some("xhigh")
        );
        assert_eq!(
            effort(Some("gpt-6.2-sol"), Some("high")).as_deref(),
            Some("high")
        );
    }

    #[test]
    fn the_model_of_the_codex_settings_decides_max_when_the_profile_names_none() {
        let models = [model_of("gpt-6.2-sol", &["max"])];
        let mut config = config();
        config.codex.model = Some(String::from("gpt-6.2-sol"));
        let mut profile = profile();
        profile.effort = Some(String::from("max"));
        let call = build(&CodexInvocationInput {
            codex_models: &models,
            ..base(&config, &profile)
        });
        assert_eq!(
            value_of(&call.invocation.args, "model_reasoning_effort"),
            Some("'max'")
        );
    }

    #[test]
    fn no_effort_leaves_the_key_out() {
        let mut bare = config();
        bare.codex.effort = None;
        let none = call_with(RunKind::Work, &bare, None, |profile| profile.effort = None);
        assert_eq!(
            value_of(&none.invocation.args, "model_reasoning_effort"),
            None
        );
    }

    #[test]
    fn extra_arguments_of_a_full_access_run_come_before_the_double_dash() {
        let args = call_with(RunKind::Work, &config(), None, |profile| {
            profile.model = Some(String::from("gpt-6.2-sol"));
        })
        .invocation
        .args;
        let dashes = args.len() - 2;
        assert_eq!(args[dashes - 2..dashes], ["--search", "--color=never"]);
        assert_eq!(args[dashes], "--");
        assert!(position(&args, "-m") < position(&args, "--search"));
    }

    #[test]
    fn a_read_only_run_ignores_the_extra_arguments_that_could_widen_the_sandbox() {
        let mut risky = config();
        risky.codex.extra_args = vec![
            String::from("--dangerously-bypass-approvals-and-sandbox"),
            String::from("-s"),
            String::from("danger-full-access"),
        ];
        let mut calls: Vec<(String, Vec<String>)> = [
            RunKind::Research,
            RunKind::Plan,
            RunKind::Orchestrate,
            RunKind::Review,
        ]
        .into_iter()
        .map(|kind| {
            let args = call_with(kind, &risky, None, |_| {}).invocation.args;
            (format!("{kind:?}"), args)
        })
        .collect();
        calls.push((
            String::from("draft"),
            draft_of(&risky, &profile()).invocation.args,
        ));
        for (name, args) in calls {
            assert!(
                !args.contains(&String::from("--dangerously-bypass-approvals-and-sandbox")),
                "{name}"
            );
            assert_eq!(args.iter().filter(|arg| *arg == "-s").count(), 1, "{name}");
            assert_eq!(args[position(&args, "-s") + 1], "read-only", "{name}");
        }
    }

    #[test]
    fn a_builder_is_a_work_run_with_full_access_and_the_team_environment() {
        let config = config();
        let profile = profile();
        let seat = |role, part| Some(TeamSeat { role, part });
        for (input_kind, team, sandbox) in [
            (
                RunKind::Work,
                seat(TeamRole::Builder, Some("2")),
                "danger-full-access",
            ),
            (
                RunKind::Merge,
                seat(TeamRole::Orchestrator, Some("2")),
                "danger-full-access",
            ),
            (
                RunKind::Orchestrate,
                seat(TeamRole::Orchestrator, None),
                "read-only",
            ),
            (RunKind::Review, seat(TeamRole::Reviewer, None), "read-only"),
        ] {
            let call = build(&CodexInvocationInput {
                kind: input_kind,
                team,
                ..base(&config, &profile)
            });
            let args = &call.invocation.args;
            assert_eq!(args[position(args, "-s") + 1], sandbox, "{input_kind:?}");
            let env = &call.invocation.env;
            let role = team.map(|seat| seat.role.as_str());
            assert_eq!(env.set.get("NULLRADIX_TEAM_ROLE").map(String::as_str), role);
            let part = team.and_then(|seat| seat.part);
            assert_eq!(env.set.get("NULLRADIX_TEAM_PART").map(String::as_str), part);
        }
        let plain = build(&base(&config, &profile)).invocation.env;
        assert!(!plain.set.contains_key("NULLRADIX_TEAM_ROLE"));
        assert!(plain.remove.contains(&String::from("NULLRADIX_TEAM_ROLE")));
        assert!(plain.remove.contains(&String::from("NULLRADIX_TEAM_PART")));
    }

    #[test]
    fn the_session_context_starts_the_prompt() {
        let config = config();
        let with = call_with(RunKind::Work, &config, Some("  Memory: be kind.\n"), |_| {});
        assert_eq!(with.stdin, "Memory: be kind.\n\nDo the ticket.");
        for empty in [None, Some(""), Some(" \n ")] {
            let without = call_with(RunKind::Work, &config, empty, |_| {});
            assert_eq!(without.stdin, "Do the ticket.");
        }
    }

    #[test]
    fn normal_arguments_hold_nothing_a_cmd_shim_refuses() {
        let config = config();
        let profile = Profile {
            model: Some(String::from("gpt-6.2-sol")),
            effort: Some(String::from("max")),
            ..profile()
        };
        let work = build(&CodexInvocationInput {
            daemon_home: Some("C:\\Users\\me\\AppData\\nullradix"),
            daemon_profile: Some("dev"),
            ..base(&config, &profile)
        });
        let draft = draft_of(&config, &profile);
        for args in [work.invocation.args, draft.invocation.args] {
            for arg in &args {
                assert!(!arg.contains(['"', '%', '!', '^']), "{arg}");
                assert!(!arg.chars().any(char::is_control), "{arg:?}");
            }
        }
    }

    #[test]
    fn strings_are_literal_unless_they_hold_a_quote_or_a_control_character() {
        assert_eq!(toml_string("C:\\bin\\x.exe"), "'C:\\bin\\x.exe'");
        assert_eq!(toml_string("a\\b"), "'a\\b'");
        assert_eq!(toml_string("it's"), "\"it's\"");
        assert_eq!(toml_string("a\"b\\c'"), "\"a\\\"b\\\\c'\"");
        assert_eq!(toml_string("l1\nl2"), "\"l1\\nl2\"");
    }

    #[test]
    fn basic_strings_escape_quotes_backslashes_and_control_characters() {
        assert_eq!(toml_basic("a\"b\\c"), "\"a\\\"b\\\\c\"");
        assert_eq!(toml_basic("l1\nl2\t\u{1}"), "\"l1\\nl2\\t\\u0001\"");
        assert_eq!(toml_basic("a\rb"), "\"a\\rb\"");
        assert_eq!(toml_basic("a\u{7f}b"), "\"a\\u007Fb\"");
        assert_eq!(toml_string("a\rb"), "\"a\\rb\"");
        assert_eq!(toml_string("a\u{7f}b"), "\"a\\u007Fb\"");
    }

    #[test]
    fn a_hostile_ticket_key_cannot_end_its_value_or_add_a_variable() {
        let config = config();
        let profile = profile();
        for (key, shown) in [("A', X='1", "\"A', X='1\""), ("A\", X=\"1", "'A\", X=\"1'")] {
            let call = build(&CodexInvocationInput {
                ticket_key: Some(key),
                run_id: "r",
                ..base(&config, &profile)
            });
            assert_eq!(
                value_of(&call.invocation.args, "mcp_servers.nullradix.env"),
                Some(format!("{{NULLRADIX_RUN='r', NULLRADIX_TICKET={shown}}}").as_str()),
                "{key}"
            );
        }
    }

    #[test]
    fn built_in_templates_name_no_claude_only_tool_of_the_memory_plugin_or_todo_list() {
        for kind in PromptKind::ALL {
            let template = default_template(kind);
            for tool in ["TodoWrite", "mcp__plugin_", "mcp__"] {
                assert!(!template.contains(tool), "{kind:?} names {tool}");
            }
        }
        for role in RolePrompt::iter() {
            let template = role_template(role);
            for tool in ["TodoWrite", "mcp__plugin_", "mcp__"] {
                assert!(!template.contains(tool), "{role:?} names {tool}");
            }
        }
    }
}
