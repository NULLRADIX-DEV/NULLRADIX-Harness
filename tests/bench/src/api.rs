use std::io::{BufRead, BufReader};
use std::net::SocketAddr;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::Value;
use ureq::Agent;

const TIMEOUT: Duration = Duration::from_secs(60);
/// The largest body `get_len` reads.
const MAX_BODY: u64 = 64 * 1024 * 1024;

fn agent(timeout: Duration) -> Agent {
    Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(timeout))
        .proxy(None)
        .build()
        .into()
}

/// True when the daemon at `address` answers its health check.
pub(crate) fn healthy(agent: &Agent, address: SocketAddr) -> bool {
    agent
        .get(&format!("http://{address}/api/v1/health"))
        .call()
        .is_ok_and(|response| response.status() == 200)
}

pub(crate) fn probe() -> Agent {
    agent(Duration::from_secs(2))
}

/// The HTTP API of a daemon, with the token of its home.
#[derive(Debug, Clone)]
pub struct Api {
    agent: Agent,
    base: String,
    bearer: String,
}

impl Api {
    pub(crate) fn new(address: SocketAddr, token: &str) -> Self {
        Self {
            agent: agent(TIMEOUT),
            base: format!("http://{address}"),
            bearer: format!("Bearer {token}"),
        }
    }

    pub fn get(&self, path: &str) -> Result<Value> {
        let response = self
            .agent
            .get(&format!("{}{path}", self.base))
            .header("Authorization", &self.bearer)
            .call()?;
        read(response, path)
    }

    /// Reads a whole response unparsed and returns its size, so a big page costs the daemon only.
    pub fn get_len(&self, path: &str) -> Result<usize> {
        let mut response = self
            .agent
            .get(&format!("{}{path}", self.base))
            .header("Authorization", &self.bearer)
            .call()?;
        if !response.status().is_success() {
            bail!("{path} answered {}", response.status());
        }
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_BODY)
            .read_to_vec()?;
        Ok(body.len())
    }

    pub fn post(&self, path: &str, body: &Value) -> Result<Value> {
        let response = self
            .agent
            .post(&format!("{}{path}", self.base))
            .header("Authorization", &self.bearer)
            .send_json(body)?;
        read(response, path)
    }

    pub fn put(&self, path: &str, body: &Value) -> Result<Value> {
        let response = self
            .agent
            .put(&format!("{}{path}", self.base))
            .header("Authorization", &self.bearer)
            .send_json(body)?;
        read(response, path)
    }

    pub fn patch(&self, path: &str, body: &Value) -> Result<Value> {
        let response = self
            .agent
            .patch(&format!("{}{path}", self.base))
            .header("Authorization", &self.bearer)
            .send_json(body)?;
        read(response, path)
    }

    pub fn post_empty(&self, path: &str) -> Result<()> {
        let response = self
            .agent
            .post(&format!("{}{path}", self.base))
            .header("Authorization", &self.bearer)
            .send_empty()?;
        read(response, path).map(|_| ())
    }

    /// Sequence number of the newest change; the event stream names it first.
    pub fn event_head(&self) -> Result<i64> {
        let mut stream = self.events("/api/v1/events")?;
        loop {
            if let Some(seq) = stream.next_id()? {
                return Ok(seq);
            }
        }
    }

    /// Reads the replay of the changes after `since` up to number `until`; returns the events.
    pub fn replay_events(&self, since: i64, until: i64) -> Result<u32> {
        let mut stream = self.events(&format!("/api/v1/events?since={since}"))?;
        let mut events = 0;
        loop {
            if let Some(seq) = stream.next_id()? {
                events += 1;
                if seq >= until {
                    return Ok(events);
                }
            }
        }
    }

    fn events(&self, path: &str) -> Result<EventStream> {
        let response = self
            .agent
            .get(&format!("{}{path}", self.base))
            .header("Authorization", &self.bearer)
            .header("Accept", "text/event-stream")
            .call()?;
        if response.status() != 200 {
            bail!("{path} answered {}", response.status());
        }
        Ok(EventStream(BufReader::new(
            response.into_body().into_reader(),
        )))
    }
}

/// An open event stream; every event carries its sequence number as id.
struct EventStream(BufReader<ureq::BodyReader<'static>>);

impl EventStream {
    /// The id when the next line is an event id.
    fn next_id(&mut self) -> Result<Option<i64>> {
        let mut line = String::new();
        if self.0.read_line(&mut line)? == 0 {
            bail!("the event stream ended early");
        }
        if line.trim() == "event: reset" {
            bail!("the daemon asked the stream to reset; the replay is longer than it allows");
        }
        Ok(line
            .strip_prefix("id:")
            .and_then(|id| id.trim().parse().ok()))
    }
}

fn read(mut response: ureq::http::Response<ureq::Body>, path: &str) -> Result<Value> {
    let status = response.status();
    if !status.is_success() {
        let text = response.body_mut().read_to_string().unwrap_or_default();
        bail!("{path} answered {status}: {text}");
    }
    if status == 204 || status == 202 {
        return Ok(Value::Null);
    }
    response
        .body_mut()
        .read_json()
        .with_context(|| format!("{path} answered no JSON"))
}
