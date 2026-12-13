#![allow(
    clippy::assert_is_empty,
    clippy::panic,
    clippy::unnecessary_wraps,
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "integration tests fail loudly and read as one story"
)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use nullradix_app::dispatch::local_time::LocalTime;
use nullradix_app::notification_settings::{
    Edit, NotificationSettingsRepository, NotificationSettingsService, SettingsWriter,
    StoredNotifications,
};
use nullradix_app::notifications::channel::{
    ChannelFailure, ChannelKind, NoticeChannel, NoticeMessage,
};
use nullradix_app::notifications::service::{Channels, NotificationService};
use nullradix_app::notifier::{Notice, NoticeKind, NoticeSubject, Notifier};
use nullradix_app::secrets::repository::ChannelSecretWrite;
use nullradix_app::secrets::service::SecretVault;
use nullradix_app::secrets::testing::{FailingSecretStore, memory_vault};
use nullradix_app::secrets::vault::{Plaintext, SecretStoreKeys};
use nullradix_app::{AppError, Change, ChangeSignal, Clock, ErrorKind, SystemClock};
use nullradix_domain::{
    Delivery, DiscordPatch, NotificationPatch, NotificationSettings, NtfyPatch, QuietHoursPatch,
    RemoteChannel, TelegramPatch, Timestamp,
};
use nullradix_store::Store;
use tokio::sync::{Notify, Semaphore};

const TOKEN: &[u8] = b"123456:telegram-token-value-0123456789";
const WEBHOOK: &[u8] = b"https://discord.com/api/webhooks/12345/webhook-token-value-0123";
/// A send limit no test reaches.
const LONG: Duration = Duration::from_secs(60);
const MINUTE: i64 = 60_000;
const DAY: i64 = 24 * 60 * MINUTE;

/// What a fake channel took.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Taken {
    message: NoticeMessage,
    secret: Option<Vec<u8>>,
}

#[derive(Default)]
struct Fake {
    taken: Mutex<Vec<Taken>>,
    fails: Mutex<Option<ChannelFailure>>,
    gate: Option<Arc<Semaphore>>,
    entered: Notify,
    /// Fails with a text that holds the secret twice, as a careless service would.
    echoes: bool,
    /// Fails with the secret in other forms: encoded, in pieces, in another case.
    echoes_forms: bool,
}

impl Fake {
    fn held(gate: &Arc<Semaphore>) -> Arc<Self> {
        Arc::new(Self {
            gate: Some(gate.clone()),
            ..Self::default()
        })
    }

    fn echoing() -> Arc<Self> {
        Arc::new(Self {
            echoes: true,
            ..Self::default()
        })
    }

    fn echoing_forms() -> Arc<Self> {
        Arc::new(Self {
            echoes_forms: true,
            ..Self::default()
        })
    }

    fn failing(code: &'static str, text: &str) -> Arc<Self> {
        let fake = Arc::new(Self::default());
        *fake.fails.lock().unwrap() = Some(ChannelFailure::new(code, text));
        fake
    }

    fn taken(&self) -> Vec<Taken> {
        self.taken.lock().unwrap().clone()
    }

    fn titles(&self) -> Vec<String> {
        self.taken().into_iter().map(|t| t.message.title).collect()
    }
}

#[async_trait]
impl NoticeChannel for Fake {
    async fn send(
        &self,
        message: &NoticeMessage,
        secret: Option<&Plaintext>,
        _settings: &NotificationSettings,
    ) -> Result<(), ChannelFailure> {
        self.entered.notify_one();
        if let Some(gate) = &self.gate {
            gate.acquire().await.unwrap().forget();
        }
        if self.echoes_forms {
            let secret = secret.map_or_else(String::new, |secret| {
                String::from_utf8_lossy(secret.expose()).into_owned()
            });
            let token = secret.rsplit('/').next().unwrap_or_default().to_owned();
            let encoded = secret.replace(':', "%3A").replace('/', "%2F");
            return Err(ChannelFailure::new(
                "rejected",
                format!(
                    "bad {encoded} at /api/webhooks/12345/{} and {}",
                    token.to_ascii_uppercase(),
                    token.replace('-', "%2D")
                ),
            ));
        }
        if self.echoes {
            let secret = secret.map_or_else(String::new, |secret| {
                String::from_utf8_lossy(secret.expose()).into_owned()
            });
            let padding = "x".repeat(290);
            return Err(ChannelFailure::new(
                "rejected",
                format!("{padding}{secret} answered 401 for {secret}"),
            ));
        }
        if let Some(failure) = self.fails.lock().unwrap().clone() {
            return Err(failure);
        }
        self.taken.lock().unwrap().push(Taken {
            message: message.clone(),
            secret: secret.map(|secret| secret.expose().to_vec()),
        });
        Ok(())
    }
}

