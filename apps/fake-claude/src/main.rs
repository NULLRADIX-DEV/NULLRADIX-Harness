//! A test stand-in for Claude Code and for `codex exec` or `codex login`; never shipped.

use std::env;
use std::io::{self, Read, Write};
use std::process::{Command, ExitCode, Stdio};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

/// A one-pixel PNG, base64 encoded.
const PIXEL_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args == ["--version"] {
        return version();
    }
    if args.starts_with(&[String::from("auth"), String::from("login")]) {
        return auth_login(&args);
    }
    if is_codex_login(&args) {
        return codex_login(&args);
    }
    let mut prompt = String::new();
    let _ = io::stdin().read_to_string(&mut prompt);
    if is_codex_exec(&args) {
        return codex_exec(&prompt);
    }
    if is_merge_session(&prompt) {
        return merge_session(&prompt);
    }
    let mode = marker(&prompt)
        .or_else(|| env::var("FAKE_CLAUDE_MODE").ok())
        .unwrap_or_else(|| String::from("ok"));
    match mode.as_str() {
        "usage" => {
            usage_run(&ticket());
            ExitCode::SUCCESS
        }
        "usage-limit" => usage_limit(),
        "max-turns" => max_turns(),
        "denied" => {
            denied();
            ExitCode::SUCCESS
        }
        "edit" => edit(),
        "review" => review(),
        "team" => team(&prompt),
        // a stream starting and never ending, for timeouts
        "hang" => {
            write(lines(&[init_event()]).as_bytes());
            sleep_forever()
        }
        // runs until stopped, for timeouts and cancels
        "sleep" => sleep_forever(),
        "fail" => {
            let _ = io::stderr().write_all(b"broken");
            ExitCode::from(3)
        }
        "stream" => {
            stream(&ticket());
            ExitCode::SUCCESS
        }
        "image" => {
            image();
            ExitCode::SUCCESS
        }
        "huge" => {
            huge();
            ExitCode::FAILURE
        }
        "split" => {
            split();
            ExitCode::SUCCESS
        }
        "escape" => escape(),
        "cwd" => {
            let cwd = env::current_dir().unwrap_or_default();
            write(format!("cwd={}\n", cwd.display()).as_bytes());
            ExitCode::SUCCESS
        }
        _ => {
            write(result(&reply(&mode, &prompt)).to_string().as_bytes());
            ExitCode::SUCCESS
        }
    }
}

/// `codex --version`: `FAKE_CODEX_VERSION` is a version, `fail` or `hang`; 0.162.1 without it.
fn version() -> ExitCode {
    match env::var("FAKE_CODEX_VERSION").as_deref() {
        Ok("fail") => {
            let _ = io::stderr().write_all(b"fake codex cannot tell its version\n");
            ExitCode::from(2)
        }
        Ok("hang") => sleep_forever(),
        Ok(version) if !version.is_empty() => {
            write(format!("codex-cli {version}\n").as_bytes());
            ExitCode::SUCCESS
        }
        _ => {
            write(b"codex-cli 0.162.1\n");
            ExitCode::SUCCESS
        }
    }
}

/// Codex is called as `codex [--no-daemon] exec --json ...`.
fn is_codex_exec(args: &[String]) -> bool {
    args.iter().any(|arg| arg == "exec") && args.iter().any(|arg| arg == "--json")
}

/// A Codex run as `codex exec --json` streams it; the events follow the real ones.
fn codex_exec(prompt: &str) -> ExitCode {
    let mode = marker(prompt)
        .or_else(|| env::var("FAKE_CODEX_MODE").ok())
        .unwrap_or_else(|| String::from("ok"));
    let started = [
        json!({ "type": "thread.started", "thread_id": "01a273a9-0000-7000-8000-000000000001" }),
        json!({ "type": "turn.started" }),
    ];
    let failed = |message: &str| {
        let mut events = started.to_vec();
        events.push(json!({ "type": "turn.failed", "error": { "message": message } }));
        write(lines(&events).as_bytes());
        ExitCode::FAILURE
    };
    match mode.as_str() {
        "sleep" => sleep_forever(),
        "fail" => failed("the fake codex was told to fail"),
        "usage-limit" => {
            failed("You've hit your usage limit. Upgrade to Pro or try again at 9:12 PM.")
        }
        "team" => codex_team(prompt, &started),
        _ => {
            let ticket = ticket();
            let mut events = started.to_vec();
            events.push(json!({
                "type": "item.completed",
                "item": {
                    "id": "item_0", "type": "command_execution",
                    "command": format!("nullradix ticket show {ticket}"),
                    "aggregated_output": "ok", "exit_code": 0, "status": "completed"
                }
            }));
            events.push(json!({
                "type": "item.completed",
                "item": { "id": "item_1", "type": "agent_message", "text": codex_reply(&mode, prompt) }
            }));
            events.push(json!({
                "type": "turn.completed",
                "usage": {
                    "input_tokens": 1000, "cached_input_tokens": 600,
                    "cache_write_input_tokens": 0, "output_tokens": 50,
                    "reasoning_output_tokens": 10
                }
            }));
            write(lines(&events).as_bytes());
            ExitCode::SUCCESS
        }
    }
}

