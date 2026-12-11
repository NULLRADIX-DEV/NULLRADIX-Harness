//! `nullradix mcp`: the memory MCP server for Claude Code, relayed to the daemon over stdio.

use std::io::{self, BufRead, Read, Write};
use std::path::Path;
use std::process::ExitCode;

use nullradix_client::{AgentContext, Client, ClientError};
use serde_json::{Value, json};

use crate::config::Profile;
use crate::{connect, logging};

/// Largest message in bytes, as the daemon takes it.
const MESSAGE_MAX: usize = nullradix_api::MCP_MESSAGE_MAX;
/// JSON-RPC server error codes of the bridge.
const UNREACHABLE: i64 = -32000;
const UNAUTHORIZED: i64 = -32001;
const VERSION_MISMATCH: i64 = -32002;
const INVALID_REQUEST: i64 = -32600;
const INTERNAL_ERROR: i64 = -32603;

/// One line of stdin, at most [`MESSAGE_MAX`] bytes; longer lines are skipped whole.
enum Line {
    Message(Vec<u8>),
    TooLong,
    End,
}

fn read_line(input: &mut impl BufRead) -> io::Result<Line> {
    let mut line = Vec::new();
    let read = input
        .by_ref()
        .take(MESSAGE_MAX as u64 + 1)
        .read_until(b'\n', &mut line)?;
    if read == 0 {
        return Ok(Line::End);
    }
    if line.last() == Some(&b'\n') {
        line.pop();
        return Ok(Line::Message(line));
    }
    if line.len() <= MESSAGE_MAX {
        return Ok(Line::Message(line));
    }
    // drop the rest of the long line
    let mut rest = Vec::new();
    loop {
        rest.clear();
        let read = input
            .by_ref()
            .take(64 * 1024)
            .read_until(b'\n', &mut rest)?;
        if read == 0 || rest.last() == Some(&b'\n') {
            return Ok(Line::TooLong);
        }
    }
}

fn failure(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// The daemon of `profile`, connected on first use and again after it went away.
struct Daemon<'a> {
    profile: Profile,
    home: Option<&'a Path>,
    /// Who the bridge speaks for; sent on every request of every connection.
    context: AgentContext,
    client: Option<Client>,
}

impl Daemon<'_> {
    fn client(&mut self) -> anyhow::Result<&Client> {
        if self.client.is_none() {
            self.client = Some(connect::connect_as(
                self.profile,
                self.home,
                self.context.clone(),
            )?);
        }
        self.client
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("no daemon"))
    }

    /// The daemon's answer; after a lost daemon or a refused token the next message connects anew.
    fn forward(&mut self, message: &Value) -> anyhow::Result<Option<Value>> {
        let answer = self.client()?.post_mcp(message);
        if matches!(
            answer,
            Err(ClientError::Unreachable { .. } | ClientError::Refused { status: 401, .. })
        ) {
            self.client = None;
        }
        Ok(answer?)
    }
}

/// The JSON-RPC error code for a message the daemon did not answer.
fn code_of(error: &anyhow::Error) -> i64 {
    match error.downcast_ref::<ClientError>() {
        None | Some(ClientError::Unreachable { .. }) => UNREACHABLE,
        Some(ClientError::MissingToken | ClientError::Refused { status: 401, .. }) => UNAUTHORIZED,
        Some(ClientError::VersionMismatch { .. }) => VERSION_MISMATCH,
        Some(ClientError::Refused { status, .. }) if *status < 500 => INVALID_REQUEST,
        Some(_) => INTERNAL_ERROR,
    }
}

/// The reply to one line, if it needs one.
fn reply(daemon: &mut Daemon<'_>, line: &[u8]) -> Option<Value> {
    let Ok(message) = serde_json::from_slice::<Value>(line) else {
        return Some(failure(&Value::Null, -32700, "the message is no JSON"));
    };
    let request = message.get("method").is_some() && message.get("id").is_some();
    match daemon.forward(&message) {
        Ok(answer) => answer,
        Err(error) if request => {
            let id = message.get("id").cloned().unwrap_or(Value::Null);
            Some(failure(&id, code_of(&error), &format!("{error:#}")))
        }
        Err(error) => {
            tracing::warn!(error = %format!("{error:#}"), "cannot pass on a notification");
            None
        }
    }
}

/// The caller the bridge speaks for: its run or session, else an interactive Claude Code session.
fn bridge_context() -> AgentContext {
    let cwd = std::env::current_dir()
        .ok()
        .and_then(|folder| folder.to_str().map(str::to_owned));
    AgentContext::from_env().or_claude_code(cwd)
}

