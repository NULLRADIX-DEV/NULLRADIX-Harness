//! Runs `curl`, shipped by every supported system, with the request as a config on stdin.

use std::fmt::Write as _;
use std::net::IpAddr;
use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;
use nullradix_domain::{CatalogUrl, EndpointHost, Reach, is_public_address};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

/// Largest answer read; a bigger one fails the request.
pub(crate) const RESPONSE_MAX: usize = 1 << 20;
/// Largest part of curl's own complaint kept.
const ERROR_MAX: u64 = 4_096;
/// Grace for starting curl and its own timeout to fire first.
const PROCESS_GRACE: Duration = Duration::from_secs(5);

/// `text` as a curl config string; none when it holds control characters.
pub(crate) fn quoted(text: &str) -> Option<String> {
    if text.chars().any(char::is_control) {
        return None;
    }
    Some(text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Config lines keeping a request on its URL: no redirects, and https only for an https URL.
pub(crate) fn pinned(url: &str) -> &'static str {
    if url.starts_with("https://") {
        "max-redirs = 0\nproto = \"=https\"\n"
    } else {
        "max-redirs = 0\n"
    }
}

/// Looks up the addresses of a host name.
#[async_trait]
pub(crate) trait Resolve: Send + Sync {
    async fn resolve(&self, host: &str, port: u16) -> std::io::Result<Vec<IpAddr>>;
}

pub(crate) struct SystemResolver;

#[async_trait]
impl Resolve for SystemResolver {
    async fn resolve(&self, host: &str, port: u16) -> std::io::Result<Vec<IpAddr>> {
        let addresses = tokio::net::lookup_host((host, port)).await?;
        Ok(addresses.map(|address| address.ip()).collect())
    }
}

/// Host, port and every checked address of the host.
pub(crate) type Pin = (String, u16, Vec<IpAddr>);

/// Why a host cannot be pinned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PinError {
    /// The name resolves to an address outside the reach.
    Refused,
    /// The name did not resolve.
    Unreachable,
}

/// The addresses curl connects to; for a public reach all of them must be public.
pub(crate) async fn pin_host(
    resolver: &dyn Resolve,
    reach: Reach,
    url: &CatalogUrl,
) -> Result<Option<Pin>, PinError> {
    let endpoint = url.endpoint().ok_or(PinError::Refused)?;
    let host = match endpoint.host {
        EndpointHost::Address(_) => return Ok(None),
        EndpointHost::Name(name) => name,
    };
    let addresses = resolver
        .resolve(&host, endpoint.port)
        .await
        .map_err(|_| PinError::Unreachable)?;
    if reach == Reach::Public && addresses.iter().any(|ip| !is_public_address(*ip)) {
        return Err(PinError::Refused);
    }
    if addresses.is_empty() {
        return Err(PinError::Unreachable);
    }
    Ok(Some((host, endpoint.port, addresses)))
}

/// The config line keeping curl on the checked addresses of a host.
pub(crate) fn resolve_line(pin: &Pin) -> String {
    let (host, port, addresses) = pin;
    let escaped = host.replace('\\', "\\\\").replace('"', "\\\"");
    let addresses: Vec<String> = addresses
        .iter()
        .map(|address| match address {
            IpAddr::V4(address) => address.to_string(),
            IpAddr::V6(address) => format!("[{address}]"),
        })
        .collect();
    let mut line = String::new();
    let _ = writeln!(
        line,
        "resolve = \"{escaped}:{port}:{}\"",
        addresses.join(",")
    );
    line
}

/// Runs curl with a config on stdin, keeping secrets off the command line; the answer has headers.
pub(crate) async fn run(config: &str, limit: Duration) -> Result<String, String> {
    let mut command = tokio::process::Command::new("curl");
    command
        .args(arguments(limit, suppresses_connect_headers().await))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(config.as_bytes())
            .await
            .map_err(|error| error.to_string())?;
    }
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return Err(String::from("curl has no output"));
    };
    let finished = async {
        let (body, said) = read_both(stdout, stderr).await?;
        let status = child.wait().await.map_err(|error| error.to_string())?;
        if status.success() {
            Ok(String::from_utf8_lossy(&body).into_owned())
        } else {
            Err(String::from_utf8_lossy(&said).trim().to_owned())
        }
    };
    tokio::time::timeout(limit + PROCESS_GRACE, finished)
        .await
        .map_err(|_| String::from("curl did not finish in time"))?
}

