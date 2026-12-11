//! The document comment tools of the memory MCP server: agents read comments and resolve them.

use std::fmt::Write as _;

use nullradix_app::AppError;
use nullradix_domain::{Board, Id, Project};
use serde_json::{Map, Value, json};

use crate::mcp::{arguments_problem, number_argument, string_schema, text_argument};
use crate::mcp_code::{Answer, Origin};
use crate::{ApiState, DocCommentDto, DocCommentFilterDto, comment_text, no_comments};

/// Bytes an answer has at most.
pub(crate) const TEXT_MAX: usize = 16 * 1024;
/// Bytes of it kept free for the notes after the comments.
const NOTES_ROOM: usize = 4 * 1024;
/// Bytes of the comments in an answer at most.
const COMMENTS_MAX: usize = TEXT_MAX - NOTES_ROOM;
/// Bytes the text and the answer of a comment keep when it alone is larger than the room.
const FIELD_MAX: usize = 3 * 1024;
/// Bytes the quote of such a comment keeps (500 characters of 4 bytes).
const QUOTE_MAX: usize = 2000;
/// Bytes the heading of such a comment keeps (200 characters of 4 bytes).
const HEADING_MAX: usize = 800;
/// What stands where a text was cut.
const CUT_MARK: &str = "... [cut]";
/// Documents named as unreadable in an answer at most.
const UNREADABLE_SHOWN: usize = 10;

pub(crate) fn is_doc_tool(name: &str) -> bool {
    matches!(name, "doc_comments" | "doc_comment_resolve")
}

fn board_schema() -> Value {
    string_schema("Id of the board whose documents the comments are on")
}

/// The input schemas of the two tools.
pub(crate) fn tools() -> Value {
    json!([
        {
            "name": "doc_comments",
            "title": "Comments on documents",
            "description": "Lists the comments people left on passages of the documents of a \
                board (specs, plans, maps, glossary, decisions): id, document, heading, line, the \
                quoted passage and the comment. Open ones unless asked otherwise. Check them \
                before you work from a spec or plan and resolve the ones your change settles.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "board": board_schema(),
                    "path": string_schema("One document relative to the repository root, such as docs/superpowers/specs/2026-01-02-login-design.md; every document of the board when left out"),
                    "status": { "type": "string", "enum": ["open", "resolved", "all"],
                        "description": "Which comments, open when left out" }
                },
                "required": ["board"],
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": true, "openWorldHint": false }
        },
        {
            "name": "doc_comment_resolve",
            "title": "Resolve a comment on a document",
            "description": "Marks a comment as resolved and keeps what was done about it as its \
                answer. Only resolve a comment after your change has settled it; you cannot \
                add, edit, reopen or delete comments.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "board": board_schema(),
                    "id": string_schema("Id of the comment: K- and 8 hex digits"),
                    "resolution": string_schema("What was done about it, 1 to 4000 characters"),
                    "version": { "type": "integer", "minimum": 1,
                        "description": "The version of the comment you read; the comment is read now when left out" }
                },
                "required": ["board", "id", "resolution"],
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false,
                "idempotentHint": false, "openWorldHint": false }
        }
    ])
}

async fn board_argument(
    state: &ApiState,
    arguments: &Map<String, Value>,
) -> Result<(Id<Project>, Id<Board>), AppError> {
    let board =
        text_argument(arguments, "board")?.ok_or_else(|| arguments_problem("board is required"))?;
    state.memory.named_board(&board).await
}

fn filter_argument(arguments: &Map<String, Value>) -> Result<DocCommentFilterDto, AppError> {
    match text_argument(arguments, "status")?.as_deref() {
        None | Some("open") => Ok(DocCommentFilterDto::Open),
        Some("resolved") => Ok(DocCommentFilterDto::Resolved),
        Some("all") => Ok(DocCommentFilterDto::All),
        Some(_) => Err(arguments_problem("status must be open, resolved or all")),
    }
}

