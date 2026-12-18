use std::process::ExitCode;

use clap::{Args, Subcommand};
use nullradix_api::{
    PostTeamMessage, ReportTeam, ResumeTeam, ReviewFindingDto, ReviewTeam, SplitTeam, StopTeam,
    TeamDto, TeamMessageDto,
};
use nullradix_client::Client;
use serde::Serialize;

use crate::research::read_limited;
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
            parts: Vec::new(),
            members: vec![TeamMemberDto {
                run_id: Uuid::nil(),
                role: TeamRoleDto::Builder,
                slot: 0,
                part: Some(0),
                round: 1,
                step: MemberStepDto::Build,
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
