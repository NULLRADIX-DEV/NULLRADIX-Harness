//! The one place a notice is queued, matched to the settings and sent to the chosen channels.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use futures_util::future::join_all;
use nullradix_domain::{
    Delivery, NotificationEvent, NotificationSettings, QuietHours, RemoteChannel, SessionState,
};
use parking_lot::Mutex;
use tokio::sync::mpsc::{self, error::TrySendError};
use tokio::task::JoinHandle;

use super::attention::{AttentionTracker, SessionFacts, collected};
use super::browser::NO_LISTENER;
use super::channel::{ChannelFailure, ChannelKind, NoticeChannel, NoticeMessage};
use super::redact;
use crate::dispatch::local_time::{LocalTime, minute_with_offset};
use crate::notification_settings::{NotificationSettingsService, NotificationState};
use crate::notifier::{Notice, NoticeKind, NoticeSubject, Notifier};
use crate::secrets::service::SecretVault;
use crate::secrets::vault::Plaintext;
use crate::{AppError, Clock};

/// Notices waiting for the worker; one beyond is dropped.
const QUEUE: usize = 64;

/// The time a channel gets to take one notice.
const SEND_LIMIT: Duration = Duration::from_secs(30);

/// Longest failure text the test route answers.
const FAILURE_MAX: usize = 300;

/// The code a missing helper program has; it is told once.
pub const HELPER_MISSING: &str = "helper-missing";
/// The code of a toast refused because too many are in flight.
pub const TOO_MANY_TOASTS: &str = "too-many-toasts";
/// The code of a toast the system did not show.
pub const TOAST_FAILED: &str = "toast-failed";
/// The code of a channel that did not answer in time.
pub const TIMEOUT: &str = "timeout";
/// The code of a channel this machine does not have.
pub const UNAVAILABLE: &str = "unavailable";

/// The channels this machine can send through.
pub type Channels = HashMap<ChannelKind, Arc<dyn NoticeChannel>>;

pub struct NotificationService {
    sender: mpsc::Sender<Notice>,
    receiver: Mutex<Option<mpsc::Receiver<Notice>>>,
    dropped: AtomicUsize,
    sending: Arc<Sending>,
    /// Held while a session notice is queued, so the queue keeps the order of the changes.
    attention: Mutex<AttentionTracker>,
}

/// One stored change of an interactive session.
#[derive(Debug, Clone, Copy)]
pub struct SessionChange<'a> {
    pub facts: &'a SessionFacts,
    /// Orders the changes of the session: the sequence number of the change that stored it.
    pub stamp: i64,
    pub before: Option<SessionState>,
    pub after: SessionState,
}

impl std::fmt::Debug for NotificationService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NotificationService")
            .finish_non_exhaustive()
    }
}

/// What the worker and the test route share.
struct Sending {
    settings: Arc<NotificationSettingsService>,
    vault: Arc<SecretVault>,
    channels: Channels,
    clock: Arc<dyn Clock>,
    local_time: Arc<dyn LocalTime>,
    limit: Duration,
    /// Channels whose missing helper was told already.
    told: Told,
}

impl NotificationService {
    #[must_use]
    pub fn new(
        settings: Arc<NotificationSettingsService>,
        vault: Arc<SecretVault>,
        channels: Channels,
        clock: Arc<dyn Clock>,
        local_time: Arc<dyn LocalTime>,
    ) -> Self {
        let (sender, receiver) = mpsc::channel(QUEUE);
        Self {
            sender,
            receiver: Mutex::new(Some(receiver)),
            dropped: AtomicUsize::new(0),
            attention: Mutex::new(AttentionTracker::new()),
            sending: Arc::new(Sending {
                settings,
                vault,
                channels,
                clock,
                local_time,
                limit: SEND_LIMIT,
                told: Told::default(),
            }),
        }
    }

    /// Gives each channel `limit` to take a notice; call before the service is shared.
    #[must_use]
    pub fn with_send_limit(mut self, limit: Duration) -> Self {
        let sending = Arc::get_mut(&mut self.sending);
        debug_assert!(sending.is_some(), "the send limit is set before sharing");
        if let Some(sending) = sending {
            sending.limit = limit;
        }
        self
    }

