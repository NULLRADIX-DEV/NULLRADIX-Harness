use std::process::ExitCode;

use anyhow::bail;
use clap::{Args, Subcommand};
use nullradix_api::{
    PostTeamMessage, ProjectDto, PutTeamSettings, ReportTeam, ResumeTeam, ReviewFindingDto,
    ReviewTeam, SplitTeam, StopTeam, TeamDto, TeamMessageDto, TeamRoleDto, TeamTemplateDto,
};
use nullradix_client::Client;
use nullradix_domain::tokens_text;
use serde::Serialize;
use uuid::Uuid;

use crate::project;
use crate::research::read_limited;
use crate::table::{Column, ascii, render};
use crate::ticket::canonical;

#[derive(Subcommand)]
pub(crate) enum TeamCommand {
    /// Show the team of a ticket and the messages of its channel
    Show(ShowArgs),
    /// Say something in the channel of the team
    #[command(
        after_help = "Example:\n  nullradix team say \"The API shape is settled\" --to builder"
    )]
    Say(SayArgs),
    /// Answer the split of a ticket as the orchestrator: 1 to 8 parts
    #[command(after_help = SPLIT_FORMAT)]
    Split(SplitArgs),
    /// Answer the part of a ticket as its builder: done or blocked
    #[command(after_help = REPORT_FORMAT)]
    Report(ReportArgs),
    /// Answer the review of a ticket as its reviewer: pass or changes, with findings
    #[command(after_help = REVIEW_FORMAT)]
    Review(ReviewArgs),
    /// Stop the team of a ticket and plan the ticket again; a person does this
    Stop(StopArgs),
    /// Resume a blocked or held team, with one more round when asked; a person does this
    #[command(after_help = "Example:\n  nullradix team resume --ticket ARC-7 --extra-round")]
    Resume(ResumeArgs),
    /// List the team templates of a project and the global ones, or the global ones alone
    #[command(after_help = "Example:\n  nullradix team templates --project ARC")]
    Templates(TemplatesArgs),
    /// Turn teams on or off for tickets without a label; a person does this
    #[command(
        after_help = "Examples:\n  nullradix team by-default on\n  nullradix team by-default inherit --project ARC"
    )]
    ByDefault(ByDefaultArgs),
}

#[derive(Args)]
pub(crate) struct TemplatesArgs {
    /// Project id, key or name; the global templates alone when left out
    #[arg(long)]
    project: Option<String>,
    /// Print JSON instead of a table
    #[arg(long)]
    json: bool,
}

/// What the team-by-default switch of a scope is set to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum SwitchArg {
    On,
    Off,
    /// Follow the global switch; needs --project
    Inherit,
}

#[derive(Args)]
pub(crate) struct ByDefaultArgs {
    /// on or off; inherit removes the override of a project
    #[arg(value_enum)]
    value: SwitchArg,
    /// Project id, key or name; the global switch when left out
    #[arg(long)]
    project: Option<String>,
}

#[derive(Args)]
pub(crate) struct StopArgs {
    #[command(flatten)]
    ticket: TicketArgs,
}

#[derive(Args)]
pub(crate) struct ResumeArgs {
    #[command(flatten)]
    ticket: TicketArgs,
    /// Allow one more round than the limit and start it
    #[arg(long)]
    extra_round: bool,
    /// A new money limit of the team, in cents
    #[arg(long)]
    budget_cents: Option<i64>,
    /// A new token limit of the team
    #[arg(long)]
    budget_tokens: Option<i64>,
}

const REVIEW_FORMAT: &str = r#"File: [{"severity": "must", "path": "a.rs", "line": 4, "text": "x"}]
Examples:
  nullradix team review pass
  nullradix team review changes --findings findings.json"#;

/// What a reviewer thinks of the work.
#[derive(Clone, Copy, clap::ValueEnum)]
pub(crate) enum ReviewVerdictArg {
    Pass,
    Changes,
}

#[derive(Args)]
pub(crate) struct ReviewArgs {
    #[command(flatten)]
    ticket: TicketArgs,
    /// pass when nothing must or should change, else changes
    #[arg(value_enum)]
    verdict: ReviewVerdictArg,
    /// JSON file with the findings, at most 50; `-` reads standard input
    #[arg(long)]
    findings: Option<std::path::PathBuf>,
}