struct FixedClock(Mutex<Timestamp>);

impl Clock for FixedClock {
    fn now(&self) -> Timestamp {
        *self.0.lock().unwrap()
    }
}

struct Offset(i32);

#[async_trait]
impl LocalTime for Offset {
    async fn offset_minutes(&self, _at: Timestamp) -> i32 {
        self.0
    }
}

/// The five fake channels in the order of `ChannelKind`.
struct Fakes([Arc<Fake>; 5]);

impl Fakes {
    fn plain() -> Self {
        Self(std::array::from_fn(|_| Arc::new(Fake::default())))
    }

    fn with(mut self, kind: ChannelKind, fake: Arc<Fake>) -> Self {
        self.0[index(kind)] = fake;
        self
    }
}

fn index(kind: ChannelKind) -> usize {
    match kind {
        ChannelKind::Desktop => 0,
        ChannelKind::Browser => 1,
        ChannelKind::Ntfy => 2,
        ChannelKind::Telegram => 3,
        ChannelKind::Discord => 4,
    }
}

struct Fixture {
    service: Arc<NotificationService>,
    settings: Arc<NotificationSettingsService>,
    store: Arc<Store>,
    vault: Arc<SecretVault>,
    clock: Arc<FixedClock>,
    fakes: Fakes,
    _dir: nullradix_testkit::TestDir,
}

fn at(hour: i64, minute: i64) -> Timestamp {
    Timestamp::from_millis(20_000 * DAY + (hour * 60 + minute) * MINUTE)
}

async fn fixture() -> Fixture {
    build(Fakes::plain(), 0, None, LONG).await
}

/// The service over fakes; `unreadable` replaces the settings store.
async fn build(
    fakes: Fakes,
    offset: i32,
    unreadable: Option<Arc<dyn NotificationSettingsRepository>>,
    limit: Duration,
) -> Fixture {
    let dir = nullradix_testkit::tempdir();
    let store = Arc::new(Store::open(&dir.path().join("nullradix.db")).await.unwrap());
    let vault = memory_vault(store.clone());
    let repository: Arc<dyn NotificationSettingsRepository> =
        unreadable.unwrap_or_else(|| store.clone());
    let settings = Arc::new(NotificationSettingsService::new(
        repository,
        vault.clone(),
        Arc::new(SystemClock),
        ChangeSignal::new(),
    ));
    let mut channels = Channels::new();
    for kind in [
        ChannelKind::Desktop,
        ChannelKind::Browser,
        ChannelKind::Ntfy,
        ChannelKind::Telegram,
        ChannelKind::Discord,
    ] {
        channels.insert(kind, fakes.0[index(kind)].clone());
    }
    let clock = Arc::new(FixedClock(Mutex::new(at(12, 0))));
    let service = NotificationService::new(
        settings.clone(),
        vault.clone(),
        channels,
        clock.clone(),
        Arc::new(Offset(offset)),
    )
    .with_send_limit(limit);
    Fixture {
        service: Arc::new(service),
        settings,
        store,
        vault,
        clock,
        fakes,
        _dir: dir,
    }
}

impl Fixture {
    fn fake(&self, kind: ChannelKind) -> &Fake {
        &self.fakes.0[index(kind)]
    }

    fn desktop(&self) -> &Fake {
        self.fake(ChannelKind::Desktop)
    }