    /// Starts the worker that sends the queued notices one after the other; the first call only.
    #[must_use]
    pub fn start(&self) -> JoinHandle<()> {
        let receiver = self.receiver.lock().take();
        let sending = Arc::clone(&self.sending);
        tokio::spawn(async move {
            let Some(mut receiver) = receiver else {
                return;
            };
            while let Some(notice) = receiver.recv().await {
                sending.deliver(&notice).await;
            }
        })
    }

    /// Sends one notice now and waits for it, as the worker does for each queued notice.
    pub async fn deliver(&self, notice: &Notice) {
        self.sending.deliver(notice).await;
    }

    /// How many notices were dropped because the queue was full.
    #[must_use]
    pub fn dropped(&self) -> usize {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Sends an example notice to one channel, whatever its events and quiet hours say.
    pub async fn test(&self, channel: ChannelKind) -> Result<(), AppError> {
        let state = self.sending.settings.state().await?;
        if let Some(reason) = not_ready(channel, &state) {
            return Err(AppError::conflict("notification-channel-not-ready", reason));
        }
        if !self.sending.channels.contains_key(&channel) {
            return Err(AppError::conflict(
                "notification-channel-not-ready",
                format!("{} is not available on this machine", channel.as_str()),
            ));
        }
        let secret = self.sending.secret_of(channel, &state).await?;
        let message = NoticeMessage::new(&example(), &state.settings);
        self.sending
            .send_one(channel, &message, secret.as_ref(), &state)
            .await
            .map_err(|failure| {
                let text: String = failure.text.chars().take(FAILURE_MAX).collect();
                if failure.code == NO_LISTENER {
                    return AppError::conflict("notification-channel-not-ready", text);
                }
                AppError::bad_gateway("notification-failed", text)
            })
    }
}

impl NotificationService {
    /// Queues what a change of an interactive session tells the person, one notice for all waiting.
    pub fn session_changed(&self, change: &SessionChange<'_>) {
        let facts = change.facts;
        let mut tracker = self.attention.lock();
        let Some(kind) = tracker.observe(
            &facts.id,
            change.stamp,
            self.sending.clock.now(),
            change.before,
            change.after,
            &facts.label(),
        ) else {
            return;
        };
        let notice = match tracker.pending() {
            [_] => facts.notice(kind),
            pending => collected(pending),
        };
        // queued under the lock: a later change never overtakes an earlier one
        self.enqueue(&notice);
    }

    fn enqueue(&self, notice: &Notice) {
        match self.sender.try_send(notice.clone()) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                let total = self.dropped.fetch_add(1, Ordering::Relaxed) + 1;
                tracing::info!(
                    kind = notice.kind.as_str(),
                    dropped_total = total,
                    "too many notices at once, dropped one"
                );
            }
            Err(TrySendError::Closed(_)) => {
                tracing::debug!(kind = notice.kind.as_str(), "the notice queue is closed");
            }
        }
    }
}

#[async_trait]
impl Notifier for NotificationService {
    async fn notify(&self, notice: &Notice) -> Result<(), AppError> {
        self.enqueue(notice);
        Ok(())
    }
}

fn example() -> Notice {
    Notice {
        kind: NoticeKind::SessionWaiting,
        subject: NoticeSubject::Ticket(String::from("ARC-0042")),
        title: String::from("Favorites"),
        text: String::from("Test notice from NULLRADIX"),
    }
}

/// Why the channel cannot send now, none when it can.
fn not_ready(channel: ChannelKind, state: &NotificationState) -> Option<String> {
    let settings = &state.settings;
    let delivery = |wanted: Delivery| {
        (settings.delivery != wanted).then(|| {
            format!(
                "delivery is {}, not {}",
                settings.delivery.as_str(),
                wanted.as_str()
            )
        })
    };
    match channel {
        ChannelKind::Desktop => delivery(Delivery::Desktop),
        ChannelKind::Browser => delivery(Delivery::Browser),
        ChannelKind::Ntfy => {
            if !settings.ntfy.enabled {
                Some(String::from("ntfy is not switched on"))
            } else if settings.ntfy.topic.is_empty() {
                Some(String::from("ntfy has no topic"))
            } else {
                None
            }
        }
        ChannelKind::Telegram => {
            if !settings.telegram.enabled {
                Some(String::from("Telegram is not switched on"))
            } else if settings.telegram.chat_id.is_empty() {
                Some(String::from("Telegram has no chat"))
            } else if !state.has_secret(RemoteChannel::Telegram) {
                Some(String::from("Telegram has no bot token"))
            } else {
                None
            }
        }
        ChannelKind::Discord => {
            if !settings.discord.enabled {
                Some(String::from("Discord is not switched on"))
            } else if !state.has_secret(RemoteChannel::Discord) {
                Some(String::from("Discord has no webhook"))
            } else {
                None
            }
        }
    }
}