const REPORT_FORMAT: &str = r#"Examples:
  nullradix team report done --summary "Built the login form"
  nullradix team report blocked --summary "No API key" --reason "The API key is missing""#;

/// How a builder ended its part.
#[derive(Clone, Copy, clap::ValueEnum)]
pub(crate) enum ReportStatus {
    Done,
    Blocked,
}

#[derive(Args)]
pub(crate) struct ReportArgs {
    #[command(flatten)]
    ticket: TicketArgs,
    /// done when the part is built and committed, blocked when it cannot be built
    #[arg(value_enum)]
    status: ReportStatus,
    /// What you built or tried, a few sentences
    #[arg(long)]
    summary: String,
    /// Why the part is blocked; needed for blocked
    #[arg(long)]
    reason: Option<String>,
}

const SPLIT_FORMAT: &str = r#"File: {"parts": [{"title": "...", "brief": "...", "touches": ["src/"]}]}
Example:
  nullradix team split --from split.json"#;

#[derive(Args)]
pub(crate) struct SplitArgs {
    #[command(flatten)]
    ticket: TicketArgs,
    /// JSON file with the parts; `-` reads standard input
    #[arg(long, default_value = "-")]
    from: std::path::PathBuf,
}

#[derive(Args)]
pub(crate) struct TicketArgs {
    /// Ticket key such as ARC-7; a run of a team has it set
    #[arg(long, env = "NULLRADIX_TICKET")]
    ticket: String,
}

#[derive(Args)]
pub(crate) struct ShowArgs {
    #[command(flatten)]
    ticket: TicketArgs,
    /// Show only messages after this number
    #[arg(long, default_value_t = 0)]
    after: i64,
}

#[derive(Args)]
pub(crate) struct SayArgs {
    #[command(flatten)]
    ticket: TicketArgs,
    /// The message, 1 to 8000 characters
    text: String,
    /// A role such as builder, or one seat such as builder:1; everyone when left out
    #[arg(long)]
    to: Option<String>,
}

/// The wire word of an enum such as `failed-checks`.
fn word(value: &impl Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn team_lines(team: &TeamDto) -> Vec<String> {
    let mut lines = vec![format!(
        "{} team {}, round {}/{}",
        team.ticket_key,
        word(&team.state),
        team.round,
        team.max_rounds
    )];
    if let Some(reason) = &team.hold_reason {
        lines.push(format!("  waiting: {reason}"));
    }
    for part in &team.parts {
        lines.push(format!(
            "  part {} {}: {}",
            part.position + 1,
            word(&part.state),
            part.title
        ));
    }
    for member in &team.members {
        let seat = format!("{}:{}", word(&member.role), member.slot);
        let state = if member.settled_at.is_some() {
            "settled"
        } else {
            "running"
        };
        lines.push(format!(
            "  member {seat} round {} {} ({state})",
            member.round,
            word(&member.step)
        ));
    }
    lines
}

fn message_line(message: &TeamMessageDto) -> String {
    let who = message
        .role
        .as_ref()
        .map_or_else(|| word(&message.author_kind), word);
    let to = message.to_role.as_ref().map_or_else(String::new, |role| {
        let slot = message
            .to_slot
            .map_or_else(String::new, |slot| format!(":{slot}"));
        format!(" -> {}{slot}", word(role))
    });
    format!("#{} {who}{to}: {}", message.seq, message.body)
}

fn stop(args: &StopArgs, client: &Client) -> anyhow::Result<()> {
    let key = canonical(&args.ticket.ticket)?;
    let team = client.team(&key)?;
    let version = team.version;
    let stopped = client.stop_team(&key, &StopTeam { version })?;
    println!("Team of {key} stopped: {}.", word(&stopped.state));
    Ok(())
}

fn resume(args: &ResumeArgs, client: &Client) -> anyhow::Result<()> {
    let key = canonical(&args.ticket.ticket)?;
    let team = client.team(&key)?;
    let input = ResumeTeam {
        version: team.version,
        extra_round: args.extra_round.then_some(true),
        budget_cents: args.budget_cents,
        budget_tokens: args.budget_tokens,
    };
    let resumed = client.resume_team(&key, &input)?;
    println!(
        "Team of {key} resumed: {}, round {}/{}.",
        word(&resumed.state),
        resumed.round,
        resumed.max_rounds
    );
    Ok(())
}

/// The project a key, id or name names; the key is read as for other commands.
fn project_of(client: &Client, wanted: &str) -> anyhow::Result<ProjectDto> {
    let projects = client.list_projects()?.items;
    let id = Uuid::parse_str(wanted).ok();
    let by_id_or_name = projects
        .iter()
        .find(|project| Some(project.id) == id || project.name == wanted)
        .cloned();
    match project::by_key(projects, wanted).or(by_id_or_name) {
        Some(project) => Ok(project),
        None => bail!("no project has the key {wanted}"),
    }
}

const fn role_text(role: TeamRoleDto) -> &'static str {
    match role {
        TeamRoleDto::Orchestrator => "orchestrator",
        TeamRoleDto::Builder => "builder",
        TeamRoleDto::Reviewer => "reviewer",
    }
}

