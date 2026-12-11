#![allow(
    clippy::assert_is_empty,
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "integration tests fail loudly and read as one story"
)]

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::comments::Author;
use nullradix_app::dispatch::local_time::LocalTime;
use nullradix_app::hooks::HookService;
use nullradix_app::notification_settings::NotificationSettingsService;
use nullradix_app::notifications::attention::SessionFacts;
use nullradix_app::notifications::channel::{
    ChannelFailure, ChannelKind, NoticeChannel, NoticeMessage,
};
use nullradix_app::notifications::service::{Channels, NotificationService, SessionChange};
use nullradix_app::notifier::{Notice, NoticeKind, NoticeSubject, Notifier};
use nullradix_app::projects::ProjectService;
use nullradix_app::questions::{NewQuestion, NewResearch, QuestionService};
use nullradix_app::secrets::testing::memory_vault;
use nullradix_app::secrets::vault::Plaintext;
use nullradix_app::sessions::{
    SessionRepository, SessionScope, SessionService, SessionWrite, StoredSession,
};
use nullradix_app::tickets::{NewTicket, TicketService, WriteOptions};
use nullradix_app::{AppError, Change, ChangeSignal, Clock, SystemClock, UuidV7Generator};
use nullradix_domain::{
    Actor, HookDetails, HookEvent, HookKind, Id, NotificationSettings, OptionDraft, SessionRef,
    SessionState, Timestamp, Version,
};
use nullradix_store::Store;
use tokio::sync::{Notify, mpsc};

const A: &str = "0192f4c0-7a3e-7c3a-9d2b-5e6f7a8b9c01";
const B: &str = "0192f4c0-7a3e-7c3a-9d2b-5e6f7a8b9c02";
const C: &str = "0192f4c0-7a3e-7c3a-9d2b-5e6f7a8b9c03";
const START: i64 = 1_791_626_400_000;

struct Utc;

#[async_trait]
impl LocalTime for Utc {
    async fn offset_minutes(&self, _at: Timestamp) -> i32 {
        0
    }
}

struct Frozen;

impl Clock for Frozen {
    fn now(&self) -> Timestamp {
        Timestamp::from_millis(START)
    }
}

/// A clock the test sets.
struct Dial(AtomicI64);

impl Dial {
    fn advance(&self, by: Duration) {
        self.0
            .fetch_add(i64::try_from(by.as_millis()).unwrap(), Ordering::SeqCst);
    }
}

impl Clock for Dial {
    fn now(&self) -> Timestamp {
        Timestamp::from_millis(self.0.load(Ordering::SeqCst))
    }
}

/// Holds the first delivery after it was armed, until released.
struct Hold {
    armed: AtomicBool,
    entered: Notify,
    release: Notify,
}

impl Hold {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            armed: AtomicBool::new(false),
            entered: Notify::new(),
            release: Notify::new(),
        })
    }
}

/// The desktop channel as a pipe the test reads.
struct Recorder(mpsc::UnboundedSender<NoticeMessage>, Arc<Hold>);

#[async_trait]
impl NoticeChannel for Recorder {
    async fn send(
        &self,
        message: &NoticeMessage,
        _secret: Option<&Plaintext>,
        _settings: &NotificationSettings,
    ) -> Result<(), ChannelFailure> {
        if self.1.armed.swap(false, Ordering::SeqCst) {
            self.1.entered.notify_one();
            self.1.release.notified().await;
        }
        self.0.send(message.clone()).unwrap();
        Ok(())
    }
}

/// Holds the first read of a session after it was armed, until released.
struct Gated {
    inner: Arc<Store>,
    armed: AtomicBool,
    entered: Notify,
    release: Notify,
}

impl Gated {
    fn arm(&self) {
        self.armed.store(true, Ordering::SeqCst);
    }
}

#[async_trait]
impl SessionRepository for Gated {
    async fn begin(&self) -> Result<Box<dyn SessionWrite>, AppError> {
        SessionRepository::begin(self.inner.as_ref()).await
    }

