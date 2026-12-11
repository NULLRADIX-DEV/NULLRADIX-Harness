//! Notices for open browser tabs: a small hub the event stream listens to.

use async_trait::async_trait;
use nullradix_domain::NotificationSettings;
use tokio::sync::broadcast;

use super::channel::{ChannelFailure, NoticeChannel, NoticeMessage};
use crate::notifier::NoticeKind;
use crate::secrets::vault::Plaintext;

/// Notices a slow tab may miss before it skips ahead.
const BACKLOG: usize = 32;
/// Longest title, body, tag and path a tab is sent, in characters.
pub const TITLE_MAX: usize = 100;
pub const BODY_MAX: usize = 200;
pub const TAG_MAX: usize = 64;
pub const PATH_MAX: usize = 200;

/// The code of a notice that no open tab took.
pub const NO_LISTENER: &str = "no-listener";

/// Where a click on a notice leads when its own path cannot be trusted.
const FALLBACK_PATH: &str = "/board";

/// What an open tab shows; it carries no id and is never stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserNotice {
    pub kind: NoticeKind,
    pub tag: String,
    pub title: String,
    pub body: String,
    /// A path of the web app: one `/` at the start, never `//` or `/\`.
    pub path: String,
    pub urgent: bool,
}

impl BrowserNotice {
    #[must_use]
    pub fn new(message: &NoticeMessage) -> Self {
        let body = if message.line2.is_empty() {
            message.line1.clone()
        } else {
            format!("{}\n{}", message.line1, message.line2)
        };
        Self {
            kind: message.kind,
            tag: cut(&message.tag, TAG_MAX),
            title: cut(&message.title, TITLE_MAX),
            body: cut(&body, BODY_MAX),
            path: safe_path(&message.web_path),
            urgent: message.urgent,
        }
    }
}

/// Fans each notice out to the tabs that listen right now; nobody gets an earlier one.
pub struct NoticeHub {
    sender: broadcast::Sender<BrowserNotice>,
}

impl NoticeHub {
    #[must_use]
    pub fn new() -> Self {
        let (sender, _) = broadcast::channel(BACKLOG);
        Self { sender }
    }

    /// A receiver that sees the notices published from now on.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<BrowserNotice> {
        self.sender.subscribe()
    }
}

impl Default for NoticeHub {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for NoticeHub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NoticeHub").finish_non_exhaustive()
    }
}

#[async_trait]
impl NoticeChannel for NoticeHub {
    async fn send(
        &self,
        message: &NoticeMessage,
        _secret: Option<&Plaintext>,
        _settings: &NotificationSettings,
    ) -> Result<(), ChannelFailure> {
        self.sender
            .send(BrowserNotice::new(message))
            .map(|_| ())
            .map_err(|_| ChannelFailure::new(NO_LISTENER, "no open tab listens"))
    }
}

fn cut(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// The path when a tab may navigate to it, else the board.
fn safe_path(path: &str) -> String {
    let mut chars = path.chars();
    let valid = chars.next() == Some('/')
        && !matches!(chars.next(), Some('/' | '\\'))
        && path.chars().count() <= PATH_MAX
        && !path.chars().any(char::is_control);
    if valid {
        path.to_owned()
    } else {
        String::from(FALLBACK_PATH)
    }
}

#[cfg(test)]
mod tests {
    use tokio::sync::broadcast::error::{RecvError, TryRecvError};

    use super::*;

    fn message() -> NoticeMessage {
        NoticeMessage {
            kind: NoticeKind::Review,
            urgent: true,
            title: String::from("Ready for review"),
            line1: String::from("ARC-0042 Favorites"),
            line2: String::from("Please look"),
            app_link: String::from("nullradix://ticket/ARC-0042"),
            web_path: String::from("/open/ticket/ARC-0042"),
            tag: String::from("t-ARC-0042"),
            hero: false,
        }
    }

    async fn send(hub: &NoticeHub, message: &NoticeMessage) -> Result<(), ChannelFailure> {
        hub.send(message, None, &NotificationSettings::default())
            .await
    }

    #[tokio::test]
    async fn a_listening_tab_gets_the_notice_with_title_body_tag_and_path() {
        let hub = NoticeHub::new();
        let mut tab = hub.subscribe();
        send(&hub, &message()).await.unwrap();
        let notice = tab.recv().await.unwrap();
        assert_eq!(
            notice,
            BrowserNotice {
                kind: NoticeKind::Review,
                tag: String::from("t-ARC-0042"),
                title: String::from("Ready for review"),
                body: String::from("ARC-0042 Favorites\nPlease look"),
                path: String::from("/open/ticket/ARC-0042"),
                urgent: true,
            }
        );
    }

    #[tokio::test]
    async fn without_a_listening_tab_the_notice_fails_and_is_not_kept() {
        let hub = NoticeHub::new();
        let failure = send(&hub, &message()).await.unwrap_err();
        assert_eq!(failure.code, NO_LISTENER);
        // a tab that opens afterwards sees nothing of it
        let mut late = hub.subscribe();
        assert_eq!(late.try_recv().unwrap_err(), TryRecvError::Empty);
    }

    #[tokio::test]
    async fn a_slow_tab_skips_what_it_missed_and_goes_on() {
        let hub = NoticeHub::new();
        let mut tab = hub.subscribe();
        for index in 0..=BACKLOG {
            let mut next = message();
            next.tag = format!("n{index}");
            send(&hub, &next).await.unwrap();
        }
        assert_eq!(tab.recv().await.unwrap_err(), RecvError::Lagged(1));
        assert_eq!(tab.recv().await.unwrap().tag, "n1");
    }

    #[test]
    fn a_missing_second_line_leaves_no_blank_line() {
        let mut one = message();
        one.line2.clear();
        assert_eq!(BrowserNotice::new(&one).body, "ARC-0042 Favorites");
    }

    #[test]
    fn title_body_and_tag_are_cut_at_their_caps() {
        let mut long = message();
        long.title = "t".repeat(TITLE_MAX + 1);
        long.line1 = "b".repeat(BODY_MAX);
        long.line2 = "c".repeat(BODY_MAX);
        long.tag = "g".repeat(TAG_MAX + 1);
        let notice = BrowserNotice::new(&long);
        assert_eq!(notice.title.chars().count(), TITLE_MAX);
        assert_eq!(notice.body.chars().count(), BODY_MAX);
        assert_eq!(notice.tag.chars().count(), TAG_MAX);
        let exact = BrowserNotice::new(&NoticeMessage {
            title: "t".repeat(TITLE_MAX),
            ..message()
        });
        assert_eq!(exact.title.chars().count(), TITLE_MAX);
    }

    #[test]
    fn only_a_path_of_this_app_survives() {
        let long = format!("/{}", "a".repeat(PATH_MAX));
        let fine = format!("/{}", "a".repeat(PATH_MAX - 1));
        for (path, expected) in [
            ("/sessions/abc", "/sessions/abc"),
            ("/", "/"),
            ("/docs/\u{dc}bersicht.md", "/docs/\u{dc}bersicht.md"),
            (fine.as_str(), fine.as_str()),
            ("//evil.example/x", "/board"),
            ("/\\evil.example", "/board"),
            ("https://evil.example", "/board"),
            ("javascript:alert(1)", "/board"),
            ("sessions", "/board"),
            ("", "/board"),
            ("/a\nb", "/board"),
            (long.as_str(), "/board"),
        ] {
            let mut next = message();
            next.web_path = path.to_owned();
            assert_eq!(BrowserNotice::new(&next).path, expected, "{path:?}");
        }
    }
}