/// The seats of a template such as `orchestrator, 2 builders, 2 reviewers`.
fn seats_text(template: &TeamTemplateDto) -> String {
    let count = |role| {
        template
            .members
            .iter()
            .filter(|seat| seat.role == role)
            .count()
    };
    let plural = |n: usize, role: TeamRoleDto| {
        format!("{n} {}{}", role_text(role), if n == 1 { "" } else { "s" })
    };
    [
        String::from(role_text(TeamRoleDto::Orchestrator)),
        plural(count(TeamRoleDto::Builder), TeamRoleDto::Builder),
        plural(count(TeamRoleDto::Reviewer), TeamRoleDto::Reviewer),
    ]
    .join(", ")
}

/// The budget of a template such as `$12.50, 2M tokens`, or `none`.
fn budget_text(template: &TeamTemplateDto) -> String {
    let mut parts = Vec::new();
    if let Some(cents) = template.budget_cents {
        parts.push(format!("${}.{:02}", cents / 100, cents % 100));
    }
    if let Some(tokens) = template.budget_tokens {
        parts.push(format!("{} tokens", tokens_text(tokens)));
    }
    if parts.is_empty() {
        String::from("none")
    } else {
        parts.join(", ")
    }
}

fn describe_templates(items: &[TeamTemplateDto]) -> String {
    if items.is_empty() {
        return String::from("no team templates\n");
    }
    let rows: Vec<Vec<String>> = items
        .iter()
        .map(|template| {
            let status = template
                .problem
                .as_ref()
                .map_or_else(String::new, |problem| {
                    format!("cannot be used: {}", ascii(problem))
                });
            vec![
                ascii(&template.name),
                if template.project_id.is_some() {
                    String::from("project")
                } else {
                    String::from("global")
                },
                if template.is_default {
                    String::from("yes")
                } else {
                    String::new()
                },
                template.max_rounds.to_string(),
                budget_text(template),
                seats_text(template),
                status,
            ]
        })
        .collect();
    render(
        &[
            Column::left("NAME"),
            Column::left("SCOPE"),
            Column::left("DEFAULT"),
            Column::right("ROUNDS"),
            Column::left("BUDGET"),
            Column::left("SEATS"),
            Column::left("PROBLEM"),
        ],
        &rows,
    )
}

fn templates(args: &TemplatesArgs, client: &Client) -> anyhow::Result<()> {
    let project = args
        .project
        .as_deref()
        .map(|wanted| project_of(client, wanted))
        .transpose()?;
    let items = client
        .list_team_templates(project.as_ref().map(|project| project.id))?
        .items;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&items)?);
    } else {
        print!("{}", describe_templates(&items));
    }
    Ok(())
}

/// The value to save for a switch; only a project may drop its override.
fn switch_value(value: SwitchArg, project: bool) -> anyhow::Result<Option<bool>> {
    match value {
        SwitchArg::On => Ok(Some(true)),
        SwitchArg::Off => Ok(Some(false)),
        SwitchArg::Inherit if project => Ok(None),
        SwitchArg::Inherit => bail!("inherit needs --project, the global switch is on or off"),
    }
}