/// The last message of a Codex run: a given reply, an echo of what came in, or `done`.
fn codex_reply(mode: &str, prompt: &str) -> String {
    match mode {
        "reply" => env::var("FAKE_CODEX_REPLY").unwrap_or_default(),
        "echo" => {
            let args: Vec<String> = env::args().skip(1).collect();
            format!(
                "ticket={} args={} prompt={prompt}",
                ticket(),
                args.join(" ")
            )
        }
        _ => String::from("done"),
    }
}

/// The instruction of a merge session names the branch of the target to merge.
fn is_merge_session(prompt: &str) -> bool {
    prompt.contains(" cannot be merged into ") && prompt.contains("git merge ")
}

/// Merges the target and resolves every conflict; `FAKE_CLAUDE_MERGE=fail` gives up.
fn merge_session(prompt: &str) -> ExitCode {
    use std::process::Command;
    if env::var("FAKE_CLAUDE_MERGE").is_ok_and(|mode| mode == "fail") {
        let _ = io::stderr().write_all(b"cannot resolve the conflict");
        return ExitCode::from(3);
    }
    let Some(target) = prompt
        .split("git merge ")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
    else {
        return ExitCode::FAILURE;
    };
    let git = |args: &[&str]| {
        Command::new("git")
            .args(["-c", "user.name=fake", "-c", "user.email=fake@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
    };
    // the merge stops on the conflicts; they are written over below
    if git(&["merge", "--no-edit", target]).is_err() {
        return ExitCode::FAILURE;
    }
    let Ok(listed) = git(&["diff", "--name-only", "--diff-filter=U"]) else {
        return ExitCode::FAILURE;
    };
    for file in String::from_utf8_lossy(&listed.stdout).lines() {
        if std::fs::write(file.trim(), "resolved\n").is_err() {
            return ExitCode::FAILURE;
        }
    }
    let committed = git(&["add", "-A"]).is_ok_and(|output| output.status.success())
        && git(&["commit", "-q", "--no-edit"]).is_ok_and(|output| output.status.success());
    if !committed {
        return ExitCode::FAILURE;
    }
    let mut events = working_events(&ticket());
    events.push(usage_result("success", false, &json!([])));
    write(lines(&events).as_bytes());
    ExitCode::SUCCESS
}

/// `[fake-claude:mode]` in the prompt picks the behaviour of one run over the environment.
fn marker(prompt: &str) -> Option<String> {
    let (_, rest) = prompt.split_once("[fake-claude:")?;
    let (mode, _) = rest.split_once(']')?;
    (!mode.is_empty()).then(|| mode.to_owned())
}

fn init_event() -> Value {
    json!({ "type": "system", "subtype": "init", "model": "fake-opus", "session_id": "fake-session-1" })
}

/// The result event of a run with cost; tokens and costs are fixed so tests can name them.
fn usage_result(subtype: &str, is_error: bool, denials: &Value) -> Value {
    json!({
        "type": "result", "subtype": subtype, "is_error": is_error, "num_turns": 7,
        "duration_ms": 61000, "total_cost_usd": 0.4321, "session_id": "fake-session-1",
        "result": "done",
        "usage": {
            "input_tokens": 1200, "output_tokens": 340,
            "cache_read_input_tokens": 9000, "cache_creation_input_tokens": 150
        },
        "modelUsage": {
            "fake-haiku": { "inputTokens": 10, "outputTokens": 2, "costUSD": 0.01 },
            "fake-opus": {
                "inputTokens": 1190, "outputTokens": 338, "cacheReadInputTokens": 9000,
                "cacheCreationInputTokens": 150, "costUSD": 0.4221
            }
        },
        "permission_denials": denials
    })
}

fn working_events(ticket: &str) -> Vec<Value> {
    vec![
        init_event(),
        json!({
            "type": "assistant", "session_id": "fake-session-1",
            "message": { "content": [
                { "type": "text", "text": format!("Working on {ticket}.") },
                {
                    "type": "tool_use", "id": "toolu_1", "name": "Bash",
                    "input": { "command": format!("nullradix ticket show {ticket}") },
                },
            ] }
        }),
        json!({
            "type": "user", "session_id": "fake-session-1",
            "message": { "content": [{ "type": "tool_result", "tool_use_id": "toolu_1", "content": "ok" }] }
        }),
    ]
}

/// A clean run: a short stream and a result with cost, tokens and models.
fn usage_run(ticket: &str) {
    let mut events = working_events(ticket);
    events.push(usage_result("success", false, &json!([])));
    write(lines(&events).as_bytes());
}

/// Claude Code stops at the usage limit: an error result saying so and exit 1.
fn usage_limit() -> ExitCode {
    let mut events = vec![init_event()];
    events.push(json!({
        "type": "result", "subtype": "success", "is_error": true, "num_turns": 1,
        "result": "Claude AI usage limit reached|1760000000", "session_id": "fake-session-1"
    }));
    write(lines(&events).as_bytes());
    ExitCode::FAILURE
}

fn max_turns() -> ExitCode {
    let mut events = working_events(&ticket());
    events.push(usage_result("error_max_turns", true, &json!([])));
    write(lines(&events).as_bytes());
    ExitCode::FAILURE
}

/// A clean run with two tool calls refused by Claude Code.
fn denied() {
    let denials = json!([
        { "tool_name": "Bash", "tool_input": { "command": "git push origin main" } },
        { "tool_name": "Bash", "tool_input": { "command": "git push origin main" } },
        { "tool_name": "Write", "tool_input": { "file_path": "/etc/hosts" } },
    ]);
    let mut events = working_events(&ticket());
    events.push(usage_result("success", false, &denials));
    write(lines(&events).as_bytes());
}

/// Changes a file in the working folder like Claude resolving a conflict, then ends cleanly.
fn edit() -> ExitCode {
    let file = std::path::Path::new("edited.txt");
    if std::fs::write(file, format!("edited for {}\n", ticket())).is_err() {
        return ExitCode::FAILURE;
    }
    let mut events = working_events(&ticket());
    events.push(usage_result("success", false, &json!([])));
    write(lines(&events).as_bytes());
    ExitCode::SUCCESS
}

/// Commits a change of every kind on the branch of its working folder and runs two checks.
fn review() -> ExitCode {
    use std::fs;
    use std::process::Command;
    let changes = [
        fs::write(
            "src/price.ts",
            "export const price = (net: number) => net * 0.9;
",
        ),
        fs::write(
            "src/discount.ts",
            "export const DISCOUNT = 0.1;
",
        ),
        fs::write("logo.bin", [0_u8, 1, 2, 0, 255]),
        fs::remove_file("src/old.ts"),
        fs::rename("docs/note.md", "docs/hint.md"),
    ];
    if changes.iter().any(Result::is_err) {
        return ExitCode::FAILURE;
    }
    let git = |args: &[&str]| {
        Command::new("git")
            .args(["-c", "user.name=fake", "-c", "user.email=fake@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .is_ok_and(|output| output.status.success())
    };
    if !git(&["add", "-A"]) || !git(&["commit", "-q", "-m", "Work on the ticket"]) {
        return ExitCode::FAILURE;
    }
    let check = |id: &str, command: &str, failed: bool, output: &str| {
        [
            json!({
                "type": "assistant", "session_id": "fake-session-1",
                "message": { "content": [
                    { "type": "tool_use", "id": id, "name": "Bash", "input": { "command": command } },
                ] }
            }),
            json!({
                "type": "user", "session_id": "fake-session-1",
                "message": { "content": [
                    { "type": "tool_result", "tool_use_id": id, "content": output, "is_error": failed },
                ] }
            }),
        ]
    };
    let mut events = vec![init_event()];
    events.extend(check(
        "toolu_1",
        "npx vitest run",
        false,
        "Tests 7 passed (7)",
    ));
    events.extend(check(
        "toolu_2",
        "npm run lint",
        true,
        "1 problem (1 error, 0 warnings)",
    ));
    events.push(usage_result("success", false, &json!([])));
    write(lines(&events).as_bytes());
    ExitCode::SUCCESS
}

/// Mode `team`: answers with the team tool call of the role in `NULLRADIX_TEAM_ROLE`.
fn team(prompt: &str) -> ExitCode {
    let Ok(role) = env::var("NULLRADIX_TEAM_ROLE") else {
        let _ = io::stderr().write_all(b"NULLRADIX_TEAM_ROLE is not set");
        return ExitCode::from(2);
    };
    let part = env::var("NULLRADIX_TEAM_PART").unwrap_or_default();
    let Some((tool, input)) = team_answer(&role, &part, prompt) else {
        let _ = io::stderr().write_all(b"NULLRADIX_TEAM_ROLE names no role");
        return ExitCode::from(2);
    };
    let name = format!("mcp__plugin_nullradix_memory__{tool}");
    if let Err(problem) = team_effect(tool, &input, &part) {
        let _ = io::stderr().write_all(problem.as_bytes());
        return ExitCode::from(3);
    }
    let mut events = working_events(&ticket());
    events.push(json!({
        "type": "assistant", "session_id": "fake-session-1",
        "message": { "content": [
            { "type": "tool_use", "id": "toolu_team", "name": name, "input": input },
        ] }
    }));
    events.push(json!({
        "type": "user", "session_id": "fake-session-1",
        "message": { "content": [{ "type": "tool_result", "tool_use_id": "toolu_team", "content": "ok" }] }
    }));
    let mut last = usage_result("success", false, &json!([]));
    last["result"] = json!(input.to_string());
    events.push(last);
    write(lines(&events).as_bytes());
    ExitCode::SUCCESS
}

/// What the tool call does at the daemon; a run without a daemon run has nobody to tell.
fn team_effect(tool: &str, input: &Value, part: &str) -> Result<(), String> {
    if env::var_os("NULLRADIX_RUN").is_none() {
        return Ok(());
    }
    match tool {
        "team_split" => answer_split(input),
        "team_review" => answer_review(input),
        "team_report" => build_part(part).and_then(|()| answer_report(input)),
        _ => Ok(()),
    }
}

/// Codex in mode `team`: calls the tool of its role on the `nullradix` MCP server it was given.
fn codex_team(prompt: &str, started: &[Value]) -> ExitCode {
    let Ok(role) = env::var("NULLRADIX_TEAM_ROLE") else {
        let _ = io::stderr().write_all(b"NULLRADIX_TEAM_ROLE is not set");
        return ExitCode::from(2);
    };
    let part = env::var("NULLRADIX_TEAM_PART").unwrap_or_default();
    let Some((tool, input)) = team_answer(&role, &part, prompt) else {
        let _ = io::stderr().write_all(b"NULLRADIX_TEAM_ROLE names no role");
        return ExitCode::from(2);
    };
    let answer = if env::var_os("NULLRADIX_RUN").is_some() {
        let built = if tool == "team_report" {
            build_part(&part)
        } else {
            Ok(())
        };
        built.and_then(|()| mcp_call(tool, &input))
    } else {
        Ok(String::from("ok"))
    };
    let answer = match answer {
        Ok(answer) => answer,
        Err(problem) => {
            let _ = io::stderr().write_all(problem.as_bytes());
            return ExitCode::from(3);
        }
    };
    let call = json!({
        "id": "item_0", "type": "mcp_tool_call", "server": "nullradix", "tool": tool,
        "arguments": input
    });
    let mut events = started.to_vec();
    let mut begun = call.clone();
    begun["status"] = json!("in_progress");
    events.push(json!({ "type": "item.started", "item": begun }));
    let mut ended = call;
    ended["status"] = json!("completed");
    ended["result"] = json!({
        "content": [{ "type": "text", "text": answer }], "structured_content": null
    });
    ended["error"] = Value::Null;
    events.push(json!({ "type": "item.completed", "item": ended }));
    events.push(json!({
        "type": "item.completed",
        "item": { "id": "item_1", "type": "agent_message", "text": "done" }
    }));
    events.push(json!({
        "type": "turn.completed",
        "usage": {
            "input_tokens": 1000, "cached_input_tokens": 600,
            "cache_write_input_tokens": 0, "output_tokens": 50,
            "reasoning_output_tokens": 10
        }
    }));
    write(lines(&events).as_bytes());
    ExitCode::SUCCESS
}

/// The quoted values of `-c mcp_servers.nullradix.*` as Codex starts the server from them.
struct McpServer {
    command: String,
    args: Vec<String>,
    env: Vec<(String, String)>,
}

/// The text between the single quotes of every `'...'` in `text`.
fn quoted(text: &str) -> Vec<String> {
    text.split('\'')
        .enumerate()
        .filter(|(at, _)| at % 2 == 1)
        .map(|(_, part)| part.to_owned())
        .collect()
}

/// The server of the Codex arguments; none when the call was not given one.
fn mcp_server() -> Option<McpServer> {
    let args: Vec<String> = env::args().skip(1).collect();
    let value = |key: &str| {
        let prefix = format!("mcp_servers.nullradix.{key}=");
        args.iter()
            .find_map(|arg| arg.strip_prefix(&prefix).map(str::to_owned))
    };
    let command = quoted(&value("command")?).into_iter().next()?;
    let words = quoted(&value("args")?);
    let pairs = quoted(&value("env").unwrap_or_default());
    // the env is `{KEY='value', ...}`: names sit between the quotes
    let names: Vec<String> = value("env")
        .unwrap_or_default()
        .split('\'')
        .step_by(2)
        .filter_map(|part| {
            let name = part.trim_matches(|c: char| c == '{' || c == ',' || c == ' ');
            name.strip_suffix('=').map(str::to_owned)
        })
        .collect();
    Some(McpServer {
        command,
        args: words,
        env: names.into_iter().zip(pairs).collect(),
    })
}

/// The variables a started MCP server keeps from the environment of Codex.
const BRIDGE_BASE_ENV: [&str; 9] = [
    "PATH",
    "PATHEXT",
    "SystemRoot",
    "TEMP",
    "TMP",
    "HOME",
    "USERPROFILE",
    "LOCALAPPDATA",
    "APPDATA",
];

/// Coverage builds write their profile into the working folder without it, dirtying the tree.
const COVERAGE_ENV: &str = "LLVM_PROFILE_FILE";

/// The variables of `found` the bridge starts with, before the configured ones.
fn bridge_base_env(
    found: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Vec<(&'static str, std::ffi::OsString)> {
    BRIDGE_BASE_ENV
        .iter()
        .chain([&COVERAGE_ENV])
        .filter_map(|name| found(name).map(|value| (*name, value)))
        .collect()
}

/// Starts the bridge as Codex does and calls one tool over stdio; the answer is its text.
fn mcp_call(tool: &str, input: &Value) -> Result<String, String> {
    let server = mcp_server().ok_or_else(|| String::from("no mcp_servers.nullradix in -c"))?;
    // like Codex: a small base env plus the configured one, so the -c env alone must suffice
    let mut child = Command::new(&server.command)
        .args(&server.args)
        .env_clear()
        .envs(bridge_base_env(|name| env::var_os(name)))
        .envs(server.env.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|error| format!("cannot run {}: {error}", server.command))?;
    let mut stdin = child.stdin.take().ok_or("no stdin")?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let messages = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": { "name": "codex", "version": "0.162.1" } } }),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": { "name": tool, "arguments": input } }),
    ];
    for message in &messages {
        writeln!(stdin, "{message}").map_err(|error| error.to_string())?;
    }
    stdin.flush().map_err(|error| error.to_string())?;
    let mut answer = Err(String::from("the bridge gave no answer"));
    for line in io::BufRead::lines(io::BufReader::new(stdout)) {
        let line = line.map_err(|error| error.to_string())?;
        let Ok(reply) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if reply["id"] != 2 {
            continue;
        }
        let text = reply["result"]["content"][0]["text"]
            .as_str()
            .or_else(|| reply["error"]["message"].as_str())
            .unwrap_or_default()
            .to_owned();
        let failed = reply.get("error").is_some() || reply["result"]["isError"] == true;
        answer = if failed { Err(text) } else { Ok(text) };
        break;
    }
    // the bridge ends on the closed input; no kill races its exit
    drop(stdin);
    let _ = child.wait();
    answer
}

/// The nullradix program the fake calls, as a model would from its shell.
fn nullradix_program() -> Result<std::path::PathBuf, String> {
    env::var_os("FAKE_CLAUDE_NULLRADIX")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            let dir = env::current_exe().ok()?.parent()?.to_path_buf();
            Some(dir.join(format!("nullradix{}", env::consts::EXE_SUFFIX)))
        })
        .ok_or_else(|| String::from("no nullradix program found"))
}

