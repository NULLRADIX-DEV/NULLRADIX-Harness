//! Logs an account in through `claude auth login` or `codex login`; the browser opens by itself.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use nullradix_domain::{Account, AccountKind, ConfigDir, Id, Timestamp};
use parking_lot::Mutex;
use strum::IntoStaticStr;
use tokio::sync::{mpsc, oneshot, watch};

use crate::accounts::{AccountPatch, AccountService, RemovalHook};
use crate::dispatcher_config::DispatcherConfigService;
use crate::usage::{ClaudeLogins, CodexAccounts};
use crate::{AppError, Clock};

/// A login taking longer is given up.
pub const LOGIN_TIMEOUT: Duration = Duration::from_mins(10);
/// How much of the output stays; the end holds the reason of a failure.
pub const OUTPUT_MAX_CHARS: usize = 4_000;
/// How long the last lines may still arrive once the process has ended.
const OUTPUT_GRACE: Duration = Duration::from_millis(500);
/// How long a stopped login may take to exit before its files are used anyway.
const STOP_GRACE: Duration = Duration::from_secs(3);
pub const EMAIL_MAX: usize = 254;

/// What to start: the folder the CLI keeps the login in, none for the server's own login.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginSpec {
    pub config_dir: Option<ConfigDir>,
    /// Filled into the login page of the browser; Claude only.
    pub email: Option<String>,
    /// Claude or Codex.
    pub kind: AccountKind,
    /// Codex logs in with a code typed on another device instead of a local browser callback.
    pub device: bool,
    /// The command of the dispatcher settings for the kind; none means the one of the path.
    pub command: Option<String>,
}

/// A running `claude auth login`.
pub struct LoginProcess {
    /// Standard output and error, line by line.
    pub output: mpsc::Receiver<String>,
    /// Ends with the process; the value is its exit code, none when a signal ended it.
    pub exit: oneshot::Receiver<Option<i32>>,
    /// What the person pasted from the browser.
    pub input: mpsc::Sender<String>,
    pub kill: Box<dyn Fn() + Send + Sync>,
}

#[async_trait]
pub trait LoginRunner: Send + Sync {
    /// Fails when Claude Code cannot be started.
    async fn start(&self, spec: &LoginSpec) -> Result<LoginProcess, AppError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, IntoStaticStr)]
#[strum(serialize_all = "kebab-case")]
pub enum LoginState {
    Running,
    Done,
    Failed,
    Cancelled,
}

