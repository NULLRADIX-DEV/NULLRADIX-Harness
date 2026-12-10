//! Where a rendered notice goes: the port every channel implements.

use async_trait::async_trait;
use nullradix_domain::{NotificationSettings, RemoteChannel};

use super::texts::render;
use crate::AppError;
use crate::notifier::{Notice, NoticeKind};
use crate::secrets::vault::Plaintext;

/// A way to reach the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChannelKind {
    Desktop,
    Browser,
    Ntfy,
    Telegram,
    Discord,
}

impl ChannelKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Browser => "browser",
            Self::Ntfy => "ntfy",
            Self::Telegram => "telegram",
            Self::Discord => "discord",
        }
    }

    /// The channel's name in the settings, when it keeps a secret there.
    #[must_use]
    pub const fn remote(self) -> Option<RemoteChannel> {
        match self {
            Self::Ntfy => Some(RemoteChannel::Ntfy),
            Self::Telegram => Some(RemoteChannel::Telegram),
            Self::Discord => Some(RemoteChannel::Discord),
            Self::Desktop | Self::Browser => None,
        }
    }
}

impl From<RemoteChannel> for ChannelKind {
    fn from(channel: RemoteChannel) -> Self {
        match channel {
            RemoteChannel::Ntfy => Self::Ntfy,
            RemoteChannel::Telegram => Self::Telegram,
            RemoteChannel::Discord => Self::Discord,
        }
    }
}

/// A notice with its words and links, ready for any channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeMessage {
    pub kind: NoticeKind,
    pub urgent: bool,
    pub title: String,
    pub line1: String,
    pub line2: String,
    pub app_link: String,
    pub web_path: String,
    pub tag: String,
    /// The large image is wanted: a waiting session and the setting is on.
    pub hero: bool,
}

impl NoticeMessage {
    #[must_use]
    pub fn new(notice: &Notice, settings: &NotificationSettings) -> Self {
        let rendered = render(notice);
        Self {
            kind: notice.kind,
            urgent: notice.kind.urgent(),
            title: rendered.title,
            line1: rendered.line1,
            line2: rendered.line2,
            app_link: notice.app_link(),
            web_path: notice.web_path(),
            tag: notice.tag(),
            hero: settings.hero_image
                && matches!(
                    notice.kind,
                    NoticeKind::SessionWaiting | NoticeKind::SessionsWaiting
                ),
        }
    }
}

/// Why a channel did not take a notice; the text never holds a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelFailure {
    /// A short stable word for the log.
    pub code: &'static str,
    pub text: String,
}

impl ChannelFailure {
    #[must_use]
    pub fn new(code: &'static str, text: impl Into<String>) -> Self {
        Self {
            code,
            text: text.into(),
        }
    }
}

impl From<&AppError> for ChannelFailure {
    fn from(error: &AppError) -> Self {
        Self::new(error.code(), error.message())
    }
}

#[async_trait]
pub trait NoticeChannel: Send + Sync {
    /// Sends the message and waits until the channel took it or failed.
    async fn send(
        &self,
        message: &NoticeMessage,
        secret: Option<&Plaintext>,
        settings: &NotificationSettings,
    ) -> Result<(), ChannelFailure>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notifier::NoticeSubject;

    fn waiting(kind: NoticeKind) -> Notice {
        Notice {
            kind,
            subject: NoticeSubject::None,
            title: String::from("repo"),
            text: String::from("text"),
        }
    }

    #[test]
    fn the_hero_needs_the_setting_and_a_waiting_session() {
        let mut settings = NotificationSettings::default();
        let waits = waiting(NoticeKind::SessionWaiting);
        assert!(!NoticeMessage::new(&waits, &settings).hero);
        settings.hero_image = true;
        assert!(NoticeMessage::new(&waits, &settings).hero);
        let collected = waiting(NoticeKind::SessionsWaiting);
        assert!(NoticeMessage::new(&collected, &settings).hero);
        let done = waiting(NoticeKind::SessionReady);
        assert!(!NoticeMessage::new(&done, &settings).hero);
    }

    #[test]
    fn a_message_carries_the_urgency_and_the_links_of_its_notice() {
        let settings = NotificationSettings::default();
        let message = NoticeMessage::new(&waiting(NoticeKind::Merged), &settings);
        assert!(!message.urgent);
        assert_eq!(message.app_link, "nullradix://open/board");
        assert_eq!(message.web_path, "/board");
        assert_eq!(message.tag, "merged");
        let urgent = NoticeMessage::new(&waiting(NoticeKind::Blocked), &settings);
        assert!(urgent.urgent);
    }

    #[test]
    fn the_remote_channels_map_both_ways() {
        for channel in [
            RemoteChannel::Ntfy,
            RemoteChannel::Telegram,
            RemoteChannel::Discord,
        ] {
            let kind = ChannelKind::from(channel);
            assert_eq!(kind.remote(), Some(channel));
            assert_eq!(kind.as_str(), channel.as_str());
        }
        assert_eq!(ChannelKind::Desktop.remote(), None);
        assert_eq!(ChannelKind::Browser.remote(), None);
    }
}
