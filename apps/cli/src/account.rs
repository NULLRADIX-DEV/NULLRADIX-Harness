use std::io::{self, BufRead, IsTerminal};
use std::process::ExitCode;
use std::str::FromStr;
use std::time::Duration;

use anyhow::{Context, bail};
use clap::{Args, Subcommand, ValueEnum};
use nullradix_api::{
    AccountDto, AccountKindDto, AccountStatusDto, CreateAccount, CreateAccountLogin, LoginCode,
    LoginDto, LoginStateDto, SecretsCauseDto, SecretsHealth, StartLogin, UpdateAccount,
    UsageReasonDto, UsageWindowDto,
};
use nullradix_client::{Client, ClientError};

/// How often a running login is looked at.
const LOGIN_POLL: Duration = Duration::from_secs(1);

#[derive(Subcommand)]
pub(crate) enum AccountCommand {
    /// List the accounts runs are spread over
    List {
        /// Print JSON instead of a table
        #[arg(long)]
        json: bool,
    },
    /// Show the login and the usage limits of every account
    Usage {
        /// Ask Anthropic again instead of using a reading of the last minute
        #[arg(long)]
        fresh: bool,
        /// Print JSON instead of text
        #[arg(long)]
        json: bool,
    },
    /// Add an account with its own folder, or take over an existing one
    Add(AddArgs),
    /// Log an account in with `claude auth login` or `codex login`; it opens the browser
    Login {
        /// Account id, as `nullradix account list` shows it
        account: String,
        /// Email the login page of the browser starts with; Claude only
        #[arg(long)]
        email: Option<String>,
        /// Log in with a code typed on the login page instead of a local callback; Codex only
        #[arg(long)]
        device: bool,
        /// Start the login and return, without following it
        #[arg(long)]
        no_wait: bool,
    },
    /// Change name, fallback switch or limits of an account
    Set(SetArgs),
    /// Let runs use the account
    Enable {
        /// Account id, as `nullradix account list` shows it
        account: String,
    },
    /// Keep runs away from the account
    Disable {
        /// Account id, as `nullradix account list` shows it
        account: String,
    },
    /// Let the dispatcher use a paused account again before its pause ends
    Resume {
        /// Account id, as `nullradix account list` shows it
        account: String,
    },
    /// Remove an account and its stored token
    Remove {
        /// Account id, as `nullradix account list` shows it
        account: String,
        /// Also delete the account's own Claude folder, with its login
        #[arg(long)]
        delete_dir: bool,
    },
    /// Store or forget the long-lived token of `claude setup-token`
    #[command(subcommand)]
    Token(TokenCommand),
}

#[derive(Subcommand)]
pub(crate) enum TokenCommand {
    /// Read the token from standard input and keep it in the secret store
    Set {
        /// Account id, as `nullradix account list` shows it
        account: String,
    },
    /// Forget the token; runs use the login in the account's folder again
    Clear {
        /// Account id, as `nullradix account list` shows it
        account: String,
    },
}

/// The providers an account is added for; `OpenRouter` accounts have no folder to log in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum KindArg {
    Claude,
    Codex,
}

impl KindArg {
    const fn dto(self) -> AccountKindDto {
        match self {
            Self::Claude => AccountKindDto::Claude,
            Self::Codex => AccountKindDto::Codex,
        }
    }
}

#[derive(Args)]
pub(crate) struct AddArgs {
    /// Display name; the account id is made from it
    name: String,
    /// Which CLI the account logs in to
    #[arg(long, value_enum, default_value = "claude")]
    kind: KindArg,
    /// Existing folder to take over, such as ~/.mcacc/work or ~/.codex
    #[arg(long)]
    dir: Option<String>,
    /// Log the account in right away
    #[arg(long, conflicts_with = "dir")]
    login: bool,
    /// Email the login page of the browser starts with; Claude only
    #[arg(long, requires = "login")]
    email: Option<String>,
    /// Log in with a code typed on the login page instead of a local callback; Codex only
    #[arg(long, requires = "login")]
    device: bool,
}