impl LoginState {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginStatus {
    pub state: LoginState,
    pub started_at: Timestamp,
    /// The login page, for when no browser opened.
    pub url: Option<String>,
    /// The one-time code of a Codex device login.
    pub device_code: Option<String>,
    /// The end of what the CLI printed.
    pub output: String,
}

#[must_use]
pub fn not_running(account: &nullradix_domain::AccountSlug) -> AppError {
    AppError::conflict(
        "account-login-not-running",
        format!("no login is running for account {account}"),
    )
}

#[must_use]
pub fn email_invalid(email: &str) -> AppError {
    AppError::invalid(
        "account-invalid",
        format!("{email} does not look like an email address"),
    )
}

#[must_use]
pub fn claude_not_found(program: &str) -> AppError {
    AppError::unavailable(
        "claude-not-found",
        format!("Claude Code was not found as {program}, install it or put it on the path"),
    )
}

#[must_use]
pub fn codex_not_found(program: &str) -> AppError {
    AppError::unavailable(
        "codex-not-found",
        format!("Codex was not found as {program}, install it or put it on the path"),
    )
}

#[must_use]
pub fn codex_login_busy() -> AppError {
    AppError::conflict(
        "codex-login-busy",
        "another Codex login is running, finish or cancel it first",
    )
}

#[must_use]
pub fn login_code_not_needed() -> AppError {
    AppError::invalid(
        "login-code-not-needed",
        "a Codex login needs no code; finish it in the browser",
    )
}

#[must_use]
pub fn login_kind_unsupported(kind: AccountKind) -> AppError {
    AppError::invalid(
        "login-kind-unsupported",
        format!("a {} account has no login to run", kind.as_str()),
    )
}

#[must_use]
pub fn code_empty() -> AppError {
    AppError::invalid("input-invalid", "the code is empty")
}

#[must_use]
pub fn login_not_found(account: &nullradix_domain::AccountSlug) -> AppError {
    AppError::not_found(
        "login-not-found",
        format!("account {account} has had no login yet"),
    )
}

/// An email safe on any command line: no spaces, quotes or shell characters.
fn checked_email(email: &str) -> Result<String, AppError> {
    let email = email.trim();
    let allowed = |letter: char| letter.is_ascii_alphanumeric() || "._+-@".contains(letter);
    let valid = !email.is_empty()
        && email.len() <= EMAIL_MAX
        && email.chars().all(allowed)
        && email.matches('@').count() == 1
        && !email.starts_with(['@', '-'])
        && !email.ends_with('@');
    if valid {
        Ok(email.to_owned())
    } else {
        Err(email_invalid(email))
    }
}

/// The last [`OUTPUT_MAX_CHARS`] characters.
fn tail(text: &str) -> String {
    let count = text.chars().count();
    text.chars()
        .skip(count.saturating_sub(OUTPUT_MAX_CHARS))
        .collect()
}

/// Drops terminal colour, cursor and link sequences the CLI prints around links and codes.
fn without_ansi(text: &str) -> String {
    let mut clean = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(letter) = chars.next() {
        if letter != '\u{1b}' {
            clean.push(letter);
            continue;
        }
        if chars.next_if_eq(&'[').is_some() {
            while chars.next().is_some_and(|end| !end.is_ascii_alphabetic()) {}
        } else if chars.next_if_eq(&']').is_some() {
            // an OSC sequence ends with BEL or with ESC and a backslash
            while let Some(end) = chars.next() {
                if end == '\u{7}' || (end == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                    break;
                }
            }
        }
    }
    clean
}

/// The one-time code of a device login: two blocks of capitals and digits joined by a dash.
fn first_device_code(output: &str) -> Option<String> {
    output
        .split_whitespace()
        .find(|word| {
            word.split_once('-').is_some_and(|(left, right)| {
                let block = |part: &str| {
                    (4..=8).contains(&part.len())
                        && part
                            .chars()
                            .all(|letter| letter.is_ascii_uppercase() || letter.is_ascii_digit())
                };
                block(left) && block(right)
            })
        })
        .map(str::to_owned)
}

/// The first `https` address in the output, without trailing punctuation.
fn first_url(output: &str) -> Option<String> {
    let start = output.find("https://")?;
    let url: String = output[start..]
        .chars()
        .take_while(|letter| !letter.is_whitespace())
        .collect();
    let url = url.trim_end_matches([')', ']', '.', ',', '\'', '"']);
    (url.len() > "https://".len()).then(|| url.to_owned())
}

struct Login {
    kind: AccountKind,
    status: Arc<Mutex<LoginStatus>>,
    input: Option<mpsc::Sender<String>>,
    kill: Option<Arc<dyn Fn() + Send + Sync>>,
    task: Option<tokio::task::JoinHandle<()>>,
    /// Turns true once the process is over and its output is read.
    ended: Option<watch::Receiver<bool>>,
    /// Turns true as soon as the process itself has exited, before its output is settled.
    exited: Arc<AtomicBool>,
}

impl Login {
    fn running(&self) -> bool {
        self.status.lock().state == LoginState::Running
    }
}

pub struct LoginService {
    runner: Arc<dyn LoginRunner>,
    accounts: Arc<AccountService>,
    logins: Arc<dyn ClaudeLogins>,
    codex: Option<Arc<dyn CodexAccounts>>,
    commands: Option<Arc<DispatcherConfigService>>,
    clock: Arc<dyn Clock>,
    timeout: Duration,
    running: Mutex<HashMap<Id<Account>, Login>>,
    /// Held from the check for a running Codex login until the new one is entered.
    codex_start: tokio::sync::Mutex<()>,
}

impl std::fmt::Debug for LoginService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoginService").finish_non_exhaustive()
    }
}