    async fn ticket_id(
        &self,
        key: &nullradix_domain::TicketKey,
    ) -> Result<Option<Id<nullradix_domain::Ticket>>, AppError> {
        SessionRepository::ticket_id(self.inner.as_ref(), key).await
    }

    async fn list(&self, scope: SessionScope) -> Result<Vec<StoredSession>, AppError> {
        SessionRepository::list(self.inner.as_ref(), scope).await
    }

    async fn get(&self, id: &SessionRef) -> Result<Option<StoredSession>, AppError> {
        if self.armed.swap(false, Ordering::SeqCst) {
            self.entered.notify_one();
            self.release.notified().await;
        }
        SessionRepository::get(self.inner.as_ref(), id).await
    }

    async fn prune_before(
        &self,
        before: Timestamp,
        now: Timestamp,
    ) -> Result<(u64, Option<Change>), AppError> {
        SessionRepository::prune_before(self.inner.as_ref(), before, now).await
    }
}

struct Fixture {
    store: Arc<Store>,
    signal: ChangeSignal,
    runners: Arc<nullradix_app::repositories::RunnerService>,
    service: Arc<NotificationService>,
    sessions: Arc<SessionService>,
    hooks: Arc<HookService>,
    gate: Arc<Gated>,
    hold: Arc<Hold>,
    clock: Arc<Dial>,
    received: mpsc::UnboundedReceiver<NoticeMessage>,
    serial: AtomicU64,
    _worker: tokio::task::JoinHandle<()>,
}

async fn fixture() -> Fixture {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let signal = ChangeSignal::new();
    let runners = common::runners(&store, &signal).await;
    let vault = memory_vault(store.clone());
    let settings = Arc::new(NotificationSettingsService::new(
        store.clone(),
        vault.clone(),
        Arc::new(SystemClock),
        signal.clone(),
    ));
    let (sender, received) = mpsc::unbounded_channel();
    let hold = Hold::new();
    let clock = Arc::new(Dial(AtomicI64::new(START)));
    let mut channels = Channels::new();
    channels.insert(
        ChannelKind::Desktop,
        Arc::new(Recorder(sender, hold.clone())),
    );
    let service = Arc::new(NotificationService::new(
        settings,
        vault,
        channels,
        clock.clone(),
        Arc::new(Utc),
    ));
    let worker = service.start();
    let gate = Arc::new(Gated {
        inner: store.clone(),
        armed: AtomicBool::new(false),
        entered: Notify::new(),
        release: Notify::new(),
    });
    let sessions = Arc::new(
        SessionService::new(
            gate.clone(),
            runners.clone(),
            Arc::new(Frozen),
            Arc::new(UuidV7Generator),
            signal.clone(),
        )
        .with_notices(service.clone()),
    );
    let hooks =
        Arc::new(HookService::new(store.clone(), Arc::new(Frozen)).with_sessions(sessions.clone()));
    Fixture {
        store,
        signal,
        runners,
        service,
        sessions,
        hooks,
        gate,
        hold,
        clock,
        received,
        serial: AtomicU64::new(0),
        _worker: worker,
    }
}

fn details() -> HookDetails {
    HookDetails::default()
}

fn waiting() -> HookDetails {
    HookDetails {
        notification_type: Some(String::from("permission_prompt")),
        ..details()
    }
}

fn prompt(text: &str) -> HookDetails {
    HookDetails {
        prompt: Some(text.to_owned()),
        model: Some(String::from("opus")),
        ..details()
    }
}

impl Fixture {
    fn event(&self, kind: HookKind, session: &str, details: HookDetails) -> HookEvent {
        self.event_in("/elsewhere", kind, session, details)
    }

