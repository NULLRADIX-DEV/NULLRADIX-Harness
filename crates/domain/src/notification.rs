//! Notification channels and the notification settings.

use std::collections::BTreeSet;

use strum::{EnumIter, EnumString, IntoStaticStr};

use crate::theme::FieldError;

/// Longest ntfy server address.
pub const NTFY_SERVER_MAX: usize = 300;

/// Longest ntfy topic.
pub const NTFY_TOPIC_MAX: usize = 64;

/// Most digits of a Telegram chat id, without the sign.
pub const CHAT_ID_DIGITS_MAX: usize = 20;

/// The ntfy server a fresh installation points at.
pub const DEFAULT_NTFY_SERVER: &str = "https://ntfy.sh";

/// A notification channel beyond the desktop; each keeps one secret in the vault.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString, EnumIter)]
#[strum(serialize_all = "kebab-case")]
pub enum RemoteChannel {
    Ntfy,
    Telegram,
    Discord,
}

impl RemoteChannel {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// Something worth a notice; the declaration order is the stored order.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, IntoStaticStr, EnumString, EnumIter,
)]
#[strum(serialize_all = "kebab-case")]
pub enum NotificationEvent {
    SessionWaiting,
    SessionReady,
    Question,
    Research,
    Review,
    Blocked,
    MergeWaiting,
    Merged,
    Paused,
    Budget,
}

impl NotificationEvent {
    pub const ALL: [Self; 10] = [
        Self::SessionWaiting,
        Self::SessionReady,
        Self::Question,
        Self::Research,
        Self::Review,
        Self::Blocked,
        Self::MergeWaiting,
        Self::Merged,
        Self::Paused,
        Self::Budget,
    ];

    /// What Telegram and Discord show until the person chooses.
    pub const REMOTE_DEFAULT: [Self; 6] = [
        Self::Question,
        Self::Research,
        Self::Review,
        Self::Blocked,
        Self::MergeWaiting,
        Self::Budget,
    ];

    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// Where the notices of this computer go.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, IntoStaticStr, EnumString, EnumIter)]
#[strum(serialize_all = "kebab-case")]
pub enum Delivery {
    Off,
    #[default]
    Desktop,
    Browser,
}

impl Delivery {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// A minute of the local day, `00:00` to `23:59`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalMinute(u16);

impl LocalMinute {
    const DEFAULT_FROM: Self = Self(22 * 60);
    const DEFAULT_TO: Self = Self(7 * 60);

    /// Reads exactly `HH:MM`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let &[tens_h, units_h, b':', tens_m, units_m] = text.as_bytes() else {
            return None;
        };
        let digit = |byte: u8| byte.is_ascii_digit().then(|| u16::from(byte - b'0'));
        let hours = digit(tens_h)? * 10 + digit(units_h)?;
        let minutes = digit(tens_m)? * 10 + digit(units_m)?;
        (hours < 24 && minutes < 60).then_some(Self(hours * 60 + minutes))
    }

    /// Minutes since midnight.
    #[must_use]
    pub fn minutes(self) -> u16 {
        self.0
    }

    /// As `HH:MM`.
    #[must_use]
    pub fn text(self) -> String {
        format!("{:02}:{:02}", self.0 / 60, self.0 % 60)
    }
}

/// A daily window in which the remote channels stay silent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuietHours {
    pub enabled: bool,
    pub from: LocalMinute,
    pub to: LocalMinute,
}

impl Default for QuietHours {
    fn default() -> Self {
        Self {
            enabled: false,
            from: LocalMinute::DEFAULT_FROM,
            to: LocalMinute::DEFAULT_TO,
        }
    }
}