/// Whether this curl knows `--suppress-connect-headers` from 7.54; found once.
async fn suppresses_connect_headers() -> bool {
    static KNOWN: tokio::sync::OnceCell<bool> = tokio::sync::OnceCell::const_new();
    *KNOWN
        .get_or_init(|| async {
            let mut command = tokio::process::Command::new("curl");
            command.arg("--version").kill_on_drop(true);
            #[cfg(windows)]
            {
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                command.creation_flags(CREATE_NO_WINDOW);
            }
            let output = tokio::time::timeout(PROCESS_GRACE, command.output()).await;
            match output {
                Ok(Ok(output)) => knows_connect_headers(&String::from_utf8_lossy(&output.stdout)),
                _ => true,
            }
        })
        .await
}

/// The first line of `curl --version` names the version; an unreadable one is taken as new.
fn knows_connect_headers(version: &str) -> bool {
    let number = version
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("curl "))
        .and_then(|rest| rest.split_whitespace().next());
    let mut parts = number
        .into_iter()
        .flat_map(|number| number.split('.'))
        .map(str::parse::<u32>);
    match (parts.next(), parts.next()) {
        (Some(Ok(major)), Some(Ok(minor))) => (major, minor) >= (7, 54),
        _ => true,
    }
}

/// `-q` must come first to take effect: no `.curlrc` may change the request.
fn arguments(limit: Duration, suppress_connect_headers: bool) -> Vec<String> {
    let mut arguments: Vec<String> = ["-q", "--silent", "--show-error", "--include"]
        .map(String::from)
        .into();
    if suppress_connect_headers {
        arguments.push(String::from("--suppress-connect-headers"));
    }
    arguments.extend(["--max-time"].map(String::from));
    arguments.push(limit.as_secs().to_string());
    arguments.extend(["--config", "-"].map(String::from));
    arguments
}

/// Reads both streams together; a full pipe on one never stalls curl writing the other.
async fn read_both(
    stdout: impl AsyncRead + Unpin,
    mut stderr: impl AsyncRead + Unpin,
) -> Result<(Vec<u8>, Vec<u8>), String> {
    let out = async {
        let mut body = Vec::new();
        stdout
            .take(RESPONSE_MAX as u64 + 1)
            .read_to_end(&mut body)
            .await
            .map_err(|error| error.to_string())?;
        if body.len() > RESPONSE_MAX {
            return Err(String::from("the answer is too large"));
        }
        Ok(body)
    };
    let err = async {
        let mut said = Vec::new();
        (&mut stderr)
            .take(ERROR_MAX)
            .read_to_end(&mut said)
            .await
            .map_err(|error| error.to_string())?;
        // what is beyond the cap is read and dropped
        tokio::io::copy(&mut stderr, &mut tokio::io::sink())
            .await
            .map_err(|error| error.to_string())?;
        Ok(said)
    };
    tokio::try_join!(out, err)
}

/// The status line, `Retry-After` and body of the last answer in output printed with `--include`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Response<'a> {
    pub(crate) status: u16,
    pub(crate) retry_after: Option<String>,
    pub(crate) body: &'a str,
}

