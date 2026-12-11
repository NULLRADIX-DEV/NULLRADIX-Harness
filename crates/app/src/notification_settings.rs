//! The notification settings row: read with a fallback per field, patched in one transaction.

use std::sync::Arc;

use async_trait::async_trait;
use std::str::FromStr;

use nullradix_domain::{
    ChannelSecret, FieldError, NotificationPatch, NotificationSettings, RemoteChannel, Timestamp,
    Version,
};
use serde_json::Value;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::auth::CommandRefusal;
use crate::notification_row;
use crate::notifications::redact::redact;
use crate::secrets::repository::ChannelSecretWrite;
use crate::secrets::service::{SecretVault, vault_changed};
use crate::settings_problems as problems;
use crate::{AppError, Change, ChangeSignal, Clock, FieldProblem};

/// Key of the row in the settings table.
pub const NOTIFICATIONS_KEY: &str = "notifications";

/// Entity id of the notification settings row in the change feed; the feed takes only UUIDs.
pub const NOTIFICATIONS_FEED_ID: Uuid = Uuid::from_u128(0x6e75_6c6c_7261_6469_7800_6e6f_7469_6679);

/// The stored row: its JSON and its version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredNotifications {
    pub text: String,
    pub version: Version,
}

/// The next stored text, and whether the ntfy token goes with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edited {
    pub text: String,
    pub drop_ntfy_token: bool,
}

/// The next stored row from the current text, none until the first save.
pub type Edit<'a> = dyn Fn(Option<&str>) -> Result<Edited, AppError> + Send + Sync + 'a;

#[async_trait]
pub trait NotificationSettingsRepository: Send + Sync {
    /// The row, none until something saved it.
    async fn read(&self) -> Result<Option<StoredNotifications>, AppError>;
    /// Writes what `edit` answers and records the change, none when equal; drops the token with it.
    async fn edit(
        &self,
        edit: &Edit<'_>,
        at: Timestamp,
    ) -> Result<(StoredNotifications, Option<Change>), AppError>;
}

/// One chat a Telegram bot saw lately; the id is text, as group ids are negative and long.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelegramChat {
    pub id: String,
    pub title: String,
}

/// Asks Telegram which chats a bot saw lately; an error says why it could not, without the token.
#[async_trait]
pub trait TelegramChats: Send + Sync {
    async fn recent_chats(&self, token: &str) -> Result<Vec<TelegramChat>, String>;
}

/// Longest failure text a chat listing answers.
const FAILURE_MAX: usize = 300;

/// Who asks for a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsWriter {
    /// The person in the app.
    Person,
    /// A token holder; agents never get this far.
    Other,
}

/// The settings as they read now, with what the vault holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationState {
    pub settings: NotificationSettings,
    /// False while nothing was ever saved.
    pub saved: bool,
    /// The channels that hold a sealed secret.
    pub secrets: Vec<RemoteChannel>,
}

impl NotificationState {
    #[must_use]
    pub fn has_secret(&self, channel: RemoteChannel) -> bool {
        self.secrets.contains(&channel)
    }

    /// Whether the channel is switched on and has everything it needs to send.
    #[must_use]
    pub fn ready(&self, channel: RemoteChannel) -> bool {
        let settings = &self.settings;
        match channel {
            RemoteChannel::Ntfy => settings.ntfy.enabled && !settings.ntfy.topic.is_empty(),
            RemoteChannel::Telegram => {
                settings.telegram.enabled
                    && !settings.telegram.chat_id.is_empty()
                    && self.has_secret(channel)
            }
            RemoteChannel::Discord => settings.discord.enabled && self.has_secret(channel),
        }
    }
}

/// A token tried to change where messages go; only the person in the app may.
#[must_use]
pub fn target_needs_person() -> AppError {
    AppError::forbidden(
        "notification-target-needs-person",
        "only the person in the app can change the ntfy server or topic or the Telegram chat",
    )
}

fn channel_named(name: &str) -> Result<RemoteChannel, AppError> {
    RemoteChannel::from_str(name).map_err(|_| {
        AppError::not_found(
            "notification-channel-not-found",
            "there is no such notification channel; use ntfy, telegram or discord",
        )
    })
}

fn secret_invalid(error: FieldError) -> AppError {
    AppError::invalid(
        "notification-secret-invalid",
        "the secret does not have the format of the channel",
    )
    .with_fields(vec![FieldProblem {
        field: error.field,
        message: error.message,
    }])
}

fn settings_changed() -> AppError {
    AppError::conflict(
        "version-conflict",
        "the notification settings changed meanwhile; try again",
    )
}

const INVALID: &str = "the notification settings are not valid";

/// A present `null` is refused: a field is set or left out.
#[must_use]
pub fn null_refused(fields: &[&str]) -> AppError {
    problems::null_refused(INVALID, fields)
}

fn refused(errors: Vec<FieldError>) -> AppError {
    problems::refused(INVALID, errors)
}