impl LoginService {
    #[must_use]
    pub fn new(
        runner: Arc<dyn LoginRunner>,
        accounts: Arc<AccountService>,
        logins: Arc<dyn ClaudeLogins>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            runner,
            accounts,
            logins,
            codex: None,
            commands: None,
            clock,
            timeout: LOGIN_TIMEOUT,
            running: Mutex::new(HashMap::new()),
            codex_start: tokio::sync::Mutex::new(()),
        }
    }

    /// Reads the login of Codex accounts, to check a login ended well and to name the account.
    #[must_use]
    pub fn with_codex(mut self, codex: Arc<dyn CodexAccounts>) -> Self {
        self.codex = Some(codex);
        self
    }

    /// Starts logins with the commands of the dispatcher settings, read at each start.
    #[must_use]
    pub fn with_commands(mut self, settings: Arc<DispatcherConfigService>) -> Self {
        self.commands = Some(settings);
        self
    }

    async fn stored_command(&self, kind: AccountKind) -> Option<String> {
        let settings = self.commands.as_ref()?;
        let config = settings.get().await.ok()?.config;
        let command = if kind == AccountKind::Codex {
            config.codex.command
        } else {
            config.claude.command
        };
        Some(command).filter(|command| !command.trim().is_empty())
    }

    /// Whether a Codex login of another account runs; they share one local callback port.
    fn codex_busy(&self, account: Option<Id<Account>>) -> bool {
        self.running.lock().iter().any(|(id, login)| {
            login.kind == AccountKind::Codex && login.running() && Some(*id) != account
        })
    }

    #[must_use]
    pub const fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Adds an account and logs it in; without a name it is named after the email once logged in.
    pub async fn create_and_login(
        self: &Arc<Self>,
        name: &str,
        email: Option<&str>,
        (kind, device): (AccountKind, bool),
    ) -> Result<(Account, LoginStatus), AppError> {
        if kind == AccountKind::Openrouter {
            return Err(login_kind_unsupported(kind));
        }
        let email = email
            .map(str::trim)
            .filter(|email| !email.is_empty())
            .map(checked_email)
            .transpose()?;
        let _slot = self.slot(kind).await;
        if kind == AccountKind::Codex && self.codex_busy(None) {
            return Err(codex_login_busy());
        }
        let named = !name.trim().is_empty();
        let shown = if named {
            name
        } else if kind == AccountKind::Codex {
            "Codex account"
        } else {
            email.as_deref().unwrap_or("New account")
        };
        let account = self
            .accounts
            .create_of_kind(shown, None, kind, None)
            .await?;
        let status = self.start_locked(&account, email, device, !named).await?;
        Ok((account, status))
    }

    /// Starts the login of an account; one still running is ended first.
    pub async fn login(
        self: &Arc<Self>,
        account: &Account,
        email: Option<&str>,
        device: bool,
    ) -> Result<LoginStatus, AppError> {
        if account.kind() == AccountKind::Openrouter {
            return Err(login_kind_unsupported(account.kind()));
        }
        let email = email
            .map(str::trim)
            .filter(|email| !email.is_empty())
            .map(checked_email)
            .transpose()?;
        self.start(account, email, device, false).await
    }

    /// Codex logins are entered one at a time, from the busy check to the new entry.
    async fn slot(&self, kind: AccountKind) -> Option<tokio::sync::MutexGuard<'_, ()>> {
        if kind == AccountKind::Codex {
            Some(self.codex_start.lock().await)
        } else {
            None
        }
    }

    async fn start(
        self: &Arc<Self>,
        account: &Account,
        email: Option<String>,
        device: bool,
        rename_to_email: bool,
    ) -> Result<LoginStatus, AppError> {
        let _slot = self.slot(account.kind()).await;
        self.start_locked(account, email, device, rename_to_email)
            .await
    }

    /// Like `start`, for a caller holding the Codex slot.
    async fn start_locked(
        self: &Arc<Self>,
        account: &Account,
        email: Option<String>,
        device: bool,
        rename_to_email: bool,
    ) -> Result<LoginStatus, AppError> {
        let kind = account.kind();
        let codex = kind == AccountKind::Codex;
        self.cancel(account.id(), false);
        if codex && self.codex_busy(Some(account.id())) {
            return Err(codex_login_busy());
        }
        let spec = LoginSpec {
            config_dir: account.config_dir().cloned(),
            email: if codex { None } else { email },
            kind,
            device: codex && device,
            command: self.stored_command(kind).await,
        };
        let status = Arc::new(Mutex::new(LoginStatus {
            state: LoginState::Running,
            started_at: self.clock.now(),
            url: None,
            device_code: None,
            output: String::new(),
        }));
        let process = match self.runner.start(&spec).await {
            Ok(process) => process,
            Err(error) => {
                {
                    let mut seen = status.lock();
                    seen.state = LoginState::Failed;
                    seen.output = format!("The login could not be started: {}", error.message());
                }
                let shown = status.lock().clone();
                self.running.lock().insert(
                    account.id(),
                    Login {
                        kind,
                        status,
                        input: None,
                        kill: None,
                        task: None,
                        ended: None,
                        exited: Arc::new(AtomicBool::new(true)),
                    },
                );
                return Ok(shown);
            }
        };
        let kill: Arc<dyn Fn() + Send + Sync> = Arc::from(process.kill);
        let input = process.input.clone();
        let (finish, ended) = watch::channel(false);
        let exited = Arc::new(AtomicBool::new(false));
        let watcher = Watch {
            exited: Arc::clone(&exited),
            finish,
            service: Arc::clone(self),
            status: Arc::clone(&status),
            account: account.clone(),
            rename_to_email,
            kill: Arc::clone(&kill),
        };
        let task = tokio::spawn(watcher.run(process.output, process.exit));
        let shown = status.lock().clone();
        self.running.lock().insert(
            account.id(),
            Login {
                kind,
                status,
                input: Some(input),
                kill: Some(kill),
                task: Some(task),
                ended: Some(ended),
                exited,
            },
        );
        Ok(shown)
    }

    /// How the last login of the account stands, if there was one.
    #[must_use]
    pub fn status(&self, account: Id<Account>) -> Option<LoginStatus> {
        self.running
            .lock()
            .get(&account)
            .map(|login| login.status.lock().clone())
    }

    /// Hands the code of the browser to the running login.
    pub fn code(&self, account: &Account, code: &str) -> Result<(), AppError> {
        if account.kind() == AccountKind::Codex {
            return Err(login_code_not_needed());
        }
        let sender = {
            let running = self.running.lock();
            running
                .get(&account.id())
                .filter(|login| login.running())
                .and_then(|login| login.input.clone())
        };
        let Some(sender) = sender else {
            return Err(not_running(account.slug()));
        };
        let code = code.trim();
        if code.is_empty() {
            return Err(code_empty());
        }
        sender
            .try_send(format!("{code}\n"))
            .map_err(|_| not_running(account.slug()))
    }

    /// Ends a running login; `keep` false also forgets how it went.
    pub fn cancel(&self, account: Id<Account>, keep: bool) {
        self.end(account, keep, true);
    }

    /// Ends a running login and gives its process a moment to exit; it lets go of its files.
    pub async fn stop(&self, account: Id<Account>) {
        if let Some(mut ended) = self.end(account, false, false) {
            let _ = tokio::time::timeout(STOP_GRACE, ended.wait_for(|done| *done)).await;
        }
    }

    /// Kills a running login; with `abort` it is no longer followed. The receiver tells the end.
    fn end(&self, account: Id<Account>, keep: bool, abort: bool) -> Option<watch::Receiver<bool>> {
        let mut running = self.running.lock();
        let mut ended = None;
        if let Some(login) = running.get_mut(&account) {
            if login.running() {
                login.status.lock().state = LoginState::Cancelled;
                if let Some(kill) = &login.kill {
                    kill();
                }
                // an exited process holds no files; its follow-up may wait on the caller
                let exited = login.exited.load(Ordering::SeqCst);
                if !exited {
                    ended.clone_from(&login.ended);
                }
                if exited && let Some(task) = login.task.take() {
                    task.abort();
                }
            }
            if abort && let Some(task) = login.task.take() {
                task.abort();
            }
        }
        if !keep {
            running.remove(&account);
        }
        ended
    }

    /// Ends every login, as the daemon stops.
    pub fn close(&self) {
        let ids: Vec<Id<Account>> = self.running.lock().keys().copied().collect();
        for id in ids {
            self.cancel(id, true);
        }
    }

    /// The email of the person logged in to the account.
    async fn email_of(&self, account: &Account) -> Option<String> {
        if account.kind() == AccountKind::Codex {
            let codex = self.codex.as_ref()?;
            return codex.login(account.config_dir()).await.found()?.email;
        }
        self.logins.email(account.config_dir()).await
    }

    /// Names the account after the email its login belongs to.
    async fn rename_to_email(&self, account: &Account) {
        let Some(email) = self.email_of(account).await else {
            return;
        };
        let patch = AccountPatch {
            name: Some(email),
            ..AccountPatch::default()
        };
        let Ok(current) = self.accounts.get(account.id()).await else {
            return;
        };
        if let Err(error) = self
            .accounts
            .update(current.id(), patch, current.version())
            .await
        {
            tracing::debug!(code = error.code(), "account not renamed after its login");
        }
    }
}