    fn event_in(
        &self,
        cwd: &str,
        kind: HookKind,
        session: &str,
        details: HookDetails,
    ) -> HookEvent {
        let serial = u128::from(self.serial.fetch_add(1, Ordering::SeqCst) + 1);
        HookEvent::new(
            Id::from_uuid(uuid::Uuid::from_u128(serial)),
            kind,
            SessionRef::parse(session).unwrap(),
            cwd,
            Frozen.now(),
            details,
        )
        .unwrap()
    }

    async fn hook(&self, kind: HookKind, session: &str, details: HookDetails) {
        let event = self.event(kind, session, details);
        self.hooks.receive(&event).await.unwrap();
    }

    /// Everything queued so far: a marker notice follows them through the one worker.
    async fn drain(&mut self) -> Vec<NoticeMessage> {
        let marker = Notice {
            kind: NoticeKind::Paused,
            subject: NoticeSubject::None,
            title: String::new(),
            text: String::from("marker"),
        };
        self.service.notify(&marker).await.unwrap();
        let mut taken = Vec::new();
        loop {
            let message = self.received.recv().await.unwrap();
            if message.kind == NoticeKind::Paused {
                return taken;
            }
            taken.push(message);
        }
    }
}

fn kinds(messages: &[NoticeMessage]) -> Vec<NoticeKind> {
    messages.iter().map(|message| message.kind).collect()
}

#[tokio::test]
async fn a_prompt_then_stop_gives_a_session_ready_notice() {
    let mut f = fixture().await;
    f.hook(HookKind::SessionStart, A, details()).await;
    f.hook(HookKind::UserPrompt, A, prompt("Fix the login"))
        .await;
    assert!(f.drain().await.is_empty());
    f.hook(HookKind::Stop, A, details()).await;
    let taken = f.drain().await;
    assert_eq!(kinds(&taken), [NoticeKind::SessionReady]);
    let ready = &taken[0];
    assert_eq!(ready.title, "Session is done");
    assert_eq!(ready.line1, "Fix the login");
    assert_eq!(ready.line2, "Fix the login - opus");
    assert_eq!(ready.app_link, format!("nullradix://open/sessions/{A}"));
    assert_eq!(ready.web_path, format!("/sessions/{A}"));
    assert_eq!(ready.tag, "attention");
    assert!(!ready.urgent);
}

#[tokio::test]
async fn a_permission_prompt_gives_a_session_waiting_notice_once() {
    let mut f = fixture().await;
    f.hook(HookKind::SessionStart, A, details()).await;
    f.hook(HookKind::UserPrompt, A, prompt("Fix the login"))
        .await;
    let event = f.event(HookKind::Notification, A, waiting());
    f.hooks.receive(&event).await.unwrap();
    // the same event again, as a spooled hook is sent again
    f.hooks.receive(&event).await.unwrap();
    // another prompt while it waits tells nothing new
    f.hook(HookKind::Notification, A, waiting()).await;
    let taken = f.drain().await;
    assert_eq!(kinds(&taken), [NoticeKind::SessionWaiting]);
    assert_eq!(taken[0].title, "Session needs your answer");
    assert!(taken[0].urgent);
}

#[tokio::test]
async fn a_session_first_seen_waiting_gives_a_notice() {
    let mut f = fixture().await;
    f.hook(HookKind::Notification, A, waiting()).await;
    assert_eq!(kinds(&f.drain().await), [NoticeKind::SessionWaiting]);
}

#[tokio::test]
async fn a_session_that_starts_or_ends_idle_tells_nothing() {
    let mut f = fixture().await;
    f.hook(HookKind::SessionStart, A, details()).await;
    f.hook(HookKind::Stop, A, details()).await;
    f.hook(HookKind::SessionEnd, A, details()).await;
    assert!(f.drain().await.is_empty());
}

