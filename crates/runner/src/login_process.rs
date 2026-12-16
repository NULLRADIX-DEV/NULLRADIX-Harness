//! Runs `claude auth login` or `codex login` as a child process of the daemon.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use async_trait::async_trait;
use nullradix_app::AppError;
use nullradix_app::login::{
    LoginProcess, LoginRunner, LoginSpec, claude_not_found, codex_not_found,
};
use nullradix_app::repositories::network_path_refused;
use nullradix_domain::{AccountKind, NetworkShares};
use nullradix_os::ProcessTree;
use tokio::sync::{mpsc, oneshot};

use crate::accounts::{expand_home, refuses_typed};

const POLL: Duration = Duration::from_millis(100);
/// Variables making Claude Code log in somewhere else than in the account's folder.
const REMOVED: [&str; 3] = ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "CLAUDECODE"];
/// Variables making Codex use a key or token instead of the login in the account's home.
const CODEX_REMOVED: [&str; 5] = [
    "OPENAI_API_KEY",
    "CODEX_API_KEY",
    "CODEX_ACCESS_TOKEN",
    "CODEX_HOME",
    "RUST_LOG",
];
/// Keeps the login in `auth.json` of the home, not in a keychain shared by all homes.
const CODEX_FILE_STORE: &str = "cli_auth_credentials_store=file";

#[derive(Debug, Clone)]
pub struct LocalLoginRunner {
    program: String,
    prefix: Vec<String>,
    codex_program: String,
    codex_prefix: Vec<String>,
    /// `NULLRADIX_CODEX` replaces only a plain `codex` command; for tests and operators.
    codex_override: Option<(String, Vec<String>)>,
    /// What `~` stands for in an account folder.
    home: Option<PathBuf>,
    /// Folder for the default account; otherwise it follows the environment of the daemon.
    default_folder: Option<PathBuf>,
    shares: NetworkShares,
}

/// How to start `command`; on Windows `claude` is a batch file only `cmd` finds.
fn launcher(windows: bool, command: &str) -> (String, Vec<String>) {
    let executable = command.to_ascii_lowercase().ends_with(".exe");
    if windows && !executable {
        (
            String::from("cmd"),
            vec![String::from("/C"), command.to_owned()],
        )
    } else {
        (command.to_owned(), Vec::new())
    }
}

impl LocalLoginRunner {
    /// The `claude` of the path, or the command named by `NULLRADIX_CLAUDE`; likewise `codex`.
    #[must_use]
    pub fn claude() -> Self {
        let command = std::env::var("NULLRADIX_CLAUDE")
            .ok()
            .filter(|command| !command.trim().is_empty())
            .unwrap_or_else(|| String::from("claude"));
        let codex = std::env::var("NULLRADIX_CODEX")
            .ok()
            .filter(|command| !command.trim().is_empty());
        Self::command(&command).with_codex_override(codex.as_deref())
    }

    /// A plain `codex` command is replaced by `command`; any other stays as it is.
    #[must_use]
    fn with_codex_override(mut self, command: Option<&str>) -> Self {
        self.codex_override = command.map(|command| launcher(cfg!(windows), command));
        self
    }

    #[must_use]
    pub fn command(command: &str) -> Self {
        let (program, prefix) = launcher(cfg!(windows), command);
        Self::with_launcher(program, prefix)
    }

    /// Starts `program` with `prefix` before the login arguments; tests can stand in for Claude.
    #[must_use]
    pub fn with_launcher(program: String, prefix: Vec<String>) -> Self {
        let (codex_program, codex_prefix) = launcher(cfg!(windows), "codex");
        Self {
            program,
            prefix,
            codex_program,
            codex_prefix,
            codex_override: None,
            home: nullradix_os::home_dir(),
            default_folder: None,
            shares: NetworkShares::default(),
        }
    }

    /// Starts `program` with `prefix` before the Codex login arguments; tests stand in for Codex.
    #[must_use]
    pub fn with_codex_launcher(mut self, program: String, prefix: Vec<String>) -> Self {
        self.codex_program = program;
        self.codex_prefix = prefix;
        self
    }