/// Commits a small change of the part on the branch of the working folder.
fn build_part(part: &str) -> Result<(), String> {
    let file = format!("team-part-{part}.txt");
    std::fs::write(
        &file,
        format!("Part {part} was built by the fake builder.\n"),
    )
    .map_err(|error| format!("cannot write {file}: {error}"))?;
    let git = |args: &[&str]| {
        Command::new("git")
            .args(["-c", "user.name=fake", "-c", "user.email=fake@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .map_err(|error| error.to_string())
            .and_then(|output| {
                if output.status.success() {
                    Ok(())
                } else {
                    Err(String::from_utf8_lossy(&output.stderr).into_owned())
                }
            })
    };
    let mut files = vec![file];
    // every part writes the same file, so the second merge of the team conflicts
    if env::var_os("FAKE_CLAUDE_TEAM_CONFLICT").is_some() {
        std::fs::write("team-shared.txt", format!("Part {part} wrote this line.\n"))
            .map_err(|error| format!("cannot write team-shared.txt: {error}"))?;
        files.push(String::from("team-shared.txt"));
    }
    for file in &files {
        git(&["add", file])?;
    }
    git(&["commit", "-q", "-m", &format!("Build part {part}")])
}

/// Sends the report to the daemon with `nullradix team report`, as a model would.
fn answer_report(input: &Value) -> Result<(), String> {
    let program = nullradix_program()?;
    let status = input["status"].as_str().unwrap_or("done");
    let summary = input["summary"].as_str().unwrap_or("Built the part.");
    let output = Command::new(&program)
        .args(["team", "report", status, "--summary", summary])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| format!("cannot run {}: {error}", program.display()))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).into_owned())
    }
}