#[tokio::test]
async fn a_second_waiting_session_gives_one_collected_notice() {
    let mut f = fixture().await;
    f.hook(HookKind::UserPrompt, A, prompt("First task")).await;
    f.hook(HookKind::Notification, A, waiting()).await;
    f.hook(HookKind::UserPrompt, B, prompt("Second task")).await;
    f.hook(HookKind::Stop, B, details()).await;
    let taken = f.drain().await;
    assert_eq!(
        kinds(&taken),
        [NoticeKind::SessionWaiting, NoticeKind::SessionsWaiting]
    );
    let collected = &taken[1];
    assert_eq!(collected.title, "2 sessions wait for you");
    assert_eq!(collected.line1, "1 needs an answer, 1 is done");
    assert_eq!(collected.line2, "First task - Second task");
    assert_eq!(collected.app_link, "nullradix://open/sessions");
    assert_eq!(collected.web_path, "/sessions");
    assert_eq!(collected.tag, "attention");
    assert!(collected.urgent);
}

#[tokio::test]
async fn a_session_that_runs_again_or_ends_leaves_the_collected_count() {
    let mut f = fixture().await;
    f.hook(HookKind::Notification, A, waiting()).await;
    f.hook(HookKind::Notification, B, waiting()).await;
    f.hook(HookKind::Notification, C, waiting()).await;
    let taken = f.drain().await;
    assert_eq!(taken[2].title, "3 sessions wait for you");
    f.hook(HookKind::UserPrompt, A, details()).await;
    f.hook(HookKind::SessionEnd, B, details()).await;
    assert!(f.drain().await.is_empty());
    f.hook(HookKind::Stop, A, details()).await;
    let taken = f.drain().await;
    assert_eq!(kinds(&taken), [NoticeKind::SessionsWaiting]);
    assert_eq!(taken[0].title, "2 sessions wait for you");
    assert_eq!(taken[0].line1, "1 needs an answer, 1 is done");
}

#[tokio::test]
async fn the_sessions_of_a_nullradix_run_tell_nothing() {
    let mut f = fixture().await;
    let run = || HookDetails {
        run: Some(String::from("run-7")),
        ..details()
    };
    f.hook(HookKind::SessionStart, A, run()).await;
    f.hook(
        HookKind::UserPrompt,
        A,
        HookDetails {
            prompt: Some(String::from("go")),
            ..run()
        },
    )
    .await;
    f.hook(
        HookKind::Notification,
        A,
        HookDetails {
            notification_type: Some(String::from("permission_prompt")),
            ..run()
        },
    )
    .await;
    f.hook(HookKind::Stop, A, run()).await;
    assert!(f.drain().await.is_empty());
}

#[tokio::test]
async fn a_change_stored_late_cannot_bring_back_a_state_the_session_left() {
    let mut f = fixture().await;
    f.hook(HookKind::UserPrompt, A, prompt("Fix the login"))
        .await;
    // the waiting change is stored, but its notice is still on its way
    f.gate.arm();
    let held = {
        let hooks = f.hooks.clone();
        let event = f.event(HookKind::Notification, A, waiting());
        tokio::spawn(async move { hooks.receive(&event).await.unwrap() })
    };
    f.gate.entered.notified().await;
    f.hook(HookKind::Stop, A, details()).await;
    f.gate.release.notify_one();
    held.await.unwrap();
    let taken = f.drain().await;
    assert_eq!(kinds(&taken), [NoticeKind::SessionReady]);
    // the session counts as done, not as waiting
    f.hook(HookKind::Notification, B, waiting()).await;
    let taken = f.drain().await;
    assert_eq!(kinds(&taken), [NoticeKind::SessionsWaiting]);
    assert_eq!(taken[0].line1, "1 needs an answer, 1 is done");
}