    /// Lets account folders on these hosts be used.
    #[must_use]
    pub fn with_network_shares(mut self, shares: NetworkShares) -> Self {
        self.shares = shares;
        self
    }

    /// Uses `home` for `~` in account folders, as the folders and usage of the daemon do.
    #[must_use]
    pub fn with_home(mut self, home: Option<PathBuf>) -> Self {
        self.home = home;
        self
    }

    /// Logs the default account in in this folder; it exists before Claude starts.
    #[must_use]
    pub fn with_default_folder(mut self, folder: Option<PathBuf>) -> Self {
        self.default_folder = folder;
        self
    }

    /// The folder Claude Code logs in to; none when it follows the environment of the daemon.
    fn folder_of(&self, spec: &LoginSpec) -> Option<PathBuf> {
        match &spec.config_dir {
            Some(dir) => Some(expand_home(self.home.as_deref(), dir.as_str())),
            None => self.default_folder.clone(),
        }
    }

    fn build(&self, spec: &LoginSpec) -> Command {
        let mut command = if spec.kind == AccountKind::Codex {
            self.build_codex(spec)
        } else {
            self.build_claude(spec)
        };
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    /// `codex login` with the account's folder as its home.
    fn build_codex(&self, spec: &LoginSpec) -> Command {
        let (program, prefix) = match (&spec.command, &self.codex_override) {
            (Some(command), Some(replacement)) if command == "codex" => replacement.clone(),
            (Some(command), _) => launcher(cfg!(windows), command),
            (None, Some(replacement)) => replacement.clone(),
            (None, None) => (self.codex_program.clone(), self.codex_prefix.clone()),
        };
        let mut command = ProcessTree::command(&program);
        command
            .args(&prefix)
            .args(["-c", CODEX_FILE_STORE, "login"]);
        if spec.device {
            command.arg("--device-auth");
        }
        for name in CODEX_REMOVED {
            command.env_remove(name);
        }
        // the home is set after the removal above, so an inherited one never counts
        if let Some(dir) = &spec.config_dir {
            command.env(
                "CODEX_HOME",
                expand_home(self.home.as_deref(), dir.as_str()),
            );
        }
        command
    }

    /// The settings command, but a plain `claude` stays the path command or `NULLRADIX_CLAUDE`.
    fn claude_launcher(&self, spec: &LoginSpec) -> (String, Vec<String>) {
        match &spec.command {
            Some(command) if command != "claude" => launcher(cfg!(windows), command),
            _ => (self.program.clone(), self.prefix.clone()),
        }
    }

    fn build_claude(&self, spec: &LoginSpec) -> Command {
        let (program, prefix) = self.claude_launcher(spec);
        let mut command = ProcessTree::command(&program);
        command.args(&prefix).args(["auth", "login", "--claudeai"]);
        if let Some(email) = &spec.email {
            command.args(["--email", email]);
        }
        for name in REMOVED {
            command.env_remove(name);
        }
        if let Some(folder) = self.folder_of(spec) {
            command.env("CLAUDE_CONFIG_DIR", folder);
        }
        command
    }
}

fn lines(pipe: impl std::io::Read + Send + 'static, output: mpsc::Sender<String>) {
    thread::spawn(move || {
        for line in BufReader::new(pipe).lines().map_while(Result::ok) {
            if output.blocking_send(format!("{line}\n")).is_err() {
                return;
            }
        }
    });
}

#[async_trait]
impl LoginRunner for LocalLoginRunner {
    async fn start(&self, spec: &LoginSpec) -> Result<LoginProcess, AppError> {
        if let Some(dir) = &spec.config_dir
            && refuses_typed(&self.shares, dir.as_str())
        {
            return Err(network_path_refused(dir.as_str()));
        }
        if spec.kind == AccountKind::Codex && spec.config_dir.is_none() {
            return Err(AppError::invalid(
                "codex-home-missing",
                "a Codex account needs a home folder of its own",
            ));
        }
        if spec.config_dir.is_none()
            && spec.kind != AccountKind::Codex
            && let Some(folder) = self.default_folder.clone()
        {
            tokio::task::spawn_blocking(move || std::fs::create_dir_all(folder))
                .await
                .map_err(AppError::internal)?
                .map_err(AppError::internal)?;
        }
        let mut command = self.build(spec);
        // the start waits for the reaper to report; it runs off the async threads
        let mut tree = tokio::task::spawn_blocking(move || ProcessTree::spawn(&mut command))
            .await
            .map_err(AppError::internal)?
            .map_err(|error| {
                if error.kind() != std::io::ErrorKind::NotFound {
                    AppError::internal(error)
                } else if spec.kind == AccountKind::Codex {
                    codex_not_found(spec.command.as_deref().unwrap_or(&self.codex_program))
                } else {
                    claude_not_found(&self.claude_launcher(spec).0)
                }
            })?;
        let (output, lines_in) = mpsc::channel::<String>(64);
        let (input, mut typed) = mpsc::channel::<String>(8);
        let (exit, exited) = oneshot::channel();
        if let Some(stdout) = tree.take_stdout() {
            lines(stdout, output.clone());
        }
        if let Some(stderr) = tree.take_stderr() {
            lines(stderr, output.clone());
        }
        drop(output);
        if let Some(mut stdin) = tree.take_stdin() {
            thread::spawn(move || {
                while let Some(text) = typed.blocking_recv() {
                    if stdin
                        .write_all(text.as_bytes())
                        .and_then(|()| stdin.flush())
                        .is_err()
                    {
                        return;
                    }
                }
            });
        }
        let tree = Arc::new(Mutex::new(tree));
        let watched = Arc::clone(&tree);
        thread::spawn(move || {
            let code = loop {
                let status = watched
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .try_wait();
                match status {
                    Ok(Some(status)) => break status.code(),
                    Ok(None) => thread::sleep(POLL),
                    Err(_) => break None,
                }
            };
            let _ = exit.send(code);
        });
        Ok(LoginProcess {
            output: lines_in,
            exit: exited,
            input,
            kill: Box::new(move || {
                let _ = tree.lock().unwrap_or_else(PoisonError::into_inner).kill();
            }),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use nullradix_domain::ConfigDir;

    use super::*;

    /// A stand-in for Claude Code: a shell running `script`, followed by the login arguments.
    fn shell(script: &str) -> LocalLoginRunner {
        if cfg!(windows) {
            LocalLoginRunner::with_launcher(
                String::from("cmd"),
                vec![String::from("/C"), script.to_owned()],
            )
        } else {
            LocalLoginRunner::with_launcher(
                String::from("sh"),
                vec![
                    String::from("-c"),
                    script.to_owned(),
                    String::from("claude"),
                ],
            )
        }
    }

    fn spec() -> LoginSpec {
        LoginSpec {
            config_dir: None,
            email: None,
            kind: AccountKind::Claude,
            device: false,
            command: None,
        }
    }

    async fn collect(output: &mut mpsc::Receiver<String>) -> String {
        let mut text = String::new();
        while let Some(line) = output.recv().await {
            text.push_str(&line);
        }
        text
    }

    #[tokio::test]
    async fn collects_output_and_reports_a_clean_exit() {
        let mut process = shell("echo https://claude.ai/login")
            .start(&spec())
            .await
            .unwrap();
        let text = collect(&mut process.output).await;
        assert!(text.starts_with("https://claude.ai/login"), "{text}");
        assert_eq!((&mut process.exit).await.unwrap(), Some(0));
    }

    #[tokio::test]
    async fn the_arguments_of_a_login_follow_the_launcher() {
        let runner = shell(if cfg!(windows) {
            "echo args"
        } else {
            "echo args \"$@\""
        });
        let with_email = LoginSpec {
            config_dir: None,
            email: Some(String::from("me@example.com")),
            kind: AccountKind::Claude,
            device: false,
            command: None,
        };
        let mut process = runner.start(&with_email).await.unwrap();
        let text = collect(&mut process.output).await;
        assert!(
            text.contains("auth login --claudeai --email me@example.com"),
            "{text}"
        );
    }

    #[tokio::test]
    async fn a_failing_login_reports_its_exit_code_and_stderr() {
        let script = if cfg!(windows) {
            "echo broken 1>&2& exit 3"
        } else {
            "echo broken 1>&2; exit 3"
        };
        let mut process = shell(script).start(&spec()).await.unwrap();
        let text = collect(&mut process.output).await;
        assert!(text.contains("broken"), "{text}");
        assert_eq!((&mut process.exit).await.unwrap(), Some(3));
    }

    #[tokio::test]
    async fn typed_text_reaches_the_process_and_closing_the_input_ends_it() {
        let echo = if cfg!(windows) {
            "findstr /V ZZZZ & rem"
        } else {
            "cat"
        };
        let mut process = shell(echo).start(&spec()).await.unwrap();
        process.input.send("the-code\n".to_owned()).await.unwrap();
        drop(process.input);
        let text = collect(&mut process.output).await;
        assert!(text.starts_with("the-code"), "{text}");
        assert_eq!((&mut process.exit).await.unwrap(), Some(0));
    }

    #[tokio::test]
    async fn killing_ends_a_login_that_waits() {
        let wait = if cfg!(windows) {
            "ping -n 60 127.0.0.1"
        } else {
            "sleep 60"
        };
        let process = shell(wait).start(&spec()).await.unwrap();
        let started = Instant::now();
        (process.kill)();
        let result = tokio::time::timeout(Duration::from_secs(20), process.exit)
            .await
            .unwrap()
            .unwrap();
        assert_ne!(result, Some(0));
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn the_claude_command_of_the_settings_replaces_the_default_program() {
        let runner = LocalLoginRunner::with_launcher(String::from("claude"), Vec::new());
        let own = LoginSpec {
            command: Some(String::from("/opt/claude.exe")),
            ..spec()
        };
        assert_eq!(runner.build(&own).get_program(), "/opt/claude.exe");
        // a plain `claude` keeps the program of the path or of NULLRADIX_CLAUDE
        let plain = LoginSpec {
            command: Some(String::from("claude")),
            ..spec()
        };
        let named = LocalLoginRunner::with_launcher(String::from("/test/fake-claude"), Vec::new());
        assert_eq!(named.build(&plain).get_program(), "/test/fake-claude");
        assert_eq!(named.build(&spec()).get_program(), "/test/fake-claude");
    }

    #[tokio::test]
    async fn a_missing_settings_command_is_claude_not_found_with_its_name() {
        let runner = LocalLoginRunner::with_launcher(String::from("claude"), Vec::new());
        let own = LoginSpec {
            command: Some(String::from("nullradix-no-such-claude.exe")),
            ..spec()
        };
        let error = runner.start(&own).await.err().unwrap();
        assert_eq!(error.code(), "claude-not-found");
        assert!(error.message().contains("nullradix-no-such-claude.exe"));
    }

    #[tokio::test]
    async fn a_missing_program_is_claude_not_found() {
        let runner =
            LocalLoginRunner::with_launcher(String::from("nullradix-no-such-claude"), Vec::new());
        let error = runner.start(&spec()).await.err().unwrap();
        assert_eq!(error.code(), "claude-not-found");
    }

    fn codex_spec(dir: Option<&str>, device: bool) -> LoginSpec {
        LoginSpec {
            config_dir: dir.map(|dir| ConfigDir::parse(dir).unwrap()),
            email: None,
            kind: AccountKind::Codex,
            device,
            command: None,
        }
    }

    fn envs_of(command: &Command) -> Vec<(String, Option<String>)> {
        command
            .get_envs()
            .map(|(name, value)| {
                (
                    name.to_string_lossy().into_owned(),
                    value.map(|value| value.to_string_lossy().into_owned()),
                )
            })
            .collect()
    }

    fn args_of(command: &Command) -> Vec<String> {
        command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn a_codex_login_runs_in_the_home_of_the_account_without_competing_credentials() {
        let runner = LocalLoginRunner::with_launcher(String::from("claude"), Vec::new())
            .with_codex_launcher(String::from("codex"), Vec::new());
        let command = runner.build(&codex_spec(Some("/data/accounts/gpt"), false));
        assert_eq!(args_of(&command), ["-c", CODEX_FILE_STORE, "login"]);
        let envs = envs_of(&command);
        assert!(envs.contains(&(
            String::from("CODEX_HOME"),
            Some(String::from("/data/accounts/gpt"))
        )));
        for name in CODEX_REMOVED.iter().filter(|name| **name != "CODEX_HOME") {
            assert!(envs.contains(&((*name).to_owned(), None)), "{name}");
        }
        assert!(envs.iter().all(|(name, _)| name != "CLAUDE_CONFIG_DIR"));
    }

    #[test]
    fn a_device_login_asks_codex_for_a_code() {
        let runner = LocalLoginRunner::with_launcher(String::from("claude"), Vec::new())
            .with_codex_launcher(String::from("codex"), Vec::new());
        let command = runner.build(&codex_spec(Some("/data/accounts/gpt"), true));
        assert_eq!(
            args_of(&command),
            ["-c", CODEX_FILE_STORE, "login", "--device-auth"]
        );
    }

    #[tokio::test]
    async fn a_codex_login_without_a_home_is_refused_before_it_starts() {
        let runner = LocalLoginRunner::with_launcher(String::from("claude"), Vec::new())
            .with_default_folder(Some(PathBuf::from("/data/.claude")));
        let error = runner.start(&codex_spec(None, false)).await.err().unwrap();
        assert_eq!(error.code(), "codex-home-missing");
        // an inherited home is dropped even then
        let command = runner.build(&codex_spec(None, false));
        assert!(envs_of(&command).contains(&(String::from("CODEX_HOME"), None)));
    }

    #[test]
    fn the_codex_command_of_the_settings_replaces_the_default_program() {
        let runner = LocalLoginRunner::with_launcher(String::from("claude"), Vec::new());
        let spec = LoginSpec {
            command: Some(String::from("/opt/codex.exe")),
            ..codex_spec(Some("/data/accounts/gpt"), false)
        };
        let command = runner.build(&spec);
        assert_eq!(command.get_program(), "/opt/codex.exe");
    }

    #[test]
    fn the_named_codex_replaces_only_a_plain_codex_command() {
        let runner = LocalLoginRunner::with_launcher(String::from("claude"), Vec::new())
            .with_codex_override(Some("/test/fake-codex.exe"));
        let plain = LoginSpec {
            command: Some(String::from("codex")),
            ..codex_spec(Some("/data/accounts/gpt"), false)
        };
        assert_eq!(runner.build(&plain).get_program(), "/test/fake-codex.exe");
        let unset = codex_spec(Some("/data/accounts/gpt"), false);
        assert_eq!(runner.build(&unset).get_program(), "/test/fake-codex.exe");
        let own = LoginSpec {
            command: Some(String::from("/opt/codex.exe")),
            ..codex_spec(Some("/data/accounts/gpt"), false)
        };
        assert_eq!(runner.build(&own).get_program(), "/opt/codex.exe");
        let none = LocalLoginRunner::with_launcher(String::from("claude"), Vec::new());
        assert_ne!(none.build(&plain).get_program(), "/test/fake-codex.exe");
    }

    #[tokio::test]
    async fn the_process_of_a_codex_login_sees_the_home_of_the_account() {
        let temp = nullradix_testkit::tempdir();
        let home = temp.path().join("gpt");
        let echo = if cfg!(windows) {
            "echo %CODEX_HOME%"
        } else {
            "echo \"$CODEX_HOME\""
        };
        let (program, prefix) = if cfg!(windows) {
            (
                String::from("cmd"),
                vec![String::from("/C"), echo.to_owned()],
            )
        } else {
            (
                String::from("sh"),
                vec![String::from("-c"), echo.to_owned(), String::from("codex")],
            )
        };
        let runner = shell("echo claude").with_codex_launcher(program, prefix);
        let spec = codex_spec(Some(home.to_str().unwrap()), false);
        let mut process = runner.start(&spec).await.unwrap();
        let text = collect(&mut process.output).await;
        assert!(text.contains(home.to_str().unwrap()), "{text}");
    }

    #[tokio::test]
    async fn a_missing_codex_program_is_codex_not_found() {
        let runner = LocalLoginRunner::with_launcher(String::from("claude"), Vec::new())
            .with_codex_launcher(String::from("nullradix-no-such-codex"), Vec::new());
        let error = runner
            .start(&codex_spec(Some("/data/accounts/gpt"), false))
            .await
            .err()
            .unwrap();
        assert_eq!(error.code(), "codex-not-found");
    }

    fn config_dir_of(command: &Command) -> Option<std::ffi::OsString> {
        command
            .get_envs()
            .find(|(name, _)| *name == "CLAUDE_CONFIG_DIR")
            .and_then(|(_, value)| value.map(std::ffi::OsStr::to_os_string))
    }

    #[test]
    fn an_isolated_home_serves_tilde_folders_and_the_default_account_alike() {
        let temp = nullradix_testkit::tempdir();
        let home = temp.path().join("data");
        let runner = LocalLoginRunner::with_launcher(String::from("claude"), Vec::new())
            .with_home(Some(home.clone()))
            .with_default_folder(Some(home.join(".claude")));
        let tilde = LoginSpec {
            config_dir: Some(nullradix_domain::ConfigDir::parse("~/.mcacc/work").unwrap()),
            email: None,
            kind: AccountKind::Claude,
            device: false,
            command: None,
        };
        assert_eq!(
            config_dir_of(&runner.build(&tilde)),
            Some(home.join(".mcacc/work").into_os_string())
        );
        assert_eq!(
            config_dir_of(&runner.build(&spec())),
            Some(home.join(".claude").into_os_string())
        );
    }

    #[test]
    fn the_default_account_follows_the_daemon_without_an_isolated_home() {
        let runner = LocalLoginRunner::with_launcher(String::from("claude"), Vec::new());
        assert_eq!(config_dir_of(&runner.build(&spec())), None);
    }

    #[tokio::test]
    async fn the_default_folder_exists_when_the_login_starts() {
        let temp = nullradix_testkit::tempdir();
        let folder = temp.path().join("data/.claude");
        let runner = shell("echo hi").with_default_folder(Some(folder.clone()));
        let mut process = runner.start(&spec()).await.unwrap();
        assert!(folder.is_dir());
        collect(&mut process.output).await;
    }
    #[test]
    fn windows_finds_the_batch_file_of_claude_through_cmd() {
        assert_eq!(
            launcher(true, "claude"),
            (
                String::from("cmd"),
                vec![String::from("/C"), String::from("claude")]
            )
        );
        assert_eq!(
            launcher(true, "C:\\tools\\claude.EXE"),
            (String::from("C:\\tools\\claude.EXE"), Vec::new())
        );
        assert_eq!(
            launcher(false, "claude"),
            (String::from("claude"), Vec::new())
        );
    }

    #[test]
    fn accounts_log_in_in_their_own_folder_and_without_competing_credentials() {
        let runner = LocalLoginRunner::with_launcher(String::from("claude"), Vec::new());
        let own = LoginSpec {
            config_dir: Some(nullradix_domain::ConfigDir::parse("/data/accounts/max").unwrap()),
            email: None,
            kind: AccountKind::Claude,
            device: false,
            command: None,
        };
        let command = runner.build(&own);
        let envs: Vec<(String, Option<String>)> = command
            .get_envs()
            .map(|(name, value)| {
                (
                    name.to_string_lossy().into_owned(),
                    value.map(|value| value.to_string_lossy().into_owned()),
                )
            })
            .collect();
        assert!(envs.contains(&(
            String::from("CLAUDE_CONFIG_DIR"),
            Some(String::from("/data/accounts/max"))
        )));
        for name in REMOVED {
            assert!(envs.contains(&(name.to_owned(), None)), "{name}");
        }
        let default = runner.build(&spec());
        assert!(
            default
                .get_envs()
                .all(|(name, _)| name != "CLAUDE_CONFIG_DIR")
        );
    }

    #[tokio::test]
    async fn a_stored_network_folder_is_refused_before_claude_starts() {
        let runner = shell("echo started");
        for text in [
            "//srv/share/claude",
            "\\\\srv\\share\\claude",
            "~/\\\\srv\\share",
        ] {
            let spec = LoginSpec {
                config_dir: Some(ConfigDir::parse(text).unwrap()),
                email: None,
                kind: AccountKind::Claude,
                device: false,
                command: None,
            };
            let error = runner.start(&spec).await.err().unwrap();
            assert_eq!(error.code(), "network-path-refused", "{text}");
        }
    }
}