/// Sends the review to the daemon with `nullradix team review`, as a model would.
fn answer_review(input: &Value) -> Result<(), String> {
    let program = nullradix_program()?;
    let verdict = input["verdict"].as_str().unwrap_or("pass");
    let findings = input["findings"].as_array().filter(|list| !list.is_empty());
    let mut command = Command::new(&program);
    command.args(["team", "review", verdict]);
    if findings.is_some() {
        command.args(["--findings", "-"]);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("cannot run {}: {error}", program.display()))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(input["findings"].to_string().as_bytes())
            .map_err(|error| error.to_string())?;
    }
    let output = child
        .wait_with_output()
        .map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).into_owned())
    }
}

/// Sends the split to the daemon with `nullradix team split`, as a model would.
fn answer_split(input: &Value) -> Result<(), String> {
    let program = nullradix_program()?;
    let mut child = Command::new(&program)
        .args(["team", "split", "--from", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("cannot run {}: {error}", program.display()))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(input.to_string().as_bytes())
            .map_err(|error| error.to_string())?;
    }
    let output = child
        .wait_with_output()
        .map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).into_owned())
    }
}

/// The tool a role calls and its input; none for a name that is no role.
fn team_answer(role: &str, part: &str, prompt: &str) -> Option<(&'static str, Value)> {
    match role {
        // one part over the whole tree, or two apart ones with `FAKE_CLAUDE_TEAM_PARTS=2`
        "orchestrator" => Some(("team_split", split_input())),
        // done, naming the part the builder was given
        "builder" => Some((
            "team_report",
            json!({ "status": "done", "summary": format!("Built part {part}.") }),
        )),
        // a pass, or changes with one finding when `FAKE_CLAUDE_TEAM_VERDICT=changes`
        "reviewer" => Some(("team_review", review_input(prompt))),
        _ => None,
    }
}