fn events_of(channel: RemoteChannel, settings: &NotificationSettings) -> &[NotificationEvent] {
    match channel {
        RemoteChannel::Ntfy => &settings.ntfy.events,
        RemoteChannel::Telegram => &settings.telegram.events,
        RemoteChannel::Discord => &settings.discord.events,
    }
}

impl Sending {
    /// Sends one notice to every channel the settings choose; a failure of one stops none.
    async fn deliver(&self, notice: &Notice) {
        if self.channels.is_empty() {
            return;
        }
        let state = match self.settings.state().await {
            Ok(state) => state,
            Err(error) => {
                tracing::warn!(
                    code = error.code(),
                    kind = notice.kind.as_str(),
                    "cannot read the notification settings, dropped a notice"
                );
                return;
            }
        };
        let targets = self.targets(notice.kind.event(), &state).await;
        if targets.is_empty() {
            return;
        }
        let message = NoticeMessage::new(notice, &state.settings);
        let sends = targets.iter().map(|channel| async {
            match self.secret_of(*channel, &state).await {
                Ok(secret) => {
                    // the outcome is logged where it fails
                    let _ = self
                        .send_one(*channel, &message, secret.as_ref(), &state)
                        .await;
                }
                Err(error) => self.log(*channel, &ChannelFailure::from(&error)),
            }
        });
        join_all(sends).await;
    }

    /// The registered channels that show this event now.
    async fn targets(
        &self,
        event: NotificationEvent,
        state: &NotificationState,
    ) -> Vec<ChannelKind> {
        let settings = &state.settings;
        let mut targets = Vec::new();
        let local = match settings.delivery {
            Delivery::Desktop => Some(ChannelKind::Desktop),
            Delivery::Browser => Some(ChannelKind::Browser),
            Delivery::Off => None,
        };
        if let Some(local) = local
            && settings.events.contains(&event)
            && self.channels.contains_key(&local)
        {
            targets.push(local);
        }
        let mut quiet = None;
        for remote in [
            RemoteChannel::Ntfy,
            RemoteChannel::Telegram,
            RemoteChannel::Discord,
        ] {
            let kind = ChannelKind::from(remote);
            if !self.channels.contains_key(&kind)
                || !state.ready(remote)
                || !events_of(remote, settings).contains(&event)
            {
                continue;
            }
            if quiet.is_none() {
                quiet = Some(self.in_quiet_hours(&settings.quiet_hours).await);
            }
            if quiet == Some(false) {
                targets.push(kind);
            }
        }
        targets
    }

    async fn in_quiet_hours(&self, hours: &QuietHours) -> bool {
        if !hours.enabled {
            return false;
        }
        let now = self.clock.now();
        let offset = self.local_time.offset_minutes(now).await;
        let minute = u16::try_from(minute_with_offset(now, offset)).unwrap_or(0);
        hours.contains(minute)
    }

    /// The secret of a remote channel that holds one.
    async fn secret_of(
        &self,
        channel: ChannelKind,
        state: &NotificationState,
    ) -> Result<Option<Plaintext>, AppError> {
        let Some(remote) = channel.remote().filter(|remote| state.has_secret(*remote)) else {
            return Ok(None);
        };
        self.vault.reveal_channel(remote).await
    }

    async fn send_one(
        &self,
        channel: ChannelKind,
        message: &NoticeMessage,
        secret: Option<&Plaintext>,
        state: &NotificationState,
    ) -> Result<(), ChannelFailure> {
        let outcome = self.try_send(channel, message, secret, state).await;
        if let Err(failure) = &outcome {
            self.log(channel, failure);
        }
        outcome
    }

    async fn try_send(
        &self,
        channel: ChannelKind,
        message: &NoticeMessage,
        secret: Option<&Plaintext>,
        state: &NotificationState,
    ) -> Result<(), ChannelFailure> {
        let Some(sender) = self.channels.get(&channel) else {
            return Err(ChannelFailure::new(
                UNAVAILABLE,
                format!("{} is not available on this machine", channel.as_str()),
            ));
        };
        tokio::time::timeout(self.limit, sender.send(message, secret, &state.settings))
            .await
            .unwrap_or_else(|_| {
                Err(ChannelFailure::new(
                    TIMEOUT,
                    format!("{} did not answer in time", channel.as_str()),
                ))
            })
            .map_err(|failure| redact(failure, secret))
    }