#[tokio::test]
async fn an_answered_session_is_not_left_waiting_by_a_late_change() {
    let mut f = fixture().await;
    f.hook(HookKind::UserPrompt, A, prompt("Fix the login"))
        .await;
    f.gate.arm();
    let held = {
        let hooks = f.hooks.clone();
        let event = f.event(HookKind::Notification, A, waiting());
        tokio::spawn(async move { hooks.receive(&event).await.unwrap() })
    };
    f.gate.entered.notified().await;
    f.hook(HookKind::UserPrompt, A, prompt("Yes")).await;
    f.gate.release.notify_one();
    held.await.unwrap();
    assert!(f.drain().await.is_empty());
    f.hook(HookKind::Notification, B, waiting()).await;
    let taken = f.drain().await;
    assert_eq!(kinds(&taken), [NoticeKind::SessionWaiting]);
}

fn changed(service: &NotificationService, number: i64) {
    let facts = SessionFacts {
        id: format!("session-{number}"),
        ..SessionFacts::default()
    };
    service.session_changed(&SessionChange {
        facts: &facts,
        stamp: number,
        before: Some(SessionState::Running),
        after: SessionState::Waiting,
    });
}

#[tokio::test]
async fn a_stuck_channel_holds_back_neither_the_count_nor_the_order_of_the_notices() {
    let mut f = fixture().await;
    f.hold.armed.store(true, Ordering::SeqCst);
    changed(&f.service, 1);
    // the worker holds the first notice in the channel
    f.hold.entered.notified().await;
    // asking for the others does not wait for the delivery of the first
    for number in 2..=4 {
        changed(&f.service, number);
    }
    f.hold.release.notify_one();
    let taken = f.drain().await;
    let titles: Vec<&str> = taken.iter().map(|message| message.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Session needs your answer",
            "2 sessions wait for you",
            "3 sessions wait for you",
            "4 sessions wait for you",
        ]
    );
}

#[tokio::test]
async fn a_session_never_seen_again_stops_counting_after_six_hours() {
    let mut f = fixture().await;
    f.hook(HookKind::Notification, A, waiting()).await;
    f.clock.advance(Duration::from_hours(5));
    f.hook(HookKind::Notification, B, waiting()).await;
    let taken = f.drain().await;
    assert_eq!(
        kinds(&taken),
        [NoticeKind::SessionWaiting, NoticeKind::SessionsWaiting]
    );
    assert_eq!(taken[1].title, "2 sessions wait for you");
    // A is seven hours old now, B two: only B and the new one count
    f.clock.advance(Duration::from_hours(2));
    f.hook(HookKind::Notification, C, waiting()).await;
    let taken = f.drain().await;
    assert_eq!(kinds(&taken), [NoticeKind::SessionsWaiting]);
    assert_eq!(taken[0].title, "2 sessions wait for you");
}

#[tokio::test]
async fn a_session_notice_names_the_repository_ticket_and_session() {
    let mut f = fixture().await;
    let ids = Arc::new(UuidV7Generator);
    let person = local_person(f.store.as_ref(), "anna", ids.as_ref(), &SystemClock)
        .await
        .unwrap();
    let projects = ProjectService::new(
        f.store.clone(),
        Arc::new(SystemClock),
        ids.clone(),
        f.signal.clone(),
    );
    let boards = BoardService::new(
        f.store.clone(),
        f.store.clone(),
        f.store.clone(),
        f.runners.clone(),
        Arc::new(SystemClock),
        ids.clone(),
        f.signal.clone(),
    );
    let tickets = TicketService::new(
        f.store.clone(),
        f.store.clone(),
        Arc::new(SystemClock),
        ids.clone(),
        f.signal.clone(),
    );
    let project = projects.create("ARC", "Arches").await.unwrap();
    let board = boards.create(project.id(), "Main", &person).await.unwrap();
    boards
        .set_repository(
            project.id(),
            board.board.id(),
            f.runners.local().id(),
            "/work/arches",
            Version::INITIAL,
        )
        .await
        .unwrap();
    let input = NewTicket {
        title: String::from("Login"),
        ..NewTicket::default()
    };
    let options = WriteOptions {
        by_person: true,
        force: false,
        allow_duplicate: true,
        from_agent: false,
    };
    tickets
        .create(project.id(), board.board.id(), &input, &person, options)
        .await
        .unwrap();

    let in_checkout = |kind, details| f.event_in("/work/arches/web", kind, A, details);
    let named = HookDetails {
        ticket: Some(String::from("arc-1")),
        model: Some(String::from("opus")),
        ..details()
    };
    f.hooks
        .receive(&in_checkout(HookKind::SessionStart, named))
        .await
        .unwrap();
    f.hooks
        .receive(&in_checkout(HookKind::UserPrompt, prompt("Fix the login")))
        .await
        .unwrap();
    f.sessions.settled().await;
    f.hooks
        .receive(&in_checkout(HookKind::Notification, waiting()))
        .await
        .unwrap();
    let taken = f.drain().await;
    assert_eq!(kinds(&taken), [NoticeKind::SessionWaiting]);
    assert_eq!(taken[0].line1, "arches - ARC-0001 Login");
    assert_eq!(taken[0].line2, "Fix the login - opus");
}

