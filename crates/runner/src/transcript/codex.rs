//! Reads Codex rollouts (`sessions/YYYY/MM/DD/rollout-*.jsonl`) from their `item_completed` lines.

use std::borrow::Cow;
use std::collections::HashMap;
use std::io::{self, BufRead};
use std::path::{Component, Path};

use nullradix_app::dispatch::codex_transcript::inner_command;
use nullradix_app::session_detail::{
    ContextUsage, SystemLevel, TokenTotals, TranscriptChunk, TranscriptEntry, TranscriptFacts,
};
use serde_json::{Value, json};

use super::jsonl::{self, Line, LineReader, number, text};
use super::reader::tool_result;
use super::summary::{MINUS, relative, summarize};

/// Codex keeps its rollouts in this subfolder of the home.
pub(super) const SESSIONS: &str = "sessions";
/// Lines at the start of a rollout searched for the working folder.
const HEAD_LINES: usize = 32;

fn digits(part: Component<'_>, length: usize) -> bool {
    matches!(part, Component::Normal(name)
        if name.len() == length && name.as_encoded_bytes().iter().all(u8::is_ascii_digit))
}

/// Whether `file` has the shape `<home>/sessions/YYYY/MM/DD/rollout-*.jsonl` of a Codex rollout.
pub(super) fn is_rollout(file: &Path) -> bool {
    let names: Vec<Component<'_>> = file.components().collect();
    let Some(at) = names.len().checked_sub(5) else {
        return false;
    };
    let shaped = matches!(names[at], Component::Normal(name) if name == SESSIONS)
        && digits(names[at + 1], 4)
        && digits(names[at + 2], 2)
        && digits(names[at + 3], 2)
        && matches!(names[at + 4], Component::Normal(name)
            if name.to_string_lossy().starts_with("rollout-")
                && name.to_string_lossy().ends_with(".jsonl"));
    shaped
        && names[..at]
            .iter()
            .any(|part| matches!(part, Component::Normal(_)))
}

/// Working folder from the first lines: the session meta, else the first turn context.
fn session_cwd(path: &Path) -> io::Result<Option<String>> {
    let mut lines = jsonl::open_lines(path, 0)?;
    for _ in 0..HEAD_LINES {
        let Some(line) = lines.next_line()? else {
            break;
        };
        let Ok(value) = serde_json::from_str::<Value>(line.text) else {
            continue;
        };
        if matches!(text(&value, "type"), Some("session_meta" | "turn_context"))
            && let Some(cwd) = value.pointer("/payload/cwd").and_then(Value::as_str)
        {
            return Ok(Some(cwd.to_owned()));
        }
    }
    Ok(None)
}

/// Reads the rollout at `path` from offset `base`, about `limit` entries at most.
pub(crate) fn parse_file(path: &Path, base: u64, limit: usize) -> io::Result<TranscriptChunk> {
    let cwd = session_cwd(path)?;
    parse_lines(&mut jsonl::open_lines(path, base)?, limit, cwd.as_deref())
}

/// Reads lines until `limit` entries are found; the cursor stops behind the last line used.
fn parse_lines<R: BufRead>(
    lines: &mut LineReader<R>,
    limit: usize,
    cwd: Option<&str>,
) -> io::Result<TranscriptChunk> {
    let wanted = limit.max(1);
    let mut page = Page::new(cwd);
    let mut cursor = lines.complete();
    while page.entries.len() < wanted {
        let Some(line) = lines.next_line()? else {
            break;
        };
        page.feed(&line);
        cursor = line.end;
    }
    if page.entries.len() < wanted {
        cursor = lines.complete();
    }
    Ok(TranscriptChunk {
        entries: page.entries,
        cursor,
        skipped: page.skipped,
    })
}

struct Page<'a> {
    entries: Vec<TranscriptEntry>,
    skipped: u64,
    cwd: Option<&'a str>,
    /// Entry ids to their place, so a repeated item replaces its entry.
    places: HashMap<String, usize>,
}

