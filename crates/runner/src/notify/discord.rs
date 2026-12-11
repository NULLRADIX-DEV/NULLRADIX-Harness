//! The Discord channel: one plain text message per notice to a webhook.

use std::sync::Arc;

use async_trait::async_trait;
use nullradix_app::notifications::channel::{ChannelFailure, NoticeChannel, NoticeMessage};
use nullradix_app::secrets::vault::Plaintext;
use nullradix_domain::{CatalogUrl, ChannelSecret, NotificationSettings, Reach, RemoteChannel};
use serde_json::json;

use super::{Post, PostRequest, Voice};

const VOICE: Voice = Voice {
    name: "discord",
    rejected: "discord-rejected",
    unreachable: "discord-unreachable",
};
/// Longest message Discord takes, in characters.
const CONTENT_MAX: usize = 2_000;
const USERNAME: &str = "NULLRADIX";

#[derive(Clone)]
pub struct DiscordChannel {
    post: Arc<dyn Post>,
}

impl std::fmt::Debug for DiscordChannel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiscordChannel").finish_non_exhaustive()
    }
}

impl DiscordChannel {
    #[must_use]
    pub fn new(post: Arc<dyn Post>) -> Self {
        Self { post }
    }
}

/// Puts a backslash before every character Discord reads as formatting or a mention.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(
            c,
            '\\' | '*' | '_' | '~' | '`' | '|' | '>' | '<' | '[' | ']' | '#' | '@'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The message: the title in bold, then the lines that are not empty; at most 2000 characters.
fn content(message: &NoticeMessage) -> String {
    let mut text = format!("**{}**", escape(&message.title));
    for line in [&message.line1, &message.line2] {
        if !line.is_empty() {
            text.push('\n');
            text.push_str(&escape(line));
        }
    }
    let mut cut: String = text.chars().take(CONTENT_MAX).collect();
    // a cut right behind a backslash would leave a stray escape
    let slashes = cut.chars().rev().take_while(|c| *c == '\\').count();
    if slashes % 2 == 1 {
        cut.pop();
    }
    cut
}

/// The webhook, checked again against the Discord hosts; the host may be spelled in any case.
fn webhook(text: &str) -> Option<String> {
    let url = CatalogUrl::parse(text, Reach::Public).ok()?;
    ChannelSecret::parse(RemoteChannel::Discord, url.as_str()).ok()?;
    Some(url.as_str().to_owned())
}

fn request(url: String, message: &NoticeMessage) -> PostRequest {
    let body = json!({
        "content": content(message),
        "username": USERNAME,
        "allowed_mentions": { "parse": [] },
    });
    PostRequest {
        url,
        headers: vec![(
            String::from("Content-Type"),
            String::from("application/json"),
        )],
        body: body.to_string(),
        reach: Reach::Public,
    }
}

#[async_trait]
impl NoticeChannel for DiscordChannel {
    async fn send(
        &self,
        message: &NoticeMessage,
        secret: Option<&Plaintext>,
        _settings: &NotificationSettings,
    ) -> Result<(), ChannelFailure> {
        let text = secret
            .and_then(|secret| std::str::from_utf8(secret.expose()).ok())
            .ok_or_else(|| ChannelFailure::new(VOICE.rejected, "discord has no webhook"))?;
        let url = webhook(text).ok_or_else(|| {
            ChannelFailure::new(
                VOICE.rejected,
                "the stored webhook is not a Discord webhook URL",
            )
        })?;
        let outcome = self.post.post(&request(url, message)).await;
        VOICE.judge(outcome, Some(text))
    }
}