fn by_default(args: &ByDefaultArgs, client: &Client) -> anyhow::Result<()> {
    let by_default = switch_value(args.value, args.project.is_some())?;
    let project = args
        .project
        .as_deref()
        .map(|wanted| project_of(client, wanted))
        .transpose()?;
    let id = project.as_ref().map(|project| project.id);
    let current = client.team_settings(id)?;
    let saved = client.put_team_settings(&PutTeamSettings {
        project_id: id,
        by_default,
        version: current.version,
    })?;
    let own = match saved.by_default {
        Some(true) => "on",
        Some(false) => "off",
        None => "inherited",
    };
    match &project {
        None => println!("The global team switch is {own}."),
        Some(project) => println!(
            "Team by default for {}: {own}; tickets get {}.",
            ascii(&project.key),
            if saved.effective {
                "a team"
            } else {
                "one agent"
            }
        ),
    }
    Ok(())
}

pub(crate) fn run(command: TeamCommand, client: &Client) -> anyhow::Result<ExitCode> {
    match command {
        TeamCommand::Show(args) => {
            let key = canonical(&args.ticket.ticket)?;
            for line in team_lines(&client.team(&key)?) {
                println!("{line}");
            }
            let page = client.team_messages(&key, args.after)?;
            for message in &page.items {
                println!("{}", message_line(message));
            }
            if let (true, Some(last)) = (page.more, page.items.last()) {
                println!("More messages follow: --after {}", last.seq);
            }
        }
        TeamCommand::Say(args) => {
            let key = canonical(&args.ticket.ticket)?;
            let input = PostTeamMessage {
                body: args.text,
                kind: None,
                to: args.to,
            };
            let message = client.post_team_message(&key, &input)?;
            println!("Message #{} posted to {key}.", message.seq);
        }
        TeamCommand::Split(args) => {
            let key = canonical(&args.ticket.ticket)?;
            let text = read_limited(&args.from, "split")?;
            let input: SplitTeam = serde_json::from_str(&text).map_err(|error| {
                anyhow::anyhow!("the split is not valid JSON of the shape: {error}")
            })?;
            let taken = client.split_team(&key, &input)?;
            println!("Split of {key} taken: {} part(s).", taken.parts);
        }
        TeamCommand::Report(args) => {
            let key = canonical(&args.ticket.ticket)?;
            let input = ReportTeam {
                status: Some(
                    match args.status {
                        ReportStatus::Done => "done",
                        ReportStatus::Blocked => "blocked",
                    }
                    .to_owned(),
                ),
                summary: Some(args.summary),
                reason: args.reason,
            };
            let taken = client.report_team(&key, &input)?;
            println!("Report of {key} taken: {}.", taken.status);
        }
        TeamCommand::Stop(args) => stop(&args, client)?,
        TeamCommand::Resume(args) => resume(&args, client)?,
        TeamCommand::Templates(args) => templates(&args, client)?,
        TeamCommand::ByDefault(args) => by_default(&args, client)?,
        TeamCommand::Review(args) => {
            let key = canonical(&args.ticket.ticket)?;
            let findings = match &args.findings {
                Some(from) => {
                    let text = read_limited(from, "findings")?;
                    serde_json::from_str::<Vec<ReviewFindingDto>>(&text).map_err(|error| {
                        anyhow::anyhow!("the findings are not a JSON list of the shape: {error}")
                    })?
                }
                None => Vec::new(),
            };
            let input = ReviewTeam {
                verdict: Some(
                    match args.verdict {
                        ReviewVerdictArg::Pass => "pass",
                        ReviewVerdictArg::Changes => "changes",
                    }
                    .to_owned(),
                ),
                findings,
            };
            let taken = client.review_team(&key, &input)?;
            println!(
                "Review of {key} taken: {} with {} finding(s).",
                taken.verdict, taken.findings
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use clap::Parser;
    use nullradix_api::{
        MemberStepDto, MessageAuthorDto, MessageKindDto, TeamMemberDto, TeamOriginDto, TeamRoleDto,
        TeamStateDto,
    };
    use uuid::Uuid;

    use super::*;

    #[derive(Parser)]
    struct Cli {
        #[command(subcommand)]
        command: TeamCommand,
    }

    fn message(role: Option<TeamRoleDto>, to_slot: Option<u32>) -> TeamMessageDto {
        TeamMessageDto {
            id: Uuid::nil(),
            seq: 7,
            author_kind: MessageAuthorDto::Member,
            run_id: None,
            actor_id: None,
            role,
            to_role: Some(TeamRoleDto::Builder),
            to_slot,
            kind: MessageKindDto::Chat,
            body: String::from("hello"),
            created_at: 0,
        }
    }

    #[test]
    fn say_takes_the_text_and_a_ticket() {
        let cli =
            Cli::try_parse_from(["team", "say", "hi", "--ticket", "ARC-7", "--to", "builder"])
                .unwrap();
        let TeamCommand::Say(args) = cli.command else {
            panic!("say expected");
        };
        assert_eq!(
            (args.text.as_str(), args.to.as_deref()),
            ("hi", Some("builder"))
        );
        assert_eq!(args.ticket.ticket, "ARC-7");
    }

    #[test]
    fn split_reads_a_file_or_standard_input() {
        let cli = Cli::try_parse_from(["team", "split", "--ticket", "ARC-7"]).unwrap();
        let TeamCommand::Split(args) = cli.command else {
            panic!("split expected");
        };
        assert_eq!(args.from, std::path::PathBuf::from("-"));
        let cli = Cli::try_parse_from(["team", "split", "--ticket", "ARC-7", "--from", "s.json"])
            .unwrap();
        let TeamCommand::Split(args) = cli.command else {
            panic!("split expected");
        };
        assert_eq!(args.from, std::path::PathBuf::from("s.json"));
    }

    #[test]
    fn report_takes_a_status_a_summary_and_a_reason() {
        let cli = Cli::try_parse_from([
            "team",
            "report",
            "blocked",
            "--ticket",
            "ARC-7",
            "--summary",
            "Stuck",
            "--reason",
            "No key",
        ])
        .unwrap();
        let TeamCommand::Report(args) = cli.command else {
            panic!("report expected");
        };
        assert!(matches!(args.status, ReportStatus::Blocked));
        assert_eq!(
            (args.summary.as_str(), args.reason.as_deref()),
            ("Stuck", Some("No key"))
        );
        assert!(Cli::try_parse_from(["team", "report", "done", "--ticket", "ARC-7"]).is_err());
        assert!(
            Cli::try_parse_from([
                "team",
                "report",
                "maybe",
                "--ticket",
                "ARC-7",
                "--summary",
                "x"
            ])
            .is_err()
        );
    }

    #[test]
    fn review_takes_a_verdict_and_findings_from_a_file() {
        let cli = Cli::try_parse_from([
            "team",
            "review",
            "changes",
            "--ticket",
            "ARC-7",
            "--findings",
            "f.json",
        ])
        .unwrap();
        let TeamCommand::Review(args) = cli.command else {
            panic!("review expected");
        };
        assert!(matches!(args.verdict, ReviewVerdictArg::Changes));
        assert_eq!(args.findings, Some(std::path::PathBuf::from("f.json")));
        let cli = Cli::try_parse_from(["team", "review", "pass", "--ticket", "ARC-7"]).unwrap();
        let TeamCommand::Review(args) = cli.command else {
            panic!("review expected");
        };
        assert!(matches!(args.verdict, ReviewVerdictArg::Pass));
        assert_eq!(args.findings, None);
        assert!(Cli::try_parse_from(["team", "review", "maybe", "--ticket", "ARC-7"]).is_err());
    }

    fn template(name: &str, project: bool) -> TeamTemplateDto {
        let seat = |role, slot| nullradix_api::TemplateSeatDto {
            role,
            slot,
            profile: None,
            focus: None,
            prompt: None,
            profile_gone: false,
        };
        TeamTemplateDto {
            id: Uuid::nil(),
            project_id: project.then(Uuid::nil),
            name: name.to_owned(),
            is_default: false,
            max_rounds: 3,
            budget_cents: None,
            budget_tokens: None,
            members: vec![
                seat(TeamRoleDto::Orchestrator, 0),
                seat(TeamRoleDto::Builder, 0),
                seat(TeamRoleDto::Reviewer, 0),
                seat(TeamRoleDto::Reviewer, 1),
            ],
            problem: None,
            created_at: 0,
            updated_at: 0,
            version: 1,
        }
    }

    #[test]
    fn templates_take_an_optional_project_and_json() {
        let cli = Cli::try_parse_from(["team", "templates"]).unwrap();
        let TeamCommand::Templates(args) = cli.command else {
            panic!("templates expected");
        };
        assert_eq!((args.project, args.json), (None, false));
        let cli = Cli::try_parse_from(["team", "templates", "--project", "ARC", "--json"]).unwrap();
        let TeamCommand::Templates(args) = cli.command else {
            panic!("templates expected");
        };
        assert_eq!((args.project.as_deref(), args.json), (Some("ARC"), true));
    }

    #[test]
    fn by_default_takes_on_off_or_inherit_and_a_project() {
        let cli =
            Cli::try_parse_from(["team", "by-default", "inherit", "--project", "Arches"]).unwrap();
        let TeamCommand::ByDefault(args) = cli.command else {
            panic!("by-default expected");
        };
        assert_eq!(args.value, SwitchArg::Inherit);
        assert_eq!(args.project.as_deref(), Some("Arches"));
        assert!(Cli::try_parse_from(["team", "by-default"]).is_err());
        assert!(Cli::try_parse_from(["team", "by-default", "maybe"]).is_err());
    }

    #[test]
    fn only_a_project_may_inherit() {
        assert_eq!(switch_value(SwitchArg::On, false).unwrap(), Some(true));
        assert_eq!(switch_value(SwitchArg::Off, true).unwrap(), Some(false));
        assert_eq!(switch_value(SwitchArg::Inherit, true).unwrap(), None);
        let error = switch_value(SwitchArg::Inherit, false).unwrap_err();
        assert!(error.to_string().contains("needs --project"), "{error}");
    }

    #[test]
    fn a_line_per_template_shows_scope_default_budget_seats_and_problem() {
        let mut global = template("default", false);
        global.is_default = true;
        global.budget_cents = Some(1250);
        global.budget_tokens = Some(2_000_000);
        let mut broken = template("broken", true);
        broken.max_rounds = 2;
        broken.problem = Some(String::from("profile gone"));
        assert_eq!(
            describe_templates(&[broken, global]),
            "NAME     SCOPE    DEFAULT  ROUNDS  BUDGET             SEATS                                 PROBLEM\n\
             broken   project                2  none               orchestrator, 1 builder, 2 reviewers  cannot be used: profile gone\n\
             default  global   yes           3  $12.50, 2M tokens  orchestrator, 1 builder, 2 reviewers\n"
        );
        assert_eq!(describe_templates(&[]), "no team templates\n");
    }

    #[test]
    fn messages_name_who_wrote_and_to_whom() {
        assert_eq!(
            message_line(&message(Some(TeamRoleDto::Reviewer), Some(1))),
            "#7 reviewer -> builder:1: hello"
        );
        assert_eq!(
            message_line(&message(None, None)),
            "#7 member -> builder: hello"
        );
    }

    #[test]
    fn the_team_shows_its_state_and_members() {
        let team = TeamDto {
            id: Uuid::nil(),
            ticket_key: String::from("ARC-0007"),
            origin: TeamOriginDto::Person,
            state: TeamStateDto::Building,
            round: 1,
            max_rounds: 3,
            base_commit: None,
            hold_reason: None,
            budget_cents: None,
            budget_tokens: None,
            created_at: 0,
            updated_at: 0,
            finished_at: None,
            version: 1,
            spent_cents: 0,
            spent_tokens: 0,
            parts: Vec::new(),
            members: vec![TeamMemberDto {
                run_id: Uuid::nil(),
                role: TeamRoleDto::Builder,
                slot: 0,
                part: Some(0),
                round: 1,
                step: MemberStepDto::Build,
                focus: None,
                reported_at: None,
                settled_at: None,
            }],
            rounds: Vec::new(),
        };
        assert_eq!(
            team_lines(&team),
            [
                "ARC-0007 team building, round 1/3",
                "  member builder:0 round 1 build (running)"
            ]
        );
    }
}