impl<'a> Page<'a> {
    fn new(cwd: Option<&'a str>) -> Self {
        Self {
            entries: Vec::new(),
            skipped: 0,
            cwd,
            places: HashMap::new(),
        }
    }

    fn feed(&mut self, line: &Line<'_>) {
        let value = match serde_json::from_str::<Value>(line.text) {
            Ok(value) if value.is_object() => value,
            _ => {
                self.skipped += 1;
                return;
            }
        };
        if text(&value, "type") != Some("event_msg") {
            return;
        }
        let Some(payload) = value.get("payload") else {
            return;
        };
        let at = text(&value, "timestamp").unwrap_or("");
        match text(payload, "type") {
            Some("item_completed") => {
                if let Some(item) = payload.get("item") {
                    // item ids are uuids, unique per thread in every rollout checked
                    let id = text(item, "id")
                        .map_or_else(|| format!("line-{}", line.start), str::to_owned);
                    self.item(item, &id, at);
                }
            }
            Some("turn_aborted") => {
                let reason = text(payload, "reason").unwrap_or("aborted");
                self.push(TranscriptEntry::System {
                    id: format!("line-{}:aborted", line.start),
                    at: at.to_owned(),
                    text: format!("Turn {reason}"),
                    level: SystemLevel::Warning,
                });
            }
            _ => {}
        }
    }

    /// Adds an entry, or replaces the one with the same id.
    fn push(&mut self, entry: TranscriptEntry) {
        if let Some(&place) = self.places.get(entry.id()) {
            self.entries[place] = entry;
            return;
        }
        self.places
            .insert(entry.id().to_owned(), self.entries.len());
        self.entries.push(entry);
    }

    fn item(&mut self, item: &Value, id: &str, at: &str) {
        let (id, at) = (id.to_owned(), at.to_owned());
        match text(item, "type") {
            Some("UserMessage") => {
                let content = parts_text(item.get("content"));
                if !content.trim().is_empty() {
                    self.push(TranscriptEntry::Prompt {
                        id,
                        at,
                        text: content,
                    });
                }
            }
            Some("AgentMessage") => {
                let content = parts_text(item.get("content"));
                if !content.trim().is_empty() {
                    self.push(TranscriptEntry::Text {
                        id,
                        at,
                        text: content,
                    });
                }
            }
            Some("Reasoning") => {
                let summary = parts_text(item.get("summary_text"));
                if !summary.trim().is_empty() {
                    self.push(TranscriptEntry::Thinking {
                        id,
                        at,
                        text: summary,
                        duration_ms: None,
                    });
                }
            }
            Some("CommandExecution") => self.command(item, id, at),
            Some("FileChange") => self.file_changes(item, &id, &at),
            Some("McpToolCall") => self.mcp_call(item, id, at),
            _ => {}
        }
    }

    fn command(&mut self, item: &Value, id: String, at: String) {
        let command = command_text(item.get("command"));
        let code = number(item, "exit_code");
        let status = text(item, "status").unwrap_or("");
        let failed = code.map_or(matches!(status, "failed" | "declined"), |code| code != 0);
        let output = item
            .get("aggregated_output")
            .and_then(Value::as_str)
            .unwrap_or("");
        self.push(TranscriptEntry::Tool {
            id,
            at,
            name: String::from("Bash"),
            summary: summarize("Bash", &json!({ "command": command }), self.cwd),
            input: json!({ "command": command }).to_string(),
            result: Some(tool_result(
                &json!({ "content": output.replace('\r', ""), "is_error": failed }),
            )),
        });
    }