#[derive(Args)]
pub(crate) struct SetArgs {
    /// Account id, as `nullradix account list` shows it
    account: String,
    /// New display name
    #[arg(long)]
    name: Option<String>,
    /// Use the account only when no other allowed account is free, or not: true or false
    #[arg(long, value_name = "BOOL")]
    fallback: Option<bool>,
    /// Usage ceiling in percent for the five hour window, or `none` for the default
    #[arg(long, value_name = "PERCENT|none")]
    limit_five_hour: Option<LimitArg>,
    /// Usage ceiling in percent for the week, or `none` for the default
    #[arg(long, value_name = "PERCENT|none")]
    limit_week: Option<LimitArg>,
}

/// A limit given on the command line; the daemon checks the range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LimitArg {
    Percent(i64),
    Default,
}

impl FromStr for LimitArg {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.eq_ignore_ascii_case("none") {
            return Ok(Self::Default);
        }
        text.trim_end_matches('%')
            .parse()
            .map(Self::Percent)
            .map_err(|_| format!("`{text}` is neither a whole number nor `none`"))
    }
}

impl LimitArg {
    const fn value(self) -> Option<i64> {
        match self {
            Self::Percent(percent) => Some(percent),
            Self::Default => None,
        }
    }
}

pub(crate) fn run(command: AccountCommand, client: &Client) -> anyhow::Result<ExitCode> {
    match command {
        AccountCommand::List { json } => list(client, json)?,
        AccountCommand::Add(args) => add(client, args)?,
        AccountCommand::Login {
            account,
            email,
            device,
            no_wait,
        } => {
            let found = find(client, &account)?;
            let request = login_request(found.kind, email, device)?;
            let started = client.start_login(found.id, &request)?;
            println!("login started for {account}");
            if !no_wait {
                follow_login(client, &found, started)?;
            }
        }
        AccountCommand::Usage { fresh, json } => usage(client, fresh, json)?,
        AccountCommand::Set(args) => set(client, args)?,
        AccountCommand::Enable { account } => switch(client, &account, true)?,
        AccountCommand::Disable { account } => switch(client, &account, false)?,
        AccountCommand::Resume { account } => {
            let found = find(client, &account)?;
            let resumed = client.resume_account(found.id)?;
            println!("{}", describe(&resumed));
        }
        AccountCommand::Remove {
            account,
            delete_dir,
        } => {
            let found = find(client, &account)?;
            client
                .delete_account(found.id, found.version, delete_dir)
                .map_err(|error| person_only(error, "remove an account", "remove it"))
                .with_context(|| format!("cannot remove {account}"))?;
            println!("removed {account}");
        }
        AccountCommand::Token(token) => {
            return refuse_token_change(token, &mut io::stdin().lock());
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn list(client: &Client, json: bool) -> anyhow::Result<()> {
    let accounts = client.list_accounts()?.items;
    if json {
        println!("{}", serde_json::to_string_pretty(&accounts)?);
        return Ok(());
    }
    for account in &accounts {
        println!("{}", describe(account));
    }
    if let Some(hint) = client
        .secrets_status()
        .ok()
        .and_then(|secrets| secrets_hint(&secrets))
    {
        eprintln!("{hint}");
    }
    Ok(())
}

/// What to do when stored tokens cannot be read now; none while they can.
fn secrets_hint(secrets: &SecretsHealth) -> Option<String> {
    let cause = match secrets.cause? {
        SecretsCauseDto::KeyMissing => "the data key of this database is not on this machine",
        SecretsCauseDto::KeyWrong => "the data key on this machine does not open this database",
        SecretsCauseDto::VaultMissing => "the database holds tokens but no vault for their key",
        SecretsCauseDto::StoreUnreachable => {
            return Some(format!(
                "stored tokens cannot be read: the secret store ({}) did not answer, unlock it and try again",
                secrets.backend
            ));
        }
        SecretsCauseDto::DatabaseFailed => {
            return Some(String::from(
                "stored tokens cannot be read: the database did not answer, see the daemon log and try again",
            ));
        }
    };
    Some(format!(
        "stored tokens cannot be read: {cause}; run `nullradix confirm`, then reset the secrets in Settings > Accounts and enter the tokens again"
    ))
}

fn set(client: &Client, args: SetArgs) -> anyhow::Result<()> {
    let account = find(client, &args.account)?;
    change(
        client,
        &account,
        &UpdateAccount {
            version: account.version,
            name: args.name,
            fallback: args.fallback,
            limit_five_hour: args.limit_five_hour.map(LimitArg::value),
            limit_week: args.limit_week.map(LimitArg::value),
            ..UpdateAccount::default()
        },
    )
}

fn switch(client: &Client, slug: &str, enabled: bool) -> anyhow::Result<()> {
    let account = find(client, slug)?;
    change(
        client,
        &account,
        &UpdateAccount {
            version: account.version,
            enabled: Some(enabled),
            ..UpdateAccount::default()
        },
    )
}

fn change(client: &Client, account: &AccountDto, update: &UpdateAccount) -> anyhow::Result<()> {
    let changed = client.update_account(account.id, update)?;
    println!("updated {}", describe(&changed));
    Ok(())
}

/// What a login asks of the daemon; an email is for Claude and a device code for Codex.
fn login_request(
    kind: AccountKindDto,
    email: Option<String>,
    device: bool,
) -> anyhow::Result<StartLogin> {
    let codex = kind == AccountKindDto::Codex;
    if codex && email.is_some() {
        bail!("--email is for Claude accounts; the login page of Codex asks for the email itself");
    }
    if !codex && device {
        bail!("--device is for Codex accounts; Claude shows a code on its login page instead");
    }
    Ok(StartLogin { email, device })
}

/// The kind a request names; a Claude account is the default and leaves it out.
fn kind_of(kind: KindArg) -> Option<AccountKindDto> {
    (kind != KindArg::Claude).then(|| kind.dto())
}

fn add(client: &Client, args: AddArgs) -> anyhow::Result<()> {
    let kind = kind_of(args.kind);
    if !args.login {
        let account = client.create_account(&CreateAccount {
            name: args.name,
            config_dir: args.dir,
            kind,
        })?;
        println!("added {} ({})", account.slug, account.name);
        return Ok(());
    }
    let request = login_request(args.kind.dto(), args.email, args.device)?;
    let started = client.create_account_login(&CreateAccountLogin {
        name: Some(args.name),
        email: request.email,
        kind,
        device: request.device,
    })?;
    println!("added {} ({})", started.account.slug, started.account.name);
    follow_login(client, &started.account, started.login)
}

/// Waits for a login, shows its page and forwards the code a person pastes.
fn follow_login(client: &Client, account: &AccountDto, first: LoginDto) -> anyhow::Result<()> {
    // a Codex login takes no code, so nothing is read from the terminal for it
    let codex = account.kind == nullradix_api::AccountKindDto::Codex;
    let typed = (!codex && std::io::stdin().is_terminal()).then(|| {
        let (sender, receiver) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || {
            for line in io::stdin().lock().lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    return;
                }
            }
        });
        receiver
    });
    if typed.is_some() {
        eprintln!("If Claude asks for a code, paste it here and press Enter.");
    }
    let mut shown_url = false;
    let mut shown_code = false;
    let mut login = first;
    loop {
        if let Some(url) = login.url.as_deref().filter(|_| !shown_url) {
            if login.device_code.is_some() {
                eprintln!("Open {url}");
            } else {
                eprintln!("If no browser opened, visit {url}");
            }
            shown_url = true;
        }
        if let Some(code) = login.device_code.as_deref().filter(|_| !shown_code) {
            eprintln!("Enter the code {code} on that page.");
            shown_code = true;
        }
        match login.state {
            LoginStateDto::Running => {}
            LoginStateDto::Done => {
                println!("{} is logged in", account.slug);
                return Ok(());
            }
            LoginStateDto::Failed => bail!("the login failed:\n{}", failure(&login.output)),
            LoginStateDto::Cancelled => bail!("the login was cancelled"),
        }
        match typed.as_ref().map(|lines| lines.recv_timeout(LOGIN_POLL)) {
            Some(Ok(line)) if !line.trim().is_empty() => {
                client.send_login_code(account.id, &LoginCode { code: line })?;
            }
            Some(Ok(_)) => {}
            Some(Err(_)) | None => std::thread::sleep(LOGIN_POLL),
        }
        login = client.get_login(account.id)?;
    }
}