#[async_trait]
impl RemovalHook for LoginService {
    async fn removing(&self, account: &Account) {
        self.stop(account.id()).await;
    }
}

/// Follows one running login: collects its output, watches the clock and settles the outcome.
struct Watch {
    exited: Arc<AtomicBool>,
    service: Arc<LoginService>,
    status: Arc<Mutex<LoginStatus>>,
    account: Account,
    rename_to_email: bool,
    kill: Arc<dyn Fn() + Send + Sync>,
    finish: watch::Sender<bool>,
}

impl Watch {
    /// Adds what the CLI printed, and keeps the first login page and device code it names.
    fn push(&self, chunk: &str) {
        let mut seen = self.status.lock();
        seen.output = tail(&format!("{}{}", seen.output, without_ansi(chunk)));
        if seen.url.is_none() {
            seen.url = first_url(&seen.output);
        }
        if seen.device_code.is_none() && self.account.kind() == AccountKind::Codex {
            seen.device_code = first_device_code(&seen.output);
        }
    }

    /// A finished Codex login must have left a login in the home of the account.
    async fn left_a_login(&self) -> bool {
        let Some(codex) = &self.service.codex else {
            return true;
        };
        let started = self.status.lock().started_at;
        // an `auth.json` older than this login is the one of an earlier login
        codex
            .login(self.account.config_dir())
            .await
            .found()
            .is_some_and(|login| login.updated_at.is_none_or(|at| at >= started))
    }