    /// One entry per changed file, with its diff as result.
    fn file_changes(&mut self, item: &Value, id: &str, at: &str) {
        let Some(changes) = item.get("changes").and_then(Value::as_object) else {
            return;
        };
        let failed = text(item, "status") == Some("failed");
        for (index, (path, change)) in changes.iter().enumerate() {
            let diff = text(change, "unified_diff").unwrap_or("");
            let name = match text(change, "type") {
                Some("add") => "Write",
                Some("delete") => "Delete",
                _ => "Edit",
            };
            let (added, removed) = diff_counts(diff);
            let file = relative(path, self.cwd);
            self.push(TranscriptEntry::Tool {
                id: format!("{id}:{index}"),
                at: at.to_owned(),
                name: name.to_owned(),
                summary: format!("{name} {file} (+{added} {MINUS}{removed})"),
                input: json!({ "file_path": path }).to_string(),
                result: Some(tool_result(&json!({ "content": diff, "is_error": failed }))),
            });
        }
    }

    fn mcp_call(&mut self, item: &Value, id: String, at: String) {
        let server = text(item, "server").unwrap_or("");
        let tool = text(item, "tool").unwrap_or("");
        let error = item.get("error").filter(|error| !error.is_null());
        let result = item.get("result");
        let output = match error {
            Some(error) => text(error, "message")
                .or_else(|| error.as_str())
                .unwrap_or("failed")
                .to_owned(),
            None => parts_text(result.and_then(|result| result.get("content"))),
        };
        let failed = error.is_some()
            || text(item, "status") == Some("failed")
            || result.and_then(|result| result.get("isError")) == Some(&Value::Bool(true));
        self.push(TranscriptEntry::Tool {
            id,
            at,
            name: format!("mcp:{server}/{tool}"),
            summary: format!("{tool} ({server})"),
            input: item
                .get("arguments")
                .map_or_else(|| String::from("{}"), ToString::to_string),
            result: Some(tool_result(
                &json!({ "content": output, "is_error": failed }),
            )),
        });
    }
}

/// Texts of a list of parts, as strings or objects with `text`, one per line.
fn parts_text(parts: Option<&Value>) -> String {
    let Some(parts) = parts.and_then(Value::as_array) else {
        return String::new();
    };
    parts
        .iter()
        .filter_map(|part| part.as_str().or_else(|| part.get("text")?.as_str()))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A word as it would stand in a command line.
fn quoted(word: &str) -> Cow<'_, str> {
    if word.is_empty() || word.contains(char::is_whitespace) {
        Cow::Owned(format!("\"{word}\""))
    } else {
        Cow::Borrowed(word)
    }
}

/// The command as typed, or the script of a shell wrapper such as `powershell -Command`.
fn command_text(command: Option<&Value>) -> String {
    match command {
        Some(Value::String(line)) => inner_command(line).to_owned(),
        Some(Value::Array(words)) => {
            let line = words
                .iter()
                .filter_map(Value::as_str)
                .map(quoted)
                .collect::<Vec<_>>()
                .join(" ");
            inner_command(&line).to_owned()
        }
        _ => String::new(),
    }
}

/// Added and removed lines of a unified diff.
fn diff_counts(diff: &str) -> (usize, usize) {
    diff.lines().fold((0, 0), |(added, removed), line| {
        if line.starts_with("+++") || line.starts_with("---") {
            (added, removed)
        } else if line.starts_with('+') {
            (added + 1, removed)
        } else if line.starts_with('-') {
            (added, removed + 1)
        } else {
            (added, removed)
        }
    })
}

/// Collects the figures of a rollout line by line.
#[derive(Debug, Clone, Default)]
pub(crate) struct CodexFacts {
    branch: Option<String>,
    version: Option<String>,
    model: Option<String>,
    tokens: TokenTotals,
    context: Option<ContextUsage>,
    duration_ms: Option<i64>,
}

