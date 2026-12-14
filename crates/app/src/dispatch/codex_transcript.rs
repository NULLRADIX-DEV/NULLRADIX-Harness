//! Turns the `codex exec --json` output of a Codex run into readable log lines.

use serde_json::Value;

use super::stream::Pipe;
use super::transcript::{
    FAIL_MAX, LineKind, RunLogFormatter, SAY_MAX, TranscriptLine, clip, clipped_line, json_event,
    normalize_root, one_line, raw_line, relative_path, shell_kind, string,
};

/// File changes of one item shown at most.
const MAX_CHANGES: usize = 100;
const COMMAND_MAX: usize = 120;
const SEARCH_MAX: usize = 80;

/// Shells that run the command given after their `-c` style flag.
const SHELLS: [&str; 7] = ["powershell", "pwsh", "bash", "sh", "zsh", "cmd", "fish"];
const SHELL_FLAGS: [&str; 3] = [" -command ", " -c ", " /c "];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Started,
    Updated,
    Completed,
}

/// Formats Codex output line by line; the events carry all they need, so it keeps no calls.
#[derive(Debug, Default)]
pub struct CodexFormatter {
    /// Working folder with forward slashes; paths below it show relative.
    root: Option<String>,
}

impl CodexFormatter {
    #[must_use]
    pub fn new(root: Option<&str>) -> Self {
        Self {
            root: normalize_root(root),
        }
    }

    /// The log lines of one output line; unknown events give none.
    pub fn format(&mut self, pipe: Pipe, line: &str) -> Vec<TranscriptLine> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        match json_event(pipe, trimmed) {
            Some(event) => self.event(&event),
            None => vec![raw_line(trimmed)],
        }
    }

    fn event(&self, event: &Value) -> Vec<TranscriptLine> {
        let item = event.get("item").filter(|item| item.is_object());
        match (string(event, "type"), item) {
            ("thread.started", _) => vec![TranscriptLine::plain(LineKind::Start, "Codex starts")],
            ("item.started", Some(item)) => self.item(item, Phase::Started),
            ("item.updated", Some(item)) => self.item(item, Phase::Updated),
            ("item.completed", Some(item)) => self.item(item, Phase::Completed),
            ("turn.completed", _) => vec![done_line(event)],
            ("turn.failed", _) => failure(LineKind::Abort, "ended", event),
            ("error", _) => failure(LineKind::Fail, "error", event),
            _ => Vec::new(),
        }
    }

    fn item(&self, item: &Value, phase: Phase) -> Vec<TranscriptLine> {
        match (string(item, "type"), phase) {
            ("agent_message", Phase::Completed) => {
                clipped_line(LineKind::Say, string(item, "text"), SAY_MAX)
                    .into_iter()
                    .collect()
            }
            ("command_execution", Phase::Started) => vec![command_call(item)],
            ("command_execution", Phase::Completed) => vec![command_result(item)],
            ("mcp_tool_call", Phase::Started) => vec![mcp_call(item)],
            ("mcp_tool_call", Phase::Completed) => vec![mcp_result(item)],
            ("file_change", Phase::Completed) => self.file_changes(item),
            ("web_search", Phase::Completed) => vec![web_search(item)],
            ("todo_list", _) => vec![todo_line(item)],
            ("error", Phase::Completed) => vec![
                clipped_line(LineKind::Fail, string(item, "message"), FAIL_MAX)
                    .unwrap_or_else(|| TranscriptLine::plain(LineKind::Fail, "error")),
            ],
            _ => Vec::new(),
        }
    }

    fn file_changes(&self, item: &Value) -> Vec<TranscriptLine> {
        let changes = item
            .get("changes")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        let mut lines: Vec<TranscriptLine> = changes
            .iter()
            .take(MAX_CHANGES)
            .filter_map(|change| {
                let path = string(change, "path");
                if path.is_empty() {
                    return None;
                }
                let (verb, tool) = match string(change, "kind") {
                    "add" => ("writes", "Write"),
                    "delete" => ("deletes", "Delete"),
                    _ => ("edits", "Edit"),
                };
                Some(TranscriptLine::with_detail(
                    LineKind::Edit,
                    format!("{verb} {}", relative_path(self.root.as_deref(), path)),
                    format!("{tool} {path}"),
                ))
            })
            .collect();
        if changes.len() > MAX_CHANGES {
            lines.push(TranscriptLine::plain(
                LineKind::Edit,
                format!("... and {} more files", changes.len() - MAX_CHANGES),
            ));
        }
        if string(item, "status") == "failed" {
            lines.push(TranscriptLine::plain(LineKind::Fail, "file change failed"));
        }
        lines
    }
}

