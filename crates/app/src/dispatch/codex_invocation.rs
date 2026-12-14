//! Builds the `codex exec` call of a run from the configuration; the prompt goes over stdin.

use std::fmt::Write as _;
use std::path::Path;
use std::time::Duration;

use nullradix_domain::{AgentKind, CodexSettings, Profile, RunKind};

use super::invocation::{DRAFT_TIMEOUT, Invocation};
use crate::hooks::{SESSION_VAR, TICKET_VAR};
use crate::runs::RunEnv;

/// The model name that leaves the choice to Codex.
const DEFAULT_MODEL: &str = "default";
const RUN_VAR: &str = "NULLRADIX_RUN";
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

    /// Work and merge runs change the checkout; research and plan runs only read it.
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
    pub run_id: &'a str,
    pub cwd: &'a Path,
    /// Folder of the chosen account (`CODEX_HOME`); none keeps Codex's own home.
    pub codex_home: Option<&'a str>,
    /// The memory text a Claude session reads at its start; it opens the prompt.
    pub session_context: Option<&'a str>,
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
    pub prompt: &'a str,
}

/// The call and the text written to its input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexCall {
    pub invocation: Invocation,
    pub stdin: String,
}

/// A TOML basic string, as `-c` reads its value.
fn toml_string(text: &str) -> String {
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

fn config(args: &mut Vec<String>, key: &str, value: &str) {
    args.extend([String::from("-c"), format!("{key}={value}")]);
}

fn mcp_keys(args: &mut Vec<String>, program: &str, run_id: &str, ticket_key: Option<&str>) {
    let prefix = format!("mcp_servers.{MCP_SERVER}");
    config(args, &format!("{prefix}.command"), &toml_string(program));
    config(args, &format!("{prefix}.args"), "[\"mcp\"]");
    let mut env = format!("{RUN_VAR}={}", toml_string(run_id));
    if let Some(key) = ticket_key {
        let _ = write!(env, ", {TICKET_VAR}={}", toml_string(key));
    }
    config(args, &format!("{prefix}.env"), &format!("{{{env}}}"));
}

/// The model of a run: the profile's, else the general one; `default` names none.
fn model(codex: &CodexSettings, profile: &Profile) -> Option<String> {
    let model = profile.model.as_ref().or(codex.model.as_ref())?;
    (model != DEFAULT_MODEL && !model.is_empty()).then(|| model.clone())
}

/// The effort of a run in Codex's own names.
fn effort(codex: &CodexSettings, profile: &Profile) -> Option<String> {
    let level = profile.effort.as_ref().or(codex.effort.as_ref())?;
    Some(AgentKind::Codex.effort(level).to_owned())
}

/// What one call is made of, whatever the kind of run.
struct Parts<'a> {
    codex: &'a CodexSettings,
    profile: &'a Profile,
    sandbox: CodexSandbox,
    cwd: &'a Path,
    /// Program and ticket of the memory server; none leaves the server out.
    mcp: Option<(&'a str, Option<&'a str>)>,
    run_id: &'a str,
}

/// Extra arguments could widen the sandbox, so only a run with full access takes them.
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
    config(&mut args, "approval_policy", "\"never\"");
    if let Some(effort) = effort(parts.codex, parts.profile) {
        config(&mut args, "model_reasoning_effort", &toml_string(&effort));
    }
    config(&mut args, "model_reasoning_summary", "\"concise\"");
    config(
        &mut args,
        "project_doc_fallback_filenames",
        "[\"CLAUDE.md\"]",
    );
    config(&mut args, "cli_auth_credentials_store", "\"file\"");
    if let Some((program, ticket_key)) = parts.mcp {
        mcp_keys(&mut args, program, parts.run_id, ticket_key);
    }
    if let Some(model) = model(parts.codex, parts.profile) {
        args.extend([String::from("-m"), model]);
    }
    if parts.sandbox == CodexSandbox::DangerFullAccess {
        args.extend(parts.codex.extra_args.iter().cloned());
    }
    args.push(String::from("-"));
    args
}