/// The review a reviewer gives.
fn review_input(prompt: &str) -> Value {
    let verdict = env::var("FAKE_CLAUDE_TEAM_VERDICT").unwrap_or_default();
    // `changes-first`: only the reviewer of correctness asks, in round 1, so no two seats race
    let first = verdict == "changes-first"
        && prompt.contains("Correctness.")
        && prompt_round(prompt) == Some(1);
    if verdict == "changes" || first {
        return json!({ "verdict": "changes", "findings": [
            { "severity": "must", "path": finding_path(), "line": 1,
              "text": "The part needs another look." },
        ] });
    }
    json!({ "verdict": "pass", "findings": [] })
}

/// A file of the first part with two parts, else a file no part owns.
fn finding_path() -> &'static str {
    if env::var("FAKE_CLAUDE_TEAM_PARTS").is_ok_and(|parts| parts == "2") {
        "src/a/lib.txt"
    } else {
        "team-part-1.txt"
    }
}

/// The round named in the prompt of a reviewer: "round 2 of 3".
fn prompt_round(prompt: &str) -> Option<u32> {
    prompt.split("round ").skip(1).find_map(|rest| {
        let (number, after) = rest.split_once(' ')?;
        after.starts_with("of ").then(|| number.parse().ok())?
    })
}