impl QuietHours {
    /// Whether the minute is in the window, also over midnight; ignores `enabled`.
    #[must_use]
    pub fn contains(&self, minute_of_day: u16) -> bool {
        let (from, to) = (self.from.0, self.to.0);
        match from.cmp(&to) {
            std::cmp::Ordering::Less => (from..to).contains(&minute_of_day),
            std::cmp::Ordering::Greater => minute_of_day >= from || minute_of_day < to,
            std::cmp::Ordering::Equal => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NtfySettings {
    pub enabled: bool,
    pub server: String,
    pub topic: String,
    pub events: Vec<NotificationEvent>,
}

impl Default for NtfySettings {
    fn default() -> Self {
        Self {
            enabled: false,
            server: String::from(DEFAULT_NTFY_SERVER),
            topic: String::new(),
            events: NotificationEvent::ALL.to_vec(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelegramSettings {
    pub enabled: bool,
    pub chat_id: String,
    pub events: Vec<NotificationEvent>,
}

impl Default for TelegramSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            chat_id: String::new(),
            events: NotificationEvent::REMOTE_DEFAULT.to_vec(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscordSettings {
    pub enabled: bool,
    pub events: Vec<NotificationEvent>,
}

impl Default for DiscordSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            events: NotificationEvent::REMOTE_DEFAULT.to_vec(),
        }
    }
}

/// Every notification choice, with the defaults filled in; the secrets live in the vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationSettings {
    pub delivery: Delivery,
    /// A large image for waiting sessions, Windows only.
    pub hero_image: bool,
    /// What desktop or browser shows.
    pub events: Vec<NotificationEvent>,
    pub quiet_hours: QuietHours,
    pub ntfy: NtfySettings,
    pub telegram: TelegramSettings,
    pub discord: DiscordSettings,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self {
            delivery: Delivery::default(),
            hero_image: false,
            events: NotificationEvent::ALL.to_vec(),
            quiet_hours: QuietHours::default(),
            ntfy: NtfySettings::default(),
            telegram: TelegramSettings::default(),
            discord: DiscordSettings::default(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QuietHoursPatch {
    pub enabled: Option<bool>,
    /// `HH:MM` as sent.
    pub from: Option<String>,
    /// `HH:MM` as sent.
    pub to: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NtfyPatch {
    pub enabled: Option<bool>,
    pub server: Option<String>,
    pub topic: Option<String>,
    /// Event ids as sent.
    pub events: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TelegramPatch {
    pub enabled: Option<bool>,
    pub chat_id: Option<String>,
    /// Event ids as sent.
    pub events: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiscordPatch {
    pub enabled: Option<bool>,
    /// Event ids as sent.
    pub events: Option<Vec<String>>,
}

/// A partial update: only the fields that are set change, a nested object changes its own fields.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotificationPatch {
    pub delivery: Option<Delivery>,
    pub hero_image: Option<bool>,
    /// Event ids as sent; replaces the whole list.
    pub events: Option<Vec<String>>,
    pub quiet_hours: Option<QuietHoursPatch>,
    pub ntfy: Option<NtfyPatch>,
    pub telegram: Option<TelegramPatch>,
    pub discord: Option<DiscordPatch>,
}

impl NotificationPatch {
    /// Whether the patch names no field at all, so applying it changes nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.delivery.is_none()
            && self.hero_image.is_none()
            && self.events.is_none()
            && self.quiet_hours.as_ref().is_none_or(|quiet| {
                quiet.enabled.is_none() && quiet.from.is_none() && quiet.to.is_none()
            })
            && self.ntfy.as_ref().is_none_or(|ntfy| {
                ntfy.enabled.is_none()
                    && ntfy.server.is_none()
                    && ntfy.topic.is_none()
                    && ntfy.events.is_none()
            })
            && self.telegram.as_ref().is_none_or(|telegram| {
                telegram.enabled.is_none()
                    && telegram.chat_id.is_none()
                    && telegram.events.is_none()
            })
            && self
                .discord
                .as_ref()
                .is_none_or(|discord| discord.enabled.is_none() && discord.events.is_none())
    }
}

/// What a patch changed, as far as who may write and which secrets stay valid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Patched {
    /// The ntfy server differs from the stored one; its token was entered for the old server.
    pub ntfy_server_changed: bool,
    /// Where messages go changed: the ntfy server or topic, or the Telegram chat.
    pub target_changed: bool,
}

/// An id shortened for a message, so a huge value does not fill the answer.
fn clip(id: &str) -> String {
    id.chars().take(32).collect()
}

/// The events for the ids: each known, each once, in stored order.
fn events_of<'a>(
    ids: impl IntoIterator<Item = &'a str>,
    field: &'static str,
) -> Result<Vec<NotificationEvent>, FieldError> {
    let refuse = |message: String| FieldError::new(field, message);
    let mut events = BTreeSet::new();
    for id in ids {
        let event = id
            .parse::<NotificationEvent>()
            .map_err(|_| refuse(format!("`{}` is not a notification event", clip(id))))?;
        if !events.insert(event) {
            return Err(refuse(format!("`{}` is listed twice", event.as_str())));
        }
    }
    Ok(events.into_iter().collect())
}

/// `http(s)://host[:port][/path]`, no user, query or fragment.
fn check_server(server: &str) -> Result<(), String> {
    let shape =
        || String::from("must be http or https, a host, an optional port and an optional path");
    if server.len() > NTFY_SERVER_MAX {
        return Err(format!("must be at most {NTFY_SERVER_MAX} characters"));
    }
    let rest = server
        .strip_prefix("https://")
        .or_else(|| server.strip_prefix("http://"))
        .ok_or_else(shape)?;
    let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let port = if let Some(inner) = authority.strip_prefix('[') {
        let (address, after) = inner.split_once(']').ok_or_else(shape)?;
        let address_fits = !address.is_empty()
            && address
                .bytes()
                .all(|b| b.is_ascii_hexdigit() || matches!(b, b':' | b'.'));
        if !address_fits {
            return Err(shape());
        }
        if after.is_empty() {
            None
        } else {
            Some(after.strip_prefix(':').ok_or_else(shape)?)
        }
    } else {
        let (host, port) = match authority.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        };
        let host_fits = !host.is_empty()
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'));
        if !host_fits {
            return Err(shape());
        }
        port
    };
    if let Some(port) = port {
        let digits = (1..=5).contains(&port.len()) && port.bytes().all(|b| b.is_ascii_digit());
        if !digits || !matches!(port.parse::<u32>(), Ok(1..=65535)) {
            return Err(String::from("must have a port between 1 and 65535"));
        }
    }
    let path_fits = path
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'~' | b'/' | b'-'));
    if path_fits { Ok(()) } else { Err(shape()) }
}

fn topic_fits(topic: &str) -> bool {
    topic.len() <= NTFY_TOPIC_MAX
        && topic
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn chat_id_fits(chat_id: &str) -> bool {
    let digits = chat_id.strip_prefix('-').unwrap_or(chat_id);
    chat_id.is_empty()
        || ((1..=CHAT_ID_DIGITS_MAX).contains(&digits.len())
            && digits.bytes().all(|b| b.is_ascii_digit()))
}

fn set_events(
    errors: &mut Vec<FieldError>,
    field: &'static str,
    ids: Option<&Vec<String>>,
    target: &mut Vec<NotificationEvent>,
) {
    if let Some(ids) = ids {
        match events_of(ids.iter().map(String::as_str), field) {
            Ok(events) => *target = events,
            Err(error) => errors.push(error),
        }
    }
}

impl QuietHours {
    fn patched(self, patch: &QuietHoursPatch, errors: &mut Vec<FieldError>) -> Self {
        let before = errors.len();
        let mut time = |field: &'static str, text: Option<&String>, current: LocalMinute| {
            let Some(text) = text else {
                return current;
            };
            LocalMinute::parse(text).unwrap_or_else(|| {
                errors.push(FieldError::new(
                    field,
                    "must be a time as HH:MM, 00:00 to 23:59",
                ));
                current
            })
        };
        let from = time("quietHours.from", patch.from.as_ref(), self.from);
        let to = time("quietHours.to", patch.to.as_ref(), self.to);
        let named = patch.from.is_some() || patch.to.is_some();
        if named && errors.len() == before && from == to {
            let field = if patch.to.is_some() {
                "quietHours.to"
            } else {
                "quietHours.from"
            };
            errors.push(FieldError::new(
                field,
                "must differ from the other end of the quiet hours",
            ));
        }
        Self {
            enabled: patch.enabled.unwrap_or(self.enabled),
            from,
            to,
        }
    }
}

impl NotificationSettings {
    /// The settings after the patch, or every refused field.
    pub fn patched(&self, patch: &NotificationPatch) -> Result<(Self, Patched), Vec<FieldError>> {
        let mut next = self.clone();
        let mut errors = Vec::new();
        if let Some(delivery) = patch.delivery {
            next.delivery = delivery;
        }
        if let Some(hero) = patch.hero_image {
            next.hero_image = hero;
        }
        set_events(
            &mut errors,
            "events",
            patch.events.as_ref(),
            &mut next.events,
        );
        if let Some(quiet) = &patch.quiet_hours {
            next.quiet_hours = self.quiet_hours.patched(quiet, &mut errors);
        }
        if let Some(ntfy) = &patch.ntfy {
            if let Some(enabled) = ntfy.enabled {
                next.ntfy.enabled = enabled;
            }
            if let Some(server) = &ntfy.server {
                match check_server(server) {
                    Ok(()) => next.ntfy.server.clone_from(server),
                    Err(message) => errors.push(FieldError::new("ntfy.server", message)),
                }
            }
            if let Some(topic) = &ntfy.topic {
                if topic_fits(topic) {
                    next.ntfy.topic.clone_from(topic);
                } else {
                    errors.push(FieldError::new(
                        "ntfy.topic",
                        format!("must be empty or 1 to {NTFY_TOPIC_MAX} letters, digits, - or _"),
                    ));
                }
            }
            set_events(
                &mut errors,
                "ntfy.events",
                ntfy.events.as_ref(),
                &mut next.ntfy.events,
            );
        }
        if let Some(telegram) = &patch.telegram {
            if let Some(enabled) = telegram.enabled {
                next.telegram.enabled = enabled;
            }
            if let Some(chat_id) = &telegram.chat_id {
                if chat_id_fits(chat_id) {
                    next.telegram.chat_id.clone_from(chat_id);
                } else {
                    errors.push(FieldError::new(
                        "telegram.chatId",
                        format!("must be empty or a number of up to {CHAT_ID_DIGITS_MAX} digits, negative for groups"),
                    ));
                }
            }
            set_events(
                &mut errors,
                "telegram.events",
                telegram.events.as_ref(),
                &mut next.telegram.events,
            );
        }
        if let Some(discord) = &patch.discord {
            if let Some(enabled) = discord.enabled {
                next.discord.enabled = enabled;
            }
            set_events(
                &mut errors,
                "discord.events",
                discord.events.as_ref(),
                &mut next.discord.events,
            );
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        let ntfy_server_changed = next.ntfy.server != self.ntfy.server;
        let patched = Patched {
            ntfy_server_changed,
            target_changed: ntfy_server_changed
                || next.ntfy.topic != self.ntfy.topic
                || next.telegram.chat_id != self.telegram.chat_id,
        };
        Ok((next, patched))
    }
}

/// Whether the ids name known events, each once; they come back in stored order.
#[must_use]
pub fn parse_events<'a>(ids: impl IntoIterator<Item = &'a str>) -> Option<Vec<NotificationEvent>> {
    events_of(ids, "events").ok()
}

/// Whether the text is a usable ntfy server address.
#[must_use]
pub fn is_ntfy_server(server: &str) -> bool {
    check_server(server).is_ok()
}

/// Whether the text is empty or a usable ntfy topic.
#[must_use]
pub fn is_ntfy_topic(topic: &str) -> bool {
    topic_fits(topic)
}

/// Whether the text is empty or a usable Telegram chat id.
#[must_use]
pub fn is_chat_id(chat_id: &str) -> bool {
    chat_id_fits(chat_id)
}

/// Longest ntfy access token.
pub const NTFY_TOKEN_MAX: usize = 200;

const DISCORD_HOSTS: [&str; 4] = [
    "discord.com",
    "discordapp.com",
    "ptb.discord.com",
    "canary.discord.com",
];

/// The field a refused secret is named by.
const SECRET_FIELD: &str = "value";

fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_'
}

fn digits_between(text: &str, least: usize, most: usize) -> bool {
    (least..=most).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn token_between(text: &str, least: usize, most: usize) -> bool {
    (least..=most).contains(&text.len()) && text.chars().all(is_token_char)
}

fn is_telegram_token(text: &str) -> bool {
    text.split_once(':')
        .is_some_and(|(id, secret)| digits_between(id, 5, 20) && token_between(secret, 30, 80))
}

fn is_discord_webhook(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("https://") else {
        return false;
    };
    let parts: Vec<&str> = rest.split('/').collect();
    let [host, "api", "webhooks", id, token] = parts[..] else {
        return false;
    };
    DISCORD_HOSTS.contains(&host) && digits_between(id, 5, 25) && token_between(token, 20, 100)
}

fn is_ntfy_token(text: &str) -> bool {
    (1..=NTFY_TOKEN_MAX).contains(&text.len()) && text.chars().all(|c| c.is_ascii_graphic())
}

/// The secret of a notification channel; only ever held in memory and sealed in the vault.
#[derive(Clone, PartialEq, Eq)]
pub struct ChannelSecret {
    channel: RemoteChannel,
    text: String,
}

impl ChannelSecret {
    /// Checks the text against the channel's format; the refusal never repeats the text.
    pub fn parse(channel: RemoteChannel, text: &str) -> Result<Self, FieldError> {
        let text = text.trim();
        let (fits, message) = match channel {
            RemoteChannel::Telegram => (
                is_telegram_token(text),
                "must be a bot token: 5 to 20 digits, a colon, then 30 to 80 letters, digits, - or _",
            ),
            RemoteChannel::Discord => (
                is_discord_webhook(text),
                "must be a Discord webhook URL: https://discord.com/api/webhooks/<id>/<token> (also discordapp.com, ptb.discord.com or canary.discord.com)",
            ),
            RemoteChannel::Ntfy => (
                is_ntfy_token(text),
                "must be 1 to 200 printable characters without spaces",
            ),
        };
        if fits {
            Ok(Self {
                channel,
                text: text.to_owned(),
            })
        } else {
            Err(FieldError::new(SECRET_FIELD, message))
        }
    }

    #[must_use]
    pub const fn channel(&self) -> RemoteChannel {
        self.channel
    }

    /// Hands the text over, so the caller owns the one copy and can wipe it.
    #[must_use]
    pub fn into_text(self) -> String {
        self.text
    }
}

impl std::fmt::Debug for ChannelSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChannelSecret")
            .field("channel", &self.channel)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use strum::IntoEnumIterator;

    use super::*;

    #[test]
    fn channels_use_their_kebab_case_names() {
        let names: Vec<&str> = RemoteChannel::iter().map(RemoteChannel::as_str).collect();
        assert_eq!(names, ["ntfy", "telegram", "discord"]);
    }

    #[test]
    fn a_name_parses_back_and_unknown_names_fail() {
        for channel in RemoteChannel::iter() {
            assert_eq!(RemoteChannel::from_str(channel.as_str()), Ok(channel));
        }
        assert!(RemoteChannel::from_str("slack").is_err());
        assert!(RemoteChannel::from_str("Ntfy").is_err());
    }

    use NotificationEvent as Event;

    fn ids(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    fn fields(errors: &[FieldError]) -> Vec<&str> {
        errors.iter().map(|error| error.field.as_str()).collect()
    }

    fn ntfy(patch: NtfyPatch) -> NotificationPatch {
        NotificationPatch {
            ntfy: Some(patch),
            ..NotificationPatch::default()
        }
    }

    fn server(text: &str) -> NotificationPatch {
        ntfy(NtfyPatch {
            server: Some(text.to_owned()),
            ..NtfyPatch::default()
        })
    }

    fn topic(text: &str) -> NotificationPatch {
        ntfy(NtfyPatch {
            topic: Some(text.to_owned()),
            ..NtfyPatch::default()
        })
    }

    fn chat(text: &str) -> NotificationPatch {
        NotificationPatch {
            telegram: Some(TelegramPatch {
                chat_id: Some(text.to_owned()),
                ..TelegramPatch::default()
            }),
            ..NotificationPatch::default()
        }
    }

    fn quiet(from: Option<&str>, to: Option<&str>) -> NotificationPatch {
        NotificationPatch {
            quiet_hours: Some(QuietHoursPatch {
                enabled: None,
                from: from.map(str::to_owned),
                to: to.map(str::to_owned),
            }),
            ..NotificationPatch::default()
        }
    }

    fn accepted(patch: &NotificationPatch) -> bool {
        NotificationSettings::default().patched(patch).is_ok()
    }

    #[test]
    fn defaults_match_the_design() {
        let settings = NotificationSettings::default();
        assert_eq!(settings.delivery, Delivery::Desktop);
        assert!(!settings.hero_image);
        assert_eq!(settings.events, NotificationEvent::ALL);
        assert!(!settings.quiet_hours.enabled);
        assert_eq!(settings.quiet_hours.from.text(), "22:00");
        assert_eq!(settings.quiet_hours.to.text(), "07:00");
        assert_eq!(
            settings.ntfy,
            NtfySettings {
                enabled: false,
                server: String::from("https://ntfy.sh"),
                topic: String::new(),
                events: NotificationEvent::ALL.to_vec(),
            }
        );
        let remote = [
            Event::Question,
            Event::Research,
            Event::Review,
            Event::Blocked,
            Event::MergeWaiting,
            Event::Budget,
        ];
        assert_eq!(
            settings.telegram,
            TelegramSettings {
                enabled: false,
                chat_id: String::new(),
                events: remote.to_vec(),
            }
        );
        assert_eq!(
            settings.discord,
            DiscordSettings {
                enabled: false,
                events: remote.to_vec(),
            }
        );
    }

    #[test]
    fn the_ten_events_keep_their_table_order_and_names() {
        let names: Vec<&str> = NotificationEvent::ALL
            .map(NotificationEvent::as_str)
            .to_vec();
        assert_eq!(
            names,
            [
                "session-waiting",
                "session-ready",
                "question",
                "research",
                "review",
                "blocked",
                "merge-waiting",
                "merged",
                "paused",
                "budget"
            ]
        );
        let declared: Vec<_> = NotificationEvent::iter().collect();
        assert_eq!(declared, NotificationEvent::ALL);
        assert!(NotificationEvent::ALL.is_sorted());
    }

    #[test]
    fn a_time_is_exactly_hh_mm() {
        for (text, minutes) in [
            ("00:00", 0),
            ("07:05", 425),
            ("12:34", 754),
            ("23:59", 1439),
        ] {
            let parsed = LocalMinute::parse(text).unwrap();
            assert_eq!(parsed.minutes(), minutes, "{text}");
            assert_eq!(parsed.text(), text);
        }
        for text in [
            "",
            "24:00",
            "12:60",
            "7:00",
            "07:0",
            "07-00",
            "0700",
            "07:000",
            " 7:00",
            "+7:00",
            "07:00 ",
            "ab:cd",
            "\u{0667}7:00",
            "07:\u{0660}0",
        ] {
            assert_eq!(LocalMinute::parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn quiet_hours_include_from_and_leave_out_to_also_around_midnight() {
        let night = QuietHours::default();
        let minute = |text: &str| LocalMinute::parse(text).unwrap().minutes();
        for inside in ["22:00", "23:30", "00:00", "06:59"] {
            assert!(night.contains(minute(inside)), "{inside}");
        }
        for outside in ["07:00", "12:00", "21:59"] {
            assert!(!night.contains(minute(outside)), "{outside}");
        }
        let day = QuietHours {
            enabled: true,
            from: LocalMinute::parse("09:00").unwrap(),
            to: LocalMinute::parse("17:30").unwrap(),
        };
        assert!(day.contains(minute("09:00")) && day.contains(minute("17:29")));
        assert!(!day.contains(minute("17:30")) && !day.contains(minute("08:59")));
        assert!(!day.contains(minute("23:00")));
        let same = QuietHours {
            to: day.from,
            ..day
        };
        assert!(!same.contains(minute("09:00")) && !same.contains(minute("12:00")));
    }

    #[test]
    fn the_ntfy_topic_is_empty_or_one_to_sixty_four_safe_characters() {
        assert!(accepted(&topic("")));
        assert!(accepted(&topic("a")));
        assert!(accepted(&topic(&"a".repeat(64))));
        assert!(accepted(&topic("Alerts_2026-x")));
        let long = NotificationSettings::default()
            .patched(&topic(&"a".repeat(65)))
            .unwrap_err();
        assert_eq!(fields(&long), ["ntfy.topic"]);
        for bad in ["a b", "a/b", "a.b", "a?b", "\u{e4}", "a\n"] {
            assert!(!accepted(&topic(bad)), "{bad:?}");
        }
    }

    #[test]
    fn the_ntfy_server_is_a_short_http_address_without_user_query_or_fragment() {
        for good in [
            "https://ntfy.sh",
            "http://localhost:8080",
            "https://example.com/ntfy",
            "https://example.com/",
            "http://192.168.1.2:1",
            "http://[::1]:8080/x",
            "http://[2001:db8::1]",
            "https://a-b.example.com:65535/a/b_c.d~e-f",
        ] {
            assert!(accepted(&server(good)), "{good}");
        }
        for bad in [
            "",
            "ntfy.sh",
            "ftp://ntfy.sh",
            "HTTPS://ntfy.sh",
            "https://",
            "https:///path",
            "https://user@ntfy.sh",
            "https://user:pass@ntfy.sh",
            "https://ntfy.sh?x=1",
            "https://ntfy.sh/a?x=1",
            "https://ntfy.sh#top",
            "https://ntfy.sh/a#top",
            "https://ntfy.sh/a b",
            "https://nt fy.sh",
            "https://ntfy.sh:",
            "https://ntfy.sh:0",
            "https://ntfy.sh:65536",
            "https://ntfy.sh:123456",
            "https://ntfy.sh:80:80",
            "https://ntfy.sh:8o",
            "https://[]",
            "https://[::g]",
            "https://[::1",
            "https://[::1]x",
            "https://[::1]:",
            "https://\u{e4}.example",
        ] {
            let refused = NotificationSettings::default().patched(&server(bad));
            assert_eq!(fields(&refused.unwrap_err()), ["ntfy.server"], "{bad}");
        }
    }

    #[test]
    fn the_ntfy_server_stops_at_three_hundred_characters() {
        let host = |length: usize| format!("https://{}", "h".repeat(length - "https://".len()));
        assert!(accepted(&server(&host(300))));
        assert!(!accepted(&server(&host(301))));
        let path = format!("https://h/{}", "p".repeat(300 - "https://h/".len()));
        assert_eq!(path.len(), 300);
        assert!(accepted(&server(&path)));
        assert!(!accepted(&server(&format!("{path}p"))));
    }

    #[test]
    fn a_telegram_chat_id_is_empty_or_a_signed_number_of_up_to_twenty_digits() {
        let digits = "1".repeat(20);
        for good in ["", "0", "123456789", "-1001234567890", digits.as_str()] {
            assert!(accepted(&chat(good)), "{good}");
        }
        assert!(accepted(&chat(&format!("-{digits}"))));
        let long = format!("{digits}1");
        for bad in [
            long.as_str(),
            "-",
            "--1",
            "+1",
            "1.5",
            "12a",
            "@channel",
            " 1",
            "1 ",
            "\u{0661}",
        ] {
            let refused = NotificationSettings::default().patched(&chat(bad));
            assert_eq!(
                fields(&refused.unwrap_err()),
                ["telegram.chatId"],
                "{bad:?}"
            );
        }
        assert!(!accepted(&chat(&format!("-{long}"))));
    }

    #[test]
    fn an_event_list_holds_known_events_once_and_is_stored_in_table_order() {
        let patch = NotificationPatch {
            events: Some(ids(&["merged", "question", "session-waiting"])),
            ..NotificationPatch::default()
        };
        let (next, _) = NotificationSettings::default().patched(&patch).unwrap();
        assert_eq!(
            next.events,
            [Event::SessionWaiting, Event::Question, Event::Merged]
        );
        let empty = NotificationPatch {
            events: Some(Vec::new()),
            ..NotificationPatch::default()
        };
        let (next, _) = NotificationSettings::default().patched(&empty).unwrap();
        assert_eq!(next.events, []);
        assert!(!empty.is_empty());
    }

    #[test]
    fn a_bad_event_list_names_the_list_that_holds_it() {
        let unknown = ids(&["question", "sideways"]);
        let twice = ids(&["review", "question", "review"]);
        let eleven = ids(&[
            "session-waiting",
            "session-ready",
            "question",
            "research",
            "review",
            "blocked",
            "merge-waiting",
            "merged",
            "paused",
            "budget",
            "budget",
        ]);
        for list in [unknown, twice, eleven, ids(&["Question"]), ids(&[""])] {
            let patch = NotificationPatch {
                events: Some(list.clone()),
                ntfy: Some(NtfyPatch {
                    events: Some(list.clone()),
                    ..NtfyPatch::default()
                }),
                telegram: Some(TelegramPatch {
                    events: Some(list.clone()),
                    ..TelegramPatch::default()
                }),
                discord: Some(DiscordPatch {
                    events: Some(list.clone()),
                    ..DiscordPatch::default()
                }),
                ..NotificationPatch::default()
            };
            let refused = NotificationSettings::default().patched(&patch).unwrap_err();
            assert_eq!(
                fields(&refused),
                ["events", "ntfy.events", "telegram.events", "discord.events"],
                "{list:?}"
            );
        }
    }

    #[test]
    fn an_event_message_does_not_echo_a_huge_value() {
        let patch = NotificationPatch {
            events: Some(vec!["x".repeat(10_000)]),
            ..NotificationPatch::default()
        };
        let refused = NotificationSettings::default().patched(&patch).unwrap_err();
        assert!(refused[0].message.len() < 100, "{}", refused[0].message);
    }

    #[test]
    fn quiet_hours_take_both_ends_and_refuse_equal_or_malformed_times() {
        let (next, _) = NotificationSettings::default()
            .patched(&quiet(Some("23:15"), Some("06:45")))
            .unwrap();
        assert_eq!(next.quiet_hours.from.text(), "23:15");
        assert_eq!(next.quiet_hours.to.text(), "06:45");
        let (only_to, _) = NotificationSettings::default()
            .patched(&quiet(None, Some("08:00")))
            .unwrap();
        assert_eq!(only_to.quiet_hours.from.text(), "22:00");

        let refused = |patch| NotificationSettings::default().patched(&patch).unwrap_err();
        assert_eq!(
            fields(&refused(quiet(Some("10:00"), Some("10:00")))),
            ["quietHours.to"]
        );
        assert_eq!(
            fields(&refused(quiet(Some("07:00"), None))),
            ["quietHours.from"]
        );
        assert_eq!(
            fields(&refused(quiet(None, Some("22:00")))),
            ["quietHours.to"]
        );
        assert_eq!(
            fields(&refused(quiet(Some("24:00"), Some("7:00")))),
            ["quietHours.from", "quietHours.to"]
        );
        assert_eq!(
            fields(&refused(quiet(Some("nine"), None))),
            ["quietHours.from"]
        );
    }

    #[test]
    fn equal_quiet_hours_are_refused_whatever_else_is_wrong() {
        let patch = NotificationPatch {
            events: Some(ids(&["sideways"])),
            ..quiet(Some("10:00"), Some("10:00"))
        };
        let refused = NotificationSettings::default().patched(&patch).unwrap_err();
        assert_eq!(fields(&refused), ["events", "quietHours.to"]);
    }

    #[test]
    fn a_patch_changes_only_the_fields_it_names_and_reports_every_refusal_at_once() {
        let patch = NotificationPatch {
            delivery: Some(Delivery::Browser),
            hero_image: Some(true),
            quiet_hours: Some(QuietHoursPatch {
                enabled: Some(true),
                ..QuietHoursPatch::default()
            }),
            ntfy: Some(NtfyPatch {
                enabled: Some(true),
                topic: Some(String::from("alerts")),
                ..NtfyPatch::default()
            }),
            discord: Some(DiscordPatch {
                enabled: Some(true),
                events: Some(ids(&["merged"])),
            }),
            ..NotificationPatch::default()
        };
        let (next, _) = NotificationSettings::default().patched(&patch).unwrap();
        let defaults = NotificationSettings::default();
        assert_eq!(next.delivery, Delivery::Browser);
        assert!(next.hero_image && next.quiet_hours.enabled);
        assert_eq!(next.quiet_hours.from, defaults.quiet_hours.from);
        assert!(next.ntfy.enabled);
        assert_eq!(next.ntfy.topic, "alerts");
        assert_eq!(next.ntfy.server, defaults.ntfy.server);
        assert_eq!(next.ntfy.events, defaults.ntfy.events);
        assert_eq!(next.discord.events, [Event::Merged]);
        assert_eq!(next.telegram, defaults.telegram);
        assert_eq!(next.events, defaults.events);

        let bad = NotificationPatch {
            ntfy: Some(NtfyPatch {
                server: Some(String::from("nope")),
                topic: Some(String::from("a b")),
                events: Some(ids(&["x"])),
                ..NtfyPatch::default()
            }),
            telegram: Some(TelegramPatch {
                chat_id: Some(String::from("abc")),
                ..TelegramPatch::default()
            }),
            ..NotificationPatch::default()
        };
        let refused = defaults.patched(&bad).unwrap_err();
        assert_eq!(
            fields(&refused),
            [
                "ntfy.server",
                "ntfy.topic",
                "ntfy.events",
                "telegram.chatId"
            ]
        );
    }

    #[test]
    fn the_report_names_a_changed_server_and_a_changed_target_only_when_the_value_differs() {
        let mut settings = NotificationSettings::default();
        settings.ntfy.server = String::from("https://ntfy.example.org");
        settings.ntfy.topic = String::from("alerts");
        settings.telegram.chat_id = String::from("42");
        let report = |patch: &NotificationPatch| settings.patched(patch).unwrap().1;
        let nothing = Patched {
            ntfy_server_changed: false,
            target_changed: false,
        };

        assert_eq!(report(&server("https://ntfy.example.org")), nothing);
        assert_eq!(report(&topic("alerts")), nothing);
        assert_eq!(report(&chat("42")), nothing);
        assert_eq!(report(&NotificationPatch::default()), nothing);
        let enabled = NotificationPatch {
            delivery: Some(Delivery::Off),
            discord: Some(DiscordPatch {
                enabled: Some(true),
                events: None,
            }),
            ..ntfy(NtfyPatch {
                enabled: Some(true),
                events: Some(Vec::new()),
                ..NtfyPatch::default()
            })
        };
        assert_eq!(report(&enabled), nothing);

        assert_eq!(
            report(&server("https://ntfy.example.org/")),
            Patched {
                ntfy_server_changed: true,
                target_changed: true
            }
        );
        let target_only = Patched {
            ntfy_server_changed: false,
            target_changed: true,
        };
        assert_eq!(report(&topic("other")), target_only);
        assert_eq!(report(&topic("")), target_only);
        assert_eq!(report(&chat("-7")), target_only);
        assert_eq!(report(&chat("")), target_only);
    }

    #[test]
    fn a_patch_without_a_field_is_empty() {
        assert!(NotificationPatch::default().is_empty());
        let nested = NotificationPatch {
            quiet_hours: Some(QuietHoursPatch::default()),
            ntfy: Some(NtfyPatch::default()),
            telegram: Some(TelegramPatch::default()),
            discord: Some(DiscordPatch::default()),
            ..NotificationPatch::default()
        };
        assert!(nested.is_empty());
        let named = [
            NotificationPatch {
                delivery: Some(Delivery::Off),
                ..NotificationPatch::default()
            },
            NotificationPatch {
                hero_image: Some(false),
                ..NotificationPatch::default()
            },
            NotificationPatch {
                events: Some(Vec::new()),
                ..NotificationPatch::default()
            },
            quiet(Some("10:00"), None),
            quiet(None, Some("10:00")),
            NotificationPatch {
                quiet_hours: Some(QuietHoursPatch {
                    enabled: Some(false),
                    ..QuietHoursPatch::default()
                }),
                ..NotificationPatch::default()
            },
            server("https://a.b"),
            topic(""),
            ntfy(NtfyPatch {
                enabled: Some(false),
                ..NtfyPatch::default()
            }),
            ntfy(NtfyPatch {
                events: Some(Vec::new()),
                ..NtfyPatch::default()
            }),
            chat(""),
            NotificationPatch {
                telegram: Some(TelegramPatch {
                    enabled: Some(true),
                    ..TelegramPatch::default()
                }),
                ..NotificationPatch::default()
            },
            NotificationPatch {
                telegram: Some(TelegramPatch {
                    events: Some(Vec::new()),
                    ..TelegramPatch::default()
                }),
                ..NotificationPatch::default()
            },
            NotificationPatch {
                discord: Some(DiscordPatch {
                    enabled: Some(false),
                    events: None,
                }),
                ..NotificationPatch::default()
            },
            NotificationPatch {
                discord: Some(DiscordPatch {
                    enabled: None,
                    events: Some(Vec::new()),
                }),
                ..NotificationPatch::default()
            },
        ];
        for (at, patch) in named.iter().enumerate() {
            assert!(!patch.is_empty(), "{at}");
        }
    }

    fn telegram_token(id: usize, secret: usize) -> String {
        format!("{}:{}", "1".repeat(id), "a".repeat(secret))
    }

    fn webhook(host: &str, id: usize, token: usize) -> String {
        format!(
            "https://{host}/api/webhooks/{}/{}",
            "7".repeat(id),
            "T".repeat(token)
        )
    }

    fn secret_fits(channel: RemoteChannel, text: &str) -> bool {
        ChannelSecret::parse(channel, text).is_ok()
    }

    #[test]
    fn a_telegram_token_holds_its_id_and_secret_at_the_limits() {
        let ok = |id, secret| secret_fits(RemoteChannel::Telegram, &telegram_token(id, secret));
        assert!(ok(5, 30));
        assert!(ok(20, 80));
        assert!(!ok(4, 30), "id one short");
        assert!(!ok(21, 30), "id one long");
        assert!(!ok(5, 29), "secret one short");
        assert!(!ok(5, 81), "secret one long");
        let telegram = |text: &str| secret_fits(RemoteChannel::Telegram, text);
        assert!(telegram(&format!("12345:{}-_Z9", "a".repeat(30))));
        assert!(!telegram(&"1".repeat(40)), "no colon");
        assert!(
            !telegram(&format!("12345:{}:b", "a".repeat(30))),
            "second colon"
        );
        assert!(
            !telegram(&format!("12a45:{}", "a".repeat(30))),
            "letter in the id"
        );
        assert!(
            !telegram(&format!("12345:{}!", "a".repeat(30))),
            "bad character"
        );
        assert!(!telegram(""));
    }

    #[test]
    fn a_discord_webhook_names_a_discord_host_and_holds_its_id_and_token_at_the_limits() {
        let ok =
            |host: &str, id, token| secret_fits(RemoteChannel::Discord, &webhook(host, id, token));
        for host in DISCORD_HOSTS {
            assert!(ok(host, 5, 20), "{host}");
        }
        assert!(ok("discord.com", 25, 100));
        assert!(!ok("discord.com", 4, 20), "id one short");
        assert!(!ok("discord.com", 26, 20), "id one long");
        assert!(!ok("discord.com", 5, 19), "token one short");
        assert!(!ok("discord.com", 5, 101), "token one long");
        for host in [
            "discord.com.evil.example",
            "evil.example",
            "xdiscord.com",
            "discord.com@evil.example",
            "discord.com:443",
            "Discord.com",
            "cdn.discordapp.com",
        ] {
            assert!(!ok(host, 5, 20), "{host}");
        }
    }

    #[test]
    fn a_discord_webhook_has_no_other_scheme_path_or_tail() {
        let good = webhook("discord.com", 18, 68);
        let discord = |text: &str| secret_fits(RemoteChannel::Discord, text);
        assert!(discord(&good));
        assert!(!discord(&good.replace("https", "http")));
        assert!(!discord(&format!("{good}/")));
        assert!(!discord(&format!("{good}?wait=true")));
        assert!(!discord(&format!("{good}#x")));
        assert!(!discord(&good.replace("/webhooks/", "/hooks/")));
        assert!(!discord(&good.replace("/api/", "/v9/")));
        assert!(!discord(&good.replace("7777", "77a7")), "letter in the id");
        assert!(
            !discord(&format!("{good}!")),
            "bad character after the token"
        );
    }

    #[test]
    fn an_ntfy_token_is_one_to_200_printable_characters_without_spaces() {
        let ntfy = |text: &str| secret_fits(RemoteChannel::Ntfy, text);
        assert!(ntfy("t"));
        assert!(ntfy(&"k".repeat(NTFY_TOKEN_MAX)));
        assert!(!ntfy(&"k".repeat(NTFY_TOKEN_MAX + 1)));
        assert!(!ntfy(""));
        assert!(!ntfy("   "));
        assert!(!ntfy("tk abc"), "inner space");
        assert!(!ntfy("tk\tabc"), "inner tab");
        assert!(!ntfy("tk\u{e9}abc"), "not ASCII");
        assert!(!ntfy("tk\u{7f}abc"), "control character");
        assert!(ntfy("tk_AbC-0.9~!"), "other printable characters");
    }

    #[test]
    fn a_pasted_secret_loses_the_whitespace_around_it() {
        let secret = ChannelSecret::parse(RemoteChannel::Ntfy, "  tk_abc\n").unwrap();
        assert_eq!(secret.channel(), RemoteChannel::Ntfy);
        assert_eq!(secret.into_text(), "tk_abc");
    }

    #[test]
    fn the_format_belongs_to_the_channel() {
        let token = telegram_token(10, 35);
        assert!(secret_fits(RemoteChannel::Telegram, &token));
        assert!(!secret_fits(RemoteChannel::Discord, &token));
        let hook = webhook("discord.com", 18, 68);
        assert!(secret_fits(RemoteChannel::Discord, &hook));
        assert!(!secret_fits(RemoteChannel::Telegram, &hook));
    }

    #[test]
    fn a_refusal_names_the_value_field_and_never_repeats_the_text() {
        let probes = [
            (RemoteChannel::Telegram, "SECRET-probe-123"),
            (
                RemoteChannel::Discord,
                "https://discord.com.evil.example/api/webhooks/12345/SECRET-probe-123",
            ),
            (RemoteChannel::Ntfy, "SECRET probe 123"),
        ];
        for (channel, text) in probes {
            let error = ChannelSecret::parse(channel, text).unwrap_err();
            assert_eq!(error.field, "value");
            assert!(!error.message.contains("SECRET"), "{}", error.message);
            assert!(error.message.is_ascii());
        }
    }

    #[test]
    fn a_channel_secret_never_shows_in_debug_output() {
        let secret = ChannelSecret::parse(RemoteChannel::Ntfy, "tk_very_secret").unwrap();
        let shown = format!("{secret:?}");
        assert!(!shown.contains("very_secret"), "{shown}");
        assert!(shown.contains("Ntfy"), "{shown}");
    }
}
