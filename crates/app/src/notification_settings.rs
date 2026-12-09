//! The notification settings row: read with a fallback per field, patched in one transaction.

use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::{
    FieldError, NotificationPatch, NotificationSettings, RemoteChannel, Timestamp, Version,
};
use serde_json::Value;

use crate::notification_row;
use crate::secrets::service::SecretVault;
use crate::{AppError, Change, ChangeSignal, Clock, FieldProblem};

pub use crate::secrets::repository::NOTIFICATIONS_FEED_ID;

/// Key of the row in the settings table.
pub const NOTIFICATIONS_KEY: &str = "notifications";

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

fn settings_invalid(fields: Vec<FieldProblem>) -> AppError {
    AppError::invalid(
        "settings-invalid",
        "the notification settings are not valid",
    )
    .with_fields(fields)
}

/// A present `null` is refused: a field is set or left out.
#[must_use]
pub fn null_refused(fields: &[&str]) -> AppError {
    settings_invalid(
        fields
            .iter()
            .map(|field| FieldProblem {
                field: (*field).to_owned(),
                message: String::from("must not be null; leave the field out to keep it"),
            })
            .collect(),
    )
}

fn refused(errors: Vec<FieldError>) -> AppError {
    settings_invalid(
        errors
            .into_iter()
            .map(|error| FieldProblem {
                field: error.field,
                message: error.message,
            })
            .collect(),
    )
}

/// Reads the stored text: an invalid field reads as default and is logged by name only.
fn settings_of(text: Option<&str>) -> NotificationSettings {
    let Some(text) = text else {
        return NotificationSettings::default();
    };
    let stored = serde_json::from_str::<Value>(text).unwrap_or(Value::Null);
    let (settings, reset) = notification_row::normalize(&stored);
    for field in reset {
        tracing::warn!(
            key = NOTIFICATIONS_KEY,
            field,
            "a stored notification setting is not valid and reads as its default"
        );
    }
    settings
}

pub struct NotificationSettingsService {
    repository: Arc<dyn NotificationSettingsRepository>,
    vault: Arc<SecretVault>,
    clock: Arc<dyn Clock>,
    signal: ChangeSignal,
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
        }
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
            let (next, patched) = settings_of(text).patched(patch).map_err(refused)?;
            if patched.target_changed && writer != SettingsWriter::Person {
                return Err(target_needs_person());
            }
            Ok(Edited {
                text: notification_row::to_value(&next).to_string(),
                drop_ntfy_token: patched.ntfy_server_changed,
            })
        };
        let (stored, change) = self.repository.edit(&edit, self.clock.now()).await?;
        if let Some(change) = change {
            self.signal.notify(&change);
        }
        self.state_of(Some(&stored.text)).await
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
