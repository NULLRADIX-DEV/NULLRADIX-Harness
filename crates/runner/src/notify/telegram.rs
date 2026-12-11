//! The Telegram channel: one HTML message per notice to a chat, and the chats a bot saw lately.

use std::collections::HashSet;
use std::sync::Arc;

use async_trait::async_trait;
use nullradix_app::notification_settings::{TelegramChat, TelegramChats};
use nullradix_app::notifications::channel::{ChannelFailure, NoticeChannel, NoticeMessage};
use nullradix_app::secrets::vault::Plaintext;
use nullradix_domain::{ChannelSecret, NotificationSettings, Reach, RemoteChannel};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Post, PostAnswer, PostRequest, Voice, cut, redact};

const VOICE: Voice = Voice {
    name: "Telegram",
    rejected: "telegram-rejected",
    unreachable: "telegram-unreachable",
};
/// The one host a bot token is ever sent to.
const HOST: &str = "api.telegram.org";
/// What Telegram answers to `getUpdates` while a webhook is set or another program reads updates.
const CONFLICT: u16 = 409;
const WEBHOOK_SET: &str = "this bot uses a webhook; enter the chat id by hand";
const OTHER_READER: &str = "another program is reading this bot's updates";
/// Chats listed, and updates asked for: few enough to stay under the answer cap.
const CHATS_MAX: usize = 20;
const UPDATES_ASKED: usize = CHATS_MAX;
/// Longest chat title listed, in characters.
const TITLE_MAX: usize = 100;
/// Longest description of Telegram shown in a failure.
const DESCRIPTION_SHOWN: usize = 200;

#[derive(Clone)]
pub struct TelegramChannel {
    post: Arc<dyn Post>,
}

impl std::fmt::Debug for TelegramChannel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TelegramChannel").finish_non_exhaustive()
    }
}

impl TelegramChannel {
    #[must_use]
    pub fn new(post: Arc<dyn Post>) -> Self {
        Self { post }
    }
}

/// The token as stored, when it still has the format of a bot token.
fn checked(text: &str) -> Option<String> {
    ChannelSecret::parse(RemoteChannel::Telegram, text)
        .ok()
        .map(ChannelSecret::into_text)
}

/// The address of a bot API method; the token is in the path, so it goes only into a request.
fn method_url(token: &str, method: &str) -> String {
    format!("https://{HOST}/bot{token}/{method}")
}

/// The text with the characters of HTML mode replaced, so a title can open no tag and no link.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            other => out.push(other),
        }
    }
    out
}

/// The message: the title in bold, then the lines that are not empty.
fn text_of(message: &NoticeMessage) -> String {
    let mut text = format!("<b>{}</b>", escape(&message.title));
    for line in [&message.line1, &message.line2] {
        if !line.is_empty() {
            text.push('\n');
            text.push_str(&escape(line));
        }
    }
    text
}

pub(super) fn send_request(
    token: &str,
    message: &NoticeMessage,
    settings: &NotificationSettings,
) -> PostRequest {
    let body = json!({
        "chat_id": settings.telegram.chat_id,
        "text": text_of(message),
        "parse_mode": "HTML",
        "link_preview_options": { "is_disabled": true },
        "disable_notification": !message.urgent,
    });
    request(method_url(token, "sendMessage"), &body)
}

fn updates_request(token: &str) -> PostRequest {
    // no allowed_updates: Telegram keeps that setting for every later reader of the bot
    let body = json!({ "limit": UPDATES_ASKED, "timeout": 0 });
    request(method_url(token, "getUpdates"), &body)
}