/// The split the orchestrator gives: the whole tree, or two parts that do not overlap.
fn split_input() -> Value {
    if env::var("FAKE_CLAUDE_TEAM_PARTS").is_ok_and(|parts| parts == "2") {
        return json!({ "parts": [
            { "title": "The first half", "brief": "Build the first half.", "touches": ["src/a/"] },
            { "title": "The second half", "brief": "Build the second half.",
              "touches": ["src/b/"] },
        ] });
    }
    json!({ "parts": [{
        "title": "The whole ticket", "brief": "Build the ticket as one part.",
        "touches": ["src/"]
    }] })
}

fn ticket() -> String {
    env::var("NULLRADIX_TICKET").unwrap_or_else(|_| String::from("undefined"))
}

fn write(bytes: &[u8]) {
    let mut stdout = io::stdout();
    let _ = stdout.write_all(bytes);
    let _ = stdout.flush();
}

fn sleep_forever() -> ExitCode {
    loop {
        thread::sleep(Duration::from_secs(1));
    }
}

/// One JSON event per line, as Claude Code streams them.
fn lines(events: &[Value]) -> String {
    let mut text = String::new();
    for event in events {
        text.push_str(&event.to_string());
        text.push('\n');
    }
    text
}

fn result(text: &str) -> Value {
    json!({ "type": "result", "subtype": "success", "is_error": false, "result": text })
}