    /// One warning per failure with channel and code, never the text; a missing helper once.
    fn log(&self, channel: ChannelKind, failure: &ChannelFailure) {
        if self.told.loud(channel, failure.code) {
            tracing::warn!(
                channel = channel.as_str(),
                code = failure.code,
                "notice not sent"
            );
        } else {
            tracing::debug!(
                channel = channel.as_str(),
                code = failure.code,
                "notice not sent"
            );
        }
    }
}

/// The failure with the secret replaced in every form it may come back in.
fn redact(mut failure: ChannelFailure, secret: Option<&Plaintext>) -> ChannelFailure {
    let Some(secret) = secret else {
        return failure;
    };
    failure.text = redact::redact(&failure.text, &String::from_utf8_lossy(secret.expose()));
    failure
}

/// Which channels had their missing helper reported.
#[derive(Default)]
struct Told(Mutex<HashSet<ChannelKind>>);

impl Told {
    /// Whether a failure is worth a warning: a missing helper only the first time, no tab never.
    fn loud(&self, channel: ChannelKind, code: &str) -> bool {
        match code {
            NO_LISTENER => false,
            HELPER_MISSING => self.0.lock().insert(channel),
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(settings: NotificationSettings, secrets: &[RemoteChannel]) -> NotificationState {
        NotificationState {
            settings,
            saved: true,
            secrets: secrets.to_vec(),
        }
    }

    #[test]
    fn a_missing_helper_is_told_once_per_channel_and_other_failures_every_time() {
        let told = Told::default();
        assert!(told.loud(ChannelKind::Desktop, HELPER_MISSING));
        assert!(!told.loud(ChannelKind::Desktop, HELPER_MISSING));
        assert!(told.loud(ChannelKind::Browser, HELPER_MISSING));
        assert!(told.loud(ChannelKind::Desktop, "toast-failed"));
        assert!(told.loud(ChannelKind::Desktop, "toast-failed"));
    }

    #[test]
    fn a_closed_browser_is_not_worth_a_warning() {
        let told = Told::default();
        assert!(!told.loud(ChannelKind::Browser, NO_LISTENER));
    }

    #[test]
    fn the_reason_agrees_with_the_readiness_of_each_remote_channel() {
        let mut every = NotificationSettings::default();
        every.ntfy.enabled = true;
        every.ntfy.topic = String::from("alerts");
        every.telegram.enabled = true;
        every.telegram.chat_id = String::from("42");
        every.discord.enabled = true;
        let all = [
            RemoteChannel::Ntfy,
            RemoteChannel::Telegram,
            RemoteChannel::Discord,
        ];
        let mut cases = vec![
            state(NotificationSettings::default(), &[]),
            state(every.clone(), &[]),
            state(every.clone(), &all),
        ];
        let mut no_topic = every.clone();
        no_topic.ntfy.topic.clear();
        cases.push(state(no_topic, &all));
        let mut no_chat = every;
        no_chat.telegram.chat_id.clear();
        cases.push(state(no_chat, &all));
        for case in cases {
            for remote in all {
                assert_eq!(
                    not_ready(remote.into(), &case).is_none(),
                    case.ready(remote),
                    "{remote:?} {case:?}"
                );
            }
        }
    }

    #[test]
    fn desktop_and_browser_are_ready_only_for_their_own_delivery() {
        for (delivery, desktop, browser) in [
            (Delivery::Desktop, true, false),
            (Delivery::Browser, false, true),
            (Delivery::Off, false, false),
        ] {
            let settings = NotificationSettings {
                delivery,
                ..NotificationSettings::default()
            };
            let case = state(settings, &[]);
            assert_eq!(not_ready(ChannelKind::Desktop, &case).is_none(), desktop);
            assert_eq!(not_ready(ChannelKind::Browser, &case).is_none(), browser);
        }
        let off = NotificationSettings {
            delivery: Delivery::Off,
            ..NotificationSettings::default()
        };
        let reason = not_ready(ChannelKind::Desktop, &state(off, &[])).unwrap();
        assert_eq!(reason, "delivery is off, not desktop");
    }
}