/// The last lines of what Claude Code printed, without the login page and the prompts.
fn failure(output: &str) -> String {
    let lines: Vec<&str> = output
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.contains("https://"))
        .collect();
    let start = lines.len().saturating_sub(6);
    lines[start..].join("\n")
}

fn usage(client: &Client, fresh: bool, json: bool) -> anyhow::Result<()> {
    let items = client.account_usage(fresh)?.items;
    if json {
        println!("{}", serde_json::to_string_pretty(&items)?);
        return Ok(());
    }
    let accounts = if items.is_empty() {
        Vec::new()
    } else {
        client.list_accounts()?.items
    };
    for status in &items {
        let kind = accounts
            .iter()
            .find(|account| account.id == status.account_id)
            .map_or(AccountKindDto::Claude, |account| account.kind);
        println!("{}", describe_usage(status, kind));
    }
    Ok(())
}

fn window(name: &str, window: Option<UsageWindowDto>) -> String {
    match window {
        Some(window) => match window.resets_at {
            Some(at) => format!(
                "{name} {}% (resets {})",
                window.percent,
                nullradix_domain::Timestamp::from_millis(at)
            ),
            None => format!("{name} {}%", window.percent),
        },
        None => format!("{name} -"),
    }
}

const fn reason_text(reason: UsageReasonDto, kind: AccountKindDto) -> &'static str {
    let codex = matches!(kind, AccountKindDto::Codex);
    match reason {
        UsageReasonDto::Off if codex => "the usage is switched off in the interface settings",
        UsageReasonDto::Off => "the Claude usage is switched off in the interface settings",
        UsageReasonDto::Disabled => "the account is disabled",
        UsageReasonDto::NoLogin if codex => "no Codex login found in the account's folder",
        UsageReasonDto::NoLogin => "no Claude login found in the account's folder",
        UsageReasonDto::TokenExpired => "the login expired, log in again with Claude Code",
        UsageReasonDto::RequestFailed => "Anthropic did not answer",
        UsageReasonDto::RateLimited => "Anthropic asked to wait before the next request",
        UsageReasonDto::NoData => "Codex has not written any limits for the account yet",
    }
}

