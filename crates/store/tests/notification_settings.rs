#![allow(
    clippy::unwrap_used,
    clippy::assert_is_empty,
    clippy::too_many_lines,
    reason = "integration tests fail loudly and read as one story"
)]

use std::io::Write;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use nullradix_app::notification_settings::{
    Edit, Edited, NOTIFICATIONS_FEED_ID, NotificationSettingsRepository,
    NotificationSettingsService, SettingsWriter, StoredNotifications,
};
use nullradix_app::secrets::repository::ChannelSecretWrite;
use nullradix_app::secrets::service::SecretVault;
use nullradix_app::secrets::testing::memory_vault;
use nullradix_app::{AppError, Change, ChangeFeed, ChangeOp, ChangeSignal, Entity, SystemClock};
use nullradix_domain::{
    Delivery, DiscordPatch, NotificationEvent, NotificationPatch, NotificationSettings, NtfyPatch,
    RemoteChannel, TelegramPatch, Timestamp, Version,
};
use nullradix_store::Store;
use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use tracing_subscriber::fmt::MakeWriter;

const PERSON: SettingsWriter = SettingsWriter::Person;
const TOKEN: SettingsWriter = SettingsWriter::Other;

struct Fixture {
    service: Arc<NotificationSettingsService>,
    store: Arc<Store>,
    vault: Arc<SecretVault>,
    raw: SqlitePool,
    _dir: nullradix_testkit::TestDir,
}

fn service_over(
    repository: Arc<dyn NotificationSettingsRepository>,
    vault: &Arc<SecretVault>,
) -> Arc<NotificationSettingsService> {
    Arc::new(NotificationSettingsService::new(
        repository,
        vault.clone(),
        Arc::new(SystemClock),
        ChangeSignal::new(),
    ))
}

async fn fixture() -> Fixture {
    let dir = nullradix_testkit::tempdir();
    let path = dir.path().join("nullradix.db");
    let store = Arc::new(Store::open(&path).await.unwrap());
    let raw = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(&path)
                .busy_timeout(Duration::from_mins(1)),
        )
        .await
        .unwrap();
    let vault = memory_vault(store.clone());
    Fixture {
        service: service_over(store.clone(), &vault),
        store,
        vault,
        raw,
        _dir: dir,
    }
}

impl Fixture {
    async fn feed(&self) -> Vec<(Entity, uuid::Uuid, ChangeOp)> {
        self.store
            .changes_since(0, 1000)
            .await
            .unwrap()
            .into_iter()
            .filter(|change| change.entity == Entity::Setting)
            .map(|change| (change.entity, change.entity_id, change.op))
            .collect()
    }

    async fn row(&self) -> Option<StoredNotifications> {
        self.store.read().await.unwrap()
    }

    async fn secrets(&self) -> Vec<String> {
        sqlx::query_scalar("SELECT channel FROM notification_secrets ORDER BY channel")
            .fetch_all(&self.raw)
            .await
            .unwrap()
    }

    /// Seals a secret for the channel through the vault, as the secret routes will.
    async fn seed(&self, channel: RemoteChannel) {
        let expected = self.row().await.map(|row| row.version);
        let written = self
            .vault
            .put_channel(channel, b"a-secret-value-0123456789", expected)
            .await
            .unwrap();
        assert!(
            matches!(written, ChannelSecretWrite::Applied(_)),
            "{written:?}"
        );
    }

