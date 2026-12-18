//! The `nullradix` command line and daemon.

mod account;
mod backup;
mod board;
mod budget;
mod claude;
mod claude_slots;
mod comment;
mod config;
mod confirm;
mod connect;
mod costs;
mod customize;
mod daemon;
mod database_backups;
mod desktop;
mod dispatcher;
mod dispatcher_prompt;
mod doc;
mod hook;
mod image_files;
mod inbox;
mod init;
mod install;
mod intake;
mod logging;
mod mcp;
mod note;
mod open;
mod plan;
mod plugin;
mod plugin_install;
mod project;
mod question;
mod refresh;
mod research;
mod run;
mod secrets;
mod selection;
mod session;
mod status;
mod step;
mod stop;
mod stop_signal;
mod table;
mod team;
mod theme;
mod theme_assets;
mod theme_catalog;
mod themes;
mod ticket;
mod token;

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Context;
use clap::{Args, Parser, Subcommand};

use nullradix_os::Paths;

use crate::config::{Config, Overrides, Profile};
use crate::selection::BoardChoice;

#[derive(Parser)]
#[command(
    name = "nullradix",
    version,
    about = "Local workbench for parallel Claude Code sessions"
)]
struct Cli {
    /// Data profile, defaults to dev for debug builds
    #[arg(long, env = "NULLRADIX_PROFILE", value_enum, global = true)]
    profile: Option<Profile>,
    /// Keep all data below this directory instead of the platform defaults
    #[arg(long, env = "NULLRADIX_HOME", global = true)]
    home: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run the daemon in the foreground
    Serve(ServeArgs),
    /// Show whether the daemon is running
    Status,
    /// Stop the daemon, for example after an update
    #[command(after_help = stop::STOP_AFTER)]
    Stop(stop::StopArgs),
    /// Set up the project of the current folder: rules, plugin and board
    Init(init::InitArgs),
    /// Install the plugin into the Claude folder of every account
    Install(install::InstallArgs),
    /// Open the web UI in the browser
    Open,
    /// Confirm the open browser session to change command fields.
    Confirm(confirm::ConfirmArgs),
    /// Manage the Claude accounts runs are spread over
    #[command(subcommand)]
    Account(account::AccountCommand),
    /// Configure the ticket-starting dispatcher
    #[command(subcommand)]
    Dispatcher(dispatcher::DispatcherCommand),
    /// Show what the runs cost in dollars and tokens, by day, project, account, model or ticket
    Costs(costs::CostsArgs),
    /// List the spending limits and release a reached one
    #[command(subcommand)]
    Budget(budget::BudgetCommand),
    /// Manage projects
    #[command(subcommand)]
    Project(project::ProjectCommand),
    /// Manage the boards of projects
    #[command(subcommand)]
    Board(board::BoardCommand),
    /// Create, list and show tickets
    #[command(subcommand)]
    Ticket(ticket::TicketCommand),
    /// Ask a person, answer and comment on questions
    #[command(subcommand)]
    Question(question::QuestionCommand),
    /// Save the research of a question and start a research run
    #[command(subcommand)]
    Research(research::ResearchCommand),
    /// Check, add, edit, remove and move the work steps of a ticket
    #[command(subcommand)]
    Step(step::StepCommand),
    /// Show the team of a ticket and talk in its channel
    #[command(subcommand)]
    Team(team::TeamCommand),
    /// Write plans and claim tickets for planning
    #[command(subcommand)]
    Plan(plan::PlanCommand),
    /// Keep findings for later tickets: add, count, list, promote and drop notes
    #[command(subcommand)]
    Note(note::NoteCommand),
    /// Read the comments people left on documents and resolve them
    #[command(subcommand)]
    Doc(doc::DocCommand),
    /// What waits for you on the boards: failed merges, questions, acceptances, notes
    #[command(after_help = inbox::INBOX_AFTER)]
    Inbox(inbox::InboxArgs),
    /// List and show Claude Code sessions
    #[command(subcommand)]
    Session(session::SessionCommand),
    /// Replace or add skills and output styles: show, copy, set, switch and reset
    #[command(subcommand)]
    Customize(customize::CustomizeCommand),
    /// List, install, choose, remove and pack themes
    #[command(subcommand)]
    Theme(theme::ThemeCommand),
    /// Run commands on the daemon's machine
    #[command(subcommand)]
    Run(run::RunCommand),
    /// Back up the database, list the backups or restore one
    #[command(subcommand)]
    Backup(backup::BackupCommand),
    /// Serve the memory tools to Claude Code over stdio; the plugin starts this
    Mcp,
    /// Supervise one run; the daemon starts this, not people
    #[command(hide = true)]
    RunSupervisor { dir: PathBuf },
}