struct Asker {
    questions: Arc<QuestionService>,
    person: Actor,
    project: Id<nullradix_domain::Project>,
    received: mpsc::UnboundedReceiver<NoticeMessage>,
    service: Arc<NotificationService>,
    _worker: tokio::task::JoinHandle<()>,
}

async fn questions() -> Asker {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let signal = ChangeSignal::new();
    let ids = Arc::new(UuidV7Generator);
    let person = local_person(store.as_ref(), "anna", ids.as_ref(), &SystemClock)
        .await
        .unwrap();
    let vault = memory_vault(store.clone());
    let settings = Arc::new(NotificationSettingsService::new(
        store.clone(),
        vault.clone(),
        Arc::new(SystemClock),
        signal.clone(),
    ));
    let (sender, received) = mpsc::unbounded_channel();
    let mut channels = Channels::new();
    channels.insert(
        ChannelKind::Desktop,
        Arc::new(Recorder(sender, Hold::new())),
    );
    let service = Arc::new(NotificationService::new(
        settings,
        vault,
        channels,
        Arc::new(SystemClock),
        Arc::new(Utc),
    ));
    let worker = service.start();
    let projects = ProjectService::new(
        store.clone(),
        Arc::new(SystemClock),
        ids.clone(),
        signal.clone(),
    );
    let boards = BoardService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        common::runners(&store, &signal).await,
        Arc::new(SystemClock),
        ids.clone(),
        signal.clone(),
    );
    let project = projects.create("ARC", "Arches").await.unwrap();
    boards.create(project.id(), "Main", &person).await.unwrap();
    let questions = Arc::new(
        QuestionService::new(
            store.clone(),
            store.clone(),
            store.clone(),
            store.clone(),
            Arc::new(SystemClock),
            ids,
            signal,
        )
        .with_notifier(service.clone()),
    );
    Asker {
        questions,
        person,
        project: project.id(),
        received,
        service,
        _worker: worker,
    }
}

/// Who writes, and whether the request names a run or a session of an agent.
#[derive(Clone, Copy)]
struct Writer {
    author: Author<'static>,
    agent: bool,
}

/// The person in the app.
const PERSON: Writer = Writer {
    author: Author {
        by_person: true,
        name: None,
        session: None,
    },
    agent: false,
};

/// A session of an agent with a token and the session header.
const AGENT: Writer = Writer {
    author: Author {
        by_person: false,
        name: Some("claude"),
        session: Some("s-1"),
    },
    agent: true,
};

/// A person at a terminal: the bearer token and no run or session header.
const TERMINAL: Writer = Writer {
    author: Author {
        by_person: false,
        name: None,
        session: None,
    },
    agent: false,
};

/// A token inside a dispatcher run: the run header and no session.
const RUN: Writer = Writer {
    author: Author {
        by_person: false,
        name: None,
        session: None,
    },
    agent: true,
};

fn option(title: &str, recommended: bool) -> OptionDraft {
    OptionDraft {
        title: title.to_owned(),
        text: format!("{title} text"),
        pros: Vec::new(),
        cons: Vec::new(),
        recommended,
    }
}

