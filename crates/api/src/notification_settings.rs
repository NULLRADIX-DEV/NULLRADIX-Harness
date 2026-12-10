//! The notification settings of the installation: delivery, events, quiet hours and the channels.

use std::fmt;

use axum::Json;
use axum::extract::{Extension, State};
use axum::http::StatusCode;
use nullradix_app::auth::{Principal, decision_needs_person};
use nullradix_app::notification_settings::{NotificationState, SettingsWriter, null_refused};
use nullradix_domain::{
    Delivery, DiscordPatch, NotificationEvent, NotificationPatch, NtfyPatch, QuietHoursPatch,
    RemoteChannel, TelegramPatch,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::auth::{AgentContext, command_writer, is_person, refuse_agent};
use crate::tickets::present;
use crate::{ApiError, ApiJson, ApiPath, ApiState, Problem, SecretJson};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum DeliveryDto {
    Off,
    Desktop,
    Browser,
}

impl From<Delivery> for DeliveryDto {
    fn from(delivery: Delivery) -> Self {
        match delivery {
            Delivery::Off => Self::Off,
            Delivery::Desktop => Self::Desktop,
            Delivery::Browser => Self::Browser,
        }
    }
}

impl From<DeliveryDto> for Delivery {
    fn from(delivery: DeliveryDto) -> Self {
        match delivery {
            DeliveryDto::Off => Self::Off,
            DeliveryDto::Desktop => Self::Desktop,
            DeliveryDto::Browser => Self::Browser,
        }
    }
}

/// Something worth a notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum NotificationEventDto {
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

impl From<NotificationEvent> for NotificationEventDto {
    fn from(event: NotificationEvent) -> Self {
        match event {
            NotificationEvent::SessionWaiting => Self::SessionWaiting,
            NotificationEvent::SessionReady => Self::SessionReady,
            NotificationEvent::Question => Self::Question,
            NotificationEvent::Research => Self::Research,
            NotificationEvent::Review => Self::Review,
            NotificationEvent::Blocked => Self::Blocked,
            NotificationEvent::MergeWaiting => Self::MergeWaiting,
            NotificationEvent::Merged => Self::Merged,
            NotificationEvent::Paused => Self::Paused,
            NotificationEvent::Budget => Self::Budget,
        }
    }
}

fn events(events: &[NotificationEvent]) -> Vec<NotificationEventDto> {
    events.iter().copied().map(Into::into).collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct QuietHoursDto {
    pub enabled: bool,
    /// Local time as `HH:MM`, included.
    pub from: String,
    /// Local time as `HH:MM`, left out; earlier than `from` means over midnight.
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NtfyDto {
    pub enabled: bool,
    pub server: String,
    pub topic: String,
    pub events: Vec<NotificationEventDto>,
    /// An access token is stored; the token itself is never shown.
    pub has_token: bool,
    /// Switched on with a topic.
    pub ready: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TelegramDto {
    pub enabled: bool,
    pub chat_id: String,
    pub events: Vec<NotificationEventDto>,
    /// A bot token is stored; the token itself is never shown.
    pub has_token: bool,
    /// Switched on with a chat id and a token.
    pub ready: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiscordDto {
    pub enabled: bool,
    pub events: Vec<NotificationEventDto>,
    /// A webhook URL is stored; the URL itself is never shown.
    pub has_webhook: bool,
    /// Switched on with a webhook.
    pub ready: bool,
}

/// Every notification setting, with defaults filled in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NotificationSettingsDto {
    pub delivery: DeliveryDto,
    /// A large image for waiting sessions, Windows only.
    pub hero_image: bool,
    /// What desktop or browser shows.
    pub events: Vec<NotificationEventDto>,
    /// Applies to ntfy, Telegram and Discord only.
    pub quiet_hours: QuietHoursDto,
    pub ntfy: NtfyDto,
    pub telegram: TelegramDto,
    pub discord: DiscordDto,
    /// False while nothing was ever saved.
    pub saved: bool,
}

impl From<NotificationState> for NotificationSettingsDto {
    fn from(state: NotificationState) -> Self {
        let ready = |channel| state.ready(channel);
        let has = |channel| state.has_secret(channel);
        let settings = &state.settings;
        Self {
            delivery: settings.delivery.into(),
            hero_image: settings.hero_image,
            events: events(&settings.events),
            quiet_hours: QuietHoursDto {
                enabled: settings.quiet_hours.enabled,
                from: settings.quiet_hours.from.text(),
                to: settings.quiet_hours.to.text(),
            },
            ntfy: NtfyDto {
                enabled: settings.ntfy.enabled,
                server: settings.ntfy.server.clone(),
                topic: settings.ntfy.topic.clone(),
                events: events(&settings.ntfy.events),
                has_token: has(RemoteChannel::Ntfy),
                ready: ready(RemoteChannel::Ntfy),
            },
            telegram: TelegramDto {
                enabled: settings.telegram.enabled,
                chat_id: settings.telegram.chat_id.clone(),
                events: events(&settings.telegram.events),
                has_token: has(RemoteChannel::Telegram),
                ready: ready(RemoteChannel::Telegram),
            },
            discord: DiscordDto {
                enabled: settings.discord.enabled,
                events: events(&settings.discord.events),
                has_webhook: has(RemoteChannel::Discord),
                ready: ready(RemoteChannel::Discord),
            },
            saved: state.saved,
        }
    }
}

/// Quiet hours to change; the others stay.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateQuietHours {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<bool>)]
    pub enabled: Option<Option<bool>>,
    /// Local time as `HH:MM`.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<String>)]
    pub from: Option<Option<String>>,
    /// Local time as `HH:MM`; not the same as `from`.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<String>)]
    pub to: Option<Option<String>>,
}

impl UpdateQuietHours {
    fn nulls(&self) -> Vec<&'static str> {
        [
            (
                "quietHours.enabled",
                self.enabled.as_ref().is_some_and(Option::is_none),
            ),
            (
                "quietHours.from",
                self.from.as_ref().is_some_and(Option::is_none),
            ),
            (
                "quietHours.to",
                self.to.as_ref().is_some_and(Option::is_none),
            ),
        ]
        .into_iter()
        .filter_map(|(field, null)| null.then_some(field))
        .collect()
    }

    fn into_patch(self) -> QuietHoursPatch {
        QuietHoursPatch {
            enabled: self.enabled.flatten(),
            from: self.from.flatten(),
            to: self.to.flatten(),
        }
    }
}

/// The ntfy fields to change; the others stay.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateNtfy {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<bool>)]
    pub enabled: Option<Option<bool>>,
    /// `http(s)://host[:port][/path]`, at most 300 characters; needs the person in the app.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<String>)]
    pub server: Option<Option<String>>,
    /// Empty or 1 to 64 letters, digits, `-` or `_`; needs the person in the app.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<String>)]
    pub topic: Option<Option<String>>,
    /// Replaces the whole list: known events, each once.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<Vec<NotificationEventDto>>)]
    pub events: Option<Option<Vec<String>>>,
}

impl UpdateNtfy {
    fn nulls(&self) -> Vec<&'static str> {
        [
            (
                "ntfy.enabled",
                self.enabled.as_ref().is_some_and(Option::is_none),
            ),
            (
                "ntfy.server",
                self.server.as_ref().is_some_and(Option::is_none),
            ),
            (
                "ntfy.topic",
                self.topic.as_ref().is_some_and(Option::is_none),
            ),
            (
                "ntfy.events",
                self.events.as_ref().is_some_and(Option::is_none),
            ),
        ]
        .into_iter()
        .filter_map(|(field, null)| null.then_some(field))
        .collect()
    }

    fn into_patch(self) -> NtfyPatch {
        NtfyPatch {
            enabled: self.enabled.flatten(),
            server: self.server.flatten(),
            topic: self.topic.flatten(),
            events: self.events.flatten(),
        }
    }
}

