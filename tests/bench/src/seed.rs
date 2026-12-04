use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::api::Api;

/// Changes the event stream must hold; a replay has a full page to read.
const MIN_CHANGES: i64 = 1_100;
const SIDE_TICKETS: usize = 10;
/// How long a short run may take to end.
const RUN_END: Duration = Duration::from_secs(30);

/// What the benchmarks need to know about the seeded daemon.
#[derive(Debug, Clone)]
pub struct Seeded {
    pub board: String,
    /// Keys of the tickets of the main board, oldest first.
    pub keys: Vec<String>,
    /// Newest change when the seeding ended.
    pub head: i64,
}

fn text(value: &Value, field: &str) -> Result<String> {
    value[field]
        .as_str()
        .map(str::to_owned)
        .with_context(|| format!("no `{field}` in {value}"))
}

fn board(api: &Api, project: &str, name: &str) -> Result<String> {
    let created = api.post(
        &format!("/api/v1/projects/{project}/boards"),
        &json!({ "name": name }),
    )?;
    text(&created, "id")
}

fn ticket(api: &Api, project: &str, board: &str, body: &Value) -> Result<String> {
    let created = api.post(
        &format!("/api/v1/projects/{project}/boards/{board}/tickets"),
        body,
    )?;
    text(&created, "key")
}

/// One project with a main board of `tickets` planned tickets and two small side boards.
pub fn seed(api: &Api, tickets: usize) -> Result<Seeded> {
    let project = text(
        &api.post(
            "/api/v1/projects",
            &json!({ "key": "BEN", "name": "Bench" }),
        )?,
        "id",
    )?;
    let main = board(api, &project, "Main")?;
    for name in ["Side one", "Side two"] {
        let side = board(api, &project, name)?;
        for number in 1..=SIDE_TICKETS {
            let body = json!({ "title": format!("{name} ticket {number}") });
            ticket(api, &project, &side, &body)?;
        }
    }
    let mut keys: Vec<String> = Vec::with_capacity(tickets);
    for number in 1..=tickets {
        let mut body = json!({
            "title": format!("Ticket {number} of the main board"),
            "description": format!("Work item {number} with a description of some length."),
            "acceptance": "It works as described.",
            "status": "planned",
            "labels": ["auto"],
            "needsPlanning": false,
            "steps": ["Read the code", "Change it", "Check it"],
        });
        if number % 10 == 0
            && let Some(previous) = keys.last()
        {
            body["dependsOn"] = json!([previous]);
        }
        let key = ticket(api, &project, &main, &body)?;
        api.put(
            &format!("/api/v1/tickets/{key}/plan"),
            &json!({ "plan": "Do the work in small steps.", "handbook": "Run the tests." }),
        )?;
        keys.push(key);
    }
    let mut head = api.event_head()?;
    let mut next = keys.iter().cycle();
    while head < MIN_CHANGES {
        let key = next.next().context("no tickets to comment on")?;
        api.post(
            &format!("/api/v1/tickets/{key}/comments"),
            &json!({ "body": "Progress note." }),
        )?;
        head += 1;
    }
    Ok(Seeded {
        board: main,
        keys,
        head: api.event_head()?,
    })
}

/// One stream-json event of a Claude session: a remark, a tool call and its result in turn.
fn session_event(number: usize) -> Value {
    match number % 3 {
        0 => json!({
            "type": "assistant",
            "message": { "id": format!("m{number}"), "content": [
                { "type": "text", "text": "I read the module and found where the change belongs." }
            ] }
        }),
        1 => json!({
            "type": "assistant",
            "message": { "id": format!("m{number}"), "content": [
                { "type": "tool_use", "id": format!("toolu_{number:06}"), "name": "Read",
                  "input": { "file_path": format!("crates/api/src/module_{}.rs", number % 40) } }
            ] }
        }),
        _ => json!({
            "type": "user",
            "message": { "content": [
                { "type": "tool_result", "tool_use_id": format!("toolu_{:06}", number - 1),
                  "content": "pub fn handler() -> Result<(), Error> {\n    Ok(())\n}\n".repeat(8) }
            ] }
        }),
    }
}

/// A short run the daemon knows, its output then replaced by `events` lines of stream-json.
pub fn seed_big_run(api: &Api, home: &Path, program: &Path, events: usize) -> Result<String> {
    let started = api.post(
        "/api/v1/runs",
        &json!({
            "label": "big run",
            "program": program,
            "args": ["--version"],
            "cwd": std::env::temp_dir(),
        }),
    )?;
    let id = text(&started, "id")?;
    let deadline = Instant::now() + RUN_END;
    while matches!(
        text(&api.get(&format!("/api/v1/runs/{id}"))?, "status")?.as_str(),
        "starting" | "running"
    ) {
        if Instant::now() > deadline {
            bail!("the short run did not end in time");
        }
        thread::sleep(Duration::from_millis(20));
    }
    let folder = home.join("data").join("runs").join(&id);
    let mut output = BufWriter::new(File::create(folder.join("output.jsonl"))?);
    let mut index = BufWriter::new(File::create(folder.join("output.idx"))?);
    let mut offset = 0_u64;
    for number in 0..events {
        let record = json!({
            "seq": number + 1,
            "stream": "stdout",
            "text": session_event(number).to_string(),
        });
        let line = format!("{record}\n");
        output.write_all(line.as_bytes())?;
        index.write_all(&offset.to_le_bytes())?;
        offset += u64::try_from(line.len())?;
    }
    output.flush()?;
    index.flush()?;
    fs::metadata(folder.join("output.jsonl")).context("the output was not written")?;
    Ok(id)
}