fn asked(title: &str, occasion: Option<&str>, options: Vec<OptionDraft>) -> NewQuestion {
    NewQuestion {
        title: title.to_owned(),
        occasion: occasion.map(str::to_owned),
        options,
        ..NewQuestion::default()
    }
}

impl Asker {
    async fn drain(&mut self) -> Vec<NoticeMessage> {
        let marker = Notice {
            kind: NoticeKind::Paused,
            subject: NoticeSubject::None,
            title: String::new(),
            text: String::from("marker"),
        };
        self.service.notify(&marker).await.unwrap();
        let mut taken = Vec::new();
        loop {
            let message = self.received.recv().await.unwrap();
            if message.kind == NoticeKind::Paused {
                return taken;
            }
            taken.push(message);
        }
    }

    async fn ask(&self, input: &NewQuestion, who: Writer) -> String {
        self.questions
            .create(self.project, input, who.author, who.agent, &self.person)
            .await
            .unwrap()
            .view
            .row
            .question
            .record()
            .key
            .to_string()
    }
}

#[tokio::test]
async fn a_new_question_from_an_agent_gives_a_notice_with_its_occasion() {
    let mut q = questions().await;
    let key = q
        .ask(
            &asked("Which cache", Some("Choosing a store"), Vec::new()),
            AGENT,
        )
        .await;
    let taken = q.drain().await;
    assert_eq!(kinds(&taken), [NoticeKind::QuestionNew]);
    let notice = &taken[0];
    assert_eq!(notice.title, "New question from a session");
    assert_eq!(notice.line1, format!("Arches - {key} Which cache"));
    assert_eq!(notice.line2, "Occasion: Choosing a store - no research yet");
    assert_eq!(notice.app_link, format!("nullradix://question/{key}"));
    assert_eq!(notice.web_path, format!("/open/question/{key}"));
    assert_eq!(notice.tag, format!("q-{key}"));
    assert!(notice.urgent);
}

#[tokio::test]
async fn a_new_question_without_an_occasion_or_with_options_says_so() {
    let mut q = questions().await;
    q.ask(&asked("Plain", None, Vec::new()), AGENT).await;
    q.ask(
        &asked(
            "Weighed",
            Some("A fork"),
            vec![option("Yes", true), option("No", false)],
        ),
        AGENT,
    )
    .await;
    let taken = q.drain().await;
    assert_eq!(taken.len(), 2);
    assert_eq!(taken[0].line2, "Occasion: not given - no research yet");
    assert_eq!(taken[1].line2, "Occasion: A fork - research is in");
}

#[tokio::test]
async fn what_a_person_writes_or_a_refused_write_tells_nothing() {
    let mut q = questions().await;
    let key = q.ask(&asked("Mine", None, Vec::new()), PERSON).await;
    q.questions
        .add_research(
            &key,
            &NewResearch {
                context: Some(String::from("my thoughts")),
                options: vec![option("One", false)],
            },
            PERSON.author,
            PERSON.agent,
            &q.person,
        )
        .await
        .unwrap();
    // an agent whose question is refused tells nothing either
    let refused = NewQuestion {
        title: String::new(),
        ..NewQuestion::default()
    };
    q.questions
        .create(q.project, &refused, AGENT.author, AGENT.agent, &q.person)
        .await
        .unwrap_err();
    let unknown = NewQuestion {
        title: String::from("About a ticket"),
        tickets: vec![String::from("arc-99")],
        ..NewQuestion::default()
    };
    q.questions
        .create(q.project, &unknown, AGENT.author, AGENT.agent, &q.person)
        .await
        .unwrap_err();
    q.questions
        .add_research(
            "ARC-Q9999",
            &NewResearch {
                context: Some(String::from("x")),
                options: Vec::new(),
            },
            AGENT.author,
            AGENT.agent,
            &q.person,
        )
        .await
        .unwrap_err();
    assert!(q.drain().await.is_empty());
}