/// Reads the stored text; the flag is set when the stored ntfy server reads as the default.
fn read_row(text: Option<&str>) -> (NotificationSettings, bool) {
    let Some(text) = text else {
        return (NotificationSettings::default(), false);
    };
    let stored = serde_json::from_str::<Value>(text).unwrap_or(Value::Null);
    let (settings, reset) = notification_row::normalize(&stored);
    let server_lost = reset
        .iter()
        .any(|field| matches!(*field, "ntfy.server" | "ntfy" | "row"));
    for field in reset {
        tracing::warn!(
            key = NOTIFICATIONS_KEY,
            field,
            "a stored notification setting is not valid and reads as its default"
        );
    }
    (settings, server_lost)
}

fn settings_of(text: Option<&str>) -> NotificationSettings {
    read_row(text).0
}

pub struct NotificationSettingsService {
    repository: Arc<dyn NotificationSettingsRepository>,
    vault: Arc<SecretVault>,
    clock: Arc<dyn Clock>,
    signal: ChangeSignal,
    chats: Option<Arc<dyn TelegramChats>>,
}

impl std::fmt::Debug for NotificationSettingsService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NotificationSettingsService")
            .finish_non_exhaustive()
    }
}

impl NotificationSettingsService {
    #[must_use]
    pub fn new(
        repository: Arc<dyn NotificationSettingsRepository>,
        vault: Arc<SecretVault>,
        clock: Arc<dyn Clock>,
        signal: ChangeSignal,
    ) -> Self {
        Self {
            repository,
            vault,
            clock,
            signal,
            chats: None,
        }
    }

    /// Lets the service list the chats of the Telegram bot; call before the service is shared.
    #[must_use]
    pub fn with_telegram_chats(mut self, chats: Arc<dyn TelegramChats>) -> Self {
        self.chats = Some(chats);
        self
    }

    async fn state_of(&self, stored: Option<&str>) -> Result<NotificationState, AppError> {
        Ok(NotificationState {
            settings: settings_of(stored),
            saved: stored.is_some(),
            secrets: self.vault.channels().await?,
        })
    }

    pub async fn state(&self) -> Result<NotificationState, AppError> {
        let stored = self.repository.read().await?;
        self.state_of(stored.as_ref().map(|row| row.text.as_str()))
            .await
    }

    /// Applies the patch to what is stored right now, so two writers of different fields keep both.
    pub async fn patch(
        &self,
        patch: &NotificationPatch,
        writer: SettingsWriter,
    ) -> Result<NotificationState, AppError> {
        // nothing to save must not make the settings look saved
        if patch.is_empty() {
            return self.state().await;
        }
        let edit = |text: Option<&str>| {
            let (current, server_lost) = read_row(text);
            let (next, patched) = current.patched(patch).map_err(refused)?;
            if patched.target_changed && writer != SettingsWriter::Person {
                return Err(target_needs_person());
            }
            // the token was entered for the server that was stored, so it goes with a lost one
            Ok(Edited {
                text: notification_row::to_value(&next).to_string(),
                drop_ntfy_token: patched.ntfy_server_changed || server_lost,
            })
        };
        let (stored, change) = self.repository.edit(&edit, self.clock.now()).await?;
        if let Some(change) = change {
            self.signal.notify(&change);
        }
        self.state_of(Some(&stored.text)).await
    }

    /// The chats the Telegram bot saw lately, newest first; the person picks the chat id from them.
    pub async fn telegram_chats(&self) -> Result<Vec<TelegramChat>, AppError> {
        let not_ready = |reason: &str| AppError::conflict("notification-channel-not-ready", reason);
        let Some(token) = self.vault.reveal_channel(RemoteChannel::Telegram).await? else {
            return Err(not_ready("Telegram has no bot token"));
        };
        let Some(chats) = &self.chats else {
            return Err(not_ready("Telegram is not available on this machine"));
        };
        let token = String::from_utf8_lossy(token.expose()).into_owned();
        chats.recent_chats(&token).await.map_err(|text| {
            let text: String = redact(&text, &token).chars().take(FAILURE_MAX).collect();
            AppError::bad_gateway("notification-failed", text)
        })
    }

    /// Seals the secret of a channel; `refusal` comes first, before anything is read.
    pub async fn set_secret(
        &self,
        channel: &str,
        value: &str,
        refusal: Option<CommandRefusal>,
    ) -> Result<(), AppError> {
        if let Some(refusal) = refusal {
            return Err(refusal.error(&["value"]));
        }
        let channel = channel_named(channel)?;
        let secret = ChannelSecret::parse(channel, value).map_err(secret_invalid)?;
        let plaintext = Zeroizing::new(secret.into_text());
        let expected = self.repository.read().await?.map(|row| row.version);
        match self
            .vault
            .put_channel(channel, plaintext.as_bytes(), expected)
            .await?
        {
            ChannelSecretWrite::Applied(change) => {
                self.signal.notify(&change);
                Ok(())
            }
            ChannelSecretWrite::Stale => Err(settings_changed()),
            ChannelSecretWrite::Absent => Err(AppError::internal(std::io::Error::other(
                "a stored channel secret was not found",
            ))),
            ChannelSecretWrite::VaultChanged => Err(vault_changed()),
        }
    }