/// `text` cut to at most `max` bytes at a character boundary, ending in the cut mark.
fn cut_text(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max.saturating_sub(CUT_MARK.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{CUT_MARK}", &text[..end])
}

/// The comment with its long texts cut until it is shorter than the room for comments.
fn made_to_fit(comment: &DocCommentDto) -> DocCommentDto {
    let mut divisor = 1;
    loop {
        let mut cut = comment.clone();
        cut.text = cut_text(&comment.text, FIELD_MAX / divisor);
        cut.resolution = comment
            .resolution
            .as_deref()
            .map(|answer| cut_text(answer, FIELD_MAX / divisor));
        cut.quote = cut_text(&comment.quote, QUOTE_MAX / divisor);
        cut.heading = comment
            .heading
            .as_deref()
            .map(|heading| cut_text(heading, HEADING_MAX / divisor));
        if comment_text(&cut).len() < COMMENTS_MAX || divisor >= 64 {
            return cut;
        }
        divisor *= 2;
    }
}

/// The comments as text, as many as fit; the first is always shown, cut when it alone is too big.
fn listing(
    items: &[DocCommentDto],
    unreadable: &[String],
    truncated: bool,
    filter: DocCommentFilterDto,
) -> Result<Answer, AppError> {
    let mut text = String::new();
    let mut kept: Vec<DocCommentDto> = Vec::new();
    for comment in items {
        let mut block = comment_text(comment);
        let mut cut = None;
        if kept.is_empty() && block.len() + 1 > COMMENTS_MAX {
            let fitting = made_to_fit(comment);
            block = comment_text(&fitting);
            cut = Some(fitting);
        }
        if text.len() + block.len() + 1 > COMMENTS_MAX {
            break;
        }
        text.push_str(&block);
        text.push('\n');
        kept.push(cut.unwrap_or_else(|| comment.clone()));
    }
    let shown = kept.len();
    let left = items.len() - shown;
    if items.is_empty() {
        text.push_str(no_comments(filter));
        text.push('\n');
    }
    if left > 0 {
        let _ = writeln!(
            text,
            "{left} more comments are not shown; ask for one document with path."
        );
    } else if truncated {
        text.push_str("More comments exist than a list holds; ask for one document with path.\n");
    }
    for path in unreadable.iter().take(UNREADABLE_SHOWN) {
        let _ = writeln!(text, "The comments file of {path} cannot be read.");
    }
    if unreadable.len() > UNREADABLE_SHOWN {
        let _ = writeln!(
            text,
            "{} more comments files cannot be read.",
            unreadable.len() - UNREADABLE_SHOWN
        );
    }
    Ok(Answer {
        text,
        data: json!({
            "items": to_value(&kept)?,
            "more": left > 0 || truncated,
            "unreadable": unreadable.iter().take(UNREADABLE_SHOWN).collect::<Vec<_>>(),
        }),
    })
}

fn to_value<T: serde::Serialize + ?Sized>(value: &T) -> Result<Value, AppError> {
    serde_json::to_value(value).map_err(AppError::internal)
}

/// Resolves the comment `id` as read at `version`; a comment changed since is a conflict.
async fn resolve_at(
    state: &ApiState,
    scope: (Id<Project>, Id<Board>),
    id: &str,
    version: nullradix_domain::Version,
    resolution: &str,
    by: &str,
) -> Result<Answer, AppError> {
    let resolved = state
        .doc_comments
        .resolve(scope.0, scope.1, id, version, Some(resolution), by)
        .await?;
    let dto = DocCommentDto::from(resolved);
    Ok(Answer {
        text: format!("Comment {} resolved.", dto.id),
        data: to_value(&dto)?,
    })
}

async fn list_comments(
    state: &ApiState,
    scope: (Id<Project>, Id<Board>),
    arguments: &Map<String, Value>,
) -> Result<Answer, AppError> {
    let filter = filter_argument(arguments)?;
    let path = text_argument(arguments, "path")?;
    let list = state
        .doc_comments
        .list(scope.0, scope.1, path.as_deref(), filter.into())
        .await?;
    let items: Vec<DocCommentDto> = list.items.into_iter().map(Into::into).collect();
    listing(&items, &list.unreadable, list.truncated, filter)
}

async fn resolve_comment(
    state: &ApiState,
    origin: &Origin<'_>,
    scope: (Id<Project>, Id<Board>),
    arguments: &Map<String, Value>,
) -> Result<Answer, AppError> {
    let id = text_argument(arguments, "id")?.ok_or_else(|| arguments_problem("id is required"))?;
    let resolution = text_argument(arguments, "resolution")?
        .ok_or_else(|| arguments_problem("resolution is required"))?;
    let by = crate::doc_comments::agent_label(state, origin.run).await?;
    let version = if let Some(version) = number_argument(arguments, "version")? {
        AppError::client_version(version)?
    } else {
        let found = state.doc_comments.get(scope.0, scope.1, &id).await?;
        found.comment.record().version
    };
    resolve_at(state, scope, &id, version, &resolution, &by).await
}

pub(crate) async fn call(
    state: &ApiState,
    origin: &Origin<'_>,
    name: &str,
    arguments: &Map<String, Value>,
) -> Result<Answer, AppError> {
    let scope = board_argument(state, arguments).await?;
    if name == "doc_comments" {
        list_comments(state, scope, arguments).await
    } else {
        resolve_comment(state, origin, scope, arguments).await
    }
}

#[cfg(test)]
mod tests;
