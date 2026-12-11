//! Sends notices to remote channels through `curl`, with the request as a config on stdin.

mod discord;
mod ntfy;
mod telegram;

use std::fmt::Write as _;
use std::time::Duration;

use async_trait::async_trait;
use nullradix_app::notifications::channel::ChannelFailure;
use nullradix_domain::{CatalogUrl, Reach};

use crate::curl::{self, PinError, Resolve, SystemResolver};

pub use discord::DiscordChannel;
pub use ntfy::NtfyChannel;
pub(crate) use nullradix_app::notifications::redact::redact;
pub use telegram::TelegramChannel;

/// Time a request may take in all, and to connect.
const REQUEST_LIMIT: Duration = Duration::from_secs(10);
const CONNECT_LIMIT: Duration = Duration::from_secs(5);
/// Longest part of an answer a failure text shows.
const ANSWER_SHOWN: usize = 200;
/// Longest part of curl's own complaint a failure text shows.
const COMPLAINT_SHOWN: usize = 300;
const USER_AGENT: &str = "nullradix";

/// One request of a channel.
#[derive(Clone, PartialEq, Eq)]
pub struct PostRequest {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
    /// Where the address may point to: public hosts over https, or anywhere.
    pub reach: Reach,
}

impl std::fmt::Debug for PostRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.headers.iter().map(|(name, _)| name.as_str()).collect();
        f.debug_struct("PostRequest")
            .field("headers", &names)
            .field("reach", &self.reach)
            .finish_non_exhaustive()
    }
}

/// What the server answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostAnswer {
    pub status: u16,
    pub body: String,
}

/// Sends a request and waits for the answer; an error says why none came, never the address.
#[async_trait]
pub trait Post: Send + Sync {
    async fn post(&self, request: &PostRequest) -> Result<PostAnswer, String>;
}

/// Posts through `curl`; a name is pinned to the addresses checked for the reach.
pub struct CurlPost {
    resolver: Box<dyn Resolve>,
}

impl std::fmt::Debug for CurlPost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CurlPost").finish_non_exhaustive()
    }
}

impl Default for CurlPost {
    fn default() -> Self {
        Self::new()
    }
}

impl CurlPost {
    #[must_use]
    pub fn new() -> Self {
        Self {
            resolver: Box::new(SystemResolver),
        }
    }

    /// The request as a curl config; nothing about it appears on a command line.
    fn config(
        request: &PostRequest,
        url: &CatalogUrl,
        pin: Option<&curl::Pin>,
    ) -> Result<String, String> {
        let refused = || String::from("the request holds control characters");
        let target = curl::quoted(url.as_str()).ok_or_else(refused)?;
        if request.body.starts_with('@') {
            return Err(String::from("the body must not start with @"));
        }
        let body = curl::quoted(&request.body).ok_or_else(refused)?;
        let mut config = format!("url = \"{target}\"\ngloboff\nrequest = \"POST\"\n");
        for (name, value) in &request.headers {
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                return Err(String::from("a header has an unusable name"));
            }
            let value = curl::quoted(value).ok_or_else(refused)?;
            let _ = writeln!(config, "header = \"{name}: {value}\"");
        }
        let _ = write!(
            config,
            "data-binary = \"{body}\"\nmax-time = {}\nconnect-timeout = {}\nmax-filesize = {}\nnoproxy = \"*\"\nuser-agent = \"{USER_AGENT}\"\n{}",
            REQUEST_LIMIT.as_secs(),
            CONNECT_LIMIT.as_secs(),
            curl::RESPONSE_MAX,
            curl::pinned(url.as_str()),
        );
        if let Some(pin) = pin {
            config.push_str(&curl::resolve_line(pin));
        }
        Ok(config)
    }
}

#[async_trait]
impl Post for CurlPost {
    async fn post(&self, request: &PostRequest) -> Result<PostAnswer, String> {
        let url = CatalogUrl::parse(&request.url, request.reach)
            .map_err(|error| format!("the address is not usable: {error}"))?;
        let pin = curl::pin_host(self.resolver.as_ref(), request.reach, &url)
            .await
            .map_err(|error| match error {
                PinError::Refused => String::from("the host resolves to a private address"),
                PinError::Unreachable => String::from("the host did not resolve"),
            })?;
        let config = Self::config(request, &url, pin.as_ref())?;
        let output = curl::run(&config, REQUEST_LIMIT)
            .await
            .map_err(|said| complaint(&said, request, &url))?;
        let response = curl::split_response(&output)
            .ok_or_else(|| String::from("curl printed no HTTP response"))?;
        Ok(PostAnswer {
            status: response.status,
            body: response.body.to_owned(),
        })
    }
}

/// What curl said, without the address of the request.
fn complaint(said: &str, request: &PostRequest, url: &CatalogUrl) -> String {
    scrub_url(said, &[&request.url, url.as_str()])
}

/// The text with the address of the request replaced, so a failure never names it.
pub(crate) fn scrub_url(text: &str, addresses: &[&str]) -> String {
    let mut out = text.to_owned();
    for address in addresses {
        out = nullradix_app::notifications::redact::replace(&out, address, "[url]");
    }
    out
}

/// The first `most` characters.
pub(crate) fn cut(text: &str, most: usize) -> String {
    text.chars().take(most).collect()
}

/// The words a channel uses for its failures.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Voice {
    pub name: &'static str,
    pub rejected: &'static str,
    pub unreachable: &'static str,
}

impl Voice {
    /// Success is any 2xx answer; anything else, and an error, is a failure without the secret.
    pub(crate) fn judge(
        self,
        outcome: Result<PostAnswer, String>,
        secret: Option<&str>,
    ) -> Result<(), ChannelFailure> {
        self.answer(outcome, secret).map(|_| ())
    }

    /// The answer when it is a 2xx one, else the failure.
    pub(crate) fn answer(
        self,
        outcome: Result<PostAnswer, String>,
        secret: Option<&str>,
    ) -> Result<PostAnswer, ChannelFailure> {
        // the whole text is redacted before the one cut, so no piece of a secret survives it
        let hide =
            |text: &str| secret.map_or_else(|| text.to_owned(), |secret| redact(text, secret));
        match outcome {
            Ok(answer) if (200..300).contains(&answer.status) => Ok(answer),
            Ok(answer) => {
                let body = cut(hide(answer.body.trim()).trim(), ANSWER_SHOWN);
                let text = if body.is_empty() {
                    format!("{} answered {}", self.name, answer.status)
                } else {
                    format!("{} answered {}: {body}", self.name, answer.status)
                };
                Err(ChannelFailure::new(self.rejected, text))
            }
            Err(said) => {
                let said = cut(hide(said.trim()).trim(), COMPLAINT_SHOWN);
                Err(ChannelFailure::new(
                    self.unreachable,
                    format!("{} not reachable: {said}", self.name),
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests;