/// One line per account: id, login, plan and the two limit windows, or why there are none.
fn describe_usage(status: &AccountStatusDto, kind: AccountKindDto) -> String {
    let login = match (&status.email, status.logged_in) {
        (Some(email), _) => email.clone(),
        (None, Some(true)) => String::from("logged in"),
        (None, Some(false)) => String::from("not logged in"),
        (None, None) => String::from("login not checked"),
    };
    let numbers = match status.usage.reason {
        Some(reason) => format!("no limits: {}", reason_text(reason, kind)),
        None => format!(
            "{}  {}",
            window("5h", status.usage.five_hour),
            window("week", status.usage.seven_day)
        ),
    };
    let plan = status.usage.plan.as_deref().unwrap_or("-");
    format!(
        "{:<16} {:<24} plan {:<6} {numbers}",
        status.slug, login, plan
    )
}

/// One line per account: id, name, switches, limits and whether a run token is stored.
fn describe(account: &AccountDto) -> String {
    let limit =
        |value: Option<i64>| value.map_or_else(|| String::from("-"), |pct| format!("{pct}%"));
    let state = match (account.enabled, account.fallback) {
        (false, _) => "disabled",
        (true, true) => "fallback",
        (true, false) => "enabled",
    };
    let token = if account.has_run_token { "set" } else { "none" };
    let folder = account
        .config_dir
        .as_deref()
        .map_or_else(|| String::from("the server's own login"), str::to_owned);
    let pause = account.paused_until.map_or_else(String::new, |until| {
        format!(
            "  paused until {} ({})",
            nullradix_domain::Timestamp::from_millis(until),
            account.pause_reason.as_deref().unwrap_or("-")
        )
    });
    // a Claude account is the usual one and needs no mark
    let kind = match account.kind {
        AccountKindDto::Claude => "",
        AccountKindDto::Codex => "  codex",
        AccountKindDto::Openrouter => "  openrouter",
    };
    format!(
        "{:<16} {:<20} {:<8} 5h {:<5} week {:<5} token {:<4} {}{kind}{pause}",
        account.slug,
        account.name,
        state,
        limit(account.limit_five_hour),
        limit(account.limit_week),
        token,
        folder
    )
}

