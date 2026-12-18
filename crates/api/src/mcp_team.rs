//! The team channel tools of the MCP server: only running members of a team see them.

use std::fmt::Write as _;

use nullradix_app::AppError;
use nullradix_app::teams::{BODY_MAX, PAGE_MAX, Post, Seat, TeamMessageRecord, not_member};
use nullradix_domain::{Id, MemberStep, MessageAuthor, Run, TeamRole};
use serde_json::{Map, Value, json};

use crate::mcp::{arguments_problem, number_argument, string_schema, text_argument};
use crate::mcp_code::{Answer, Origin};
use crate::{ApiState, MessageKindDto};
use crate::{ReviewTeam, SplitTeam, TeamMessageDto};

pub(crate) fn is_team_tool(name: &str) -> bool {
    matches!(
        name,
        "team_read" | "team_post" | "team_split" | "team_report" | "team_review"
    )
}

/// The seat of the run the origin names; none unless it is a running member of a team.
pub(crate) async fn seat(state: &ApiState, origin: &Origin<'_>) -> Result<Option<Seat>, AppError> {
    match run_of(origin) {
        Some(run) => state.team_channel.seat(run).await,
        None => Ok(None),
    }
}

fn run_of(origin: &Origin<'_>) -> Option<Id<Run>> {
    origin.run?.trim().parse().ok()
}

/// The tools of a member: the channel for all, the answer of a split for its orchestrator.
pub(crate) fn tools(role: TeamRole, step: MemberStep) -> Value {
    let mut list = channel_tools();
    if role == TeamRole::Orchestrator
        && step == MemberStep::Split
        && let Some(list) = list.as_array_mut()
    {
        list.push(split_tool());
    }
    if role == TeamRole::Builder
        && matches!(step, MemberStep::Build | MemberStep::Fix)
        && let Some(list) = list.as_array_mut()
    {
        list.push(report_tool());
    }
    if role == TeamRole::Reviewer
        && step == MemberStep::Review
        && let Some(list) = list.as_array_mut()
    {
        list.push(review_tool());
    }
    list
}

fn review_tool() -> Value {
    json!({
        "name": "team_review",
        "title": "Answer with your review",
        "description": "Answers the run: your verdict on the work of the team with its findings. \
            Call it once at the end; if it refuses the review, fix what it names and call it \
            again.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "verdict": { "type": "string", "enum": ["pass", "changes"],
                    "description": "pass when nothing must or should change, else changes" },
                "findings": {
                    "type": "array", "maxItems": 50,
                    "items": {
                        "type": "object",
                        "properties": {
                            "severity": { "type": "string", "enum": ["must", "should", "nit"],
                                "description": "must is wrong or unsafe, should is worth fixing \
                                    now, nit is only recorded" },
                            "path": string_schema(
                                "The file the finding is about, relative to the repository root"
                            ),
                            "line": { "type": "integer", "minimum": 1,
                                "description": "The line in that file" },
                            "text": string_schema(
                                "What is wrong and what to do, at most 2000 characters"
                            )
                        },
                        "required": ["severity", "text"],
                        "additionalProperties": false
                    }
                }
            },
            "required": ["verdict"],
            "additionalProperties": false
        },
        "annotations": { "readOnlyHint": false, "destructiveHint": false,
            "idempotentHint": true, "openWorldHint": false }
    })
}

fn report_tool() -> Value {
    json!({
        "name": "team_report",
        "title": "Answer with the report of your part",
        "description": "Answers the run: the part is done (everything is committed on your \
            branch) or blocked (something is missing that you cannot fix). Call it once at the \
            end; if it refuses the report, fix what it names and call it again.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "status": { "type": "string", "enum": ["done", "blocked"],
                    "description": "done when the part is built and committed, blocked when it cannot be" },
                "summary": string_schema("What you built or tried, a few sentences, at most 4000 characters"),
                "reason": string_schema("Why the part is blocked, at most 1000 characters; needed when blocked")
            },
            "required": ["status", "summary"],
            "additionalProperties": false
        },
        "annotations": { "readOnlyHint": false, "destructiveHint": false,
            "idempotentHint": true, "openWorldHint": false }
    })
}

fn split_tool() -> Value {
    json!({
        "name": "team_split",
        "title": "Answer with the split",
        "description": "Answers the run: the ticket split into 1 to 8 parts that builders build \
            in separate worktrees. Call it once; if it refuses the split, fix what it names and \
            call it again.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "parts": {
                    "type": "array", "minItems": 1, "maxItems": 8,
                    "items": {
                        "type": "object",
                        "properties": {
                            "title": string_schema("What the part delivers, 1 to 200 characters"),
                            "brief": string_schema("What to build and how to tell it is done, at most 8000 characters"),
                            "touches": {
                                "type": "array", "minItems": 1, "maxItems": 50,
                                "items": { "type": "string" },
                                "description": "Paths or folders the part changes, relative to the repository root"
                            }
                        },
                        "required": ["title", "brief", "touches"],
                        "additionalProperties": false
                    }
                }
            },
            "required": ["parts"],
            "additionalProperties": false
        },
        "annotations": { "readOnlyHint": false, "destructiveHint": false,
            "idempotentHint": true, "openWorldHint": false }
    })
}

