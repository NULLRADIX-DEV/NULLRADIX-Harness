use anyhow::{Context, Result};
use serde_json::{Value, json};

use crate::api::Api;

/// Changes the event stream must hold, so a replay has a full page to read.
const MIN_CHANGES: i64 = 1_100;
const SIDE_TICKETS: usize = 10;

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