/// The answer text: a given reply, the usage limit message, or an echo of what came in.
fn reply(mode: &str, prompt: &str) -> String {
    match mode {
        // a file lets a test change the reply between two runs
        "reply" => match env::var("FAKE_CLAUDE_REPLY_FILE") {
            Ok(path) => std::fs::read_to_string(path).unwrap_or_default(),
            Err(_) => env::var("FAKE_CLAUDE_REPLY").unwrap_or_default(),
        },
        "limit" => String::from("Claude usage limit reached"),
        _ => {
            let key = env::var("ANTHROPIC_API_KEY").unwrap_or_else(|_| String::from("-"));
            let args: Vec<String> = env::args().skip(1).collect();
            format!(
                "ticket={} key={key} args={} prompt={prompt}",
                ticket(),
                args.join(" ")
            )
        }
    }
}

/// Like `--output-format stream-json`, cut mid-line so readers must join the halves.
fn stream(ticket: &str) {
    let events = [
        json!({ "type": "system", "subtype": "init", "model": "fake-opus" }),
        json!({
            "type": "assistant",
            "message": { "content": [
                { "type": "text", "text": "Reading the ticket." },
                {
                    "type": "tool_use",
                    "name": "Bash",
                    "input": { "command": format!("nullradix ticket show {ticket}") },
                },
            ] }
        }),
        json!({
            "type": "user",
            "message": { "content": [{ "type": "tool_result", "is_error": true, "content": "denied" }] }
        }),
        json!({
            "type": "result", "subtype": "success", "is_error": false, "num_turns": 3,
            "duration_ms": 60000, "result": "done",
            "permission_denials": [{ "tool_name": "Bash", "tool_input": { "command": "git push" } }]
        }),
    ];
    let text = lines(&events);
    let half = text
        .char_indices()
        .nth(text.chars().count() / 2)
        .map_or(0, |(index, _)| index);
    write(&text.as_bytes()[..half]);
    thread::sleep(Duration::from_millis(100));
    write(&text.as_bytes()[half..]);
}

/// A stream with a session id and a screenshot inside a tool result.
fn image() {
    let events = [
        json!({ "type": "system", "subtype": "init", "model": "fake-opus", "session_id": "session-1" }),
        json!({
            "type": "assistant", "session_id": "session-1",
            "message": { "content": [
                { "type": "tool_use", "id": "toolu_image", "name": "mcp__browser__screenshot", "input": {} },
            ] }
        }),
        json!({
            "type": "user", "session_id": "session-1",
            "message": { "content": [{
                "type": "tool_result", "tool_use_id": "toolu_image",
                "content": [
                    { "type": "text", "text": "Screenshot taken" },
                    { "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": PIXEL_PNG } },
                ]
            }] }
        }),
        json!({
            "type": "result", "subtype": "success", "is_error": false, "num_turns": 2,
            "duration_ms": 1000, "result": "done", "session_id": "session-1"
        }),
    ];
    let text = lines(&events);
    write(text.as_bytes());
}

/// An overlong first line before the result; readers must keep only whole lines.
fn huge() {
    let line = format!(
        "{{\"type\":\"user\",\"x\":\"{}rate_limit{}\"}}\n",
        "a".repeat(150_000),
        "b".repeat(100_000)
    );
    write(line.as_bytes());
    write(b"{\"type\":\"result\",\"subtype\":\"error_max_turns\",\"is_error\":true,\"result\":\"\"}\n");
}