pub(crate) fn split_response(text: &str) -> Option<Response<'_>> {
    let mut rest = text;
    loop {
        let (head, body) = rest
            .split_once("\r\n\r\n")
            .or_else(|| rest.split_once("\n\n"))?;
        let mut lines = head.lines();
        let status: u16 = lines
            .next()?
            .strip_prefix("HTTP/")?
            .split_whitespace()
            .nth(1)?
            .parse()
            .ok()?;
        // an interim answer such as 100 Continue, or a proxy's CONNECT reply, comes first
        let preamble = (200..300).contains(&status) && body.trim_start().starts_with("HTTP/");
        if (100..200).contains(&status) || preamble {
            rest = body;
            continue;
        }
        let retry_after = lines.find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.trim()
                .eq_ignore_ascii_case("retry-after")
                .then(|| value.trim().to_owned())
        });
        return Some(Response {
            status,
            retry_after,
            body,
        });
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::AsyncWriteExt;

    use super::*;

    #[test]
    fn requests_stay_on_their_url() {
        assert_eq!(
            pinned("https://example.com/x"),
            "max-redirs = 0\nproto = \"=https\"\n"
        );
        assert_eq!(pinned("http://127.0.0.1:1/x"), "max-redirs = 0\n");
    }

    #[test]
    fn the_reply_after_a_proxy_connect_preamble_is_the_answer() {
        let text = "HTTP/1.1 200 Connection established\r\nProxy-Agent: x\r\n\r\nHTTP/2 200\r\nretry-after: 7\r\n\r\n{\"ok\":true}";
        let response = split_response(text).unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.retry_after.as_deref(), Some("7"));
        assert_eq!(response.body, "{\"ok\":true}");
        let bare = "HTTP/1.0 200 connection established\n\nHTTP/1.1 429 Too Many\n\nlater";
        assert_eq!(split_response(bare).unwrap().status, 429);
    }

    #[test]
    fn a_plain_ok_is_not_taken_for_a_preamble() {
        let response = split_response("HTTP/1.1 200 OK\r\n\r\nbody").unwrap();
        assert_eq!(response.body, "body");
    }

    #[test]
    fn curl_ignores_curlrc_and_hides_connect_headers() {
        let arguments = arguments(Duration::from_secs(10), true);
        assert_eq!(arguments[0], "-q");
        assert!(arguments.iter().any(|a| a == "--suppress-connect-headers"));
    }

    #[test]
    fn an_old_curl_gets_no_flag_it_does_not_know() {
        let without = arguments(Duration::from_secs(10), false);
        assert!(!without.iter().any(|a| a == "--suppress-connect-headers"));
        assert_eq!(without[0], "-q");
        assert!(without.windows(2).any(|pair| pair == ["--max-time", "10"]));
        assert!(!knows_connect_headers(
            "curl 7.29.0 (x86_64-redhat-linux-gnu) libcurl/7.29.0"
        ));
        assert!(!knows_connect_headers("curl 7.53.1 (x)"));
        assert!(knows_connect_headers("curl 7.54.0 (x)"));
        assert!(knows_connect_headers("curl 8.4.0 (x)"));
        assert!(knows_connect_headers("something else"));
    }

    #[test]
    fn any_2xx_block_before_another_status_line_is_a_preamble() {
        let text = "HTTP/1.1 204 No Content\r\n\r\nHTTP/2 400\r\n\r\n{\"error\":\"x\"}";
        let response = split_response(text).unwrap();
        assert_eq!(response.status, 400);
        assert_eq!(response.body, "{\"error\":\"x\"}");
    }

    #[tokio::test]
    async fn a_large_stderr_does_not_wait_for_stdout_to_end() {
        let (mut out_write, out_read) = tokio::io::duplex(64);
        let (mut err_write, err_read) = tokio::io::duplex(64);
        let reading = tokio::spawn(read_both(out_read, err_read));
        let writing = tokio::spawn(async move {
            err_write.write_all(&vec![b'e'; 100_000]).await.unwrap();
        });
        for _ in 0..20_000 {
            tokio::task::yield_now().await;
        }
        assert!(writing.is_finished(), "stderr was not read meanwhile");
        out_write.write_all(b"body").await.unwrap();
        drop(out_write);
        let (body, said) = reading.await.unwrap().unwrap();
        assert_eq!(body, b"body");
        assert_eq!(said.len() as u64, ERROR_MAX);
    }
}