    fn ntfy(&self) -> &Fake {
        self.fake(ChannelKind::Ntfy)
    }

    async fn patch(&self, patch: NotificationPatch) {
        self.settings
            .patch(&patch, SettingsWriter::Person)
            .await
            .unwrap();
    }

    async fn seed(&self, channel: RemoteChannel, secret: &[u8]) {
        let expected = self.store.read().await.unwrap().map(|row| row.version);
        let written = self
            .vault
            .put_channel(channel, secret, expected)
            .await
            .unwrap();
        assert!(
            matches!(written, ChannelSecretWrite::Applied(_)),
            "{written:?}"
        );
    }

    fn at(&self, moment: Timestamp) {
        *self.clock.0.lock().unwrap() = moment;
    }

    async fn blocked(&self) {
        self.service.deliver(&notice(NoticeKind::Blocked)).await;
    }
}

fn notice(kind: NoticeKind) -> Notice {
    Notice {
        kind,
        subject: NoticeSubject::Ticket(String::from("ARC-0042")),
        title: String::from("Favorites"),
        text: String::from("something happened"),
    }
}

fn events(list: &[&str]) -> Option<Vec<String>> {
    Some(list.iter().map(|event| (*event).to_owned()).collect())
}

fn ntfy_on() -> NotificationPatch {
    NotificationPatch {
        ntfy: Some(NtfyPatch {
            enabled: Some(true),
            topic: Some(String::from("alerts")),
            ..NtfyPatch::default()
        }),
        ..NotificationPatch::default()
    }
}

fn quiet() -> NotificationPatch {
    NotificationPatch {
        quiet_hours: Some(QuietHoursPatch {
            enabled: Some(true),
            ..QuietHoursPatch::default()
        }),
        ..NotificationPatch::default()
    }
}

fn delivery(delivery: Delivery) -> NotificationPatch {
    NotificationPatch {
        delivery: Some(delivery),
        ..NotificationPatch::default()
    }
}