/// One character in two writes; readers must join the bytes.
fn split() {
    let bytes = "\u{e4}".as_bytes();
    write(&bytes[..1]);
    thread::sleep(Duration::from_millis(200));
    write(&bytes[1..]);
}

/// Leaves the process group of its starter; only killing its own id stops it.
fn escape() -> ExitCode {
    #[cfg(unix)]
    {
        let _ = nix::unistd::setsid();
    }
    sleep_forever()
}

/// `claude auth login`: shows the login page, waits for a code and writes the account identity.
fn auth_login(args: &[String]) -> ExitCode {
    write(b"Opening browser to sign in...\n");
    write(b"If the browser did not open, visit: https://claude.ai/oauth/authorize?client=fake-claude\n");
    write(b"Paste code here if prompted > ");
    let mut code = String::new();
    let _ = io::stdin().read_line(&mut code);
    if code.trim() != "fake-code" {
        let _ = io::stderr().write_all(b"error: the code was not accepted\n");
        return ExitCode::FAILURE;
    }
    let email = args
        .iter()
        .position(|arg| arg == "--email")
        .and_then(|at| args.get(at + 1))
        .map_or("fake@example.com", String::as_str);
    let Some(dir) = env::var_os("CLAUDE_CONFIG_DIR") else {
        let _ = io::stderr().write_all(b"error: no CLAUDE_CONFIG_DIR\n");
        return ExitCode::FAILURE;
    };
    let identity = json!({ "oauthAccount": { "emailAddress": email } });
    let file = std::path::Path::new(&dir).join(".claude.json");
    if std::fs::write(&file, identity.to_string()).is_err() {
        let _ = io::stderr().write_all(b"error: cannot write the identity\n");
        return ExitCode::FAILURE;
    }
    write(b"\nLogin successful.\n");
    ExitCode::SUCCESS
}

/// An id token whose claims name `fake-codex@example.com` and the plan `plus`.
const CODEX_ID_TOKEN: &str = "eyJhbGciOiJub25lIn0.eyJlbWFpbCI6ImZha2UtY29kZXhAZXhhbXBsZS5jb20iLCJodHRwczovL2FwaS5vcGVuYWkuY29tL2F1dGgiOnsiY2hhdGdwdF9wbGFuX3R5cGUiOiJwbHVzIn19.sig";

/// `codex login` is the first word once the `-c key=value` pairs are skipped.
fn is_codex_login(args: &[String]) -> bool {
    let mut rest = args;
    while let [flag, _, tail @ ..] = rest {
        if flag != "-c" {
            break;
        }
        rest = tail;
    }
    rest.first().is_some_and(|word| word == "login")
}

/// `codex login`: shows the login page, or a page and a code with `--device-auth`, then logs in.
fn codex_login(args: &[String]) -> ExitCode {
    if args.iter().any(|arg| arg == "--device-auth") {
        write(b"Follow these steps to sign in with ChatGPT:\n");
        write(b"1. Open this link in your browser\n   https://auth.openai.com/codex/device\n");
        write(b"2. Enter this one-time code\n   FAKE-1234\n");
    } else {
        write(b"If your browser did not open, navigate to this URL:\n\n");
        write(b"https://auth.openai.com/oauth/authorize?client=fake-codex\n");
    }
    let Some(home) = env::var_os("CODEX_HOME") else {
        let _ = io::stderr().write_all(b"error: no CODEX_HOME\n");
        return ExitCode::FAILURE;
    };
    let home = std::path::Path::new(&home);
    let auth = json!({
        "OPENAI_API_KEY": null,
        "tokens": { "id_token": CODEX_ID_TOKEN, "access_token": "fake-access" },
    });
    let written = std::fs::create_dir_all(home)
        .and_then(|()| std::fs::write(home.join("auth.json"), auth.to_string()));
    if written.is_err() {
        let _ = io::stderr().write_all(b"error: cannot write auth.json\n");
        return ExitCode::FAILURE;
    }
    write(b"\nSuccessfully logged in\n");
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bridge_keeps_the_coverage_profile_so_it_writes_none_into_the_ticket_folder() {
        let kept = bridge_base_env(|name| Some(name.into()));
        let names: Vec<&str> = kept.iter().map(|(name, _)| *name).collect();
        assert!(names.contains(&"LLVM_PROFILE_FILE"), "{names:?}");
        assert!(names.contains(&"PATH"), "{names:?}");
        let none: Vec<(&str, std::ffi::OsString)> = Vec::new();
        assert_eq!(bridge_base_env(|_| None), none);
    }
}