/// The Telegram fields to change; the others stay.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateTelegram {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<bool>)]
    pub enabled: Option<Option<bool>>,
    /// Empty or a number of up to 20 digits, negative for groups; needs the person in the app.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<String>)]
    pub chat_id: Option<Option<String>>,
    /// Replaces the whole list: known events, each once.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<Vec<NotificationEventDto>>)]
    pub events: Option<Option<Vec<String>>>,
}

impl UpdateTelegram {
    fn nulls(&self) -> Vec<&'static str> {
        [
            (
                "telegram.enabled",
                self.enabled.as_ref().is_some_and(Option::is_none),
            ),
            (
                "telegram.chatId",
                self.chat_id.as_ref().is_some_and(Option::is_none),
            ),
            (
                "telegram.events",
                self.events.as_ref().is_some_and(Option::is_none),
            ),
        ]
        .into_iter()
        .filter_map(|(field, null)| null.then_some(field))
        .collect()
    }

    fn into_patch(self) -> TelegramPatch {
        TelegramPatch {
            enabled: self.enabled.flatten(),
            chat_id: self.chat_id.flatten(),
            events: self.events.flatten(),
        }
    }
}

/// The Discord fields to change; the others stay.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateDiscord {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<bool>)]
    pub enabled: Option<Option<bool>>,
    /// Replaces the whole list: known events, each once.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<Vec<NotificationEventDto>>)]
    pub events: Option<Option<Vec<String>>>,
}

impl UpdateDiscord {
    fn nulls(&self) -> Vec<&'static str> {
        [
            (
                "discord.enabled",
                self.enabled.as_ref().is_some_and(Option::is_none),
            ),
            (
                "discord.events",
                self.events.as_ref().is_some_and(Option::is_none),
            ),
        ]
        .into_iter()
        .filter_map(|(field, null)| null.then_some(field))
        .collect()
    }

    fn into_patch(self) -> DiscordPatch {
        DiscordPatch {
            enabled: self.enabled.flatten(),
            events: self.events.flatten(),
        }
    }
}

/// The fields to change; the others stay as they are. Secrets have routes of their own.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateNotificationSettings {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<DeliveryDto>)]
    pub delivery: Option<Option<DeliveryDto>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<bool>)]
    pub hero_image: Option<Option<bool>>,
    /// Replaces the whole list: known events, each once.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<Vec<NotificationEventDto>>)]
    pub events: Option<Option<Vec<String>>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<UpdateQuietHours>)]
    pub quiet_hours: Option<Option<UpdateQuietHours>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<UpdateNtfy>)]
    pub ntfy: Option<Option<UpdateNtfy>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<UpdateTelegram>)]
    pub telegram: Option<Option<UpdateTelegram>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<UpdateDiscord>)]
    pub discord: Option<Option<UpdateDiscord>>,
}