async fn until(condition: impl Fn() -> bool) {
    for _ in 0..2000 {
        if condition() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the condition never held");
}

#[tokio::test]
async fn default_settings_send_every_dispatcher_notice_to_the_desktop_as_before() {
    let f = fixture().await;
    let kinds = [
        (NoticeKind::Merged, "Merged"),
        (NoticeKind::Blocked, "Blocked"),
        (NoticeKind::Question, "Question from an agent"),
        (NoticeKind::Paused, "Dispatcher paused"),
        (NoticeKind::Review, "Ready for review"),
        (NoticeKind::Stuck, "Autopilot stuck"),
        (NoticeKind::MergeWaiting, "Merge waiting"),
    ];
    for (kind, _) in kinds {
        f.service.deliver(&notice(kind)).await;
    }
    let titles: Vec<_> = kinds.iter().map(|(_, title)| (*title).to_owned()).collect();
    assert_eq!(f.desktop().titles(), titles);
    let first = &f.desktop().taken()[0].message;
    assert_eq!(first.line1, "ARC-0042 Favorites");
    assert_eq!(first.line2, "something happened");
    assert_eq!(first.app_link, "nullradix://ticket/ARC-0042");
    assert_eq!(first.tag, "t-ARC-0042");
    for other in [
        ChannelKind::Browser,
        ChannelKind::Ntfy,
        ChannelKind::Telegram,
        ChannelKind::Discord,
    ] {
        assert!(f.fake(other).taken().is_empty(), "{other:?}");
    }
}

#[tokio::test]
async fn delivery_off_sends_nothing_and_browser_goes_to_the_browser_only() {
    let f = fixture().await;
    f.patch(delivery(Delivery::Off)).await;
    f.blocked().await;
    assert!(f.desktop().taken().is_empty());
    assert!(f.fake(ChannelKind::Browser).taken().is_empty());
    f.patch(delivery(Delivery::Browser)).await;
    f.blocked().await;
    assert!(f.desktop().taken().is_empty());
    assert_eq!(f.fake(ChannelKind::Browser).titles(), ["Blocked"]);
}

#[tokio::test]
async fn an_event_missing_from_the_list_skips_the_desktop() {
    let f = fixture().await;
    f.patch(NotificationPatch {
        events: events(&["question"]),
        ..NotificationPatch::default()
    })
    .await;
    f.service.deliver(&notice(NoticeKind::Merged)).await;
    assert!(f.desktop().taken().is_empty());
    // both question kinds belong to the question event
    f.service.deliver(&notice(NoticeKind::Question)).await;
    f.service.deliver(&notice(NoticeKind::QuestionNew)).await;
    assert_eq!(f.desktop().titles().len(), 2);
    f.patch(NotificationPatch {
        events: events(&[]),
        ..NotificationPatch::default()
    })
    .await;
    f.service.deliver(&notice(NoticeKind::Question)).await;
    assert_eq!(f.desktop().titles().len(), 2);
}

#[tokio::test]
async fn both_budget_kinds_follow_the_budget_event() {
    let f = fixture().await;
    let budget = |kind| Notice {
        kind,
        subject: NoticeSubject::Budget(String::from("b1")),
        title: String::from("Day budget of all runs"),
        text: String::from("8.00 of 10.00 USD (80 %)"),
    };
    let both = [NoticeKind::BudgetWarning, NoticeKind::BudgetReached];
    f.patch(NotificationPatch {
        events: events(&["merged"]),
        ..NotificationPatch::default()
    })
    .await;
    for kind in both {
        f.service.deliver(&budget(kind)).await;
    }
    assert!(f.desktop().taken().is_empty());
    f.patch(NotificationPatch {
        events: events(&["budget"]),
        ..NotificationPatch::default()
    })
    .await;
    for kind in both {
        f.service.deliver(&budget(kind)).await;
    }
    assert_eq!(f.desktop().titles(), ["Budget warning", "Budget reached"]);
    let first = &f.desktop().taken()[0].message;
    assert_eq!(first.line1, "Day budget of all runs");
    assert_eq!(first.app_link, "nullradix://open/costs");
    assert_eq!(first.tag, "budget-b1");
    // another budget has its own tag, so its notice does not replace this one
    let other = Notice {
        subject: NoticeSubject::Budget(String::from("b2")),
        ..budget(NoticeKind::BudgetWarning)
    };
    f.service.deliver(&other).await;
    assert_eq!(f.desktop().taken()[2].message.tag, "budget-b2");
}

#[tokio::test]
async fn a_remote_channel_needs_to_be_ready_and_to_list_the_event() {
    let f = fixture().await;
    // not switched on
    f.blocked().await;
    assert!(f.ntfy().taken().is_empty());
    f.patch(ntfy_on()).await;
    f.blocked().await;
    assert_eq!(f.ntfy().titles(), ["Blocked"]);
    assert_eq!(f.ntfy().taken()[0].secret, None, "ntfy needs no token");
    // no topic: not ready
    f.patch(NotificationPatch {
        ntfy: Some(NtfyPatch {
            topic: Some(String::new()),
            ..NtfyPatch::default()
        }),
        ..NotificationPatch::default()
    })
    .await;
    f.blocked().await;
    assert_eq!(f.ntfy().titles().len(), 1);
    // a topic again, but the event is not in the channel's list
    f.patch(NotificationPatch {
        ntfy: Some(NtfyPatch {
            topic: Some(String::from("alerts")),
            events: events(&["question"]),
            ..NtfyPatch::default()
        }),
        ..NotificationPatch::default()
    })
    .await;
    f.blocked().await;
    assert_eq!(f.ntfy().titles().len(), 1);
    f.service.deliver(&notice(NoticeKind::Question)).await;
    assert_eq!(f.ntfy().titles().len(), 2);
}

#[tokio::test]
async fn telegram_and_discord_send_with_their_secret_and_the_remote_default_events() {
    let f = fixture().await;
    f.patch(NotificationPatch {
        telegram: Some(TelegramPatch {
            enabled: Some(true),
            chat_id: Some(String::from("-42")),
            ..TelegramPatch::default()
        }),
        discord: Some(DiscordPatch {
            enabled: Some(true),
            ..DiscordPatch::default()
        }),
        ..NotificationPatch::default()
    })
    .await;
    let telegram = f.fake(ChannelKind::Telegram);
    let discord = f.fake(ChannelKind::Discord);
    // switched on, but there is no token and no webhook
    f.blocked().await;
    assert!(telegram.taken().is_empty());
    assert!(discord.taken().is_empty());
    f.seed(RemoteChannel::Telegram, TOKEN).await;
    f.seed(RemoteChannel::Discord, WEBHOOK).await;
    f.blocked().await;
    assert_eq!(telegram.taken()[0].secret.as_deref(), Some(TOKEN));
    assert_eq!(discord.taken()[0].secret.as_deref(), Some(WEBHOOK));
    // merged and session-ready are not among the remote defaults
    f.service.deliver(&notice(NoticeKind::Merged)).await;
    f.service.deliver(&notice(NoticeKind::SessionReady)).await;
    assert_eq!(telegram.taken().len(), 1);
    assert_eq!(discord.taken().len(), 1);
}

#[tokio::test]
async fn quiet_hours_silence_the_remote_channels_only() {
    let f = fixture().await;
    f.patch(ntfy_on()).await;
    f.patch(quiet()).await;
    f.at(at(23, 30));
    f.blocked().await;
    assert!(f.ntfy().taken().is_empty(), "inside 22:00 to 07:00");
    assert_eq!(
        f.desktop().titles(),
        ["Blocked"],
        "the desktop always shows"
    );
    f.at(at(6, 59));
    f.blocked().await;
    assert!(f.ntfy().taken().is_empty());
    f.at(at(7, 0));
    f.blocked().await;
    assert_eq!(f.ntfy().titles().len(), 1, "07:00 is outside");
    f.at(at(21, 59));
    f.blocked().await;
    assert_eq!(f.ntfy().titles().len(), 2);
    f.at(at(22, 0));
    f.blocked().await;
    assert_eq!(f.ntfy().titles().len(), 2, "22:00 is inside");
}

#[tokio::test]
async fn disabled_quiet_hours_never_silence() {
    let f = fixture().await;
    f.patch(ntfy_on()).await;
    f.at(at(23, 30));
    f.blocked().await;
    assert_eq!(f.ntfy().titles().len(), 1);
}

#[tokio::test]
async fn quiet_hours_are_read_on_the_local_clock_at_the_moment_of_the_notice() {
    // the local clock is two hours ahead of UTC
    let f = build(Fakes::plain(), 120, None, LONG).await;
    f.patch(ntfy_on()).await;
    f.patch(quiet()).await;
    f.at(at(21, 30));
    f.blocked().await;
    assert!(f.ntfy().taken().is_empty(), "21:30 UTC is 23:30 locally");
    f.at(at(4, 59));
    f.blocked().await;
    assert!(f.ntfy().taken().is_empty(), "04:59 UTC is 06:59 locally");
    f.at(at(5, 0));
    f.blocked().await;
    assert_eq!(f.ntfy().titles().len(), 1, "05:00 UTC is 07:00 locally");
}

#[tokio::test]
async fn a_failing_channel_does_not_stop_another() {
    let fakes = Fakes::plain().with(
        ChannelKind::Desktop,
        Fake::failing("toast-failed", "no helper"),
    );
    let f = build(fakes, 0, None, LONG).await;
    f.patch(ntfy_on()).await;
    f.blocked().await;
    assert!(f.desktop().taken().is_empty());
    assert_eq!(f.ntfy().titles(), ["Blocked"]);
}

/// A settings repository that cannot be read; it counts the reads.
#[derive(Default)]
struct Unreadable {
    reads: AtomicUsize,
}

#[async_trait]
impl NotificationSettingsRepository for Unreadable {
    async fn read(&self) -> Result<Option<StoredNotifications>, AppError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        Err(AppError::unavailable("database-down", "cannot read"))
    }

    async fn edit(
        &self,
        _edit: &Edit<'_>,
        _at: Timestamp,
    ) -> Result<(StoredNotifications, Option<Change>), AppError> {
        Err(AppError::unavailable("database-down", "cannot write"))
    }
}

