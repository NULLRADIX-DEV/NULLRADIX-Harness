//! The ntfy channel: one JSON message per notice to the topic of a server.

use std::sync::Arc;

use async_trait::async_trait;
use nullradix_app::notifications::channel::{ChannelFailure, NoticeChannel, NoticeMessage};
use nullradix_app::notifier::NoticeKind;
use nullradix_app::secrets::vault::Plaintext;
use nullradix_domain::{NotificationSettings, Reach};
use serde_json::json;

use super::{Post, PostRequest, Voice};

const VOICE: Voice = Voice {
    name: "ntfy",
    rejected: "ntfy-rejected",
    unreachable: "ntfy-unreachable",
};
/// ntfy priority of a notice that wants the person now, and of the rest.
const URGENT: u8 = 4;
const PLAIN: u8 = 3;

#[derive(Clone)]
pub struct NtfyChannel {
    post: Arc<dyn Post>,
}

impl std::fmt::Debug for NtfyChannel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NtfyChannel").finish_non_exhaustive()
    }
}

impl NtfyChannel {
    #[must_use]
    pub fn new(post: Arc<dyn Post>) -> Self {
        Self { post }
    }
}

/// The emoji name ntfy shows beside the title.
const fn tag_of(kind: NoticeKind) -> &'static str {
    match kind {
        NoticeKind::SessionReady | NoticeKind::Merged => "white_check_mark",
        NoticeKind::SessionWaiting => "raising_hand",
        NoticeKind::SessionsWaiting => "bell",
        NoticeKind::Question | NoticeKind::QuestionNew => "grey_question",
        NoticeKind::Research => "mag",
        NoticeKind::Review => "eyes",
        NoticeKind::Blocked | NoticeKind::Stuck => "no_entry",
        NoticeKind::MergeWaiting => "hourglass",
        NoticeKind::Paused => "pause_button",
        NoticeKind::BudgetWarning | NoticeKind::BudgetReached => "moneybag",
    }
}

/// The request for one notice; the token is set only when there is one.
pub(super) fn request(
    message: &NoticeMessage,
    token: Option<&str>,
    settings: &NotificationSettings,
) -> PostRequest {
    let lines: Vec<&str> = [message.line1.as_str(), message.line2.as_str()]
        .into_iter()
        .filter(|line| !line.is_empty())
        .collect();
    let body = json!({
        "topic": settings.ntfy.topic,
        "title": message.title,
        "message": lines.join("\n"),
        "tags": [tag_of(message.kind)],
        "priority": if message.urgent { URGENT } else { PLAIN },
    });
    let mut headers = vec![(
        String::from("Content-Type"),
        String::from("application/json"),
    )];
    if let Some(token) = token {
        headers.push((String::from("Authorization"), format!("Bearer {token}")));
    }
    PostRequest {
        url: settings.ntfy.server.trim_end_matches('/').to_owned(),
        headers,
        body: body.to_string(),
        reach: Reach::Anywhere,
    }
}

#[async_trait]
impl NoticeChannel for NtfyChannel {
    async fn send(
        &self,
        message: &NoticeMessage,
        secret: Option<&Plaintext>,
        settings: &NotificationSettings,
    ) -> Result<(), ChannelFailure> {
        if settings.ntfy.topic.is_empty() || settings.ntfy.server.is_empty() {
            return Err(ChannelFailure::new(
                VOICE.rejected,
                "ntfy has no server or topic",
            ));
        }
        let token = match secret {
            Some(secret) => Some(std::str::from_utf8(secret.expose()).map_err(|_| {
                ChannelFailure::new(VOICE.rejected, "the stored ntfy token is not text")
            })?),
            None => None,
        };
        let outcome = self.post.post(&request(message, token, settings)).await;
        VOICE.judge(outcome, token)
    }
}