impl UpdateNotificationSettings {
    /// The fields sent as `null`, nested ones by their path.
    fn nulls(&self) -> Vec<&'static str> {
        let mut nulls: Vec<&'static str> = [
            (
                "delivery",
                self.delivery.as_ref().is_some_and(Option::is_none),
            ),
            (
                "heroImage",
                self.hero_image.as_ref().is_some_and(Option::is_none),
            ),
            ("events", self.events.as_ref().is_some_and(Option::is_none)),
            (
                "quietHours",
                self.quiet_hours.as_ref().is_some_and(Option::is_none),
            ),
            ("ntfy", self.ntfy.as_ref().is_some_and(Option::is_none)),
            (
                "telegram",
                self.telegram.as_ref().is_some_and(Option::is_none),
            ),
            (
                "discord",
                self.discord.as_ref().is_some_and(Option::is_none),
            ),
        ]
        .into_iter()
        .filter_map(|(field, null)| null.then_some(field))
        .collect();
        if let Some(Some(quiet)) = &self.quiet_hours {
            nulls.extend(quiet.nulls());
        }
        if let Some(Some(ntfy)) = &self.ntfy {
            nulls.extend(ntfy.nulls());
        }
        if let Some(Some(telegram)) = &self.telegram {
            nulls.extend(telegram.nulls());
        }
        if let Some(Some(discord)) = &self.discord {
            nulls.extend(discord.nulls());
        }
        nulls
    }

    fn into_patch(self) -> NotificationPatch {
        NotificationPatch {
            delivery: self.delivery.flatten().map(Into::into),
            hero_image: self.hero_image.flatten(),
            events: self.events.flatten(),
            quiet_hours: self.quiet_hours.flatten().map(UpdateQuietHours::into_patch),
            ntfy: self.ntfy.flatten().map(UpdateNtfy::into_patch),
            telegram: self.telegram.flatten().map(UpdateTelegram::into_patch),
            discord: self.discord.flatten().map(UpdateDiscord::into_patch),
        }
    }
}

#[utoipa::path(
    get,
    path = "/settings/notifications",
    tag = "settings",
    responses((status = 200, body = NotificationSettingsDto), (status = 401, body = Problem))
)]
pub(crate) async fn notification_settings(
    State(state): State<ApiState>,
) -> Result<Json<NotificationSettingsDto>, ApiError> {
    Ok(Json(state.notification_settings.state().await?.into()))
}

#[utoipa::path(
    patch,
    path = "/settings/notifications",
    tag = "settings",
    request_body = UpdateNotificationSettings,
    responses(
        (status = 200, description = "The whole saved state", body = NotificationSettingsDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for a run or session of an agent; `notification-target-needs-person` for a token changing the ntfy server or topic or the Telegram chat", body = Problem),
        (status = 422, description = "`settings-invalid`: a field is null, malformed, too long or lists an unknown or repeated event; the errors name each field path", body = Problem),
    )
)]
pub(crate) async fn patch_notification_settings(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiJson(body): ApiJson<UpdateNotificationSettings>,
) -> Result<Json<NotificationSettingsDto>, ApiError> {
    refuse_agent(context, || {
        decision_needs_person("changing the notification settings")
    })?;
    let nulls = body.nulls();
    if !nulls.is_empty() {
        return Err(null_refused(&nulls).into());
    }
    let writer = if is_person(&principal, context) {
        SettingsWriter::Person
    } else {
        SettingsWriter::Other
    };
    let saved = state
        .notification_settings
        .patch(&body.into_patch(), writer)
        .await?;
    Ok(Json(saved.into()))
}

/// The secret of a channel: the ntfy token, the Telegram bot token or the Discord webhook URL.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SetChannelSecret {
    /// An ntfy token, a Telegram bot token as `<id>:<secret>` or a Discord webhook URL.
    #[schema(format = Password)]
    pub value: String,
}

impl fmt::Debug for SetChannelSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SetChannelSecret").finish_non_exhaustive()
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Path)]
pub(crate) struct ChannelPath {
    /// `ntfy`, `telegram` or `discord`.
    channel: String,
}

