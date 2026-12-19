#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

use std::io::Write;
use std::process::{Command, Output, Stdio};

fn fake(mode: &str, prompt: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_nullradix-fake-claude"))
        .args(["-p", "--output-format", "json"])
        .env("FAKE_CLAUDE_MODE", mode)
        .env("NULLRADIX_TICKET", "ARC-0007")
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("FAKE_CLAUDE_REPLY_FILE")
        .env("FAKE_CLAUDE_REPLY", "as told")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(prompt.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn json_lines(output: &Output) -> Vec<serde_json::Value> {
    String::from_utf8(output.stdout.clone())
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn ok_echoes_ticket_arguments_and_prompt() {
    let output = fake("ok", "fix it");
    assert!(output.status.success());
    let result = &json_lines(&output)[0];
    assert_eq!(result["type"], "result");
    assert_eq!(
        result["result"],
        "ticket=ARC-0007 key=- args=-p --output-format json prompt=fix it"
    );
}

#[test]
fn reply_and_limit_answer_as_configured() {
    assert_eq!(json_lines(&fake("reply", ""))[0]["result"], "as told");
    assert_eq!(
        json_lines(&fake("limit", ""))[0]["result"],
        "Claude usage limit reached"
    );
}

#[test]
fn fail_exits_with_3_and_complains() {
    let output = fake("fail", "");
    assert_eq!(output.status.code(), Some(3));
    assert_eq!(output.stderr, b"broken");
}

#[test]
fn stream_and_image_write_one_event_per_line() {
    let stream = json_lines(&fake("stream", ""));
    let kinds: Vec<&str> = stream
        .iter()
        .map(|event| event["type"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, vec!["system", "assistant", "user", "result"]);
    assert!(stream[1].to_string().contains("ARC-0007"));

    let image = json_lines(&fake("image", ""));
    assert_eq!(image.len(), 4);
    assert_eq!(image[3]["session_id"], "session-1");
}

#[test]
fn huge_and_split_test_readers() {
    let huge = fake("huge", "");
    assert_eq!(huge.status.code(), Some(1));
    let lines: Vec<&[u8]> = huge.stdout.split(|byte| *byte == b'\n').collect();
    assert!(lines[0].len() > 250_000);

    let split = fake("split", "");
    assert_eq!(String::from_utf8(split.stdout).unwrap(), "\u{e4}");
}

#[test]
fn cwd_reports_the_working_directory() {
    let output = fake("cwd", "");
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.starts_with("cwd="), "{text}");
}

#[test]
fn usage_streams_events_and_a_result_with_cost_and_tokens() {
    let output = fake("usage", "go");
    assert!(output.status.success());
    let events = json_lines(&output);
    assert_eq!(events[0]["session_id"], "fake-session-1");
    let result = events.last().unwrap();
    assert_eq!(result["type"], "result");
    assert_eq!(result["total_cost_usd"], 0.4321);
    assert_eq!(result["usage"]["output_tokens"], 340);
}

#[test]
fn a_marker_in_the_prompt_beats_the_environment() {
    let output = fake("ok", "do it [fake-claude:usage-limit] now");
    assert_eq!(output.status.code(), Some(1));
    let result = json_lines(&output).pop().unwrap();
    assert_eq!(result["is_error"], true);
    assert!(
        result["result"]
            .as_str()
            .unwrap()
            .contains("usage limit reached")
    );
}

#[test]
fn max_turns_and_denials_end_with_their_subtype_and_list() {
    let output = fake("max-turns", "");
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        json_lines(&output).pop().unwrap()["subtype"],
        "error_max_turns"
    );
    let denied = json_lines(&fake("denied", "")).pop().unwrap();
    assert_eq!(denied["permission_denials"].as_array().unwrap().len(), 3);
}

#[test]
fn edit_changes_a_file_in_the_working_folder() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_nullradix-fake-claude"))
        .env("FAKE_CLAUDE_MODE", "edit")
        .env("NULLRADIX_TICKET", "ARC-0007")
        .current_dir(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdin.take());
    assert!(child.wait_with_output().unwrap().status.success());
    let text = std::fs::read_to_string(dir.path().join("edited.txt")).unwrap();
    assert_eq!(text, "edited for ARC-0007\n");
}

fn fake_codex(mode: &str, prompt: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_nullradix-fake-claude"))
        .args(["--no-daemon", "exec", "--json", "--", "-"])
        .env("FAKE_CODEX_MODE", mode)
        .env("FAKE_CODEX_REPLY", "as told")
        .env("NULLRADIX_TICKET", "ARC-0007")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(prompt.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn kinds(events: &[serde_json::Value]) -> Vec<&str> {
    events
        .iter()
        .map(|event| event["type"].as_str().unwrap())
        .collect()
}

#[test]
fn a_codex_call_streams_one_turn_with_tokens_and_a_last_message() {
    let output = fake_codex("ok", "go");
    assert!(output.status.success());
    let events = json_lines(&output);
    assert_eq!(
        kinds(&events),
        [
            "thread.started",
            "turn.started",
            "item.completed",
            "item.completed",
            "turn.completed"
        ]
    );
    assert_eq!(
        events[2]["item"]["command"],
        "nullradix ticket show ARC-0007"
    );
    assert_eq!(events[3]["item"]["text"], "done");
    assert_eq!(events[4]["usage"]["output_tokens"], 50);
}

#[test]
fn a_codex_call_replies_echoes_and_fails_as_told() {
    let events = json_lines(&fake_codex("reply", ""));
    assert_eq!(events[3]["item"]["text"], "as told");
    let events = json_lines(&fake_codex("echo", "the prompt"));
    let text = events[3]["item"]["text"].as_str().unwrap();
    assert!(text.contains("prompt=the prompt") && text.contains("ticket=ARC-0007"));
    let output = fake_codex("fail", "");
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        kinds(&json_lines(&output)),
        ["thread.started", "turn.started", "turn.failed"]
    );
    let limit = json_lines(&fake_codex("usage-limit", "")).pop().unwrap();
    assert!(
        limit["error"]["message"]
            .as_str()
            .unwrap()
            .contains("usage limit")
    );
    // the marker of the prompt beats the environment, as for Claude
    let marked = fake_codex("ok", "[fake-claude:fail]");
    assert_eq!(marked.status.code(), Some(1));
}

fn fake_version(version: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_nullradix-fake-claude"));
    command.arg("--version").env_remove("FAKE_CODEX_VERSION");
    if let Some(version) = version {
        command.env("FAKE_CODEX_VERSION", version);
    }
    command.output().unwrap()
}

#[test]
fn the_version_call_prints_a_version_an_old_one_or_fails() {
    let output = fake_version(None);
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap().trim(),
        "codex-cli 0.162.1"
    );
    let old = fake_version(Some("0.150.0"));
    assert_eq!(
        String::from_utf8(old.stdout).unwrap().trim(),
        "codex-cli 0.150.0"
    );
    let failed = fake_version(Some("fail"));
    assert_eq!(failed.status.code(), Some(2));
    assert_eq!(String::from_utf8(failed.stdout).unwrap(), "");
    assert!(
        String::from_utf8(failed.stderr)
            .unwrap()
            .contains("cannot tell")
    );
}

fn fake_team(role: Option<&str>, part: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_nullradix-fake-claude"));
    command
        .args(["-p", "--output-format", "stream-json"])
        .env("FAKE_CLAUDE_MODE", "team")
        .env("NULLRADIX_TICKET", "ARC-0007")
        .env_remove("NULLRADIX_TEAM_ROLE")
        .env_remove("NULLRADIX_TEAM_PART")
        .env_remove("NULLRADIX_RUN")
        .env_remove("FAKE_CLAUDE_TEAM_VERDICT")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(role) = role {
        command.env("NULLRADIX_TEAM_ROLE", role);
    }
    if let Some(part) = part {
        command.env("NULLRADIX_TEAM_PART", part);
    }
    command.output().unwrap()
}

/// The name and input of the team tool call a team run made.
fn team_call(output: &Output) -> (String, serde_json::Value) {
    assert!(output.status.success());
    let events = json_lines(output);
    let call = events
        .iter()
        .flat_map(|event| event["message"]["content"].as_array().into_iter().flatten())
        .find(|item| item["type"] == "tool_use" && item["id"] == "toolu_team")
        .unwrap();
    let result = events.last().unwrap();
    assert_eq!(result["type"], "result");
    // the result text is the input of the call
    let text: serde_json::Value = serde_json::from_str(result["result"].as_str().unwrap()).unwrap();
    assert_eq!(text, call["input"]);
    (
        call["name"].as_str().unwrap().to_owned(),
        call["input"].clone(),
    )
}

#[test]
fn team_mode_answers_by_the_role_in_the_environment() {
    let (tool, input) = team_call(&fake_team(Some("orchestrator"), None));
    assert_eq!(tool, "mcp__plugin_nullradix_memory__team_split");
    let parts = input["parts"].as_array().unwrap();
    assert_eq!(parts.len(), 1);
    assert_ne!(parts[0]["title"], "");
    assert_ne!(parts[0]["brief"], "");
    assert_eq!(parts[0]["touches"][0], "src/");

    let (tool, input) = team_call(&fake_team(Some("builder"), Some("2-r2")));
    assert_eq!(tool, "mcp__plugin_nullradix_memory__team_report");
    assert_eq!(input["status"], "done");
    assert_eq!(input["summary"], "Built part 2-r2.");

    let (tool, input) = team_call(&fake_team(Some("reviewer"), None));
    assert_eq!(tool, "mcp__plugin_nullradix_memory__team_review");
    assert_eq!(input["verdict"], "pass");
    assert_eq!(input["findings"].as_array().unwrap().len(), 0);
}

#[test]
fn a_reviewer_asks_for_changes_with_a_must_finding_on_request() {
    let output = Command::new(env!("CARGO_BIN_EXE_nullradix-fake-claude"))
        .args(["-p", "--output-format", "stream-json"])
        .env("FAKE_CLAUDE_MODE", "team")
        .env("FAKE_CLAUDE_TEAM_VERDICT", "changes")
        .env("NULLRADIX_TICKET", "ARC-0007")
        .env("NULLRADIX_TEAM_ROLE", "reviewer")
        .env_remove("NULLRADIX_TEAM_PART")
        .env_remove("NULLRADIX_RUN")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    let (tool, input) = team_call(&output);
    assert_eq!(tool, "mcp__plugin_nullradix_memory__team_review");
    assert_eq!(input["verdict"], "changes");
    assert_eq!(input["findings"][0]["severity"], "must");
}

#[test]
fn team_mode_without_a_known_role_fails() {
    for role in [None, Some("manager")] {
        let output = fake_team(role, None);
        assert_eq!(output.status.code(), Some(2), "{role:?}");
        assert!(output.stdout.is_empty(), "{role:?}");
        assert!(!output.stderr.is_empty(), "{role:?}");
    }
}

#[test]
fn team_mode_splits_into_two_parts_that_do_not_overlap_on_request() {
    let output = Command::new(env!("CARGO_BIN_EXE_nullradix-fake-claude"))
        .args(["-p", "--output-format", "stream-json"])
        .env("FAKE_CLAUDE_MODE", "team")
        .env("FAKE_CLAUDE_TEAM_PARTS", "2")
        .env("NULLRADIX_TICKET", "ARC-0007")
        .env("NULLRADIX_TEAM_ROLE", "orchestrator")
        .env_remove("NULLRADIX_TEAM_PART")
        .env_remove("NULLRADIX_RUN")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    let (tool, input) = team_call(&output);
    assert_eq!(tool, "mcp__plugin_nullradix_memory__team_split");
    let parts = input["parts"].as_array().unwrap();
    assert_eq!(parts.len(), 2);
    assert_ne!(parts[0]["touches"], parts[1]["touches"]);
    assert!(
        parts
            .iter()
            .all(|part| part["touches"].as_array().unwrap().len() == 1)
    );
}

#[test]
fn a_codex_team_call_answers_as_an_mcp_call_of_its_role() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_nullradix-fake-claude"))
        .args(["--no-daemon", "exec", "--json", "--", "-"])
        .env("FAKE_CODEX_MODE", "team")
        .env("NULLRADIX_TEAM_ROLE", "reviewer")
        .env("FAKE_CLAUDE_TEAM_VERDICT", "changes")
        .env_remove("NULLRADIX_RUN")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"review").unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let events = json_lines(&output);
    assert_eq!(events[2]["item"]["status"], "in_progress");
    let call = &events[3]["item"];
    assert_eq!(call["type"], "mcp_tool_call");
    assert_eq!(call["tool"], "team_review");
    assert_eq!(call["arguments"]["verdict"], "changes");
    assert_eq!(events[4]["item"]["text"], "done");
}
