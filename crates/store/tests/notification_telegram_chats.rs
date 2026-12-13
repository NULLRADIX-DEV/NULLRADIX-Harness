#![allow(
    clippy::unwrap_used,
    reason = "integration tests fail loudly and read as one story"
)]

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use nullradix_app::notification_settings::{
    NotificationSettingsRepository as _, NotificationSettingsService, TelegramChat, TelegramChats,
};
use nullradix_app::secrets::repository::ChannelSecretWrite;
use nullradix_app::secrets::service::SecretVault;
use nullradix_app::secrets::testing::memory_vault;
use nullradix_app::{AppError, ChangeSignal, ErrorKind, SystemClock};
use nullradix_domain::RemoteChannel;
use nullradix_store::Store;

const TOKEN: &str = "123456:ABCdefGHIjklMNOpqrSTUvwxYZ0123456789";

/// Answers what it was told and notes the tokens it was asked with.
struct FakeChats {
    answer: Result<Vec<TelegramChat>, String>,
    asked: Mutex<Vec<String>>,
}

impl FakeChats {
    fn answering(answer: Result<Vec<TelegramChat>, String>) -> Arc<Self> {
        Arc::new(Self {
            answer,
            asked: Mutex::new(Vec::new()),
        })
    }
}

#[async_trait]
impl TelegramChats for FakeChats {
    async fn recent_chats(&self, token: &str) -> Result<Vec<TelegramChat>, String> {
        self.asked.lock().unwrap().push(token.to_owned());
        self.answer.clone()
    }
}

struct Fixture {
    store: Arc<Store>,
    vault: Arc<SecretVault>,
    signal: ChangeSignal,
    _dir: nullradix_testkit::TestDir,
}

async fn fixture() -> Fixture {
    let dir = nullradix_testkit::tempdir();
    let store = Arc::new(Store::open(&dir.path().join("nullradix.db")).await.unwrap());
    Fixture {
        vault: memory_vault(store.clone()),
        store,
        signal: ChangeSignal::new(),
        _dir: dir,
    }
}

impl Fixture {
    fn service(&self, chats: Option<Arc<FakeChats>>) -> NotificationSettingsService {
        let service = NotificationSettingsService::new(
            self.store.clone(),
            self.vault.clone(),
            Arc::new(SystemClock),
            self.signal.clone(),
        );
        match chats {
            Some(chats) => service.with_telegram_chats(chats),
            None => service,
        }
    }

    async fn seed_token(&self) {
        let row = self.store.read().await.unwrap();
        let written = self
            .vault
            .put_channel(
                RemoteChannel::Telegram,
                TOKEN.as_bytes(),
                row.map(|row| row.version),
            )
            .await
            .unwrap();
        assert!(matches!(written, ChannelSecretWrite::Applied(_)));
    }
}

fn not_ready(error: &AppError, detail: &str) {
    assert_eq!(error.kind(), ErrorKind::Conflict, "{error:?}");
    assert_eq!(error.code(), "notification-channel-not-ready");
    assert!(error.message().contains(detail), "{}", error.message());
}

#[tokio::test]
async fn without_a_bot_token_the_listing_is_not_ready_and_asks_telegram_nothing() {
    let fixture = fixture().await;
    let fake = FakeChats::answering(Ok(Vec::new()));
    let error = fixture
        .service(Some(fake.clone()))
        .telegram_chats()
        .await
        .unwrap_err();
    not_ready(&error, "no bot token");
    assert!(fake.asked.lock().unwrap().is_empty());
    // the secret of another channel is not the bot token
    let row = fixture.store.read().await.unwrap();
    fixture
        .vault
        .put_channel(
            RemoteChannel::Ntfy,
            b"tk_a1b2c3d4",
            row.map(|row| row.version),
        )
        .await
        .unwrap();
    let error = fixture
        .service(Some(fake.clone()))
        .telegram_chats()
        .await
        .unwrap_err();
    not_ready(&error, "no bot token");
    assert!(fake.asked.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_machine_without_the_channel_says_so_even_with_a_token() {
    let fixture = fixture().await;
    fixture.seed_token().await;
    let error = fixture.service(None).telegram_chats().await.unwrap_err();
    not_ready(&error, "not available");
}

#[tokio::test]
async fn the_stored_token_goes_to_telegram_and_the_chats_come_back_as_they_are() {
    let fixture = fixture().await;
    fixture.seed_token().await;
    let chats = vec![
        TelegramChat {
            id: String::from("-1001"),
            title: String::from("Team"),
        },
        TelegramChat {
            id: String::from("42"),
            title: String::from("Ada"),
        },
    ];
    let fake = FakeChats::answering(Ok(chats.clone()));
    let listed = fixture
        .service(Some(fake.clone()))
        .telegram_chats()
        .await
        .unwrap();
    assert_eq!(listed, chats);
    assert_eq!(*fake.asked.lock().unwrap(), [TOKEN]);
}

#[tokio::test]
async fn a_failure_is_a_502_with_its_text_cut_and_the_token_taken_out_in_every_form() {
    let fixture = fixture().await;
    fixture.seed_token().await;
    let encoded = TOKEN.replace(':', "%3A");
    for echo in [
        format!("bad {TOKEN} here"),
        format!("bad /bot{encoded}/getUpdates here"),
        format!("bad {} here", TOKEN.to_ascii_uppercase()),
        format!("{}{TOKEN}", "x".repeat(290)),
    ] {
        let fake = FakeChats::answering(Err(echo));
        let error = fixture
            .service(Some(fake))
            .telegram_chats()
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::BadGateway, "{error:?}");
        assert_eq!(error.code(), "notification-failed");
        let shown = error.message().to_ascii_lowercase();
        assert!(shown.contains("[secret]"), "{shown}");
        assert!(!shown.contains("abcdefghijklmnopqrstuvwxyz"), "{shown}");
        assert!(!shown.contains("123456"), "{shown}");
        assert!(error.message().chars().count() <= 300);
    }
    let long = FakeChats::answering(Err("e".repeat(1000)));
    let error = fixture
        .service(Some(long))
        .telegram_chats()
        .await
        .unwrap_err();
    assert_eq!(error.message().chars().count(), 300);
    let hook = FakeChats::answering(Err(String::from(
        "this bot uses a webhook; enter the chat id by hand",
    )));
    let error = fixture
        .service(Some(hook))
        .telegram_chats()
        .await
        .unwrap_err();
    assert_eq!(
        error.message(),
        "this bot uses a webhook; enter the chat id by hand"
    );
}