impl CodexFacts {
    pub(crate) fn feed(&mut self, value: &Value) {
        let Some(payload) = value.get("payload") else {
            return;
        };
        match text(value, "type") {
            Some("session_meta") => {
                if let Some(version) = text(payload, "cli_version") {
                    self.version = Some(version.to_owned());
                }
                if let Some(branch) = payload.pointer("/git/branch").and_then(Value::as_str) {
                    self.branch = Some(branch.to_owned());
                }
            }
            Some("turn_context") => {
                if let Some(model) = text(payload, "model") {
                    self.model = Some(model.to_owned());
                }
            }
            Some("event_msg") => match text(payload, "type") {
                Some("token_count") => self.token_count(payload),
                Some("task_complete") => {
                    if let Some(ms) = number(payload, "duration_ms") {
                        self.duration_ms = Some(self.duration_ms.unwrap_or(0).saturating_add(ms));
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    /// Totals of the thread so far and the context use of the last request.
    fn token_count(&mut self, payload: &Value) {
        let Some(info) = payload.get("info").filter(|info| info.is_object()) else {
            return;
        };
        let count = |group: &str, name: &str| {
            info.get(group)
                .and_then(|usage| number(usage, name))
                .unwrap_or(0)
        };
        // Codex counts cached tokens inside the input; the figures here keep them apart
        let cached = count("total_token_usage", "cached_input_tokens").max(0);
        self.tokens = TokenTotals {
            input: count("total_token_usage", "input_tokens")
                .saturating_sub(cached)
                .max(0),
            output: count("total_token_usage", "output_tokens"),
            cache_read: cached,
            cache_write: count("total_token_usage", "cache_write_input_tokens"),
        };
        self.context = Some(ContextUsage {
            used_tokens: count("last_token_usage", "input_tokens"),
            limit_tokens: number(info, "model_context_window"),
        });
    }

    pub(crate) fn facts(&self) -> TranscriptFacts {
        TranscriptFacts {
            client: None,
            branch: self.branch.clone(),
            version: self.version.clone(),
            title: None,
            model: self.model.clone(),
            tokens: self.tokens,
            cost_usd: None,
            duration_ms: self.duration_ms,
            context: self.context,
            todos: Vec::new(),
        }
    }
}

/// A rollout with every kind of item, one broken line and an item sent twice.
#[cfg(test)]
pub(super) fn rollout() -> String {
    use super::fixtures::line;

    let at = |second: u32| format!("2026-12-14T08:00:{second:02}.000Z");
    let item = |second, item: Value| {
        line(&json!({ "timestamp": at(second), "type": "event_msg",
            "payload": { "type": "item_completed", "thread_id": "t", "turn_id": "turn-1", "item": item } }))
    };
    let mut content = String::new();
    content.push_str(&line(&json!({ "timestamp": at(0), "type": "session_meta",
        "payload": { "cwd": CWD, "cli_version": "0.162.1", "originator": "codex_exec",
            "git": { "branch": "main", "commit_hash": "abc" } } })));
    content.push_str(&line(&json!({ "timestamp": at(1), "type": "turn_context",
        "payload": { "cwd": CWD, "model": "gpt-6.2-sol" } })));
    content.push_str(&item(
        2,
        json!({ "type": "UserMessage", "id": "u1",
        "content": [{ "type": "text", "text": "Please add a function", "text_elements": [] }] }),
    ));
    content.push_str("{\"timestamp\": broken\n");
    content.push_str(&line(&json!({ "timestamp": at(3), "type": "response_item",
        "payload": { "type": "message", "role": "developer", "content": [] } })));
    content.push_str(&item(
        4,
        json!({ "type": "Reasoning", "id": "r1",
        "summary_text": ["Looking at the code"], "raw_content": [] }),
    ));
    content.push_str(&item(
        5,
        json!({ "type": "Reasoning", "id": "r-empty",
        "summary_text": [], "raw_content": [] }),
    ));
    content.push_str(&item(
        6,
        json!({ "type": "AgentMessage", "id": "a1", "phase": "commentary",
        "content": [{ "type": "Text", "text": "I will look." }] }),
    ));
    content.push_str(&item(
        7,
        json!({ "type": "CommandExecution", "id": "c1",
        "command": ["C:\\Windows\\powershell.exe", "-Command", "cargo test"],
        "aggregated_output": "ok\r\n", "exit_code": 0, "status": "completed" }),
    ));
    content.push_str(&item(
        8,
        json!({ "type": "CommandExecution", "id": "c2",
        "command": ["bash", "-lc", "false"],
        "aggregated_output": "", "exit_code": 1, "status": "failed" }),
    ));
    content.push_str(&item(
        9,
        json!({ "type": "FileChange", "id": "f1", "status": "completed",
        "changes": {
            "D:\\Projects\\demo\\src\\main.rs": { "type": "update",
                "unified_diff": "@@ -1,1 +1,2 @@\n fn main() {}\n+fn hello() {}\n" },
            "D:\\Projects\\demo\\src\\new.rs": { "type": "add", "unified_diff": "+pub fn x() {}\n" }
        } }),
    ));
    content.push_str(&item(
        10,
        json!({ "type": "McpToolCall", "id": "m1",
        "server": "nullradix", "tool": "memory_search", "arguments": { "query": "x" },
        "status": "completed",
        "result": { "content": [{ "type": "text", "text": "found" }], "isError": false } }),
    ));
    content.push_str(&item(11, json!({ "type": "SubAgentActivity", "id": "s1" })));
    content.push_str(&line(&json!({ "timestamp": at(12), "type": "event_msg",
        "payload": { "type": "token_count", "info": {
            "total_token_usage": { "input_tokens": 1000, "cached_input_tokens": 400,
                "cache_write_input_tokens": 5, "output_tokens": 70 },
            "last_token_usage": { "input_tokens": 600, "output_tokens": 20 },
            "model_context_window": 258_400 } } })));
    content.push_str(&line(&json!({ "timestamp": at(13), "type": "event_msg",
        "payload": { "type": "token_count", "info": null } })));
    content.push_str(&item(
        14,
        json!({ "type": "AgentMessage", "id": "a1", "phase": "final_answer",
        "content": [{ "type": "Text", "text": "Done." }] }),
    ));
    content.push_str(&line(&json!({ "timestamp": at(15), "type": "event_msg",
        "payload": { "type": "task_complete", "duration_ms": 1500 } })));
    content.push_str(&line(&json!({ "timestamp": at(16), "type": "event_msg",
        "payload": { "type": "turn_aborted", "turn_id": "turn-2", "reason": "interrupted" } })));
    content
}

/// Working folder of [`rollout`].
#[cfg(test)]
pub(super) const CWD: &str = "D:\\Projects\\demo";

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    /// A scrubbed rollout of `codex exec` 0.162.1.
    const REAL: &str = include_str!("fixtures/codex-exec-0.162.1.jsonl");

    fn parse(bytes: &[u8], base: u64, limit: usize) -> TranscriptChunk {
        let mut lines = LineReader::new(Cursor::new(bytes), base);
        parse_lines(&mut lines, limit, Some(CWD)).unwrap()
    }

    fn find<'a>(entries: &'a [TranscriptEntry], id: &str) -> &'a TranscriptEntry {
        entries
            .iter()
            .find(|entry| entry.id() == id)
            .unwrap_or_else(|| panic!("entry {id} missing"))
    }

    fn len(text: &str) -> u64 {
        u64::try_from(text.len()).unwrap()
    }

    #[test]
    fn a_rollout_yields_prompt_text_thinking_tool_and_system_entries() {
        let content = rollout();
        let page = parse(content.as_bytes(), 0, 500);
        let ids: Vec<&str> = page.entries.iter().map(TranscriptEntry::id).collect();
        assert_eq!(
            ids[..8],
            ["u1", "r1", "a1", "c1", "c2", "f1:0", "f1:1", "m1"]
        );
        // each abort has an id of its own, by the line it stands on
        let aborted = ids[8];
        assert!(aborted.starts_with("line-") && aborted.ends_with(":aborted"));
        assert_eq!(ids.len(), 9);
        assert_eq!(page.cursor, len(&content));
        match find(&page.entries, "u1") {
            TranscriptEntry::Prompt { text, at, .. } => {
                assert_eq!(text, "Please add a function");
                assert_eq!(at, "2026-12-14T08:00:02.000Z");
            }
            other => panic!("no prompt: {other:?}"),
        }
        match find(&page.entries, "r1") {
            TranscriptEntry::Thinking { text, .. } => assert_eq!(text, "Looking at the code"),
            other => panic!("no thinking: {other:?}"),
        }
        match find(&page.entries, aborted) {
            TranscriptEntry::System { text, level, .. } => {
                assert_eq!(text, "Turn interrupted");
                assert_eq!(*level, SystemLevel::Warning);
            }
            other => panic!("no system entry: {other:?}"),
        }
    }

    #[test]
    fn commands_files_and_mcp_calls_become_tools_with_results() {
        let page = parse(rollout().as_bytes(), 0, 500);
        match find(&page.entries, "c1") {
            TranscriptEntry::Tool {
                name,
                summary,
                input,
                result,
                ..
            } => {
                assert_eq!(name, "Bash");
                assert_eq!(summary, "Bash: cargo test");
                assert!(input.contains("cargo test"));
                let result = result.as_ref().unwrap();
                assert_eq!(result.text, "ok\n");
                assert!(!result.is_error);
            }
            other => panic!("no tool: {other:?}"),
        }
        match find(&page.entries, "c2") {
            TranscriptEntry::Tool {
                summary, result, ..
            } => {
                assert_eq!(summary, "Bash: false");
                assert!(result.as_ref().unwrap().is_error);
            }
            other => panic!("no tool: {other:?}"),
        }
        match find(&page.entries, "f1:0") {
            TranscriptEntry::Tool {
                name,
                summary,
                result,
                ..
            } => {
                assert_eq!(name, "Edit");
                assert_eq!(summary, "Edit src/main.rs (+1 \u{2212}0)");
                assert!(result.as_ref().unwrap().text.contains("+fn hello"));
            }
            other => panic!("no tool: {other:?}"),
        }
        match find(&page.entries, "f1:1") {
            TranscriptEntry::Tool { name, summary, .. } => {
                assert_eq!(name, "Write");
                assert_eq!(summary, "Write src/new.rs (+1 \u{2212}0)");
            }
            other => panic!("no tool: {other:?}"),
        }
        match find(&page.entries, "m1") {
            TranscriptEntry::Tool {
                name,
                summary,
                input,
                result,
                ..
            } => {
                assert_eq!(name, "mcp:nullradix/memory_search");
                assert_eq!(summary, "memory_search (nullradix)");
                assert_eq!(input, "{\"query\":\"x\"}");
                assert_eq!(result.as_ref().unwrap().text, "found");
            }
            other => panic!("no tool: {other:?}"),
        }
    }

    #[test]
    fn broken_lines_count_and_other_lines_are_left_out() {
        let page = parse(rollout().as_bytes(), 0, 500);
        assert_eq!(page.skipped, 1);
        let page = parse(b"[1]\nnot json\n{\"type\":\"event_msg\"}\n", 0, 500);
        assert_eq!((page.skipped, page.entries.len()), (2, 0));
    }

    #[test]
    fn a_later_item_replaces_its_entry_by_id() {
        let page = parse(rollout().as_bytes(), 0, 500);
        match find(&page.entries, "a1") {
            TranscriptEntry::Text { text, at, .. } => {
                assert_eq!(text, "Done.");
                assert_eq!(at, "2026-12-14T08:00:14.000Z");
            }
            other => panic!("no text: {other:?}"),
        }
        assert_eq!(
            page.entries
                .iter()
                .filter(|entry| entry.id() == "a1")
                .count(),
            1
        );
        // the entry keeps its first place
        assert_eq!(page.entries[2].id(), "a1");
    }

    #[test]
    fn pages_from_the_cursor_add_up_to_the_whole() {
        let content = rollout();
        let whole = parse(content.as_bytes(), 0, 500);
        let mut entries: Vec<TranscriptEntry> = Vec::new();
        let (mut cursor, mut skipped) = (0, 0);
        loop {
            let at = usize::try_from(cursor).unwrap();
            let page = parse(&content.as_bytes()[at..], cursor, 2);
            let done = page.entries.is_empty();
            skipped += page.skipped;
            for entry in page.entries {
                match entries.iter().position(|seen| seen.id() == entry.id()) {
                    Some(index) => entries[index] = entry,
                    None => entries.push(entry),
                }
            }
            cursor = page.cursor;
            if done {
                break;
            }
        }
        assert_eq!(entries, whole.entries);
        assert_eq!((cursor, skipped), (whole.cursor, whole.skipped));
    }

    #[test]
    fn a_half_last_line_waits() {
        let content = rollout();
        let bytes = format!("{content}{{\"type\":\"event_msg\"");
        let page = parse(bytes.as_bytes(), 0, 500);
        assert_eq!(page.cursor, len(&content));
        assert_eq!(page.skipped, 1);
    }

    #[test]
    fn a_file_reads_with_the_folder_of_its_first_line() {
        let dir = nullradix_testkit::tempdir();
        let path = dir.path().join("rollout-x.jsonl");
        let content = rollout();
        std::fs::write(&path, &content).unwrap();
        let page = parse_file(&path, 0, 500).unwrap();
        match find(&page.entries, "f1:0") {
            TranscriptEntry::Tool { summary, .. } => assert!(summary.starts_with("Edit src/")),
            other => panic!("no tool: {other:?}"),
        }
        // a later page still knows the folder
        let first = parse_file(&path, 0, 3).unwrap();
        let later = parse_file(&path, first.cursor, 500).unwrap();
        match find(&later.entries, "f1:0") {
            TranscriptEntry::Tool { summary, .. } => assert!(summary.starts_with("Edit src/")),
            other => panic!("no tool: {other:?}"),
        }
        assert!(parse_file(&dir.path().join("gone.jsonl"), 0, 5).is_err());
    }

    #[test]
    fn shell_wrappers_show_their_script() {
        let words = |words: &[&str]| command_text(Some(&json!(words)));
        assert_eq!(
            words(&["powershell.exe", "-NoProfile", "-Command", "ls"]),
            "ls"
        );
        assert_eq!(words(&["/bin/bash", "-lc", "rg foo"]), "rg foo");
        assert_eq!(words(&["cmd", "/C", "dir"]), "dir");
        assert_eq!(words(&["git", "-c", "x=1", "status"]), "git -c x=1 status");
        assert_eq!(words(&["bash", "-c"]), "bash -c");
        assert_eq!(command_text(Some(&json!("echo hi"))), "echo hi");
        assert_eq!(command_text(None), "");
        // a command given as text, and a shell path with spaces
        let wrapped = r#""C:\Program Files\PowerShell\pwsh.exe" -Command 'cargo test'"#;
        assert_eq!(command_text(Some(&json!(wrapped))), "cargo test");
        assert_eq!(
            words(&["C:\\Program Files\\PowerShell\\pwsh.exe", "-Command", "a b"]),
            "a b"
        );
        assert_eq!(words(&["bash", "-ec", "make all"]), "make all");
    }

    #[test]
    fn a_real_exec_rollout_reads_as_prompt_command_and_answer() {
        let page = parse(REAL.as_bytes(), 0, 500);
        assert_eq!(page.skipped, 0);
        assert_eq!(page.cursor, len(REAL));
        let kinds: Vec<&str> = page
            .entries
            .iter()
            .map(|entry| match entry {
                TranscriptEntry::Prompt { .. } => "prompt",
                TranscriptEntry::Text { .. } => "text",
                TranscriptEntry::Tool { .. } => "tool",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, ["prompt", "tool", "text"]);
        match &page.entries[1] {
            TranscriptEntry::Tool {
                summary, result, ..
            } => {
                assert_eq!(summary, "Bash: echo hello-from-tool; git status --short");
                assert_eq!(result.as_ref().unwrap().text, "hello-from-tool\n");
            }
            other => panic!("no tool: {other:?}"),
        }
        match &page.entries[2] {
            TranscriptEntry::Text { text, .. } => assert_eq!(text, "done"),
            other => panic!("no text: {other:?}"),
        }
    }

    #[test]
    fn the_figures_of_a_real_exec_rollout() {
        let mut facts = CodexFacts::default();
        for line in REAL.lines() {
            facts.feed(&serde_json::from_str(line).unwrap());
        }
        let facts = facts.facts();
        assert_eq!(facts.version.as_deref(), Some("0.162.1"));
        assert_eq!(facts.branch.as_deref(), Some("main"));
        assert_eq!(facts.model.as_deref(), Some("gpt-6-luna"));
        assert_eq!(
            facts.tokens,
            TokenTotals {
                input: 10_746,
                output: 110,
                cache_read: 25_728,
                cache_write: 0
            }
        );
        assert_eq!(facts.duration_ms, Some(22_066));
    }

    #[test]
    fn the_folder_comes_from_the_session_meta_or_else_the_turn_context() {
        let dir = nullradix_testkit::tempdir();
        let path = dir.path().join("rollout-x.jsonl");
        std::fs::write(&path, REAL).unwrap();
        assert_eq!(
            session_cwd(&path).unwrap().as_deref(),
            Some("C:\\work\\repo")
        );
        // a first line that is no session meta
        let (_, without) = REAL.split_once('\n').unwrap();
        std::fs::write(&path, without).unwrap();
        assert_eq!(
            session_cwd(&path).unwrap().as_deref(),
            Some("C:\\work\\repo")
        );
        std::fs::write(&path, "{}\n").unwrap();
        assert_eq!(session_cwd(&path).unwrap(), None);
    }

    #[test]
    fn negative_cached_tokens_are_clamped() {
        let mut facts = CodexFacts::default();
        facts.feed(&json!({ "type": "event_msg", "payload": { "type": "token_count", "info": {
            "total_token_usage": { "input_tokens": 5, "cached_input_tokens": -3, "output_tokens": 1 },
            "last_token_usage": {} } } }));
        let tokens = facts.facts().tokens;
        assert_eq!((tokens.input, tokens.cache_read), (5, 0));
    }

    #[test]
    fn rollouts_are_known_by_their_path() {
        let home = Path::new("/home/a/.codex");
        let rollout = home.join("sessions/2026/12/14/rollout-2026-12-14T09-27-20-abc.jsonl");
        assert!(is_rollout(&rollout));
        for path in [
            "/home/a/.codex/sessions/rollout-x.jsonl",
            "/home/a/.codex/sessions/2026/12/14/other.jsonl",
            "/home/a/.codex/sessions/2026/12/14/rollout-x.txt",
            "/home/a/.codex/sessions/26/12/14/rollout-x.jsonl",
            "/home/a/.codex/Sessions/2026/12/14/rollout-x.jsonl",
            "/home/a/.claude/projects/-work/rollout-x.jsonl",
            "/sessions/2026/12/14/rollout-x.jsonl",
            "rollout-x.jsonl",
        ] {
            assert!(!is_rollout(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn the_figures_come_from_meta_turn_context_and_token_counts() {
        let mut facts = CodexFacts::default();
        for line in rollout().lines() {
            if let Ok(value) = serde_json::from_str::<Value>(line) {
                facts.feed(&value);
            }
        }
        let facts = facts.facts();
        assert_eq!(facts.version.as_deref(), Some("0.162.1"));
        assert_eq!(facts.branch.as_deref(), Some("main"));
        assert_eq!(facts.model.as_deref(), Some("gpt-6.2-sol"));
        assert_eq!(
            facts.tokens,
            TokenTotals {
                input: 600,
                output: 70,
                cache_read: 400,
                cache_write: 5
            }
        );
        assert_eq!(
            facts.context,
            Some(ContextUsage {
                used_tokens: 600,
                limit_tokens: Some(258_400)
            })
        );
        assert_eq!(facts.duration_ms, Some(1500));
        assert_eq!(facts.title, None);
    }
}