#[tokio::test]
async fn a_settings_read_error_skips_the_notice_and_the_worker_goes_on() {
    let broken = Arc::new(Unreadable::default());
    let f = build(Fakes::plain(), 0, Some(broken.clone()), LONG).await;
    f.blocked().await;
    assert!(f.desktop().taken().is_empty());
    assert_eq!(broken.reads.load(Ordering::SeqCst), 1);
    let worker = f.service.start();
    f.service
        .notify(&notice(NoticeKind::Blocked))
        .await
        .unwrap();
    f.service.notify(&notice(NoticeKind::Merged)).await.unwrap();
    // each queued notice reached the failing read, and the worker still runs
    until(|| broken.reads.load(Ordering::SeqCst) == 3).await;
    assert!(!worker.is_finished());
    assert!(f.desktop().taken().is_empty());
    worker.abort();
}

#[tokio::test]
async fn notify_returns_while_a_channel_is_held_and_the_queue_drops_the_overflow() {
    let gate = Arc::new(Semaphore::new(0));
    let fakes = Fakes::plain().with(ChannelKind::Desktop, Fake::held(&gate));
    let f = build(fakes, 0, None, LONG).await;
    let worker = f.service.start();
    // the worker takes the first notice and the channel holds it
    f.service.notify(&notice(NoticeKind::Merged)).await.unwrap();
    f.desktop().entered.notified().await;
    assert!(f.desktop().taken().is_empty());
    // the queue holds 64 more; the next ones are dropped and counted
    for _ in 0..64 {
        f.service.notify(&notice(NoticeKind::Merged)).await.unwrap();
    }
    assert_eq!(f.service.dropped(), 0);
    f.service.notify(&notice(NoticeKind::Merged)).await.unwrap();
    f.service.notify(&notice(NoticeKind::Merged)).await.unwrap();
    assert_eq!(f.service.dropped(), 2);
    gate.add_permits(1000);
    until(|| f.desktop().taken().len() == 65).await;
    worker.abort();
}