impl RunLogFormatter for CodexFormatter {
    fn format(&mut self, pipe: Pipe, line: &str) -> Vec<TranscriptLine> {
        Self::format(self, pipe, line)
    }
}

fn with_reference(mut line: TranscriptLine, item: &Value) -> TranscriptLine {
    line.reference = item.get("id").and_then(Value::as_str).map(str::to_owned);
    line
}

/// The file name of the program a command starts, without folder and `.exe`.
fn program(command: &str) -> String {
    let command = command.trim_start();
    let first = match command.strip_prefix('"') {
        Some(rest) => rest.split('"').next().unwrap_or(""),
        None => command.split_whitespace().next().unwrap_or(""),
    };
    let name = first.rsplit(['/', '\\']).next().unwrap_or("");
    let name = name.to_ascii_lowercase();
    name.strip_suffix(".exe")
        .map_or(name.clone(), str::to_owned)
}

/// The script a shell runs for `shell -c script`; any other command stays as it is.
fn inner_command(command: &str) -> &str {
    let command = command.trim();
    if !SHELLS.contains(&program(command).as_str()) {
        return command;
    }
    let lower = command.to_ascii_lowercase();
    for flag in SHELL_FLAGS {
        if let Some(at) = lower.find(flag) {
            let script = command[at + flag.len()..].trim();
            for quote in ['\'', '"'] {
                if let Some(inner) = script
                    .strip_prefix(quote)
                    .and_then(|rest| rest.strip_suffix(quote))
                {
                    return inner;
                }
            }
            return script;
        }
    }
    command
}

fn command_call(item: &Value) -> TranscriptLine {
    let command = string(item, "command");
    let script = inner_command(command);
    with_reference(
        TranscriptLine::with_detail(
            shell_kind(script),
            one_line(script, COMMAND_MAX),
            format!("$ {}", clip(command)),
        ),
        item,
    )
}

fn command_result(item: &Value) -> TranscriptLine {
    let output = clip(string(item, "aggregated_output").trim()).replace('\r', "");
    let detail = (!output.is_empty()).then(|| output.clone());
    let code = item.get("exit_code").and_then(Value::as_i64);
    let status = string(item, "status");
    let failed = code.map_or(matches!(status, "failed" | "declined"), |code| code != 0);
    let label = code.map_or_else(|| status.to_owned(), |code| format!("exit {code}"));
    let line = if failed {
        TranscriptLine {
            kind: LineKind::Fail,
            text: one_line(&format!("{label}: {output}"), FAIL_MAX),
            reference: None,
            detail,
        }
    } else {
        TranscriptLine {
            kind: LineKind::Ok,
            text: label,
            reference: None,
            detail,
        }
    };
    with_reference(line, item)
}

fn mcp_name(item: &Value) -> String {
    format!("mcp:{}/{}", string(item, "server"), string(item, "tool"))
}

fn mcp_call(item: &Value) -> TranscriptLine {
    let name = mcp_name(item);
    let arguments = item
        .get("arguments")
        .map_or(String::new(), ToString::to_string);
    let detail = format!("{name} {}", clip(&arguments)).trim_end().to_owned();
    with_reference(
        TranscriptLine::with_detail(LineKind::Tool, name, detail),
        item,
    )
}

fn mcp_result(item: &Value) -> TranscriptLine {
    let error = item.get("error").filter(|error| !error.is_null());
    let message = error
        .and_then(|error| error.get("message").or(Some(error)))
        .and_then(Value::as_str)
        .unwrap_or("");
    let line = if error.is_some() || string(item, "status") == "failed" {
        let message = if message.is_empty() {
            "failed"
        } else {
            message
        };
        TranscriptLine {
            kind: LineKind::Fail,
            text: one_line(message, FAIL_MAX),
            reference: None,
            detail: Some(clip(message.trim())),
        }
    } else {
        TranscriptLine::plain(LineKind::Ok, "")
    };
    with_reference(line, item)
}

fn web_search(item: &Value) -> TranscriptLine {
    let query = string(item, "query");
    TranscriptLine::with_detail(
        LineKind::Search,
        format!("searches the web \"{}\"", one_line(query, SEARCH_MAX)),
        format!("web_search {query}").trim_end().to_owned(),
    )
}