    /// Removes the secret of a channel, as `set_secret` guards; one that is not there stays absent.
    pub async fn clear_secret(
        &self,
        channel: &str,
        refusal: Option<CommandRefusal>,
    ) -> Result<(), AppError> {
        if let Some(refusal) = refusal {
            return Err(refusal.error(&["value"]));
        }
        let channel = channel_named(channel)?;
        let expected = self.repository.read().await?.map(|row| row.version);
        match self.vault.delete_channel(channel, expected).await? {
            ChannelSecretWrite::Applied(change) => {
                self.signal.notify(&change);
                Ok(())
            }
            ChannelSecretWrite::Absent => Ok(()),
            ChannelSecretWrite::Stale => Err(settings_changed()),
            ChannelSecretWrite::VaultChanged => Err(vault_changed()),
        }
    }
}

#[cfg(test)]
mod tests {
    use nullradix_domain::{Delivery, NotificationEvent};

    use super::*;

    fn state(settings: NotificationSettings, secrets: &[RemoteChannel]) -> NotificationState {
        NotificationState {
            settings,
            saved: true,
            secrets: secrets.to_vec(),
        }
    }

    fn enabled() -> NotificationSettings {
        let mut settings = NotificationSettings::default();
        settings.ntfy.enabled = true;
        settings.ntfy.topic = String::from("alerts");
        settings.telegram.enabled = true;
        settings.telegram.chat_id = String::from("42");
        settings.discord.enabled = true;
        settings
    }

    #[test]
    fn ntfy_is_ready_when_enabled_with_a_topic_and_needs_no_token() {
        let ready = |settings| state(settings, &[]).ready(RemoteChannel::Ntfy);
        assert!(ready(enabled()));
        let mut off = enabled();
        off.ntfy.enabled = false;
        assert!(!ready(off));
        let mut no_topic = enabled();
        no_topic.ntfy.topic.clear();
        assert!(!ready(no_topic));
        assert!(!ready(NotificationSettings::default()));
    }

    #[test]
    fn telegram_is_ready_when_enabled_with_a_chat_and_a_token() {
        let ready = |settings, secrets: &[RemoteChannel]| {
            state(settings, secrets).ready(RemoteChannel::Telegram)
        };
        assert!(ready(enabled(), &[RemoteChannel::Telegram]));
        assert!(!ready(enabled(), &[]), "no token");
        assert!(
            !ready(enabled(), &[RemoteChannel::Ntfy, RemoteChannel::Discord]),
            "the secret of another channel is not its token"
        );
        let mut off = enabled();
        off.telegram.enabled = false;
        assert!(!ready(off, &[RemoteChannel::Telegram]));
        let mut no_chat = enabled();
        no_chat.telegram.chat_id.clear();
        assert!(!ready(no_chat, &[RemoteChannel::Telegram]));
    }

    #[test]
    fn discord_is_ready_when_enabled_with_a_webhook() {
        let ready = |settings, secrets: &[RemoteChannel]| {
            state(settings, secrets).ready(RemoteChannel::Discord)
        };
        assert!(ready(enabled(), &[RemoteChannel::Discord]));
        assert!(!ready(enabled(), &[]), "no webhook");
        assert!(!ready(enabled(), &[RemoteChannel::Telegram]));
        let mut off = enabled();
        off.discord.enabled = false;
        assert!(!ready(off, &[RemoteChannel::Discord]));
    }

    #[test]
    fn a_secret_is_told_apart_per_channel() {
        let state = state(
            NotificationSettings::default(),
            &[RemoteChannel::Ntfy, RemoteChannel::Discord],
        );
        assert!(state.has_secret(RemoteChannel::Ntfy));
        assert!(!state.has_secret(RemoteChannel::Telegram));
        assert!(state.has_secret(RemoteChannel::Discord));
    }

    #[test]
    fn nothing_stored_reads_as_the_defaults_and_junk_does_too() {
        assert_eq!(settings_of(None), NotificationSettings::default());
        for junk in ["", "{", "[]", "null", "7", "{}"] {
            assert_eq!(
                settings_of(Some(junk)),
                NotificationSettings::default(),
                "{junk}"
            );
        }
    }

    #[test]
    fn a_valid_field_next_to_bad_ones_stays() {
        let text = r#"{"delivery": "browser", "heroImage": 1, "events": ["budget", "nope"]}"#;
        let read = settings_of(Some(text));
        assert_eq!(read.delivery, Delivery::Browser);
        assert!(!read.hero_image);
        assert_eq!(read.events, NotificationEvent::ALL);
    }

    #[test]
    fn a_null_is_refused_naming_every_field() {
        let refused = null_refused(&["delivery", "ntfy.server"]);
        assert_eq!(refused.code(), "settings-invalid");
        let names: Vec<_> = refused
            .fields()
            .iter()
            .map(|field| field.field.as_str())
            .collect();
        assert_eq!(names, ["delivery", "ntfy.server"]);
    }
}