#[tokio::test]
async fn notices_are_sent_in_the_order_they_came() {
    let f = fixture().await;
    let worker = f.service.start();
    for kind in [NoticeKind::Merged, NoticeKind::Blocked, NoticeKind::Review] {
        f.service.notify(&notice(kind)).await.unwrap();
    }
    until(|| f.desktop().taken().len() == 3).await;
    assert_eq!(
        f.desktop().titles(),
        ["Merged", "Blocked", "Ready for review"]
    );
    worker.abort();
}

#[tokio::test]
async fn a_channel_that_never_answers_is_given_up_and_reported_by_the_test() {
    let gate = Arc::new(Semaphore::new(0));
    let fakes = Fakes::plain().with(ChannelKind::Desktop, Fake::held(&gate));
    let f = build(fakes, 0, None, Duration::from_millis(250)).await;
    f.patch(ntfy_on()).await;
    // the held desktop does not keep ntfy from getting the notice
    f.blocked().await;
    assert_eq!(f.ntfy().titles(), ["Blocked"]);
    let error = f.service.test(ChannelKind::Desktop).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::BadGateway);
    assert_eq!(error.message(), "desktop did not answer in time");
}

#[tokio::test]
async fn the_test_route_needs_a_ready_registered_channel() {
    let f = fixture().await;
    // delivery is desktop, so browser is not ready
    let error = f.service.test(ChannelKind::Browser).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Conflict);
    assert_eq!(error.code(), "notification-channel-not-ready");
    assert_eq!(error.message(), "delivery is desktop, not browser");
    f.patch(delivery(Delivery::Off)).await;
    let error = f.service.test(ChannelKind::Desktop).await.unwrap_err();
    assert_eq!(error.message(), "delivery is off, not desktop");
    for (channel, text) in [
        (ChannelKind::Ntfy, "ntfy is not switched on"),
        (ChannelKind::Telegram, "Telegram is not switched on"),
        (ChannelKind::Discord, "Discord is not switched on"),
    ] {
        let error = f.service.test(channel).await.unwrap_err();
        assert_eq!(error.code(), "notification-channel-not-ready");
        assert_eq!(error.message(), text);
    }
    f.patch(NotificationPatch {
        telegram: Some(TelegramPatch {
            enabled: Some(true),
            chat_id: Some(String::from("5")),
            ..TelegramPatch::default()
        }),
        ..NotificationPatch::default()
    })
    .await;
    let error = f.service.test(ChannelKind::Telegram).await.unwrap_err();
    assert_eq!(error.message(), "Telegram has no bot token");
    for kind in [
        ChannelKind::Desktop,
        ChannelKind::Telegram,
        ChannelKind::Ntfy,
    ] {
        assert!(f.fake(kind).taken().is_empty());
    }
}