fn request(url: String, body: &Value) -> PostRequest {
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

/// A refusal with the description Telegram gave, else as it came.
fn described(outcome: Result<PostAnswer, String>) -> Result<PostAnswer, String> {
    match outcome {
        Ok(answer) if !(200..300).contains(&answer.status) => {
            let description = serde_json::from_str::<Value>(&answer.body)
                .ok()
                .and_then(|value| value.get("description")?.as_str().map(str::to_owned))
                .filter(|text| !text.trim().is_empty());
            Ok(PostAnswer {
                status: answer.status,
                body: description.unwrap_or(answer.body),
            })
        }
        other => other,
    }
}

#[async_trait]
impl NoticeChannel for TelegramChannel {
    async fn send(
        &self,
        message: &NoticeMessage,
        secret: Option<&Plaintext>,
        settings: &NotificationSettings,
    ) -> Result<(), ChannelFailure> {
        if settings.telegram.chat_id.is_empty() {
            return Err(ChannelFailure::new(VOICE.rejected, "Telegram has no chat"));
        }
        let text = secret
            .and_then(|secret| std::str::from_utf8(secret.expose()).ok())
            .ok_or_else(|| ChannelFailure::new(VOICE.rejected, "Telegram has no bot token"))?;
        let token = checked(text).ok_or_else(|| {
            ChannelFailure::new(
                VOICE.rejected,
                "the stored token is not a Telegram bot token",
            )
        })?;
        let outcome = self
            .post
            .post(&send_request(&token, message, settings))
            .await;
        VOICE.judge(described(outcome), Some(&token))
    }
}

#[derive(Deserialize)]
struct Updates {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    result: Vec<Update>,
}

#[derive(Deserialize)]
struct Update {
    #[serde(rename = "update_id")]
    order: i64,
    message: Option<Carrier>,
    channel_post: Option<Carrier>,
    my_chat_member: Option<Carrier>,
}

#[derive(Deserialize)]
struct Carrier {
    chat: Chat,
}

#[derive(Deserialize)]
struct Chat {
    id: i64,
    title: Option<String>,
    first_name: Option<String>,
    last_name: Option<String>,
    username: Option<String>,
}

impl Chat {
    /// The group or channel title, else the name of the person, else the user name, else the id.
    fn title(&self) -> String {
        let present = |text: &Option<String>| {
            text.as_deref()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        let name = match (present(&self.first_name), present(&self.last_name)) {
            (Some(first), Some(last)) => Some(format!("{first} {last}")),
            (first, last) => first.or(last),
        };
        let title = present(&self.title)
            .or(name)
            .or_else(|| present(&self.username).map(|user| format!("@{user}")))
            .unwrap_or_else(|| self.id.to_string());
        title
            .chars()
            .filter(|c| !c.is_control() && !is_format(*c))
            .take(TITLE_MAX)
            .collect()
    }
}

/// Invisible format characters (Unicode category Cf) that reorder or hide text.
const fn is_format(c: char) -> bool {
    matches!(
        c,
        '\u{ad}'
            | '\u{61c}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{e0001}'
            | '\u{e0020}'..='\u{e007f}'
    )
}

/// The chats of the updates, newest first, each once, at most `CHATS_MAX`.
fn chats_of(mut updates: Vec<Update>) -> Vec<TelegramChat> {
    updates.sort_by_key(|update| std::cmp::Reverse(update.order));
    let mut seen = HashSet::new();
    let mut chats = Vec::new();
    for update in updates {
        let carriers = [update.message, update.channel_post, update.my_chat_member];
        for chat in carriers.into_iter().flatten().map(|carrier| carrier.chat) {
            if chats.len() < CHATS_MAX && seen.insert(chat.id) {
                chats.push(TelegramChat {
                    id: chat.id.to_string(),
                    title: chat.title(),
                });
            }
        }
    }
    chats
}

#[async_trait]
impl TelegramChats for TelegramChannel {
    async fn recent_chats(&self, token: &str) -> Result<Vec<TelegramChat>, String> {
        let token = checked(token)
            .ok_or_else(|| String::from("the stored token is not a Telegram bot token"))?;
        let outcome = self.post.post(&updates_request(&token)).await;
        if let Ok(answer) = &outcome
            && answer.status == CONFLICT
        {
            let said = described(Ok(answer.clone())).map_or_else(|_| String::new(), |a| a.body);
            let reason = if said.to_ascii_lowercase().contains("webhook") {
                WEBHOOK_SET
            } else {
                OTHER_READER
            };
            return Err(String::from(reason));
        }
        let answer = VOICE
            .answer(described(outcome), Some(&token))
            .map_err(|failure| failure.text)?;
        let updates: Updates = serde_json::from_str(&answer.body)
            .map_err(|_| String::from("Telegram sent an answer that cannot be read"))?;
        if !updates.ok {
            let said = updates.description.unwrap_or_default();
            let said = cut(&redact(&said, &token), DESCRIPTION_SHOWN);
            return Err(format!("Telegram refused the request: {said}"));
        }
        Ok(chats_of(updates.result))
    }
}