/// Serves stdin until it closes.
pub(crate) fn run(profile: Profile, home: Option<&Path>) -> anyhow::Result<ExitCode> {
    // Claude Code keeps the stderr of its MCP servers in its own logs
    logging::init_stderr("warn")?;
    let mut daemon = Daemon {
        profile,
        home,
        context: bridge_context(),
        client: None,
    };
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    loop {
        let answer = match read_line(&mut input)? {
            Line::End => return Ok(ExitCode::SUCCESS),
            Line::TooLong => Some(failure(
                &Value::Null,
                INVALID_REQUEST,
                &format!("a message has at most {MESSAGE_MAX} bytes"),
            )),
            Line::Message(line) if line.iter().all(u8::is_ascii_whitespace) => None,
            Line::Message(line) => reply(&mut daemon, &line),
        };
        if let Some(answer) = answer {
            serde_json::to_writer(&mut output, &answer)?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_token_drops_the_client_for_a_new_connection() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = io::BufReader::new(stream.try_clone().unwrap());
            let mut length = 0;
            loop {
                let mut line = String::new();
                request.read_line(&mut line).unwrap();
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse::<usize>().unwrap();
                }
                if line == "\r\n" {
                    break;
                }
            }
            let mut body = vec![0_u8; length];
            request.read_exact(&mut body).unwrap();
            let problem = json!({
                "type": "about:blank", "title": "Unauthorized", "status": 401,
                "detail": "the token is unknown", "code": "token-invalid"
            })
            .to_string();
            let answer = format!(
                "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/problem+json\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{problem}",
                problem.len()
            );
            stream.write_all(answer.as_bytes()).unwrap();
        });
        let client = Client::new(
            address,
            std::time::Duration::from_secs(5),
            std::time::Duration::from_secs(5),
        )
        .with_token(nullradix_app::auth::Secret::parse(&"d".repeat(64)).unwrap());
        let mut daemon = Daemon {
            profile: Profile::Release,
            home: None,
            context: AgentContext::default(),
            client: Some(client),
        };
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
        let error = daemon.forward(&message).unwrap_err();
        server.join().unwrap();
        assert_eq!(code_of(&error), UNAUTHORIZED, "{error:#}");
        assert!(daemon.client.is_none());
    }

    #[test]
    fn the_bridge_of_a_claude_code_session_names_the_client_and_its_folder() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = io::BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            let mut length = 0;
            loop {
                let mut line = String::new();
                request.read_line(&mut line).unwrap();
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse::<usize>().unwrap();
                }
                head.push_str(&line.to_ascii_lowercase());
                if line == "\r\n" {
                    break;
                }
            }
            let mut body = vec![0_u8; length];
            request.read_exact(&mut body).unwrap();
            let answer = "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            stream.write_all(answer.as_bytes()).unwrap();
            head
        });
        let client = Client::new(
            address,
            std::time::Duration::from_secs(5),
            std::time::Duration::from_secs(5),
        )
        .with_token(nullradix_app::auth::Secret::parse(&"d".repeat(64)).unwrap())
        .with_context(bridge_context());
        let mut daemon = Daemon {
            profile: Profile::Release,
            home: None,
            context: AgentContext::default(),
            client: Some(client),
        };
        let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        assert_eq!(daemon.forward(&note).unwrap(), None);
        let head = server.join().unwrap();
        assert!(
            head.contains("x-nullradix-client: claude-code\r\n"),
            "{head}"
        );
        let folder = std::env::current_dir().unwrap();
        let cwd = nullradix_api::cwd_header_value(folder.to_str().unwrap());
        let cwd = format!("x-nullradix-cwd: {cwd}\r\n").to_lowercase();
        assert!(head.contains(&cwd), "{head}");
        assert!(!head.contains("x-nullradix-run"), "{head}");
    }

    #[test]
    fn daemon_failures_get_fitting_codes() {
        let refused = |status: u16| {
            anyhow::Error::new(ClientError::Refused {
                status,
                code: String::from("x"),
                detail: String::from("y"),
            })
        };
        assert_eq!(
            code_of(&anyhow::anyhow!("the daemon is not running")),
            UNREACHABLE
        );
        assert_eq!(
            code_of(&anyhow::Error::new(ClientError::MissingToken)),
            UNAUTHORIZED
        );
        assert_eq!(code_of(&refused(401)), UNAUTHORIZED);
        assert_eq!(code_of(&refused(403)), INVALID_REQUEST);
        assert_eq!(code_of(&refused(422)), INVALID_REQUEST);
        assert_eq!(code_of(&refused(500)), INTERNAL_ERROR);
        let version = ClientError::VersionMismatch {
            found: 1,
            expected: 2,
        };
        assert_eq!(code_of(&anyhow::Error::new(version)), VERSION_MISMATCH);
        let protocol = ClientError::Protocol(String::from("odd"));
        assert_eq!(code_of(&anyhow::Error::new(protocol)), INTERNAL_ERROR);
    }

    #[test]
    fn lines_are_split_and_long_ones_skipped_whole() {
        let long = "x".repeat(MESSAGE_MAX + 10);
        let text = format!("{{\"a\":1}}\r\n{long}\nlast");
        let mut input = io::Cursor::new(text.into_bytes());
        assert!(
            matches!(read_line(&mut input).unwrap(), Line::Message(line) if line == b"{\"a\":1}\r")
        );
        assert!(matches!(read_line(&mut input).unwrap(), Line::TooLong));
        assert!(matches!(read_line(&mut input).unwrap(), Line::Message(line) if line == b"last"));
        assert!(matches!(read_line(&mut input).unwrap(), Line::End));
    }

    #[test]
    fn a_line_of_exactly_the_cap_passes() {
        let text = format!("{}\n", "y".repeat(MESSAGE_MAX));
        let mut input = io::Cursor::new(text.into_bytes());
        assert!(
            matches!(read_line(&mut input).unwrap(), Line::Message(line) if line.len() == MESSAGE_MAX)
        );
    }
}