fn env(codex_home: Option<&str>, run_id: &str, ticket_key: Option<&str>) -> RunEnv {
    let mut env = RunEnv::default();
    if let Some(home) = codex_home.filter(|home| !home.is_empty()) {
        env.set.insert(String::from("CODEX_HOME"), home.to_owned());
    }
    env.remove
        .extend(CREDENTIAL_VARS.iter().map(|name| (*name).to_owned()));
    // the daemon may run inside a session; the run is a session of its own
    env.remove.push(SESSION_VAR.to_owned());
    match ticket_key {
        Some(key) => {
            env.set.insert(TICKET_VAR.to_owned(), key.to_owned());
        }
        None => env.remove.push(TICKET_VAR.to_owned()),
    }
    env.set.insert(RUN_VAR.to_owned(), run_id.to_owned());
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
        mcp: Some((input.mcp_program, ticket_key)),
        run_id: input.run_id,
    };
    CodexCall {
        invocation: Invocation {
            program: input.codex.command.clone(),
            args: args(&parts),
            env: env(input.codex_home, input.run_id, ticket_key),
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
        run_id: input.run_id,
    };
    CodexCall {
        invocation: Invocation {
            program: input.codex.command.clone(),
            args: args(&parts),
            env: env(input.codex_home, input.run_id, None),
            timeout: DRAFT_TIMEOUT,
        },
        stdin: input.prompt.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use nullradix_domain::DispatcherConfig;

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
        }
    }

    fn config() -> DispatcherConfig {
        let mut config = DispatcherConfig::default();
        config.codex.extra_args = vec![String::from("--search"), String::from("--color=never")];
        config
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
            codex: &config.codex,
            profile: &profile,
            mcp_program: "C:\\bin\\nullradix.exe",
            ticket_key: Some("ARC-0001"),
            run_id: "run-1",
            cwd: Path::new("/work/repo"),
            codex_home: Some("/accounts/codex-1"),
            session_context: context,
            prompt: "Do the ticket.",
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
        assert_eq!(args.last().unwrap(), "-");
        assert_eq!(args.iter().filter(|arg| *arg == "-").count(), 1);
        assert_eq!(call.stdin, "Do the ticket.");
        assert_eq!(call.invocation.timeout, Duration::from_mins(90));
    }

    #[test]
    fn the_account_folder_is_the_codex_home_and_no_api_key_gets_through() {
        let env = call(RunKind::Work).invocation.env;
        assert_eq!(env.set["CODEX_HOME"], "/accounts/codex-1");
        for name in ["OPENAI_API_KEY", "CODEX_API_KEY", "CODEX_ACCESS_TOKEN"] {
            assert!(env.remove.iter().any(|var| var == name), "{name}");
        }
        assert!(env.remove.contains(&String::from("NULLRADIX_SESSION")));
        let config = config();
        let no_home = build(&CodexInvocationInput {
            kind: RunKind::Work,
            codex: &config.codex,
            profile: &profile(),
            mcp_program: "nullradix",
            ticket_key: None,
            run_id: "run-1",
            cwd: Path::new("/work/repo"),
            codex_home: None,
            session_context: None,
            prompt: "x",
        });
        assert!(!no_home.invocation.env.set.contains_key("CODEX_HOME"));
        assert!(
            no_home
                .invocation
                .env
                .remove
                .contains(&String::from("NULLRADIX_TICKET"))
        );
    }

    #[test]
    fn the_model_default_adds_no_model_flag_and_a_named_model_does() {
        let config = config();
        let default = call_with(RunKind::Work, &config, None, |profile| {
            profile.model = Some(String::from("default"));
        });
        assert!(!default.invocation.args.contains(&String::from("-m")));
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
        ] {
            let args = call(kind).invocation.args;
            assert_eq!(args[position(&args, "-s") + 1], sandbox, "{kind:?}");
        }
        let config = config();
        let draft = draft(&CodexDraftInput {
            codex: &config.codex,
            profile: &profile(),
            run_id: "run-1",
            cwd: Path::new("/work/repo"),
            codex_home: None,
            prompt: "Answer.",
        });
        assert_eq!(
            draft.invocation.args[position(&draft.invocation.args, "-s") + 1],
            "read-only"
        );
    }

    #[test]
    fn the_memory_server_gets_the_run_and_ticket_in_its_own_environment() {
        let args = call(RunKind::Work).invocation.args;
        assert_eq!(
            value_of(&args, "mcp_servers.nullradix.command"),
            Some("\"C:\\\\bin\\\\nullradix.exe\"")
        );
        assert_eq!(
            value_of(&args, "mcp_servers.nullradix.args"),
            Some("[\"mcp\"]")
        );
        assert_eq!(
            value_of(&args, "mcp_servers.nullradix.env"),
            Some("{NULLRADIX_RUN=\"run-1\", NULLRADIX_TICKET=\"ARC-0001\"}")
        );
        let research = call(RunKind::Research);
        assert_eq!(
            value_of(&research.invocation.args, "mcp_servers.nullradix.env"),
            Some("{NULLRADIX_RUN=\"run-1\"}")
        );
        assert!(!research.invocation.env.set.contains_key("NULLRADIX_TICKET"));
        assert_eq!(research.invocation.env.set["NULLRADIX_RUN"], "run-1");
    }

    #[test]
    fn a_draft_run_has_no_memory_server_and_its_own_timeout() {
        let config = config();
        let draft = draft(&CodexDraftInput {
            codex: &config.codex,
            profile: &profile(),
            run_id: "run-2",
            cwd: Path::new("/work/repo"),
            codex_home: Some("/accounts/codex-1"),
            prompt: "Answer.",
        });
        assert!(
            draft
                .invocation
                .args
                .iter()
                .all(|arg| !arg.contains("mcp_servers"))
        );
        assert_eq!(draft.invocation.timeout, DRAFT_TIMEOUT);
        assert_eq!(draft.stdin, "Answer.");
        assert_eq!(draft.invocation.args.last().unwrap(), "-");
        assert_eq!(draft.invocation.env.set["CODEX_HOME"], "/accounts/codex-1");
    }

    #[test]
    fn the_user_config_is_ignored_and_claude_md_is_the_fallback_document() {
        let args = call(RunKind::Work).invocation.args;
        assert!(args.contains(&String::from("--ignore-user-config")));
        assert_eq!(
            value_of(&args, "project_doc_fallback_filenames"),
            Some("[\"CLAUDE.md\"]")
        );
        assert_eq!(value_of(&args, "approval_policy"), Some("\"never\""));
        assert_eq!(
            value_of(&args, "model_reasoning_summary"),
            Some("\"concise\"")
        );
        assert_eq!(
            value_of(&args, "cli_auth_credentials_store"),
            Some("\"file\"")
        );
    }

    #[test]
    fn max_effort_runs_as_xhigh_and_no_effort_leaves_the_key_out() {
        let config = config();
        let max = call_with(RunKind::Work, &config, None, |profile| {
            profile.effort = Some(String::from("max"));
        });
        assert_eq!(
            value_of(&max.invocation.args, "model_reasoning_effort"),
            Some("\"xhigh\"")
        );
        let high = call_with(RunKind::Work, &config, None, |profile| {
            profile.effort = Some(String::from("high"));
        });
        assert_eq!(
            value_of(&high.invocation.args, "model_reasoning_effort"),
            Some("\"high\"")
        );
        let mut bare = config.clone();
        bare.codex.effort = None;
        let none = call_with(RunKind::Work, &bare, None, |profile| profile.effort = None);
        assert_eq!(
            value_of(&none.invocation.args, "model_reasoning_effort"),
            None
        );
    }

    #[test]
    fn extra_arguments_of_a_full_access_run_come_before_the_dash() {
        let args = call_with(RunKind::Work, &config(), None, |profile| {
            profile.model = Some(String::from("gpt-6.2-sol"));
        })
        .invocation
        .args;
        let last = args.len() - 1;
        assert_eq!(args[last - 2..last], ["--search", "--color=never"]);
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
        for kind in [RunKind::Research, RunKind::Plan] {
            let args = call_with(kind, &risky, None, |_| {}).invocation.args;
            assert!(
                !args.contains(&String::from("--dangerously-bypass-approvals-and-sandbox")),
                "{kind:?}"
            );
            assert_eq!(args.iter().filter(|arg| *arg == "-s").count(), 1);
            assert_eq!(args[position(&args, "-s") + 1], "read-only");
        }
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
    fn toml_strings_escape_quotes_backslashes_and_control_characters() {
        assert_eq!(toml_string("a\"b\\c"), "\"a\\\"b\\\\c\"");
        assert_eq!(toml_string("l1\nl2\t\u{1}"), "\"l1\\nl2\\t\\u0001\"");
        let config = config();
        let tricky = call_with(RunKind::Work, &config, None, |_| {});
        let args = tricky.invocation.args;
        assert!(value_of(&args, "mcp_servers.nullradix.env").is_some());
        let hostile = build(&CodexInvocationInput {
            kind: RunKind::Work,
            codex: &config.codex,
            profile: &profile(),
            mcp_program: "nullradix",
            ticket_key: Some("A\", X=\"1"),
            run_id: "r",
            cwd: Path::new("/w"),
            codex_home: None,
            session_context: None,
            prompt: "p",
        });
        assert_eq!(
            value_of(&hostile.invocation.args, "mcp_servers.nullradix.env"),
            Some("{NULLRADIX_RUN=\"r\", NULLRADIX_TICKET=\"A\\\", X=\\\"1\"}")
        );
    }
}