fn todo_line(item: &Value) -> TranscriptLine {
    let todos = item
        .get("items")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let is_done = |todo: &Value| todo.get("completed") == Some(&Value::Bool(true));
    let done = todos.iter().filter(|todo| is_done(todo)).count();
    let now = todos
        .iter()
        .find(|todo| !is_done(todo))
        .map(|todo| string(todo, "text"))
        .filter(|text| !text.is_empty())
        .map_or(String::new(), |text| {
            format!(" - now: {}", one_line(text, 120))
        });
    let detail = todos
        .iter()
        .map(|todo| {
            let mark = if is_done(todo) { "[x]" } else { "[ ]" };
            format!("{mark} {}", string(todo, "text"))
        })
        .collect::<Vec<_>>()
        .join("\n");
    TranscriptLine::with_detail(
        LineKind::Todo,
        format!("todo list: {done}/{} done{now}", todos.len()),
        clip(&detail),
    )
}

fn done_line(event: &Value) -> TranscriptLine {
    let usage = event.get("usage");
    let tokens = |name: &str| {
        usage
            .and_then(|usage| usage.get(name))
            .and_then(Value::as_i64)
    };
    let text = match (tokens("input_tokens"), tokens("output_tokens")) {
        (Some(input), Some(output)) => format!("done ({input} in, {output} out tokens)"),
        _ => String::from("done"),
    };
    TranscriptLine::plain(LineKind::Done, text)
}

/// The message of a `turn.failed` or `error` event.
fn failure_message(event: &Value) -> &str {
    let error = event.get("error");
    error
        .and_then(Value::as_str)
        .or_else(|| {
            error
                .and_then(|error| error.get("message"))
                .and_then(Value::as_str)
        })
        .unwrap_or_else(|| string(event, "message"))
}