#[tokio::test]
async fn a_channel_not_registered_is_not_available_on_this_machine() {
    let f = fixture().await;
    let bare = NotificationService::new(
        f.settings.clone(),
        f.vault.clone(),
        Channels::new(),
        Arc::new(SystemClock),
        Arc::new(Offset(0)),
    );
    let error = bare.test(ChannelKind::Desktop).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Conflict);
    assert_eq!(error.code(), "notification-channel-not-ready");
    assert_eq!(error.message(), "desktop is not available on this machine");
    // the same settings do send when the channel exists
    f.service.test(ChannelKind::Desktop).await.unwrap();
}

#[tokio::test]
async fn the_test_route_sends_the_example_and_ignores_events_and_quiet_hours() {
    let f = fixture().await;
    f.patch(ntfy_on()).await;
    f.patch(quiet()).await;
    f.patch(NotificationPatch {
        events: events(&[]),
        ntfy: Some(NtfyPatch {
            events: events(&[]),
            ..NtfyPatch::default()
        }),
        ..NotificationPatch::default()
    })
    .await;
    f.at(at(23, 30));
    f.service.test(ChannelKind::Desktop).await.unwrap();
    f.service.test(ChannelKind::Ntfy).await.unwrap();
    for fake in [f.desktop(), f.ntfy()] {
        let taken = fake.taken();
        assert_eq!(taken.len(), 1);
        let message = &taken[0].message;
        assert_eq!(message.kind, NoticeKind::SessionWaiting);
        assert!(message.urgent);
        assert_eq!(message.title, "Session needs your answer");
        assert_eq!(message.line1, "ARC-0042 Favorites");
        assert_eq!(message.line2, "Test notice from NULLRADIX");
    }
    // a real notice stays silenced by the same settings
    f.blocked().await;
    assert_eq!(f.desktop().taken().len(), 1);
    assert_eq!(f.ntfy().taken().len(), 1);
}

#[tokio::test]
async fn a_failing_test_is_a_bad_gateway_with_the_bounded_failure_text() {
    let fakes = Fakes::plain().with(
        ChannelKind::Ntfy,
        Fake::failing("rejected", "ntfy answered 403: forbidden"),
    );
    let f = build(fakes, 0, None, LONG).await;
    f.patch(ntfy_on()).await;
    let error = f.service.test(ChannelKind::Ntfy).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::BadGateway);
    assert_eq!(error.code(), "notification-failed");
    assert_eq!(error.message(), "ntfy answered 403: forbidden");

    let fakes = Fakes::plain().with(
        ChannelKind::Ntfy,
        Fake::failing("rejected", &"x".repeat(5000)),
    );
    let f = build(fakes, 0, None, LONG).await;
    f.patch(ntfy_on()).await;
    let error = f.service.test(ChannelKind::Ntfy).await.unwrap_err();
    assert_eq!(error.message().chars().count(), 300);
}