#[derive(Args)]
struct ServeArgs {
    /// Address to listen on
    #[arg(long, env = "NULLRADIX_BIND")]
    bind: Option<IpAddr>,
    /// Port to listen on
    #[arg(long, env = "NULLRADIX_PORT")]
    port: Option<u16>,
    /// Log filter such as `info` or `nullradix=debug`
    #[arg(long, env = "NULLRADIX_LOG")]
    log: Option<String>,
    /// Built web UI to serve, such as `web/dist`
    #[arg(long, env = "NULLRADIX_WEB_DIR")]
    web_dir: Option<PathBuf>,
    /// Let theme catalogs use http and local or private hosts
    #[arg(long, env = "NULLRADIX_THEME_CATALOG_LOCAL")]
    theme_catalog_local: bool,
    /// Do not offer the official theme catalog while the list of sources is untouched
    #[arg(long, env = "NULLRADIX_NO_DEFAULT_THEME_CATALOG")]
    no_default_theme_catalog: bool,
}

fn main() -> ExitCode {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if let Some(call) = hook::HookCall::parse(&args) {
        return hook::run_plain(call);
    }
    // the run reaper is served before the parser: the daemon starts it, people do not
    if let [first, marker, command @ ..] = args.as_slice()
        && first == nullradix_os::REAPER_COMMAND
        && marker == "--"
    {
        let code = nullradix_os::run_reaper(command);
        return ExitCode::from(u8::try_from(code).unwrap_or(1));
    }
    nullradix_os::use_own_reaper();
    match run(Cli::parse()) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn choice(profile: Profile, home: Option<&Path>) -> anyhow::Result<BoardChoice> {
    Ok(BoardChoice::in_dir(
        &Paths::resolve(profile.app_name(), home)?.config,
    ))
}

fn serve(args: ServeArgs, profile: Profile, home: Option<&Path>) -> anyhow::Result<ExitCode> {
    let overrides = Overrides {
        bind: args.bind,
        port: args.port,
        log: args.log,
        web_dir: args.web_dir,
        theme_catalog_local: args.theme_catalog_local,
        no_default_theme_catalog: args.no_default_theme_catalog,
    };
    let config = Config::load(profile, home, overrides)?;
    daemon::run(&config)?;
    Ok(ExitCode::SUCCESS)
}

fn run(cli: Cli) -> anyhow::Result<ExitCode> {
    let profile = cli.profile.unwrap_or_else(Profile::of_build);
    match cli.command {
        Command::Serve(args) => serve(args, profile, cli.home.as_deref()),
        Command::Status => status::run(profile, cli.home.as_deref()),
        Command::Mcp => mcp::run(profile, cli.home.as_deref()),
        Command::Stop(args) => stop::run(&args, profile, cli.home.as_deref()),
        Command::Init(args) => init::run(&args, profile, cli.home.as_deref()),
        Command::Install(args) => install::run(&args, profile, cli.home.as_deref()),
        Command::Open => open::run(profile, cli.home.as_deref()),
        Command::Confirm(args) => confirm::run(&args, profile, cli.home.as_deref()),
        Command::Account(command) => {
            let client = connect::connect(profile, cli.home.as_deref())?;
            account::run(command, &client)
        }
        Command::Dispatcher(command) => {
            let client = connect::connect(profile, cli.home.as_deref())?;
            dispatcher::run(command, &client)
        }
        Command::Costs(args) => {
            let client = connect::connect(profile, cli.home.as_deref())?;
            costs::run(&args, &client)
        }
        Command::Budget(command) => {
            let client = connect::connect(profile, cli.home.as_deref())?;
            budget::run(&command, &client)
        }
        Command::Project(command) => {
            let client = connect::connect(profile, cli.home.as_deref())?;
            project::run(command, &client)
        }
        Command::Board(command) => {
            let client = connect::connect(profile, cli.home.as_deref())?;
            board::run(command, &client, &choice(profile, cli.home.as_deref())?)
        }
        Command::Ticket(command) => {
            let client = connect::connect(profile, cli.home.as_deref())?;
            ticket::run(command, &client, &choice(profile, cli.home.as_deref())?)
        }
        Command::Note(command) => {
            let client = connect::connect(profile, cli.home.as_deref())?;
            note::run(command, &client, &choice(profile, cli.home.as_deref())?)
        }
        Command::Doc(command) => {
            let client = connect::connect(profile, cli.home.as_deref())?;
            doc::run(command, &client, &choice(profile, cli.home.as_deref())?)
        }
        Command::Question(command) => {
            let client = connect::connect(profile, cli.home.as_deref())?;
            question::run(command, &client, &choice(profile, cli.home.as_deref())?)
        }
        Command::Research(command) => {
            let client = connect::connect(profile, cli.home.as_deref())?;
            research::run(command, &client)
        }
        Command::Step(command) => {
            let client = connect::connect(profile, cli.home.as_deref())?;
            step::run(command, &client)
        }
        Command::Team(command) => {
            let client = connect::connect(profile, cli.home.as_deref())?;
            team::run(command, &client)
        }
        Command::Plan(command) => {
            let client = connect::connect(profile, cli.home.as_deref())?;
            plan::run(command, &client, &choice(profile, cli.home.as_deref())?)
        }
        Command::Inbox(args) => {
            let client = connect::connect(profile, cli.home.as_deref())?;
            inbox::run(&args, &client)
        }
        Command::Session(command) => {
            let client = connect::connect(profile, cli.home.as_deref())?;
            session::run(command, &client)
        }
        Command::Customize(command) => {
            let client = connect::connect(profile, cli.home.as_deref())?;
            customize::run(command, &client)
        }
        Command::Theme(theme::ThemeCommand::Pack { dir, out }) => theme::pack(&dir, out.as_deref()),
        Command::Theme(command) => {
            let client = connect::connect(profile, cli.home.as_deref())?;
            theme::run(command, &client)
        }
        Command::Run(command) => {
            let client = connect::connect(profile, cli.home.as_deref())?;
            run::run(command, &client)
        }
        Command::Backup(command) => backup::run(command, profile, cli.home.as_deref()),
        Command::RunSupervisor { dir } => {
            nullradix_runner::supervise(&dir)
                .with_context(|| format!("cannot record the result in {}", dir.display()))?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

#[cfg(test)]
mod guide_commands {
    use std::path::PathBuf;

    use clap::Parser;
    use serde::Deserialize;

    use super::Cli;

    const COMMANDS: &str = include_str!("../../../web/src/features/guide/commands.json");
    // commands of Claude Code itself, which no plugin file defines
    const CLAUDE_CODE_COMMANDS: [&str; 1] = ["/reload-plugins"];

    #[derive(Deserialize)]
    struct GuideCommand {
        id: String,
        command: String,
    }

    fn guide_commands() -> Vec<GuideCommand> {
        serde_json::from_str(COMMANDS).expect("commands.json lists id and command")
    }

    fn plugin_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plugin")
    }

    /// The words of a shell line; double quotes keep spaces in one word.
    fn words(line: &str) -> Vec<String> {
        let mut words = Vec::new();
        let mut word = String::new();
        let mut started = false;
        let mut quoted = false;
        for letter in line.chars() {
            match letter {
                '"' => {
                    quoted = !quoted;
                    started = true;
                }
                letter if letter.is_whitespace() && !quoted => {
                    if started {
                        words.push(std::mem::take(&mut word));
                        started = false;
                    }
                }
                letter => {
                    word.push(letter);
                    started = true;
                }
            }
        }
        assert!(!quoted, "a quote is not closed in {line}");
        if started {
            words.push(word);
        }
        words
    }

    #[test]
    fn guide_words_keep_quoted_spaces_together() {
        assert_eq!(
            words(r#"nullradix ticket return ARC-7 --feedback "What to change" "" end"#),
            [
                "nullradix",
                "ticket",
                "return",
                "ARC-7",
                "--feedback",
                "What to change",
                "",
                "end"
            ]
        );
    }

    #[test]
    fn guide_commands_are_shell_or_slash_commands() {
        for GuideCommand { id, command } in guide_commands() {
            assert!(
                command.starts_with("nullradix ") || command.starts_with('/'),
                "{id}: {command} is neither a nullradix command nor a slash command"
            );
        }
    }

    #[test]
    fn guide_shell_commands_parse() {
        for GuideCommand { id, command } in guide_commands() {
            if !command.starts_with("nullradix ") {
                continue;
            }
            if let Err(error) = Cli::try_parse_from(words(&command)) {
                panic!("{id}: `{command}` is not a nullradix command: {error}");
            }
        }
    }

    #[test]
    fn guide_slash_commands_name_a_skill_of_the_plugin() {
        let manifest = std::fs::read_to_string(plugin_dir().join(".claude-plugin/plugin.json"))
            .expect("the plugin manifest");
        let manifest: serde_json::Value = serde_json::from_str(&manifest).expect("manifest JSON");
        let plugin = manifest["name"].as_str().expect("the plugin name");
        for GuideCommand { id, command } in guide_commands() {
            if !command.starts_with('/') {
                continue;
            }
            let name = command.split_whitespace().next().unwrap_or_default();
            if CLAUDE_CODE_COMMANDS.contains(&name) {
                continue;
            }
            let skill = name
                .strip_prefix('/')
                .and_then(|rest| rest.strip_prefix(plugin))
                .and_then(|rest| rest.strip_prefix(':'))
                .unwrap_or_else(|| panic!("{id}: {command} is not a /{plugin}: command"));
            let file = plugin_dir().join("skills").join(skill).join("SKILL.md");
            assert!(file.is_file(), "{id}: {command} has no {}", file.display());
        }
    }
}
