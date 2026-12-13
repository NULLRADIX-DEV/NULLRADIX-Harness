#![allow(
    clippy::panic,
    clippy::unwrap_used,
    reason = "integration tests fail loudly"
)]

use std::sync::Arc;

use nullradix_app::notification_settings::{NotificationSettingsService, SettingsWriter};
use nullradix_app::notifications::browser::{BrowserNotice, NoticeHub};
use nullradix_app::notifications::channel::ChannelKind;
use nullradix_app::notifications::service::{Channels, NotificationService};
use nullradix_app::notifier::{Notice, NoticeKind, NoticeSubject};
use nullradix_app::secrets::testing::memory_vault;
use nullradix_app::{ChangeSignal, ErrorKind, SystemClock};
use nullradix_domain::{Delivery, NotificationPatch};
use nullradix_store::Store;
use tokio::sync::broadcast::{self, error::TryRecvError};

struct Fixture {
    service: NotificationService,
    settings: Arc<NotificationSettingsService>,
    hub: Arc<NoticeHub>,
    _dir: nullradix_testkit::TestDir,
}

async fn fixture() -> Fixture {
    let dir = nullradix_testkit::tempdir();
    let store = Arc::new(Store::open(&dir.path().join("nullradix.db")).await.unwrap());
    let vault = memory_vault(store.clone());
    let settings = Arc::new(NotificationSettingsService::new(
        store,
        vault.clone(),
        Arc::new(SystemClock),
        ChangeSignal::new(),
    ));
    let hub = Arc::new(NoticeHub::new());
    let mut channels = Channels::new();
    channels.insert(ChannelKind::Browser, hub.clone());
    let service = NotificationService::new(
        settings.clone(),
        vault,
        channels,
        Arc::new(SystemClock),
        Arc::new(nullradix_app::dispatch::local_time::UtcTime),
    );
    Fixture {
        service,
        settings,
        hub,
        _dir: dir,
    }
}

impl Fixture {
    async fn patch(&self, patch: NotificationPatch) {
        self.settings
            .patch(&patch, SettingsWriter::Person)
            .await
            .unwrap();
    }

    async fn delivery(&self, delivery: Delivery) {
        self.patch(NotificationPatch {
            delivery: Some(delivery),
            ..NotificationPatch::default()
        })
        .await;
    }

    async fn deliver(&self, kind: NoticeKind) {
        self.service
            .deliver(&Notice {
                kind,
                subject: NoticeSubject::Ticket(String::from("ARC-0042")),
                title: String::from("Favorites"),
                text: String::from("something happened"),
            })
            .await;
    }
}

fn next(tab: &mut broadcast::Receiver<BrowserNotice>) -> Option<BrowserNotice> {
    match tab.try_recv() {
        Ok(notice) => Some(notice),
        Err(TryRecvError::Empty) => None,
        Err(other) => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn the_browser_delivery_sends_notices_to_the_open_tabs() {
    let f = fixture().await;
    let mut tab = f.hub.subscribe();
    f.delivery(Delivery::Browser).await;
    f.deliver(NoticeKind::Review).await;
    let notice = next(&mut tab).unwrap();
    assert_eq!(notice.kind, NoticeKind::Review);
    assert_eq!(notice.title, "Ready for review");
    assert_eq!(notice.path, "/open/ticket/ARC-0042");
    assert_eq!(notice.tag, "t-ARC-0042");
    assert!(notice.urgent);
}

#[tokio::test]
async fn the_other_deliveries_send_nothing_to_the_tabs() {
    let f = fixture().await;
    let mut tab = f.hub.subscribe();
    // the default delivery is the desktop
    f.deliver(NoticeKind::Review).await;
    f.delivery(Delivery::Off).await;
    f.deliver(NoticeKind::Review).await;
    assert_eq!(next(&mut tab), None);
}

#[tokio::test]
async fn an_event_the_person_left_out_stays_out_of_the_tabs() {
    let f = fixture().await;
    let mut tab = f.hub.subscribe();
    f.patch(NotificationPatch {
        delivery: Some(Delivery::Browser),
        events: Some(vec![String::from("review")]),
        ..NotificationPatch::default()
    })
    .await;
    f.deliver(NoticeKind::Merged).await;
    assert_eq!(next(&mut tab), None);
    f.deliver(NoticeKind::Review).await;
    assert!(next(&mut tab).is_some());
}

#[tokio::test]
async fn the_test_route_needs_a_tab_and_then_reaches_it() {
    let f = fixture().await;
    f.delivery(Delivery::Browser).await;
    let error = f.service.test(ChannelKind::Browser).await.unwrap_err();
    assert_eq!(error.code(), "notification-channel-not-ready");
    assert_eq!(error.kind(), ErrorKind::Conflict);
    let mut tab = f.hub.subscribe();
    f.service.test(ChannelKind::Browser).await.unwrap();
    assert_eq!(next(&mut tab).unwrap().title, "Session needs your answer");
    drop(tab);
    // a closed tab is the same as none: the notice says so and nothing breaks
    let error = f.service.test(ChannelKind::Browser).await.unwrap_err();
    assert_eq!(error.code(), "notification-channel-not-ready");
    assert!(error.message().contains("no open tab"));
}