#[utoipa::path(
    put,
    path = "/settings/notifications/{channel}/secret",
    tag = "settings",
    params(ChannelPath),
    request_body = SetChannelSecret,
    responses(
        (status = 204, description = "The secret is sealed; it is never returned"),
        (status = 401, body = Problem),
        (status = 403, description = "Only the person in the app sets a secret: `command-change-needs-person` for tokens and agents, `step-up-required` for a session without a confirmation", body = Problem),
        (status = 404, description = "`notification-channel-not-found`: the channel is not ntfy, telegram or discord", body = Problem),
        (status = 409, description = "`version-conflict`: the notification settings changed meanwhile; `secret-vault-changed`: the secrets were reset meanwhile", body = Problem),
        (status = 422, description = "`notification-secret-invalid`: the value does not have the format of the channel, named as field `value`; `input-invalid`: the body is not an object with one string field `value`", body = Problem),
        (status = 503, description = "The secret store did not answer (`secret-store-failed`) or the data key cannot be used: `secret-key-missing`, `secret-key-wrong`, `secret-vault-missing`", body = Problem),
    )
)]
pub(crate) async fn set_channel_secret(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<ChannelPath>,
    body: SecretJson<SetChannelSecret>,
) -> Result<StatusCode, ApiError> {
    let refusal = state
        .auth
        .command_refusal(command_writer(&principal, context))
        .await?;
    let input = body.open(refusal, "value", "an object with one string field `value`")?;
    state
        .notification_settings
        .set_secret(&path.channel, &input.value, refusal)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    delete,
    path = "/settings/notifications/{channel}/secret",
    tag = "settings",
    params(ChannelPath),
    responses(
        (status = 204, description = "The secret is gone, or there was none"),
        (status = 401, body = Problem),
        (status = 403, description = "Only the person in the app removes a secret: `command-change-needs-person` for tokens and agents, `step-up-required` for a session without a confirmation", body = Problem),
        (status = 404, description = "`notification-channel-not-found`: the channel is not ntfy, telegram or discord", body = Problem),
        (status = 409, description = "`version-conflict`: the notification settings changed meanwhile", body = Problem),
    )
)]
pub(crate) async fn clear_channel_secret(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<ChannelPath>,
) -> Result<StatusCode, ApiError> {
    let refusal = state
        .auth
        .command_refusal(command_writer(&principal, context))
        .await?;
    state
        .notification_settings
        .clear_secret(&path.channel, refusal)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, header};
    use nullradix_app::Entity;
    use nullradix_app::notification_settings::{
        NOTIFICATIONS_FEED_ID, NotificationSettingsRepository,
    };
    use nullradix_app::secrets::repository::ChannelSecretWrite;
    use nullradix_domain::RemoteChannel;
    use serde_json::{Value, json};

    use super::SetChannelSecret;
    use crate::tests::{
        TestApi, as_person, bearer, in_run, in_session, local, open_session, send, test_api,
    };

    const PATH: &str = "/api/v1/settings/notifications";

    async fn get(api: &TestApi) -> Value {
        let request = bearer(Request::get(PATH), &api.token)
            .body(Body::empty())
            .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        assert_eq!(status, 200, "{json}");
        json
    }

    /// A token patching, as the CLI or a script does.
    async fn patch(api: &TestApi, body: &Value) -> (u16, Value) {
        let request = bearer(Request::patch(PATH), &api.token)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        (status.as_u16(), json)
    }

    /// The person in the browser.
    async fn person_patch(api: &TestApi, body: &Value) -> (u16, Value) {
        let cookie = open_session(api).await;
        let request = as_person(Request::patch(PATH), &cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        (status.as_u16(), json)
    }

    fn all_events() -> Value {
        json!([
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
        ])
    }

    fn remote_events() -> Value {
        json!([
            "question",
            "research",
            "review",
            "blocked",
            "merge-waiting",
            "budget"
        ])
    }

    fn defaults() -> Value {
        json!({
            "delivery": "desktop",
            "heroImage": false,
            "events": all_events(),
            "quietHours": { "enabled": false, "from": "22:00", "to": "07:00" },
            "ntfy": {
                "enabled": false, "server": "https://ntfy.sh", "topic": "",
                "events": all_events(), "hasToken": false, "ready": false
            },
            "telegram": {
                "enabled": false, "chatId": "", "events": remote_events(),
                "hasToken": false, "ready": false
            },
            "discord": {
                "enabled": false, "events": remote_events(), "hasWebhook": false, "ready": false
            },
            "saved": false
        })
    }

    async fn settings_changes(api: &TestApi) -> usize {
        api.changes
            .changes_since(0, 1000)
            .await
            .unwrap()
            .into_iter()
            .filter(|change| change.entity == Entity::Setting)
            .filter(|change| change.entity_id == NOTIFICATIONS_FEED_ID)
            .count()
    }

    async fn seed(api: &TestApi, channel: RemoteChannel) {
        let row = api.store.read().await.unwrap();
        let written = api
            .vault
            .put_channel(
                channel,
                b"a-secret-value-0123456789",
                row.map(|row| row.version),
            )
            .await
            .unwrap();
        assert!(matches!(written, ChannelSecretWrite::Applied(_)));
    }

    #[tokio::test]
    async fn nothing_saved_answers_every_default_and_says_it_is_not_saved() {
        let api = test_api().await;
        assert_eq!(get(&api).await, defaults());
    }

    #[tokio::test]
    async fn a_patch_answers_the_whole_saved_state_and_keeps_the_other_fields() {
        let api = test_api().await;
        let (status, first) = patch(
            &api,
            &json!({
                "delivery": "browser",
                "events": ["merged", "question"],
                "quietHours": { "enabled": true, "to": "06:30" }
            }),
        )
        .await;
        assert_eq!(status, 200, "{first}");
        let mut expected = defaults();
        expected["delivery"] = json!("browser");
        expected["events"] = json!(["question", "merged"]);
        expected["quietHours"] = json!({ "enabled": true, "from": "22:00", "to": "06:30" });
        expected["saved"] = json!(true);
        assert_eq!(first, expected);

        let (_, second) = patch(
            &api,
            &json!({ "heroImage": true, "discord": { "enabled": true, "events": [] } }),
        )
        .await;
        expected["heroImage"] = json!(true);
        expected["discord"]["enabled"] = json!(true);
        expected["discord"]["events"] = json!([]);
        assert_eq!(second, expected);
        assert_eq!(get(&api).await, expected);
    }

    #[tokio::test]
    async fn each_refused_field_comes_back_with_its_path() {
        let api = test_api().await;
        let cases = [
            (json!({ "ntfy": { "server": "ntfy.sh" } }), "ntfy.server"),
            (
                json!({ "ntfy": { "server": "https://ntfy.sh?x=1" } }),
                "ntfy.server",
            ),
            (json!({ "ntfy": { "topic": "a b" } }), "ntfy.topic"),
            (json!({ "ntfy": { "topic": "a".repeat(65) } }), "ntfy.topic"),
            (
                json!({ "telegram": { "chatId": "abc" } }),
                "telegram.chatId",
            ),
            (
                json!({ "telegram": { "chatId": "1".repeat(21) } }),
                "telegram.chatId",
            ),
            (json!({ "events": ["sideways"] }), "events"),
            (json!({ "events": ["question", "question"] }), "events"),
            (json!({ "ntfy": { "events": ["Question"] } }), "ntfy.events"),
            (
                json!({ "telegram": { "events": ["review", "review"] } }),
                "telegram.events",
            ),
            (json!({ "discord": { "events": [""] } }), "discord.events"),
            (
                json!({ "quietHours": { "from": "25:00" } }),
                "quietHours.from",
            ),
            (json!({ "quietHours": { "to": "7:00" } }), "quietHours.to"),
            (
                json!({ "quietHours": { "from": "10:00", "to": "10:00" } }),
                "quietHours.to",
            ),
        ];
        for (body, field) in cases {
            let (status, problem) = patch(&api, &body).await;
            assert_eq!(status, 422, "{body} {problem}");
            assert_eq!(problem["code"], "settings-invalid", "{body}");
            assert_eq!(problem["errors"][0]["field"], field, "{body}");
        }
        let (_, problem) = patch(
            &api,
            &json!({ "events": ["x"], "ntfy": { "server": "no", "topic": "!" } }),
        )
        .await;
        let fields: Vec<_> = problem["errors"]
            .as_array()
            .unwrap()
            .iter()
            .map(|error| error["field"].as_str().unwrap())
            .collect();
        assert_eq!(fields, ["events", "ntfy.server", "ntfy.topic"]);
        assert_eq!(get(&api).await, defaults(), "nothing was saved");
    }

    #[tokio::test]
    async fn a_body_that_does_not_fit_the_shape_is_refused_and_nothing_is_saved() {
        let api = test_api().await;
        for body in [
            json!({ "unknown": 1 }),
            json!({ "saved": true }),
            json!({ "delivery": "carrier-pigeon" }),
            json!({ "heroImage": "yes" }),
            json!({ "events": "question" }),
            json!({ "events": [1] }),
            json!({ "quietHours": "night" }),
            json!({ "quietHours": { "enabled": 1 } }),
            json!({ "quietHours": { "until": "07:00" } }),
            json!({ "ntfy": { "token": "secret" } }),
            json!({ "ntfy": { "hasToken": true } }),
            json!({ "ntfy": { "ready": true } }),
            json!({ "ntfy": { "enabled": "on" } }),
            json!({ "telegram": { "chatId": 42 } }),
            json!({ "telegram": { "botToken": "x" } }),
            json!({ "discord": { "webhook": "https://discord.com/api/webhooks/1/x" } }),
            json!({ "discord": "on" }),
        ] {
            let (status, problem) = patch(&api, &body).await;
            assert_eq!(status, 422, "{body} {problem}");
        }
        assert_eq!(get(&api).await, defaults());
    }

    #[tokio::test]
    async fn a_present_null_is_refused_for_every_field_and_an_absent_one_is_fine() {
        let api = test_api().await;
        for field in [
            "delivery",
            "heroImage",
            "events",
            "quietHours",
            "ntfy",
            "telegram",
            "discord",
        ] {
            let (status, problem) = patch(&api, &json!({ field: null })).await;
            assert_eq!(status, 422, "{field} {problem}");
            assert_eq!(problem["code"], "settings-invalid", "{field}");
            assert_eq!(problem["errors"][0]["field"], field);
        }
        for (group, field) in [
            ("quietHours", "enabled"),
            ("quietHours", "from"),
            ("quietHours", "to"),
            ("ntfy", "enabled"),
            ("ntfy", "server"),
            ("ntfy", "topic"),
            ("ntfy", "events"),
            ("telegram", "enabled"),
            ("telegram", "chatId"),
            ("telegram", "events"),
            ("discord", "enabled"),
            ("discord", "events"),
        ] {
            let (status, problem) = patch(&api, &json!({ group: { field: null } })).await;
            assert_eq!(status, 422, "{group}.{field} {problem}");
            assert_eq!(problem["code"], "settings-invalid", "{group}.{field}");
            assert_eq!(problem["errors"][0]["field"], format!("{group}.{field}"));
        }
        let both = json!({ "delivery": null, "ntfy": { "topic": null } });
        let (status, problem) = patch(&api, &both).await;
        assert_eq!(status, 422);
        assert_eq!(problem["errors"].as_array().unwrap().len(), 2);
        assert_eq!(get(&api).await, defaults());
        let (status, _) = patch(&api, &json!({})).await;
        assert_eq!(status, 200, "an empty patch leaves everything out");
    }

    #[tokio::test]
    async fn a_run_or_a_session_of_an_agent_may_not_change_anything() {
        let api = test_api().await;
        let cookie = open_session(&api).await;
        let bodies = [
            json!({ "delivery": "off" }),
            json!({ "ntfy": { "topic": "alerts" } }),
            json!({ "telegram": { "chatId": "42" } }),
            json!({ "discord": { "enabled": true } }),
        ];
        for mark in [in_run, in_session] {
            for body in &bodies {
                let as_agent = mark(as_person(Request::patch(PATH), &cookie))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap();
                let (status, _, problem) = send(&api.router, as_agent).await;
                assert_eq!(status, 403, "{body}");
                assert_eq!(problem["code"], "decision-needs-person", "{body}");
                let with_token = mark(bearer(Request::patch(PATH), &api.token))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap();
                let (status, _, problem) = send(&api.router, with_token).await;
                assert_eq!(status, 403, "{body}");
                assert_eq!(problem["code"], "decision-needs-person", "{body}");
            }
        }
        assert_eq!(get(&api).await, defaults());
    }

    #[tokio::test]
    async fn only_the_person_changes_where_messages_go_and_a_token_changes_the_rest() {
        let api = test_api().await;
        for body in [
            json!({ "ntfy": { "server": "https://ntfy.example.org" } }),
            json!({ "ntfy": { "topic": "alerts" } }),
            json!({ "telegram": { "chatId": "42" } }),
            json!({ "delivery": "off", "telegram": { "chatId": "42" } }),
        ] {
            let (status, problem) = patch(&api, &body).await;
            assert_eq!(
                (status, &problem["code"]),
                (403, &json!("notification-target-needs-person")),
                "{body}"
            );
        }
        assert_eq!(get(&api).await, defaults(), "nothing was saved");

        let (status, saved) = person_patch(
            &api,
            &json!({
                "ntfy": { "server": "https://ntfy.example.org", "topic": "alerts" },
                "telegram": { "chatId": "42" }
            }),
        )
        .await;
        assert_eq!(status, 200, "{saved}");
        assert_eq!(saved["ntfy"]["topic"], "alerts");
        assert_eq!(saved["telegram"]["chatId"], "42");

        // a token may send the target it already has, and change everything else
        let (status, other) = patch(
            &api,
            &json!({
                "delivery": "browser",
                "ntfy": { "enabled": true, "topic": "alerts", "events": ["review"] },
                "telegram": { "enabled": true, "chatId": "42" },
                "discord": { "enabled": true }
            }),
        )
        .await;
        assert_eq!(status, 200, "{other}");
        assert_eq!(other["delivery"], "browser");
        assert_eq!(other["ntfy"]["enabled"], true);
        let (status, problem) = patch(&api, &json!({ "ntfy": { "topic": "other" } })).await;
        assert_eq!(
            (status, &problem["code"]),
            (403, &json!("notification-target-needs-person"))
        );
    }

    #[tokio::test]
    async fn the_secrets_show_as_flags_and_a_new_ntfy_server_clears_the_token_flag() {
        let api = test_api().await;
        let (_, saved) = person_patch(
            &api,
            &json!({
                "ntfy": { "enabled": true, "server": "https://ntfy.example.org", "topic": "alerts" },
                "telegram": { "enabled": true, "chatId": "42" },
                "discord": { "enabled": true }
            }),
        )
        .await;
        assert_eq!(saved["ntfy"]["ready"], true, "ntfy needs no token");
        assert_eq!(saved["telegram"]["ready"], false);
        assert_eq!(saved["discord"]["ready"], false);

        for channel in [
            RemoteChannel::Ntfy,
            RemoteChannel::Telegram,
            RemoteChannel::Discord,
        ] {
            seed(&api, channel).await;
        }
        let state = get(&api).await;
        assert_eq!(state["ntfy"]["hasToken"], true);
        assert_eq!(state["telegram"]["hasToken"], true);
        assert_eq!(state["discord"]["hasWebhook"], true);
        assert_eq!(state["telegram"]["ready"], true);
        assert_eq!(state["discord"]["ready"], true);
        assert!(
            !state.to_string().contains("a-secret-value"),
            "a secret never shows"
        );

        let new_server = json!({ "ntfy": { "server": "https://ntfy.example.com" } });
        let (status, moved) = person_patch(&api, &new_server).await;
        assert_eq!(status, 200, "{moved}");
        assert_eq!(moved["ntfy"]["hasToken"], false);
        assert_eq!(moved["telegram"]["hasToken"], true);
        assert_eq!(moved["discord"]["hasWebhook"], true);
        let (_, same) = person_patch(&api, &new_server).await;
        assert_eq!(same["telegram"]["hasToken"], true);
    }

    #[tokio::test]
    async fn a_change_enters_the_change_feed_once_and_an_equal_patch_does_not() {
        let api = test_api().await;
        assert_eq!(settings_changes(&api).await, 0);
        patch(&api, &json!({ "delivery": "browser" })).await;
        assert_eq!(settings_changes(&api).await, 1);
        patch(&api, &json!({ "delivery": "browser" })).await;
        assert_eq!(settings_changes(&api).await, 1, "nothing changed");
        patch(&api, &json!({ "delivery": "off" })).await;
        assert_eq!(settings_changes(&api).await, 2);
    }

    #[tokio::test]
    async fn an_empty_patch_saves_nothing_so_the_settings_stay_unsaved() {
        let api = test_api().await;
        for body in [
            json!({}),
            json!({ "ntfy": {} }),
            json!({ "quietHours": {}, "discord": {} }),
        ] {
            let (status, answer) = patch(&api, &body).await;
            assert_eq!(status, 200, "{body}");
            assert_eq!(answer, defaults(), "{body}");
            assert_eq!(get(&api).await["saved"], false, "{body}");
        }
        assert_eq!(settings_changes(&api).await, 0);
        // a field left at its default is a choice and does save
        let (_, answer) = patch(&api, &json!({ "delivery": "desktop" })).await;
        assert_eq!(answer["saved"], true);
    }

    const TELEGRAM_TOKEN: &str = "123456:ABCdefGHIjklMNOpqrSTUvwxYZ0123456789";
    const WEBHOOK: &str = "https://discord.com/api/webhooks/123456789012345678/AbCdEfGhIjKlMnOpQrStUvWxYz-0123456789_AbCdEfGh";
    const NTFY_TOKEN: &str = "tk_a1b2c3d4e5f6g7h8";

    fn secret_path(channel: &str) -> String {
        format!("{PATH}/{channel}/secret")
    }

    /// A browser session confirmed for command changes.
    async fn confirmed(api: &TestApi) -> String {
        let cookie = open_session(api).await;
        let code = api.auth.create_step_up_code().unwrap();
        let request = as_person(Request::post("/api/v1/auth/step-up"), &cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "code": code.expose() }).to_string()))
            .unwrap();
        assert_eq!(send(&api.router, request).await.0, 200);
        cookie
    }

    /// The method on the secret route, as the person in a session, a token or as marked.
    async fn secret_call(
        api: &TestApi,
        who: Option<&str>,
        method: &str,
        channel: &str,
        body: Option<&Value>,
        mark: fn(axum::http::request::Builder) -> axum::http::request::Builder,
    ) -> (u16, Value) {
        let builder = Request::builder().method(method).uri(secret_path(channel));
        let builder = match who {
            Some(cookie) => as_person(builder, cookie),
            None => bearer(builder, &api.token),
        };
        let builder = mark(builder);
        let request = match body {
            Some(body) => builder
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string())),
            None => builder.body(Body::empty()),
        }
        .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        (status.as_u16(), json)
    }

    fn plain(builder: axum::http::request::Builder) -> axum::http::request::Builder {
        builder
    }

    async fn put(api: &TestApi, cookie: &str, channel: &str, value: &str) -> (u16, Value) {
        let body = json!({ "value": value });
        secret_call(api, Some(cookie), "PUT", channel, Some(&body), plain).await
    }

    async fn delete(api: &TestApi, cookie: &str, channel: &str) -> (u16, Value) {
        secret_call(api, Some(cookie), "DELETE", channel, None, plain).await
    }

    #[tokio::test]
    async fn a_confirmed_session_sets_replaces_and_clears_each_secret() {
        let api = test_api().await;
        let cookie = confirmed(&api).await;
        for (channel, value, flag) in [
            ("telegram", TELEGRAM_TOKEN, ["telegram", "hasToken"]),
            ("discord", WEBHOOK, ["discord", "hasWebhook"]),
            ("ntfy", NTFY_TOKEN, ["ntfy", "hasToken"]),
        ] {
            assert_eq!(get(&api).await[flag[0]][flag[1]], false, "{channel}");
            let (status, body) = put(&api, &cookie, channel, value).await;
            assert_eq!((status, body), (204, Value::Null), "{channel}");
            assert_eq!(get(&api).await[flag[0]][flag[1]], true, "{channel}");
            let (status, _) = put(&api, &cookie, channel, &format!(" {value}\n")).await;
            assert_eq!(status, 204, "a second set replaces the secret: {channel}");
        }
        assert_eq!(settings_changes(&api).await, 6, "every write is a change");
        let state = get(&api).await;
        assert_eq!(state["saved"], true);
        assert!(!state.to_string().contains("ABCdefGHIjklMNOpqrSTUvwxYZ"));
        assert!(!state.to_string().contains("AbCdEfGhIjKlMnOpQrStUvWxYz"));
        assert!(!state.to_string().contains(NTFY_TOKEN));

        let (status, body) = delete(&api, &cookie, "telegram").await;
        assert_eq!((status, body), (204, Value::Null));
        let state = get(&api).await;
        assert_eq!(state["telegram"]["hasToken"], false);
        assert_eq!(
            state["discord"]["hasWebhook"], true,
            "other channels keep theirs"
        );
        assert_eq!(state["ntfy"]["hasToken"], true);
        let (status, _) = delete(&api, &cookie, "telegram").await;
        assert_eq!(status, 204, "clearing what is not there is fine");
        assert_eq!(settings_changes(&api).await, 7);
    }

    #[tokio::test]
    async fn tokens_and_agents_may_not_set_or_clear_a_secret_even_in_a_confirmed_session() {
        let api = test_api().await;
        let cookie = confirmed(&api).await;
        let body = json!({ "value": NTFY_TOKEN });
        let refused = |status: u16, json: &Value| {
            assert_eq!(status, 403, "{json}");
            assert_eq!(json["code"], "command-change-needs-person");
            assert_eq!(json["errors"][0]["field"], "value");
            assert!(!json.to_string().contains(NTFY_TOKEN));
        };
        let (status, json) = secret_call(&api, None, "PUT", "ntfy", Some(&body), plain).await;
        refused(status, &json);
        let (status, json) = secret_call(&api, None, "DELETE", "ntfy", None, plain).await;
        refused(status, &json);
        for mark in [in_run, in_session] {
            let (status, json) =
                secret_call(&api, Some(&cookie), "PUT", "ntfy", Some(&body), mark).await;
            refused(status, &json);
            let (status, json) =
                secret_call(&api, Some(&cookie), "DELETE", "ntfy", None, mark).await;
            refused(status, &json);
        }
        assert_eq!(get(&api).await["ntfy"]["hasToken"], false);
        assert_eq!(settings_changes(&api).await, 0);
        let (status, _) = put(&api, &cookie, "ntfy", NTFY_TOKEN).await;
        assert_eq!(status, 204, "the confirmed person still may");
        let (status, json) = secret_call(&api, None, "DELETE", "ntfy", None, plain).await;
        refused(status, &json);
        assert_eq!(
            get(&api).await["ntfy"]["hasToken"],
            true,
            "the token cannot clear it"
        );
    }

    #[tokio::test]
    async fn a_session_without_a_confirmation_is_asked_for_one_and_the_value_never_comes_back() {
        let api = test_api().await;
        let unconfirmed = open_session(&api).await;
        let (status, json) = put(&api, &unconfirmed, "telegram", TELEGRAM_TOKEN).await;
        assert_eq!(
            (status, json["code"].clone()),
            (403, json!("step-up-required"))
        );
        assert_eq!(json["errors"][0]["field"], "value");
        assert!(!json.to_string().contains("ABCdefGHIjklMNOpqrSTUvwxYZ"));
        assert_eq!(get(&api).await["telegram"]["hasToken"], false);

        let cookie = confirmed(&api).await;
        assert_eq!(put(&api, &cookie, "telegram", TELEGRAM_TOKEN).await.0, 204);
        let (status, json) = delete(&api, &unconfirmed, "telegram").await;
        assert_eq!(
            (status, json["code"].clone()),
            (403, json!("step-up-required"))
        );
        assert_eq!(get(&api).await["telegram"]["hasToken"], true);
    }

    #[tokio::test]
    async fn with_the_check_off_a_person_sets_a_secret_and_a_token_still_may_not() {
        use nullradix_app::auth::CommandWriter;

        let api = test_api().await;
        let code = api.auth.create_turn_off_code().unwrap();
        api.auth
            .set_step_up(
                false,
                CommandWriter::Person { elevated: false },
                Some(code.expose()),
            )
            .await
            .unwrap();
        let unconfirmed = open_session(&api).await;
        assert_eq!(put(&api, &unconfirmed, "ntfy", NTFY_TOKEN).await.0, 204);
        let body = json!({ "value": NTFY_TOKEN });
        let (status, json) = secret_call(&api, None, "PUT", "ntfy", Some(&body), plain).await;
        assert_eq!(
            (status, json["code"].clone()),
            (403, json!("command-change-needs-person"))
        );
        assert_eq!(delete(&api, &unconfirmed, "ntfy").await.0, 204);
    }

    #[tokio::test]
    async fn a_value_of_the_wrong_format_is_a_422_naming_the_value_field() {
        let api = test_api().await;
        let cookie = confirmed(&api).await;
        for (channel, value) in [
            ("telegram", "SECRET-nope"),
            (
                "discord",
                "https://discord.com.evil.example/api/webhooks/123456789/SECRET-0123456789abcdefghij",
            ),
            ("ntfy", "SECRET with a space"),
        ] {
            let (status, json) = put(&api, &cookie, channel, value).await;
            assert_eq!(status, 422, "{channel}");
            assert_eq!(json["code"], "notification-secret-invalid");
            assert_eq!(json["errors"][0]["field"], "value");
            assert!(!json.to_string().contains("SECRET"), "{json}");
            assert_eq!(
                get(&api).await[channel][if channel == "discord" {
                    "hasWebhook"
                } else {
                    "hasToken"
                }],
                false
            );
        }
        assert_eq!(settings_changes(&api).await, 0);
        for body in [
            json!({}),
            json!({ "value": NTFY_TOKEN, "extra": 1 }),
            json!({ "value": null }),
        ] {
            let (status, json) =
                secret_call(&api, Some(&cookie), "PUT", "ntfy", Some(&body), plain).await;
            assert_eq!(
                (status, json["code"].clone()),
                (422, json!("input-invalid")),
                "{body}"
            );
        }
    }

    #[tokio::test]
    async fn a_body_that_is_not_the_expected_object_is_refused_without_quoting_it() {
        let api = test_api().await;
        let cookie = confirmed(&api).await;
        for body in [
            json!(TELEGRAM_TOKEN),
            json!({ "value": 987_654_321 }),
            json!({ "value": [NTFY_TOKEN] }),
            json!({ "value": NTFY_TOKEN, "extra": TELEGRAM_TOKEN }),
        ] {
            let (status, json) =
                secret_call(&api, Some(&cookie), "PUT", "telegram", Some(&body), plain).await;
            assert_eq!(status, 422, "{body}");
            assert_eq!(json["code"], "input-invalid");
            assert_eq!(
                json["detail"], "the body must be an object with one string field `value`",
                "{body}"
            );
            for secret in [
                "ABCdefGHIjklMNOpqrSTUvwxYZ",
                "987654321",
                "tk_a1b2c3d4e5f6g7h8",
            ] {
                assert!(!json.to_string().contains(secret), "{json}");
            }
        }
        assert_eq!(settings_changes(&api).await, 0);
    }

    #[tokio::test]
    async fn a_caller_who_may_not_set_a_secret_is_refused_before_its_body_is_read() {
        let api = test_api().await;
        let cookie = confirmed(&api).await;
        let unconfirmed = open_session(&api).await;
        let empty = json!({});
        let (status, json) = secret_call(&api, None, "PUT", "ntfy", Some(&empty), plain).await;
        assert_eq!(
            (status, json["code"].clone()),
            (403, json!("command-change-needs-person")),
            "a token"
        );
        let (status, json) =
            secret_call(&api, Some(&cookie), "PUT", "ntfy", Some(&empty), in_run).await;
        assert_eq!(
            (status, json["code"].clone()),
            (403, json!("command-change-needs-person")),
            "an agent"
        );
        let (status, json) =
            secret_call(&api, Some(&unconfirmed), "PUT", "ntfy", Some(&empty), plain).await;
        assert_eq!(
            (status, json["code"].clone()),
            (403, json!("step-up-required")),
            "a session without a confirmation"
        );
        assert_eq!(json["errors"][0]["field"], "value");
    }

    #[tokio::test]
    async fn a_channel_that_does_not_exist_is_a_404() {
        let api = test_api().await;
        let cookie = confirmed(&api).await;
        let (status, json) = put(&api, &cookie, "slack", NTFY_TOKEN).await;
        assert_eq!(
            (status, json["code"].clone()),
            (404, json!("notification-channel-not-found"))
        );
        let (status, json) = delete(&api, &cookie, "slack").await;
        assert_eq!(
            (status, json["code"].clone()),
            (404, json!("notification-channel-not-found"))
        );
        assert_eq!(settings_changes(&api).await, 0);
    }

    #[tokio::test]
    async fn the_secret_routes_need_a_login() {
        let api = test_api().await;
        for method in ["PUT", "DELETE"] {
            let request = local(Request::builder().method(method).uri(secret_path("ntfy")))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "value": NTFY_TOKEN }).to_string()))
                .unwrap();
            let (status, _, _) = send(&api.router, request).await;
            assert_eq!(status, 401, "{method}");
        }
    }

    #[test]
    fn the_secret_body_never_shows_in_debug_output() {
        let body = SetChannelSecret {
            value: String::from("tk_very_secret"),
        };
        assert!(!format!("{body:?}").contains("very_secret"));
    }

    #[tokio::test]
    async fn the_settings_need_a_login() {
        let api = test_api().await;
        let request = local(Request::get(PATH)).body(Body::empty()).unwrap();
        let (status, _, _) = send(&api.router, request).await;
        assert_eq!(status, 401);
        let request = local(Request::patch(PATH))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))
            .unwrap();
        let (status, _, _) = send(&api.router, request).await;
        assert_eq!(status, 401);
    }
}