    async fn insert_row(&self, text: &str) {
        sqlx::query(
            "INSERT INTO settings (key, value, version, updated_at)
             VALUES ('notifications', ?, 1, 1)",
        )
        .bind(text)
        .execute(&self.raw)
        .await
        .unwrap();
    }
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

fn delivery(delivery: Delivery) -> NotificationPatch {
    NotificationPatch {
        delivery: Some(delivery),
        ..NotificationPatch::default()
    }
}

fn hero(on: bool) -> NotificationPatch {
    NotificationPatch {
        hero_image: Some(on),
        ..NotificationPatch::default()
    }
}

#[tokio::test]
async fn nothing_saved_reads_as_the_defaults_and_says_so() {
    let f = fixture().await;
    let state = f.service.state().await.unwrap();
    assert!(!state.saved);
    assert_eq!(state.settings, NotificationSettings::default());
    assert_eq!(state.secrets, []);
    assert!(f.row().await.is_none());
    assert!(f.feed().await.is_empty());
}

#[tokio::test]
async fn a_patch_is_kept_answered_whole_and_recorded_once_in_the_feed() {
    let f = fixture().await;
    let patch = NotificationPatch {
        delivery: Some(Delivery::Browser),
        events: Some(vec![String::from("question"), String::from("budget")]),
        ..NotificationPatch::default()
    };
    let saved = f.service.patch(&patch, PERSON).await.unwrap();
    assert!(saved.saved);
    assert_eq!(saved.settings.delivery, Delivery::Browser);
    assert_eq!(
        saved.settings.events,
        [NotificationEvent::Question, NotificationEvent::Budget]
    );
    assert_eq!(saved.settings.ntfy, NotificationSettings::default().ntfy);
    assert_eq!(f.service.state().await.unwrap(), saved);
    assert_eq!(f.row().await.unwrap().version, Version::INITIAL);
    assert_eq!(
        f.feed().await,
        [(Entity::Setting, NOTIFICATIONS_FEED_ID, ChangeOp::Update)]
    );

    let again = f.service.patch(&patch, PERSON).await.unwrap();
    assert_eq!(again, saved);
    assert_eq!(f.feed().await.len(), 1, "an equal patch changes nothing");
    assert_eq!(f.row().await.unwrap().version, Version::INITIAL);

    f.service.patch(&hero(true), PERSON).await.unwrap();
    assert_eq!(f.row().await.unwrap().version, Version::from_stored(2));
    assert_eq!(f.feed().await.len(), 2);
}

#[tokio::test]
async fn an_empty_patch_saves_nothing_and_leaves_the_settings_unsaved() {
    let f = fixture().await;
    for patch in [
        NotificationPatch::default(),
        ntfy(NtfyPatch::default()),
        NotificationPatch {
            discord: Some(DiscordPatch::default()),
            ..NotificationPatch::default()
        },
    ] {
        assert!(!f.service.patch(&patch, TOKEN).await.unwrap().saved);
    }
    assert!(f.row().await.is_none());
    assert!(f.feed().await.is_empty());
}

#[tokio::test]
async fn patches_of_different_fields_that_overlap_keep_each_other() {
    let f = fixture().await;
    let patches = [
        delivery(Delivery::Off),
        hero(true),
        topic("alerts"),
        chat("-42"),
        NotificationPatch {
            events: Some(vec![String::from("merged")]),
            ..NotificationPatch::default()
        },
        NotificationPatch {
            discord: Some(DiscordPatch {
                enabled: Some(true),
                events: None,
            }),
            ..NotificationPatch::default()
        },
    ];
    let writers = patches.map(|patch| {
        let service = f.service.clone();
        tokio::spawn(async move { service.patch(&patch, PERSON).await })
    });
    for writer in writers {
        writer.await.unwrap().unwrap();
    }
    let settings = f.service.state().await.unwrap().settings;
    assert_eq!(settings.delivery, Delivery::Off);
    assert!(settings.hero_image && settings.discord.enabled);
    assert_eq!(settings.ntfy.topic, "alerts");
    assert_eq!(settings.telegram.chat_id, "-42");
    assert_eq!(settings.events, [NotificationEvent::Merged]);
    assert_eq!(f.feed().await.len(), 6, "every patch changed something");
}

/// Holds the write transaction open from inside the edit until the test lets go.
struct HeldOpen {
    store: Arc<Store>,
    entered: Mutex<Sender<()>>,
    release: Mutex<Receiver<()>>,
}

#[async_trait]
impl NotificationSettingsRepository for HeldOpen {
    async fn read(&self) -> Result<Option<StoredNotifications>, AppError> {
        self.store.read().await
    }

    async fn edit(
        &self,
        edit: &Edit<'_>,
        at: Timestamp,
    ) -> Result<(StoredNotifications, Option<Change>), AppError> {
        let held = |text: Option<&str>| {
            let edited = edit(text)?;
            self.entered.lock().unwrap().send(()).unwrap();
            self.release.lock().unwrap().recv().unwrap();
            Ok(edited)
        };
        self.store.edit(&held, at).await
    }
}

/// Says when the second writer has asked to edit.
struct Announced {
    store: Arc<Store>,
    called: Mutex<Sender<()>>,
}

#[async_trait]
impl NotificationSettingsRepository for Announced {
    async fn read(&self) -> Result<Option<StoredNotifications>, AppError> {
        self.store.read().await
    }