    async fn run(self, output: mpsc::Receiver<String>, exit: oneshot::Receiver<Option<i32>>) {
        let finish = self.finish.clone();
        self.follow(output, exit).await;
        let _ = finish.send(true);
    }

    async fn follow(
        self,
        mut output: mpsc::Receiver<String>,
        mut exit: oneshot::Receiver<Option<i32>>,
    ) {
        let collect = async {
            while let Some(chunk) = output.recv().await {
                self.push(&chunk);
            }
        };
        let code = tokio::select! {
            () = collect => (&mut exit).await.ok().flatten(),
            result = &mut exit => result.ok().flatten(),
            () = tokio::time::sleep(self.service.timeout) => {
                {
                    let mut seen = self.status.lock();
                    seen.output = tail(&format!("{}\nThe login took too long and was stopped.", seen.output));
                    seen.state = LoginState::Failed;
                }
                (self.kill)();
                return;
            }
        };
        self.exited.store(true, Ordering::SeqCst);
        // the readers may still hold the last lines when the process has ended
        let rest = async {
            while let Some(chunk) = output.recv().await {
                self.push(&chunk);
            }
        };
        let _ = tokio::time::timeout(OUTPUT_GRACE, rest).await;
        if self.status.lock().state != LoginState::Running {
            return;
        }
        if code != Some(0) {
            self.status.lock().state = LoginState::Failed;
            (self.kill)();
            return;
        }
        if self.account.kind() == AccountKind::Codex && !self.left_a_login().await {
            let mut seen = self.status.lock();
            seen.output = tail(&format!("{}\nCodex ended without a login.", seen.output));
            seen.state = LoginState::Failed;
            return;
        }
        if self.rename_to_email {
            self.service.rename_to_email(&self.account).await;
        }
        let mut seen = self.status.lock();
        if seen.state == LoginState::Running {
            seen.state = LoginState::Done;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emails_are_checked_for_the_command_line() {
        for good in ["me@example.com", "a.b+c@d-e.org", "x_y@host"] {
            assert_eq!(checked_email(&format!(" {good} ")).unwrap(), good);
        }
        for bad in [
            "",
            "me",
            "@example.com",
            "me@",
            "a@b@c",
            "me@example.com & calc",
            "me@example.com\"",
            "-me@example.com",
            "me@exa mple.com",
            "me@example.com|x",
            "100%@example.com",
            "me@exa%41mple.com",
            &format!("{}@x.com", "a".repeat(250)),
        ] {
            let error = checked_email(bad).unwrap_err();
            assert_eq!(error.code(), "account-invalid", "{bad}");
        }
    }

    #[test]
    fn the_output_keeps_its_end() {
        assert_eq!(tail("short"), "short");
        let long = format!("{}end", "x".repeat(OUTPUT_MAX_CHARS));
        let kept = tail(&long);
        assert_eq!(kept.chars().count(), OUTPUT_MAX_CHARS);
        assert!(kept.ends_with("xend"));
    }

    #[test]
    fn finds_the_login_page_in_the_output() {
        assert_eq!(first_url("no link here"), None);
        assert_eq!(
            first_url(
                "Opening browser\nVisit https://claude.ai/oauth/authorize?code=true&x=1 to continue"
            ),
            Some(String::from(
                "https://claude.ai/oauth/authorize?code=true&x=1"
            ))
        );
        assert_eq!(
            first_url("(see https://claude.ai/login)."),
            Some(String::from("https://claude.ai/login"))
        );
        assert_eq!(first_url("https://"), None);
    }

    #[test]
    fn terminal_sequences_are_dropped_from_the_output() {
        assert_eq!(without_ansi("\u{1b}[94mcode\u{1b}[0m"), "code");
        assert_eq!(
            without_ansi("\u{1b}]8;;https://a.example/x\u{7}link\u{1b}]8;;\u{1b}\\ end"),
            "link end"
        );
        assert_eq!(without_ansi("plain"), "plain");
    }

    #[test]
    fn states_have_wire_names() {
        let names: Vec<&str> = [
            LoginState::Running,
            LoginState::Done,
            LoginState::Failed,
            LoginState::Cancelled,
        ]
        .map(LoginState::as_str)
        .to_vec();
        assert_eq!(names, ["running", "done", "failed", "cancelled"]);
    }
}