#[tokio::test]
async fn a_token_at_a_terminal_tells_nothing_but_one_in_a_run_or_session_does() {
    let mut q = questions().await;
    let key = q.ask(&asked("Typed", None, Vec::new()), TERMINAL).await;
    let research = NewResearch {
        context: Some(String::from("my notes")),
        options: vec![option("One", false)],
    };
    q.questions
        .add_research(&key, &research, TERMINAL.author, TERMINAL.agent, &q.person)
        .await
        .unwrap();
    assert!(q.drain().await.is_empty());
    // the same token with the run header, or with the session header, tells
    q.ask(&asked("From a run", None, Vec::new()), RUN).await;
    q.questions
        .add_research(&key, &research, RUN.author, RUN.agent, &q.person)
        .await
        .unwrap();
    q.ask(&asked("From a session", None, Vec::new()), AGENT)
        .await;
    let taken = q.drain().await;
    assert_eq!(
        kinds(&taken),
        [
            NoticeKind::QuestionNew,
            NoticeKind::Research,
            NoticeKind::QuestionNew
        ]
    );
}

#[tokio::test]
async fn research_from_an_agent_gives_a_notice_with_the_options_it_brought() {
    let mut q = questions().await;
    let key = q.ask(&asked("Which cache", None, Vec::new()), PERSON).await;
    let research = |context: Option<&str>, options: Vec<OptionDraft>| NewResearch {
        context: context.map(str::to_owned),
        options,
    };
    let three = research(
        None,
        vec![option("A", false), option("B", true), option("C", false)],
    );
    q.questions
        .add_research(&key, &three, AGENT.author, AGENT.agent, &q.person)
        .await
        .unwrap();
    q.questions
        .add_research(
            &key,
            &research(None, vec![option("D", false)]),
            AGENT.author,
            AGENT.agent,
            &q.person,
        )
        .await
        .unwrap();
    q.questions
        .add_research(
            &key,
            &research(Some("More context"), Vec::new()),
            AGENT.author,
            AGENT.agent,
            &q.person,
        )
        .await
        .unwrap();
    let again = research(None, vec![option("E", false), option("F", false)]);
    q.questions
        .add_research(&key, &again, AGENT.author, AGENT.agent, &q.person)
        .await
        .unwrap();
    let taken = q.drain().await;
    assert_eq!(kinds(&taken), [NoticeKind::Research; 4]);
    assert_eq!(taken[0].title, "Research is in");
    assert_eq!(taken[0].line1, format!("Arches - {key} Which cache"));
    assert_eq!(taken[0].line2, "3 options (O1 to O3), O2 recommended");
    assert_eq!(taken[1].line2, "1 option (O4)");
    assert_eq!(taken[2].line2, "Context added");
    assert_eq!(taken[3].line2, "2 options (O5 to O6)");
    assert!(!taken[0].urgent);
    assert_eq!(taken[0].app_link, format!("nullradix://question/{key}"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn questions_asked_at_once_give_one_notice_each() {
    let mut q = questions().await;
    let questions = q.questions.clone();
    let mut tasks = Vec::new();
    for number in 0..8 {
        let questions = questions.clone();
        let person = q.person.clone();
        let project = q.project;
        tasks.push(tokio::spawn(async move {
            questions
                .create(
                    project,
                    &asked(&format!("Question {number}"), None, Vec::new()),
                    AGENT.author,
                    AGENT.agent,
                    &person,
                )
                .await
                .unwrap();
        }));
    }
    for task in tasks {
        task.await.unwrap();
    }
    let taken = q.drain().await;
    assert_eq!(taken.len(), 8);
    let mut titles: Vec<String> = taken.iter().map(|message| message.line1.clone()).collect();
    titles.sort();
    titles.dedup();
    assert_eq!(titles.len(), 8, "a notice repeated or went missing");
}
