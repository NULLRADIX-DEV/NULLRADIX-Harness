//! The team channel tools of the MCP server: only running members of a team see them.

use std::fmt::Write as _;

use nullradix_app::AppError;
use nullradix_app::teams::{BODY_MAX, PAGE_MAX, Post, Recipient, Seat, TeamMessageRecord};
use nullradix_domain::{Id, MessageAuthor, Run};
use serde_json::{Map, Value, json};

use crate::TeamMessageDto;
use crate::mcp::{arguments_problem, number_argument, string_schema, text_argument};
use crate::mcp_code::{Answer, Origin};
use crate::{ApiState, MessageKindDto};

pub(crate) fn is_team_tool(name: &str) -> bool {
    matches!(name, "team_read" | "team_post")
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

/// The input schemas of the tools every member has.
pub(crate) fn tools() -> Value {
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
    let to = text_argument(arguments, "to")?
        .map(|to| Recipient::parse(&to))
        .transpose()?;
    let message = state
        .team_channel
        .post_as(run, &Post::chat(&text, to))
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

/// Runs a team tool for the run the origin names.
pub(crate) async fn call(
    state: &ApiState,
    origin: &Origin<'_>,
    name: &str,
    arguments: &Map<String, Value>,
) -> Result<Answer, AppError> {
    let Some(run) = run_of(origin) else {
        return Err(AppError::forbidden(
            "team-not-member",
            "only running members of a team use the team tools",
        ));
    };
    match name {
        "team_read" => read(state, run, arguments).await,
        _ => post(state, run, arguments).await,
    }
}