/// The account with this id, as the list shows it.
fn find(client: &Client, slug: &str) -> anyhow::Result<AccountDto> {
    let accounts = client.list_accounts()?.items;
    match accounts.into_iter().find(|account| account.slug == slug) {
        Some(account) => Ok(account),
        None => bail!("no account has the id {slug}, `nullradix account list` shows them"),
    }
}

/// A token never sets, clears or removes these; says where the person does it.
fn person_only(error: ClientError, what: &str, verb: &str) -> anyhow::Error {
    match error {
        ClientError::Refused { code, .. } if code == "command-change-needs-person" => {
            person_hint(what, verb)
        }
        other => other.into(),
    }
}

fn person_hint(what: &str, verb: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "only the person in the app can {what}: run `nullradix confirm`, then {verb} in Settings > Accounts"
    )
}

/// The CLI always acts with a token, so a run token change fails here without reading `input`.
fn refuse_token_change(
    command: TokenCommand,
    _input: &mut impl BufRead,
) -> anyhow::Result<ExitCode> {
    let (account, what, verb, done) = match command {
        TokenCommand::Set { account } => (
            account,
            "set a run token",
            "set it",
            "cannot store the token of",
        ),
        TokenCommand::Clear { account } => (
            account,
            "remove a run token",
            "remove it",
            "cannot clear the token of",
        ),
    };
    Err(person_hint(what, verb).context(format!("{done} {account}")))
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    fn account() -> AccountDto {
        AccountDto {
            id: Uuid::from_u128(1),
            slug: String::from("max"),
            name: String::from("Max"),
            kind: nullradix_api::AccountKindDto::Claude,
            config_dir: Some(String::from("/data/accounts/max")),
            enabled: true,
            fallback: false,
            limit_five_hour: Some(50),
            limit_week: None,
            has_run_token: true,
            paused_until: None,
            pause_reason: None,
            created_at: 1,
            updated_at: 1,
            version: 1,
        }
    }

    fn status(reason: Option<UsageReasonDto>) -> AccountStatusDto {
        AccountStatusDto {
            account_id: Uuid::from_u128(1),
            slug: String::from("max"),
            logged_in: Some(true),
            email: Some(String::from("max@example.com")),
            folder: String::from("/a"),
            login: None,
            usage: nullradix_api::UsageDto {
                available: reason.is_none(),
                reason,
                plan: Some(String::from("max")),
                five_hour: Some(UsageWindowDto {
                    percent: 42,
                    resets_at: Some(1_700_000_000_123),
                }),
                seven_day: Some(UsageWindowDto {
                    percent: 7,
                    resets_at: None,
                }),
                fetched_at: Some(1),
            },
        }
    }

    /// A reader that fails the test when anything reads from it.
    struct NoRead;

    impl io::Read for NoRead {
        fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
            panic!("standard input was read");
        }
    }

    impl BufRead for NoRead {
        fn fill_buf(&mut self) -> io::Result<&[u8]> {
            panic!("standard input was read");
        }

        fn consume(&mut self, _amount: usize) {}
    }

    #[test]
    fn a_token_change_names_the_person_and_never_reads_standard_input() {
        let set = refuse_token_change(
            TokenCommand::Set {
                account: String::from("max"),
            },
            &mut NoRead,
        )
        .unwrap_err();
        let text = format!("{set:#}");
        assert!(text.contains("cannot store the token of max"), "{text}");
        assert!(text.contains("set a run token"), "{text}");
        assert!(text.contains("nullradix confirm"), "{text}");
        assert!(text.contains("Settings > Accounts"), "{text}");
        let clear = refuse_token_change(
            TokenCommand::Clear {
                account: String::from("max"),
            },
            &mut NoRead,
        )
        .unwrap_err();
        let text = format!("{clear:#}");
        assert!(text.contains("cannot clear the token of max"), "{text}");
        assert!(text.contains("remove a run token"), "{text}");
    }

    fn locked(cause: Option<SecretsCauseDto>) -> SecretsHealth {
        SecretsHealth {
            status: if cause.is_some() {
                nullradix_api::SecretsStatusDto::Locked
            } else {
                nullradix_api::SecretsStatusDto::Ready
            },
            cause,
            backend: String::from("Credential Manager"),
        }
    }

    #[test]
    fn a_lost_data_key_names_the_cause_and_the_remedy() {
        assert_eq!(secrets_hint(&locked(None)), None);
        for (cause, said) in [
            (SecretsCauseDto::KeyMissing, "not on this machine"),
            (SecretsCauseDto::KeyWrong, "does not open this database"),
            (SecretsCauseDto::VaultMissing, "no vault for their key"),
        ] {
            let text = secrets_hint(&locked(Some(cause))).unwrap();
            assert!(text.contains(said), "{text}");
            assert!(text.contains("nullradix confirm"), "{text}");
            assert!(
                text.contains("reset the secrets in Settings > Accounts"),
                "{text}"
            );
        }
        let down = secrets_hint(&locked(Some(SecretsCauseDto::StoreUnreachable))).unwrap();
        assert!(down.contains("Credential Manager"), "{down}");
        assert!(
            !down.contains("reset"),
            "a reset cannot help while the store is down: {down}"
        );
        let broken = secrets_hint(&locked(Some(SecretsCauseDto::DatabaseFailed))).unwrap();
        assert!(broken.contains("database did not answer"), "{broken}");
        assert!(
            !broken.contains("Credential Manager") && !broken.contains("reset"),
            "the key store is not the cause: {broken}"
        );
    }

    #[test]
    fn a_refused_removal_names_the_place_of_the_person() {
        let refused = ClientError::Refused {
            status: 403,
            code: String::from("command-change-needs-person"),
            detail: String::from("only the person can"),
        };
        let text = person_only(refused, "remove an account", "remove it").to_string();
        assert!(text.contains("remove an account"), "{text}");
        assert!(text.contains("nullradix confirm"), "{text}");
        assert!(text.contains("Settings > Accounts"), "{text}");
        let other = ClientError::Refused {
            status: 409,
            code: String::from("version-conflict"),
            detail: String::from("stale"),
        };
        let text = person_only(other, "remove an account", "remove it").to_string();
        assert!(text.contains("version-conflict"), "{text}");
        assert!(!text.contains("Settings"), "{text}");
    }

    #[test]
    fn describes_usage_with_windows_or_the_reason_for_none() {
        let line = describe_usage(&status(None), AccountKindDto::Claude);
        assert!(line.starts_with("max "));
        assert!(line.contains("max@example.com"));
        assert!(line.contains("plan max"));
        assert!(line.contains("5h 42% (resets 2023-11-14T22:13:20.123Z)"));
        assert!(line.ends_with("week 7%"));
        let none = describe_usage(
            &status(Some(UsageReasonDto::NoLogin)),
            AccountKindDto::Claude,
        );
        assert!(none.contains("no limits: no Claude login found"));
        assert!(!none.contains("5h"));
        let mut quiet = status(None);
        quiet.email = None;
        quiet.logged_in = Some(false);
        quiet.usage.five_hour = None;
        quiet.usage.plan = None;
        let line = describe_usage(&quiet, AccountKindDto::Claude);
        assert!(line.contains("not logged in"));
        assert!(line.contains("plan -"));
        assert!(line.contains("5h -"));
        // a login nobody looked at is no missing login
        quiet.logged_in = None;
        quiet.usage.reason = Some(UsageReasonDto::Off);
        let line = describe_usage(&quiet, AccountKindDto::Claude);
        assert!(line.contains("login not checked"));
        assert!(!line.contains("not logged in"));
    }
    #[test]
    fn a_codex_account_has_its_own_words_for_no_limits() {
        let none = describe_usage(
            &status(Some(UsageReasonDto::NoLogin)),
            AccountKindDto::Codex,
        );
        assert!(none.contains("no Codex login found"), "{none}");
        assert!(!none.contains("Claude"), "{none}");
        let off = describe_usage(&status(Some(UsageReasonDto::Off)), AccountKindDto::Codex);
        assert!(!off.contains("Claude"), "{off}");
        let nothing = describe_usage(&status(Some(UsageReasonDto::NoData)), AccountKindDto::Codex);
        assert!(nothing.contains("has not written any limits"), "{nothing}");
    }

    #[test]
    fn a_login_takes_an_email_for_claude_and_a_device_code_for_codex() {
        let claude = login_request(
            AccountKindDto::Claude,
            Some(String::from("me@example.com")),
            false,
        )
        .unwrap();
        assert_eq!(claude.email.as_deref(), Some("me@example.com"));
        assert!(!claude.device);
        let codex = login_request(AccountKindDto::Codex, None, true).unwrap();
        assert!(codex.email.is_none() && codex.device);
        let email = login_request(
            AccountKindDto::Codex,
            Some(String::from("me@example.com")),
            false,
        )
        .unwrap_err();
        assert!(
            email.to_string().contains("--email is for Claude"),
            "{email}"
        );
        let device = login_request(AccountKindDto::Claude, None, true).unwrap_err();
        assert!(
            device.to_string().contains("--device is for Codex"),
            "{device}"
        );
    }

    #[test]
    fn the_kind_argument_names_codex_and_leaves_claude_out_of_the_request() {
        use clap::Parser;

        #[derive(Parser)]
        struct Cli {
            #[command(subcommand)]
            command: AccountCommand,
        }

        let parsed = Cli::try_parse_from(["x", "add", "GPT", "--kind", "codex", "--login"])
            .map(|cli| cli.command);
        let Ok(AccountCommand::Add(args)) = parsed else {
            panic!("the add command was not parsed");
        };
        assert_eq!(args.kind, KindArg::Codex);
        assert_eq!(kind_of(args.kind), Some(AccountKindDto::Codex));
        assert_eq!(kind_of(KindArg::Claude), None);
        // a device code needs a login, and an unknown kind is no account
        assert!(Cli::try_parse_from(["x", "add", "GPT", "--device"]).is_err());
        assert!(Cli::try_parse_from(["x", "add", "GPT", "--kind", "gemini"]).is_err());
        let claude = Cli::try_parse_from(["x", "add", "Max"]).map(|cli| cli.command);
        let Ok(AccountCommand::Add(args)) = claude else {
            panic!("the add command was not parsed");
        };
        assert_eq!(args.kind, KindArg::Claude);
    }

    #[test]
    fn limits_are_numbers_or_none() {
        assert_eq!("80".parse(), Ok(LimitArg::Percent(80)));
        assert_eq!("80%".parse(), Ok(LimitArg::Percent(80)));
        assert_eq!("None".parse(), Ok(LimitArg::Default));
        assert!("many".parse::<LimitArg>().is_err());
        assert_eq!(LimitArg::Percent(80).value(), Some(80));
        assert_eq!(LimitArg::Default.value(), None);
    }

    #[test]
    fn describes_an_account_without_any_secret() {
        let line = describe(&account());
        assert!(line.starts_with("max "));
        assert!(line.contains("enabled"));
        assert!(line.contains("5h 50%"));
        assert!(line.contains("week -"));
        assert!(line.contains("token set"));
        assert!(line.ends_with("/data/accounts/max"));
        let mut off = account();
        off.enabled = false;
        off.config_dir = None;
        off.has_run_token = false;
        let line = describe(&off);
        assert!(line.contains("disabled"));
        assert!(line.contains("token none"));
        assert!(line.contains("the server's own login"));
        off.enabled = true;
        off.fallback = true;
        assert!(describe(&off).contains("fallback"));
        assert!(!describe(&off).contains("codex"));
        off.kind = AccountKindDto::Codex;
        assert!(describe(&off).contains("  codex"));
        off.kind = AccountKindDto::Claude;
        off.paused_until = Some(1_800_000_000_000);
        off.pause_reason = Some(String::from("usage-limit"));
        assert!(describe(&off).ends_with("  paused until 2027-01-15T08:00:00.000Z (usage-limit)"));
    }
}