/// The input schemas of the tools every member has.
fn channel_tools() -> Value {
    json!([
        {
            "name": "team_read",
            "title": "Read the team channel",
            "description": "Reads the messages of the channel of your team: what its members \
                and the person wrote, oldest first. Pass the number of the last message you \
                saw as `after` to read only what is new.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "after": { "type": "integer", "minimum": 0,
                        "description": "Read the messages after this number; 0 reads from the start" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": PAGE_MAX,
                        "description": "At most this many messages, 50 when left out" }
                },
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": true, "openWorldHint": false }
        },
        {
            "name": "team_post",
            "title": "Post to the team channel",
            "description": "Posts a chat message to the channel of your team, for the other \
                members and the person. Keep it short and about the work.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": string_schema(&format!("The message, 1 to {BODY_MAX} characters")),
                    "to": string_schema("A role such as builder, or one seat such as builder:1; everyone when left out")
                },
                "required": ["text"],
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false,
                "idempotentHint": false, "openWorldHint": false }
        }
    ])
}

fn line(message: &TeamMessageRecord) -> String {
    let who = match (message.author, message.role) {
        (MessageAuthor::Member, Some(role)) => role.as_str(),
        (author, _) => author.as_str(),
    };
    let mut text = format!("#{} {who}", message.seq);
    if let Some(role) = message.to_role {
        let _ = write!(text, " -> {}", role.as_str());
        if let Some(slot) = message.to_slot {
            let _ = write!(text, ":{slot}");
        }
    }
    let _ = write!(text, ": {}", message.body);
    text
}

async fn read(
    state: &ApiState,
    run: Id<Run>,
    arguments: &Map<String, Value>,
) -> Result<Answer, AppError> {
    let after = number_argument(arguments, "after")?.unwrap_or(0);
    // a limit beyond the range of u32 is as good as the largest one
    let limit = number_argument(arguments, "limit")?
        .map(|limit| u32::try_from(limit.max(1)).unwrap_or(u32::MAX));
    let page = state.team_channel.read_as(run, after, limit).await?;
    let mut text = String::new();
    if page.items.is_empty() {
        text.push_str("No new messages.\n");
    }
    for message in &page.items {
        let _ = writeln!(text, "{}", line(message));
    }
    if page.more {
        text.push_str("More messages follow; read again after the last number.\n");
    }
    let last = page
        .items
        .last()
        .map_or(after.max(0), |message| message.seq);
    let items = page
        .items
        .into_iter()
        .map(|message| serde_json::to_value(TeamMessageDto::from(message)))
        .collect::<Result<Vec<_>, _>>()
        .map_err(AppError::internal)?;
    Ok(Answer {
        text,
        data: json!({ "items": items, "more": page.more, "last": last }),
    })
}

async fn post(
    state: &ApiState,
    run: Id<Run>,
    arguments: &Map<String, Value>,
) -> Result<Answer, AppError> {
    let text =
        text_argument(arguments, "text")?.ok_or_else(|| arguments_problem("text is required"))?;
    let to = text_argument(arguments, "to")?;
    let message = state
        .team_channel
        .post_as(run, &Post::chat(&text, to.as_deref()))
        .await?;
    Ok(Answer {
        text: format!("Posted message #{}.", message.seq),
        data: json!({
            "id": message.id.to_string(),
            "seq": message.seq,
            "kind": MessageKindDto::from(message.kind),
        }),
    })
}

async fn split(
    state: &ApiState,
    run: Id<Run>,
    arguments: &Map<String, Value>,
) -> Result<Answer, AppError> {
    let input: SplitTeam = serde_json::from_value(Value::Object(arguments.clone()))
        .map_err(|error| arguments_problem(&error.to_string()))?;
    let parts = state
        .team_channel
        .report_split(run, None, &input.into_parts())
        .await?;
    Ok(Answer {
        text: format!("The split of {} part(s) is taken.", parts.len()),
        data: json!({ "parts": parts.len() }),
    })
}

async fn report(
    state: &ApiState,
    run: Id<Run>,
    arguments: &Map<String, Value>,
) -> Result<Answer, AppError> {
    let status = text_argument(arguments, "status")?;
    let summary = text_argument(arguments, "summary")?;
    let reason = text_argument(arguments, "reason")?;
    let report = state
        .team_channel
        .report_builder(
            run,
            None,
            status.as_deref(),
            summary.as_deref(),
            reason.as_deref(),
        )
        .await?;
    Ok(Answer {
        text: String::from("Your report is taken."),
        data: json!({ "status": report.status }),
    })
}

async fn review(
    state: &ApiState,
    run: Id<Run>,
    arguments: &Map<String, Value>,
) -> Result<Answer, AppError> {
    let input: ReviewTeam = serde_json::from_value(Value::Object(arguments.clone()))
        .map_err(|error| arguments_problem(&error.to_string()))?;
    let verdict = input.verdict.clone();
    let report = state
        .team_channel
        .report_review(run, None, verdict.as_deref(), &input.into_findings())
        .await?;
    Ok(Answer {
        text: String::from("Your review is taken."),
        data: json!({ "verdict": report.verdict.as_str(), "findings": report.findings.len() }),
    })
}

/// Runs a team tool for the run the origin names.
pub(crate) async fn call(
    state: &ApiState,
    origin: &Origin<'_>,
    name: &str,
    arguments: &Map<String, Value>,
) -> Result<Answer, AppError> {
    let Some(run) = run_of(origin) else {
        return Err(not_member());
    };
    match name {
        "team_read" => read(state, run, arguments).await,
        "team_split" => split(state, run, arguments).await,
        "team_report" => report(state, run, arguments).await,
        "team_review" => review(state, run, arguments).await,
        _ => post(state, run, arguments).await,
    }
}