fn failure(kind: LineKind, label: &str, event: &Value) -> Vec<TranscriptLine> {
    let message = failure_message(event).trim();
    let text = if message.is_empty() {
        label.to_owned()
    } else {
        format!("{label}: {message}")
    };
    clipped_line(kind, &text, FAIL_MAX).into_iter().collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::transcript::{DETAIL_MAX, TranscriptFormatter};
    use super::*;

    const COMMAND: &str = include_str!("fixtures/codex/exec-command.jsonl");
    const ITEMS: &str = include_str!("fixtures/codex/items.hand-made.jsonl");
    const FILE_CHANGE: &str = include_str!("fixtures/codex/file-change.hand-made.jsonl");
    const TURN_FAILED: &str = include_str!("fixtures/codex/turn-failed.hand-made.jsonl");
    const ERROR: &str = include_str!("fixtures/codex/error.hand-made.jsonl");

    fn run(formatter: &mut CodexFormatter, output: &str) -> Vec<TranscriptLine> {
        output
            .lines()
            .flat_map(|line| formatter.format(Pipe::Stdout, line))
            .collect()
    }

    fn events(events: &[Value]) -> Vec<TranscriptLine> {
        let mut formatter = CodexFormatter::new(None);
        events
            .iter()
            .flat_map(|event| formatter.format(Pipe::Stdout, &event.to_string()))
            .collect()
    }

    fn kinds(lines: &[TranscriptLine]) -> Vec<&'static str> {
        lines.iter().map(|line| line.kind.as_str()).collect()
    }

    fn command_events(command: &str, output: &str, code: i64) -> Vec<Value> {
        let item = |status, output, code| {
            json!({ "id": "c1", "type": "command_execution", "command": command,
                "aggregated_output": output, "exit_code": code, "status": status })
        };
        vec![
            json!({ "type": "item.started", "item": item("in_progress", "", Value::Null) }),
            json!({ "type": "item.completed", "item": item("completed", output, json!(code)) }),
        ]
    }

    #[test]
    fn a_command_becomes_a_shell_line_and_cargo_test_is_flagged() {
        let out = events(&command_events("cargo test -p app", "ok\n", 0));
        assert_eq!(kinds(&out), ["test", "ok"]);
        assert_eq!(out[0].text, "cargo test -p app");
        assert_eq!(out[0].detail.as_deref(), Some("$ cargo test -p app"));
        assert_eq!(out[0].reference.as_deref(), Some("c1"));
        assert_eq!(out[1].text, "exit 0");
        assert_eq!(out[1].detail.as_deref(), Some("ok"));
        assert_eq!(out[1].reference.as_deref(), Some("c1"));
        let out = events(&command_events("npm test", "", 0));
        assert_eq!(out[0].kind, LineKind::Test);
        let out = events(&command_events("git status", "", 0));
        assert_eq!(out[0].kind, LineKind::Run);
        assert_eq!(out[1].detail, None);
    }

    #[test]
    fn a_failed_command_is_a_fail_line_with_its_exit_code() {
        let out = events(&command_events("cargo test", "line 1\r\nboom", 101));
        assert_eq!(kinds(&out), ["test", "fail"]);
        assert_eq!(out[1].text, "exit 101: line 1 boom");
        assert_eq!(out[1].detail.as_deref(), Some("line 1\nboom"));
    }

    #[test]
    fn a_shell_wrapper_is_unpacked_but_stays_in_the_detail() {
        let wrapped = r#""C:\\Windows\\powershell.exe" -Command 'cargo test --lib'"#;
        let out = events(&command_events(wrapped, "", 0));
        assert_eq!(out[0].kind, LineKind::Test);
        assert_eq!(out[0].text, "cargo test --lib");
        assert_eq!(out[0].detail, Some(format!("$ {wrapped}")));
        // a flag of another program is no shell wrapper
        let out = events(&command_events("git -c core.x=1 status", "", 0));
        assert_eq!(out[0].text, "git -c core.x=1 status");
        let out = events(&command_events("bash -c \"rg foo src\"", "", 0));
        assert_eq!(
            (out[0].text.as_str(), out[0].kind),
            ("rg foo src", LineKind::Search)
        );
    }

    #[test]
    fn the_real_command_fixture_reads_as_a_run_log() {
        let mut formatter = CodexFormatter::new(Some("C:\\work\\repo"));
        let out = run(&mut formatter, COMMAND);
        assert_eq!(kinds(&out), ["start", "run", "ok", "say", "done"]);
        assert_eq!(out[0].text, "Codex starts");
        assert_eq!(out[1].text, "echo hello-from-tool; git status --short");
        assert_eq!(out[2].detail.as_deref(), Some("hello-from-tool"));
        assert_eq!(out[3].text, "done First line: none");
        assert_eq!(out[3].detail.as_deref(), Some("done\n\nFirst line: none"));
        assert_eq!(out[4].text, "done (36474 in, 110 out tokens)");
    }

    #[test]
    fn file_change_paths_show_relative_to_the_working_folder() {
        let mut formatter = CodexFormatter::new(Some("C:\\work\\repo\\"));
        let out = run(&mut formatter, FILE_CHANGE);
        let texts: Vec<&str> = out
            .iter()
            .filter(|line| line.kind == LineKind::Edit)
            .map(|line| line.text.as_str())
            .collect();
        assert_eq!(
            texts,
            [
                "writes src/new.rs",
                "edits src/old.rs",
                "deletes gone.txt",
                "edits D:/elsewhere/x.txt"
            ]
        );
        let detail = out[1].detail.as_deref();
        assert_eq!(detail, Some("Write C:/work/repo/src/new.rs"));
    }

    #[test]
    fn a_huge_file_change_list_is_capped() {
        let changes: Vec<Value> = (0..=MAX_CHANGES)
            .map(|n| json!({ "path": format!("src/f{n}.rs"), "kind": "update" }))
            .collect();
        let out = events(&[json!({ "type": "item.completed", "item": {
            "id": "i", "type": "file_change", "changes": changes, "status": "completed" } })]);
        assert_eq!(out.len(), MAX_CHANGES + 1);
        assert_eq!(out[MAX_CHANGES].text, "... and 1 more files");
        let at_cap = &changes[..MAX_CHANGES];
        let out = events(&[json!({ "type": "item.completed", "item": {
            "id": "i", "type": "file_change", "changes": at_cap, "status": "completed" } })]);
        assert_eq!(out.len(), MAX_CHANGES);
    }

    #[test]
    fn a_failed_file_change_adds_a_fail_line() {
        let out = events(&[json!({ "type": "item.completed", "item": {
            "id": "i", "type": "file_change", "changes": [], "status": "failed" } })]);
        assert_eq!(kinds(&out), ["fail"]);
    }

    #[test]
    fn long_output_and_messages_are_clipped_like_claudes() {
        let big = "y".repeat(DETAIL_MAX * 3);
        let out = events(&command_events("make", &big, 2));
        assert!(out[1].text.chars().count() <= FAIL_MAX);
        assert!(out[1].text.ends_with("..."));
        let detail = out[1].detail.as_deref().unwrap_or_default();
        assert!(detail.ends_with("... cut"));
        assert!(detail.chars().count() < DETAIL_MAX + 20);
        let out = events(&command_events("make", &big, 0));
        assert!(
            out[1]
                .detail
                .as_deref()
                .unwrap_or_default()
                .ends_with("... cut")
        );
        let long = "word ".repeat(200);
        let out = events(&[json!({ "type": "item.completed", "item": {
            "id": "m", "type": "agent_message", "text": long } })]);
        assert!(out[0].text.ends_with("..."));
        assert_eq!(out[0].detail.as_deref(), Some(long.trim()));
        let mut formatter = CodexFormatter::new(None);
        let raw = formatter.format(Pipe::Stderr, &"x".repeat(100_000));
        assert!(raw[0].text.ends_with("... cut"));
    }

    #[test]
    fn unknown_events_vanish_and_non_events_pass_through() {
        let mut formatter = CodexFormatter::new(None);
        for line in [
            r#"{"type":"turn.started"}"#,
            r#"{"type":"something.new","x":1}"#,
            r#"{"type":"item.completed","item":{"id":"r","type":"reasoning","text":"hm"}}"#,
            r#"{"type":"item.completed","item":{"id":"u","type":"future_item"}}"#,
            r#"{"type":"item.started","item":{"id":"m","type":"agent_message","text":"x"}}"#,
            r#"{"type":"item.completed"}"#,
            "   ",
        ] {
            assert_eq!(formatter.format(Pipe::Stdout, line), Vec::new(), "{line}");
        }
        assert_eq!(
            formatter.format(Pipe::Stderr, "ERROR rmcp: auth"),
            vec![TranscriptLine::plain(LineKind::Raw, "ERROR rmcp: auth")]
        );
        assert_eq!(
            formatter.format(Pipe::Stdout, "plain text"),
            vec![TranscriptLine::plain(LineKind::Raw, "plain text")]
        );
    }

    #[test]
    fn the_item_fixture_shows_edits_tools_searches_and_errors() {
        let mut formatter = CodexFormatter::new(None);
        let out = run(&mut formatter, ITEMS);
        assert_eq!(
            kinds(&out),
            [
                "start", "edit", "tool", "ok", "search", "fail", "say", "done"
            ]
        );
        assert_eq!(out[2].text, "mcp:nullradix/memory_search");
        assert_eq!(
            out[2].detail.as_deref(),
            Some("mcp:nullradix/memory_search {\"query\":\"x\"}")
        );
        assert_eq!(out[2].reference, out[3].reference);
        assert_eq!(out[4].text, "searches the web \"codex exec\"");
        assert_eq!(out[5].text, "non fatal warning");
    }

    #[test]
    fn a_failed_mcp_call_is_a_fail_line() {
        let out = events(&[json!({ "type": "item.completed", "item": {
            "id": "t", "type": "mcp_tool_call", "server": "s", "tool": "x",
            "error": { "message": "denied" }, "status": "failed" } })]);
        assert_eq!(
            (kinds(&out), out[0].text.as_str()),
            (vec!["fail"], "denied")
        );
        let out = events(&[json!({ "type": "item.completed", "item": {
            "id": "t", "type": "mcp_tool_call", "server": "s", "tool": "x", "status": "failed" } })]);
        assert_eq!(out[0].text, "failed");
    }

    #[test]
    fn todo_lists_show_progress_and_the_current_item() {
        let out = events(&[json!({ "type": "item.updated", "item": {
            "id": "t", "type": "todo_list", "items": [
                { "text": "a", "completed": true },
                { "text": "b", "completed": false },
                { "text": "c", "completed": false },
            ] } })]);
        assert_eq!(out[0].text, "todo list: 1/3 done - now: b");
        assert_eq!(out[0].detail.as_deref(), Some("[x] a\n[ ] b\n[ ] c"));
    }

    #[test]
    fn failed_turns_and_errors_are_error_lines() {
        let mut formatter = CodexFormatter::new(None);
        let out = run(&mut formatter, TURN_FAILED);
        assert_eq!(kinds(&out), ["start", "abort"]);
        assert!(
            out[1]
                .text
                .starts_with("ended: You've hit your usage limit")
        );
        let out = run(&mut formatter, ERROR);
        assert_eq!(kinds(&out), ["start", "fail"]);
        assert_eq!(out[1].text, "error: stream disconnected before completion");
        let out = events(&[json!({ "type": "turn.failed" })]);
        assert_eq!(out[0].text, "ended");
    }

    #[test]
    fn one_boxed_formatter_type_serves_both_agents() {
        let mut formatters: Vec<Box<dyn RunLogFormatter>> = vec![
            Box::new(TranscriptFormatter::new(None)),
            Box::new(CodexFormatter::new(None)),
        ];
        let claude = json!({ "type": "result", "subtype": "success" }).to_string();
        let codex = json!({ "type": "turn.completed" }).to_string();
        assert_eq!(formatters[0].format(Pipe::Stdout, &claude)[0].text, "done");
        assert_eq!(formatters[1].format(Pipe::Stdout, &codex)[0].text, "done");
        assert_eq!(formatters[1].format(Pipe::Stdout, &claude), Vec::new());
    }
}