    async fn edit(
        &self,
        edit: &Edit<'_>,
        at: Timestamp,
    ) -> Result<(StoredNotifications, Option<Change>), AppError> {
        self.called.lock().unwrap().send(()).unwrap();
        self.store.edit(edit, at).await
    }
}

async fn wait_for(receiver: Receiver<()>) {
    tokio::task::spawn_blocking(move || receiver.recv().unwrap())
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn a_second_patch_asked_while_the_first_holds_the_row_keeps_both() {
    let f = fixture().await;
    let (entered_tx, entered_rx) = channel();
    let (release_tx, release_rx) = channel();
    let (called_tx, called_rx) = channel();
    let first = service_over(
        Arc::new(HeldOpen {
            store: f.store.clone(),
            entered: Mutex::new(entered_tx),
            release: Mutex::new(release_rx),
        }),
        &f.vault,
    );
    let second = service_over(
        Arc::new(Announced {
            store: f.store.clone(),
            called: Mutex::new(called_tx),
        }),
        &f.vault,
    );

    let first =
        tokio::spawn(async move { first.patch(&delivery(Delivery::Browser), PERSON).await });
    wait_for(entered_rx).await;
    let second = tokio::spawn(async move { second.patch(&hero(true), PERSON).await });
    wait_for(called_rx).await;
    release_tx.send(()).unwrap();
    first.await.unwrap().unwrap();
    second.await.unwrap().unwrap();

    let settings = f.service.state().await.unwrap().settings;
    assert_eq!(settings.delivery, Delivery::Browser);
    assert!(
        settings.hero_image,
        "the second patch read what the first wrote"
    );
    assert_eq!(f.feed().await.len(), 2);
}

#[tokio::test]
async fn a_changed_ntfy_server_deletes_the_ntfy_token_and_no_other_secret() {
    let f = fixture().await;
    f.service
        .patch(&server("https://ntfy.example.org"), PERSON)
        .await
        .unwrap();
    for channel in [
        RemoteChannel::Ntfy,
        RemoteChannel::Telegram,
        RemoteChannel::Discord,
    ] {
        f.seed(channel).await;
    }
    assert_eq!(f.secrets().await, ["discord", "ntfy", "telegram"]);

    let state = f
        .service
        .patch(&server("https://ntfy.example.com"), PERSON)
        .await
        .unwrap();
    assert_eq!(state.settings.ntfy.server, "https://ntfy.example.com");
    assert_eq!(f.secrets().await, ["discord", "telegram"]);
    assert_eq!(state.secrets.len(), 2);
    assert!(!state.has_secret(RemoteChannel::Ntfy));
    assert!(state.has_secret(RemoteChannel::Telegram));
}

#[tokio::test]
async fn the_token_stays_for_the_same_server_text_and_for_every_other_field() {
    let f = fixture().await;
    f.service
        .patch(&server("https://ntfy.example.org"), PERSON)
        .await
        .unwrap();
    f.seed(RemoteChannel::Ntfy).await;
    for patch in [
        server("https://ntfy.example.org"),
        topic("alerts"),
        ntfy(NtfyPatch {
            enabled: Some(true),
            events: Some(vec![String::from("review")]),
            ..NtfyPatch::default()
        }),
        delivery(Delivery::Off),
        chat("7"),
    ] {
        f.service.patch(&patch, PERSON).await.unwrap();
        assert_eq!(f.secrets().await, ["ntfy"]);
    }
    // a fresh install names no server, and sending the default is no change
    let fresh = fixture().await;
    fresh.insert_row("{}").await;
    fresh.seed(RemoteChannel::Ntfy).await;
    fresh
        .service
        .patch(&server("https://ntfy.sh"), PERSON)
        .await
        .unwrap();
    assert_eq!(fresh.secrets().await, ["ntfy"]);
}

#[tokio::test]
async fn the_token_goes_in_the_transaction_of_the_row_and_stays_when_that_fails() {
    let f = fixture().await;
    f.service
        .patch(&server("https://ntfy.example.org"), PERSON)
        .await
        .unwrap();
    f.seed(RemoteChannel::Ntfy).await;
    let before = f.row().await.unwrap();
    sqlx::query(
        "CREATE TRIGGER no_feed BEFORE INSERT ON change_feed
         BEGIN SELECT RAISE(ABORT, 'the feed is closed'); END",
    )
    .execute(&f.raw)
    .await
    .unwrap();

    let refused = f
        .service
        .patch(&server("https://ntfy.example.com"), PERSON)
        .await;
    assert!(refused.is_err());
    assert_eq!(f.secrets().await, ["ntfy"], "the delete was rolled back");
    assert_eq!(f.row().await.unwrap(), before, "so was the row");
}

#[tokio::test]
async fn a_token_cannot_change_where_messages_go_but_the_person_can() {
    let f = fixture().await;
    f.service
        .patch(&server("https://ntfy.example.org"), PERSON)
        .await
        .unwrap();
    f.seed(RemoteChannel::Ntfy).await;
    let before = f.row().await.unwrap();
    let feed = f.feed().await.len();

    for patch in [
        server("https://ntfy.example.com"),
        topic("alerts"),
        chat("42"),
    ] {
        let refused = f.service.patch(&patch, TOKEN).await.unwrap_err();
        assert_eq!(refused.code(), "notification-target-needs-person");
    }
    // one refused target field takes the other fields of the patch down with it
    let mixed = NotificationPatch {
        delivery: Some(Delivery::Off),
        ..topic("alerts")
    };
    let refused = f.service.patch(&mixed, TOKEN).await.unwrap_err();
    assert_eq!(refused.code(), "notification-target-needs-person");
    assert_eq!(f.row().await.unwrap(), before, "nothing was written");
    assert_eq!(f.secrets().await, ["ntfy"], "the token stayed");
    assert_eq!(f.feed().await.len(), feed);

    let state = f
        .service
        .patch(&server("https://ntfy.example.com"), PERSON)
        .await
        .unwrap();
    assert_eq!(state.settings.ntfy.server, "https://ntfy.example.com");
    let state = f.service.patch(&topic("alerts"), PERSON).await.unwrap();
    assert_eq!(state.settings.ntfy.topic, "alerts");
}

#[tokio::test]
async fn a_token_may_change_the_other_fields_and_send_the_target_it_already_has() {
    let f = fixture().await;
    let both = NotificationPatch {
        ntfy: Some(NtfyPatch {
            server: Some(String::from("https://ntfy.example.org")),
            topic: Some(String::from("alerts")),
            ..NtfyPatch::default()
        }),
        ..chat("42")
    };
    f.service.patch(&both, PERSON).await.unwrap();
    f.seed(RemoteChannel::Ntfy).await;

    let state = f.service.patch(&both, TOKEN).await.unwrap();
    assert_eq!(state.settings.telegram.chat_id, "42");
    let toggled = NotificationPatch {
        delivery: Some(Delivery::Browser),
        discord: Some(DiscordPatch {
            enabled: Some(true),
            events: Some(Vec::new()),
        }),
        ..ntfy(NtfyPatch {
            enabled: Some(true),
            events: Some(vec![String::from("blocked")]),
            ..NtfyPatch::default()
        })
    };
    let state = f.service.patch(&toggled, TOKEN).await.unwrap();
    assert_eq!(state.settings.delivery, Delivery::Browser);
    assert!(state.settings.ntfy.enabled && state.settings.discord.enabled);
    assert_eq!(f.secrets().await, ["ntfy"]);
}

#[tokio::test]
async fn a_refused_field_is_a_settings_invalid_naming_it_and_saves_nothing() {
    let f = fixture().await;
    let bad = NotificationPatch {
        events: Some(vec![String::from("sideways")]),
        ..server("nope")
    };
    let refused = f.service.patch(&bad, PERSON).await.unwrap_err();
    assert_eq!(refused.code(), "settings-invalid");
    let names: Vec<_> = refused
        .fields()
        .iter()
        .map(|field| field.field.as_str())
        .collect();
    assert_eq!(names, ["events", "ntfy.server"]);
    assert!(f.row().await.is_none());
    assert!(f.feed().await.is_empty());
    // the person is asked about the field before the writer is
    let refused = f.service.patch(&server("nope"), TOKEN).await.unwrap_err();
    assert_eq!(refused.code(), "settings-invalid");
}

#[tokio::test]
async fn ready_follows_the_switch_the_fields_and_the_vault() {
    let f = fixture().await;
    let ready = |state: &nullradix_app::notification_settings::NotificationState| {
        [
            state.ready(RemoteChannel::Ntfy),
            state.ready(RemoteChannel::Telegram),
            state.ready(RemoteChannel::Discord),
        ]
    };
    assert_eq!(ready(&f.service.state().await.unwrap()), [false; 3]);

    let everything = NotificationPatch {
        ntfy: Some(NtfyPatch {
            enabled: Some(true),
            topic: Some(String::from("alerts")),
            ..NtfyPatch::default()
        }),
        telegram: Some(TelegramPatch {
            enabled: Some(true),
            chat_id: Some(String::from("42")),
            events: None,
        }),
        discord: Some(DiscordPatch {
            enabled: Some(true),
            events: None,
        }),
        ..NotificationPatch::default()
    };
    let state = f.service.patch(&everything, PERSON).await.unwrap();
    assert_eq!(
        ready(&state),
        [true, false, false],
        "only ntfy needs no secret"
    );

    f.seed(RemoteChannel::Telegram).await;
    let state = f.service.state().await.unwrap();
    assert_eq!(ready(&state), [true, true, false]);
    assert!(state.has_secret(RemoteChannel::Telegram));

    f.seed(RemoteChannel::Discord).await;
    assert_eq!(ready(&f.service.state().await.unwrap()), [true, true, true]);

    let off = NotificationPatch {
        discord: Some(DiscordPatch {
            enabled: Some(false),
            events: None,
        }),
        ..NotificationPatch::default()
    };
    let state = f.service.patch(&off, PERSON).await.unwrap();
    assert_eq!(ready(&state), [true, true, false]);
    assert!(state.has_secret(RemoteChannel::Discord), "the secret stays");
}

/// Records what the tracing macros write.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Captured {
    type Writer = Self;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

fn capture_logs() -> (Captured, tracing::subscriber::DefaultGuard) {
    let captured = Captured::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(captured.clone())
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .finish();
    let guard = tracing::subscriber::set_default(subscriber);
    (captured, guard)
}

fn warnings(captured: &Captured) -> Vec<String> {
    String::from_utf8(captured.0.lock().unwrap().clone())
        .unwrap()
        .lines()
        .filter(|line| line.contains("WARN"))
        .map(str::to_owned)
        .collect()
}

#[tokio::test]
async fn the_row_a_secret_write_leaves_behind_reads_as_the_defaults_and_stays_quiet() {
    let f = fixture().await;
    let (captured, _guard) = capture_logs();
    f.seed(RemoteChannel::Telegram).await;
    assert_eq!(f.row().await.unwrap().text, "{}");

    let state = f.service.state().await.unwrap();
    assert!(state.saved, "a row is there");
    assert_eq!(state.settings, NotificationSettings::default());
    assert_eq!(state.secrets, [RemoteChannel::Telegram]);
    assert_eq!(warnings(&captured), Vec::<String>::new());

    let saved = f.service.patch(&hero(true), PERSON).await.unwrap();
    assert!(saved.settings.hero_image);
    assert_eq!(f.row().await.unwrap().version, Version::from_stored(2));
    assert_eq!(saved.secrets, [RemoteChannel::Telegram]);
    assert_eq!(warnings(&captured), Vec::<String>::new());
}

#[tokio::test]
async fn a_stored_row_with_bad_fields_reads_them_as_defaults_and_warns_by_name_each_read() {
    let f = fixture().await;
    f.insert_row(
        r#"{"delivery": "carrier-pigeon-7", "heroImage": true,
            "ntfy": {"topic": "not a topic 4711", "enabled": true}}"#,
    )
    .await;
    let (captured, _guard) = capture_logs();

    let state = f.service.state().await.unwrap();
    assert_eq!(state.settings.delivery, Delivery::Desktop);
    assert!(
        state.settings.hero_image,
        "a valid field next to bad ones stays"
    );
    assert!(state.settings.ntfy.enabled);
    assert_eq!(state.settings.ntfy.topic, "");
    let first = warnings(&captured);
    assert_eq!(first.len(), 2, "{first:?}");
    assert!(first[0].contains("notifications") && first[0].contains("delivery"));
    assert!(first[1].contains("notifications") && first[1].contains("ntfy.topic"));
    let log = first.join("\n");
    assert!(
        !log.contains("carrier-pigeon-7") && !log.contains("4711"),
        "{log}"
    );

    f.service.state().await.unwrap();
    assert_eq!(warnings(&captured).len(), 4, "every read warns again");

    // a patch rewrites the row with valid fields, so later reads are quiet
    f.service.patch(&hero(false), PERSON).await.unwrap();
    let after_patch = warnings(&captured).len();
    f.service.state().await.unwrap();
    assert_eq!(warnings(&captured).len(), after_patch);
    assert_eq!(
        f.service.state().await.unwrap().settings.delivery,
        Delivery::Desktop
    );
}

#[tokio::test]
async fn a_token_does_not_follow_a_stored_server_that_reads_as_the_default() {
    for bad in [
        r#"{"ntfy": {"server": "ftp://old.example.org", "enabled": true}}"#,
        r#"{"ntfy": "https://old.example.org"}"#,
        "[1, 2]",
    ] {
        let f = fixture().await;
        f.insert_row(bad).await;
        f.seed(RemoteChannel::Ntfy).await;
        assert_eq!(f.secrets().await, ["ntfy"], "{bad}");

        let state = f.service.patch(&hero(true), PERSON).await.unwrap();
        assert_eq!(state.settings.ntfy.server, "https://ntfy.sh", "{bad}");
        assert!(state.settings.hero_image, "{bad}");
        assert_eq!(f.secrets().await, Vec::<String>::new(), "{bad}");
        assert!(!state.has_secret(RemoteChannel::Ntfy), "{bad}");
    }
    // a bad field other than the server leaves the token with its server
    let f = fixture().await;
    f.insert_row(r#"{"ntfy": {"topic": "not a topic", "enabled": true}}"#)
        .await;
    f.seed(RemoteChannel::Ntfy).await;
    f.service.patch(&hero(true), PERSON).await.unwrap();
    assert_eq!(f.secrets().await, ["ntfy"]);
}

#[tokio::test]
async fn a_row_that_is_not_an_object_reads_as_the_defaults() {
    let f = fixture().await;
    f.insert_row("[1, 2]").await;
    let (captured, _guard) = capture_logs();
    let state = f.service.state().await.unwrap();
    assert!(state.saved);
    assert_eq!(state.settings, NotificationSettings::default());
    assert_eq!(warnings(&captured).len(), 1);
    let saved = f.service.patch(&hero(true), PERSON).await.unwrap();
    assert!(saved.settings.hero_image);
}

#[tokio::test]
async fn an_edit_that_drops_the_token_writes_even_when_the_text_is_equal() {
    let f = fixture().await;
    f.service.patch(&hero(true), PERSON).await.unwrap();
    f.seed(RemoteChannel::Ntfy).await;
    let row = f.row().await.unwrap();

    let keep = |text: Option<&str>| {
        Ok(Edited {
            text: text.unwrap().to_owned(),
            drop_ntfy_token: false,
        })
    };
    let (_, change) = f
        .store
        .edit(&keep, Timestamp::from_millis(5))
        .await
        .unwrap();
    assert!(change.is_none(), "equal text, nothing to drop");
    assert_eq!(f.secrets().await, ["ntfy"]);

    let drop = |text: Option<&str>| {
        Ok(Edited {
            text: text.unwrap().to_owned(),
            drop_ntfy_token: true,
        })
    };
    let (stored, change) = f
        .store
        .edit(&drop, Timestamp::from_millis(6))
        .await
        .unwrap();
    assert!(change.is_some());
    assert_eq!(stored.text, row.text);
    assert_eq!(stored.version, row.version.next());
    assert_eq!(f.secrets().await, Vec::<String>::new());
}

#[tokio::test]
async fn a_failing_edit_writes_nothing_and_leaves_the_secrets() {
    let f = fixture().await;
    f.service.patch(&hero(true), PERSON).await.unwrap();
    f.seed(RemoteChannel::Ntfy).await;
    let row = f.row().await.unwrap();
    let failing = |_: Option<&str>| Err(AppError::invalid("edit-refused", "no"));
    let error = f
        .store
        .edit(&failing, Timestamp::from_millis(5))
        .await
        .unwrap_err();
    assert_eq!(error.code(), "edit-refused");
    assert_eq!(f.row().await.unwrap(), row);
    assert_eq!(f.secrets().await, ["ntfy"]);
}