#[tokio::test]
async fn a_failure_text_never_carries_the_secret_even_where_the_cut_would_split_it() {
    let fakes = Fakes::plain().with(ChannelKind::Telegram, Fake::echoing());
    let f = build(fakes, 0, None, LONG).await;
    f.patch(NotificationPatch {
        telegram: Some(TelegramPatch {
            enabled: Some(true),
            chat_id: Some(String::from("5")),
            ..TelegramPatch::default()
        }),
        ..NotificationPatch::default()
    })
    .await;
    f.seed(RemoteChannel::Telegram, TOKEN).await;
    let error = f.service.test(ChannelKind::Telegram).await.unwrap_err();
    assert_eq!(error.code(), "notification-failed");
    let text = error.message();
    assert!(text.contains("[secret]"), "{text}");
    for part in ["123456", "telegram-token", "0123456789"] {
        assert!(!text.contains(part), "{text}");
    }
    assert_eq!(text.chars().count(), 300);
    // the worker's path through the same send logs and goes on
    f.service.deliver(&notice(NoticeKind::Blocked)).await;
}

#[tokio::test]
async fn a_failure_text_never_carries_the_secret_in_another_form() {
    let fakes = Fakes::plain().with(ChannelKind::Discord, Fake::echoing_forms());
    let f = build(fakes, 0, None, LONG).await;
    f.patch(NotificationPatch {
        discord: Some(DiscordPatch {
            enabled: Some(true),
            ..DiscordPatch::default()
        }),
        ..NotificationPatch::default()
    })
    .await;
    f.seed(RemoteChannel::Discord, WEBHOOK).await;
    let error = f.service.test(ChannelKind::Discord).await.unwrap_err();
    let text = error.message();
    assert!(text.contains("[secret]"), "{text}");
    for part in [
        "webhook-token-value",
        "webhook%2Dtoken",
        "WEBHOOK-TOKEN",
        "%2F12345%2F",
    ] {
        assert!(!text.contains(part), "{text}");
    }
}

#[tokio::test]
async fn a_vault_error_on_the_test_route_stays_the_vault_error() {
    let f = fixture().await;
    f.patch(NotificationPatch {
        telegram: Some(TelegramPatch {
            enabled: Some(true),
            chat_id: Some(String::from("5")),
            ..TelegramPatch::default()
        }),
        ..NotificationPatch::default()
    })
    .await;
    f.seed(RemoteChannel::Telegram, TOKEN).await;
    // the same database, but the key of the vault cannot be loaded
    let broken = Arc::new(SecretVault::new(
        f.store.clone(),
        Arc::new(SecretStoreKeys::new(Arc::new(FailingSecretStore))),
        Arc::new(SystemClock),
    ));
    let expected = broken
        .reveal_channel(RemoteChannel::Telegram)
        .await
        .unwrap_err();
    let telegram = Arc::new(Fake::default());
    let mut channels = Channels::new();
    channels.insert(
        ChannelKind::Telegram,
        telegram.clone() as Arc<dyn NoticeChannel>,
    );
    let service = NotificationService::new(
        f.settings.clone(),
        broken,
        channels,
        Arc::new(SystemClock),
        Arc::new(Offset(0)),
    );
    let error = service.test(ChannelKind::Telegram).await.unwrap_err();
    assert_ne!(error.kind(), ErrorKind::BadGateway);
    assert_eq!(error.kind(), expected.kind());
    assert_eq!(error.code(), expected.code());
    assert!(telegram.taken().is_empty());
}

#[tokio::test]
async fn a_service_without_channels_does_not_read_the_settings() {
    let broken = Arc::new(Unreadable::default());
    let f = build(Fakes::plain(), 0, Some(broken.clone()), LONG).await;
    let bare = NotificationService::new(
        Arc::new(NotificationSettingsService::new(
            broken.clone(),
            f.vault.clone(),
            Arc::new(SystemClock),
            ChangeSignal::new(),
        )),
        f.vault.clone(),
        Channels::new(),
        Arc::new(SystemClock),
        Arc::new(Offset(0)),
    );
    bare.deliver(&notice(NoticeKind::Blocked)).await;
    assert_eq!(broken.reads.load(Ordering::SeqCst), 0);
}
