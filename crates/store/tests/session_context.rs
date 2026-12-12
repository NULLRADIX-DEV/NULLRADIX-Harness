#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

mod common;

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::hooks::{HookService, SESSION_VAR, SessionHints};
use nullradix_app::memory::{
    MemoryActor, MemoryInput, MemoryRepository, MemoryService, ScopeInput,
};
use nullradix_app::projects::ProjectService;
use nullradix_app::session_context::{CONTEXT_MAX, SessionContext, assemble};
use nullradix_app::sessions::SessionService;
use nullradix_app::{ChangeSignal, SystemClock, UuidV7Generator};
use nullradix_domain::{HookDetails, HookEvent, HookKind, Id, Project, Repository, SessionRef};
use nullradix_domain::{Timestamp, Version};
use nullradix_store::Store;

const MEMORY_LINE: &str = "NULLRADIX memory: write notes worth keeping with the memory_propose \
    tool of the NULLRADIX memory server instead of local memory files.";
const CODE_LINE: &str = "NULLRADIX code map: ask the code_* tools of the NULLRADIX memory server \
    about code structure before you read code.";
const SECTION_CAP: usize = 32 * 1024;

/// Tells every repository the same, after a pause if it has one.
struct Told(String, Duration);

#[async_trait]
impl SessionHints for Told {
    async fn hint(&self, _repository: Id<Repository>) -> Option<String> {
        tokio::time::sleep(self.1).await;
        Some(self.0.clone())
    }
}

struct Fixture {
    memory: Arc<MemoryService>,
    boards: Arc<BoardService>,
    context: Arc<SessionContext>,
    hooks: HookService,
    sessions: Arc<SessionService>,
    store: Arc<Store>,
    arches: Id<Project>,
}

/// Arches at `/work/arches` and Other at `/work/other`, each with one board on its repository.
async fn fixture() -> Fixture {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let signal = ChangeSignal::new();
    let runners = common::runners(&store, &signal).await;
    let local = runners.local().id();
    let projects = ProjectService::new(
        store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    );
    let boards = Arc::new(BoardService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        runners.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    ));
    let person = local_person(store.as_ref(), "anna", &UuidV7Generator, &SystemClock)
        .await
        .unwrap();
    let mut arches = None;
    for (key, folder) in [("ARC", "/work/arches"), ("OTH", "/work/other")] {
        let project = projects.create(key, key).await.unwrap();
        arches = arches.or(Some(project.id()));
        let board = boards.create(project.id(), "Main", &person).await.unwrap();
        boards
            .set_repository(
                project.id(),
                board.board.id(),
                local,
                folder,
                Version::INITIAL,
            )
            .await
            .unwrap();
    }
    let memory = Arc::new(MemoryService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    ));
    // a loaded machine must not make the build give up
    let context = Arc::new(
        SessionContext::new(memory.clone(), boards.clone()).with_wait(Duration::from_secs(30)),
    );
    let sessions = Arc::new(SessionService::new(
        store.clone(),
        runners,
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal,
    ));
    let hooks = HookService::new(store.clone(), Arc::new(SystemClock))
        .with_sessions(sessions.clone())
        .with_hints(Arc::new(Told(
            String::from("the code is mapped"),
            Duration::ZERO,
        )))
        .with_context(context.clone());
    Fixture {
        memory,
        boards,
        context,
        hooks,
        sessions,
        store,
        arches: arches.unwrap(),
    }
}

impl Fixture {
    /// Writes an entry as the person; `project` names its project, none means General.
    async fn write(
        &self,
        project: Option<&str>,
        kind: &str,
        title: &str,
        body: &str,
        always: bool,
    ) {
        let scope = if project.is_some() {
            "project"
        } else {
            "global"
        };
        let input = MemoryInput {
            scope: ScopeInput {
                scope: String::from(scope),
                project: project.map(str::to_owned),
                ..ScopeInput::default()
            },
            kind: kind.to_owned(),
            title: title.to_owned(),
            body: body.to_owned(),
            always,
            ..MemoryInput::default()
        };
        self.memory
            .create(&MemoryActor::Person, &input)
            .await
            .unwrap();
    }

    async fn filled(&self) {
        self.write(None, "rule", "General rule", "Applies everywhere.", true)
            .await;
        self.write(
            Some("ARC"),
            "constraint",
            "Arches limit",
            "Stay on WAL.",
            true,
        )
        .await;
        self.write(Some("OTH"), "rule", "Other rule", "Only for Other.", true)
            .await;
        self.write(
            None,
            "knowledge",
            "Quiet note",
            "Not in every prompt.",
            false,
        )
        .await;
    }
}

fn start(serial: u128, session: &str, cwd: &str, run: Option<&str>) -> HookEvent {
    HookEvent::new(
        Id::from_uuid(uuid::Uuid::from_u128(serial)),
        HookKind::SessionStart,
        SessionRef::parse(session).unwrap(),
        cwd,
        Timestamp::from_millis(1_791_626_400_000),
        HookDetails {
            run: run.map(str::to_owned),
            ..HookDetails::default()
        },
    )
    .unwrap()
}

fn lines() -> String {
    format!("{MEMORY_LINE}\n{CODE_LINE}")
}

/// What a session in `cwd` is told when the code map has nothing to say.
async fn session_text(f: &Fixture, cwd: &str) -> String {
    assemble(None, f.context.section(cwd).await.unwrap().as_deref())
}

#[tokio::test]
async fn a_folder_of_a_project_gets_general_plus_that_project() {
    let f = fixture().await;
    f.filled().await;
    let text = session_text(&f, "/work/arches/src").await;
    let run_prompt = f
        .memory
        .prompt_section(Some(f.arches), None)
        .await
        .unwrap()
        .unwrap();
    // the section is the one a run prompt carries
    assert_eq!(text, format!("{}\n\n{}", lines(), run_prompt.trim_end()));
    assert!(text.contains("General rule"), "{text}");
    assert!(text.contains("Stay on WAL."), "{text}");
    assert!(text.contains("scope=\"project ARC\""), "{text}");
    assert!(!text.contains("Other rule"), "{text}");
    assert!(!text.contains("Title: Quiet note"), "{text}");
    assert!(text.contains("[knowledge] Quiet note: "), "{text}");
}

#[tokio::test]
async fn an_unknown_folder_gets_general_only() {
    let f = fixture().await;
    f.filled().await;
    let general = f.memory.prompt_section(None, None).await.unwrap().unwrap();
    // outside a repository, in a repository no board claims, and at a path git cannot read
    for folder in ["/elsewhere", "/work/unclaimed", "/work/unreachable"] {
        let text = session_text(&f, folder).await;
        assert_eq!(
            text,
            format!("{}\n\n{}", lines(), general.trim_end()),
            "{folder}"
        );
        assert!(text.contains("General rule"), "{folder}");
        assert!(!text.contains("Arches limit"), "{folder}");
        assert!(!text.contains("Other rule"), "{folder}");
    }
}

#[tokio::test]
async fn the_hint_lines_come_alone_when_no_entry_reaches_a_prompt() {
    let f = fixture().await;
    assert_eq!(session_text(&f, "/work/arches").await, lines());
    f.write(
        None,
        "knowledge",
        "Quiet note",
        "Not in every prompt.",
        false,
    )
    .await;
    // a note that is not always is one index line
    let text = session_text(&f, "/work/arches").await;
    assert!(text.starts_with(&lines()), "{text}");
    assert!(
        text.contains("[knowledge] Quiet note: Not in every prompt."),
        "{text}"
    );
    assert!(!text.contains("Title: Quiet note"), "{text}");
}

#[tokio::test]
async fn run_prompts_keep_their_32_kib() {
    let f = fixture().await;
    let body = "x".repeat(12 * 1024);
    for n in 0..6 {
        f.write(None, "rule", &format!("Big rule {n}"), &body, true)
            .await;
    }
    let section = f.memory.prompt_section(None, None).await.unwrap().unwrap();
    assert!(section.len() <= SECTION_CAP, "{} bytes", section.len());
    // more than a hook may carry
    assert!(section.len() > CONTEXT_MAX, "{} bytes", section.len());
    assert!(section.contains("More entries, one line each"), "{section}");
}

#[tokio::test]
async fn the_whole_context_fits_the_hook_limit_and_lists_what_did_not_fit() {
    let f = fixture().await;
    // four bytes and two UTF-16 units to the character, as the hook reader counts them
    let body = "\u{1F600}".repeat(750);
    for n in 0..10 {
        f.write(None, "rule", &format!("Big rule {n}"), &body, true)
            .await;
    }
    // the longest hint the code map gives, with a repository name of 200 characters
    let long = "h".repeat(640);
    let hooks = HookService::new(f.store.clone(), Arc::new(SystemClock))
        .with_sessions(f.sessions.clone())
        .with_hints(Arc::new(Told(long.clone(), Duration::ZERO)))
        .with_context(f.context.clone());
    hooks
        .receive(&start(1, "first", "/work/arches", None))
        .await
        .unwrap();
    f.sessions.settled().await;
    let reply = hooks
        .receive(&start(2, "second", "/work/arches", None))
        .await
        .unwrap();
    let text = reply.additional_context.unwrap();
    let units = text.encode_utf16().count();
    assert!(units <= CONTEXT_MAX, "{units} UTF-16 units");
    // the room is used: counting bytes would stop far earlier
    assert!(units > 6_000, "{units} UTF-16 units");
    assert!(
        text.starts_with(&format!("{}\n{long}\n\n## Memory", lines())),
        "{text}"
    );
    assert!(text.contains("More entries, one line each"), "{text}");
    assert!(
        text.contains("] Big rule 0: "),
        "what did not fit in full is listed as a line: {text}"
    );
    assert!(
        text.ends_with("write new ones with memory_propose."),
        "{text}"
    );
}

#[tokio::test]
async fn a_starting_session_is_told_the_lines_the_code_map_and_the_memory_in_that_order() {
    let f = fixture().await;
    f.filled().await;
    let section = f
        .context
        .section("/work/arches/web")
        .await
        .unwrap()
        .unwrap();
    // the first start finds no repository yet, so it hears the memory only
    let first = f
        .hooks
        .receive(&start(1, "first", "/work/arches/web", None))
        .await
        .unwrap();
    assert_eq!(
        first.additional_context,
        Some(assemble(None, Some(&section)))
    );
    f.sessions.settled().await;
    let second = f
        .hooks
        .receive(&start(2, "second", "/work/arches/web", None))
        .await
        .unwrap();
    assert_eq!(
        second.additional_context,
        Some(format!(
            "{}\nthe code is mapped\n\n{}",
            lines(),
            section.trim_end()
        ))
    );
    assert_eq!(
        second.env.get(SESSION_VAR).map(String::as_str),
        Some("second")
    );
    // a folder with no repository gets General and the lines
    let outside = f
        .hooks
        .receive(&start(3, "third", "/outside", None))
        .await
        .unwrap();
    let text = outside.additional_context.unwrap();
    assert!(text.contains("General rule") && !text.contains("Arches limit"));
    assert!(text.starts_with(&lines()), "{text}");
}

#[tokio::test]
async fn only_session_starts_get_the_memory() {
    let f = fixture().await;
    f.filled().await;
    for (serial, kind) in [(1, HookKind::UserPrompt), (2, HookKind::Stop)] {
        let event = HookEvent::new(
            Id::from_uuid(uuid::Uuid::from_u128(serial)),
            kind,
            SessionRef::parse("s").unwrap(),
            "/work/arches",
            Timestamp::from_millis(1_791_626_400_000),
            HookDetails::default(),
        )
        .unwrap();
        let reply = f.hooks.receive(&event).await.unwrap();
        assert_eq!(reply.additional_context, None, "{kind:?}");
    }
}

#[tokio::test]
async fn a_run_keeps_the_memory_of_its_prompt_and_is_not_told_twice() {
    let f = fixture().await;
    f.filled().await;
    let reply = f
        .hooks
        .receive(&start(1, "run-session", "/work/arches", Some("run-1")))
        .await
        .unwrap();
    assert_eq!(reply.additional_context, None);
    assert_eq!(
        reply.env.get(SESSION_VAR).map(String::as_str),
        Some("run-session")
    );
}

/// A hook service whose memory build gives up at once, for builds that never finish in no time.
fn hasty(f: &Fixture, hint: Told) -> HookService {
    let context = SessionContext::new(f.memory.clone(), f.boards.clone()).with_wait(Duration::ZERO);
    HookService::new(f.store.clone(), Arc::new(SystemClock))
        .with_sessions(f.sessions.clone())
        .with_hints(Arc::new(hint))
        .with_context(Arc::new(context))
}

#[tokio::test]
async fn a_slow_memory_build_still_returns_the_lines_the_environment_and_the_title() {
    let f = fixture().await;
    f.filled().await;
    let none = Told(String::new(), Duration::ZERO);
    // the folder is never located, so the build cannot finish
    let hooks = hasty(&f, none);
    let error = SessionContext::new(f.memory.clone(), f.boards.clone())
        .with_wait(Duration::ZERO)
        .section("/work/pending")
        .await
        .unwrap_err();
    assert_eq!(error.code(), "session-context-slow");
    // a prompt gives the session its title
    let prompt = HookEvent::new(
        Id::from_uuid(uuid::Uuid::from_u128(1)),
        HookKind::UserPrompt,
        SessionRef::parse("slow").unwrap(),
        "/work/pending",
        Timestamp::from_millis(1_791_626_400_000),
        HookDetails {
            prompt: Some(String::from("fix the login")),
            ..HookDetails::default()
        },
    )
    .unwrap();
    hooks.receive(&prompt).await.unwrap();
    let reply = hooks
        .receive(&start(2, "slow", "/work/pending", None))
        .await
        .unwrap();
    assert_eq!(reply.additional_context, Some(lines()));
    assert_eq!(reply.env.get(SESSION_VAR).map(String::as_str), Some("slow"));
    assert!(reply.session_title.is_some(), "{reply:?}");
}

/// Polls the memory build of `cwd` `polls` times yielding in between, then drops it.
async fn abandon_after(context: &SessionContext, cwd: &str, polls: usize) {
    let mut build = std::pin::pin!(context.section(cwd));
    for _ in 0..polls {
        let ready =
            std::future::poll_fn(|cx| std::task::Poll::Ready(build.as_mut().poll(cx).is_ready()))
                .await;
        if ready {
            return;
        }
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn a_build_that_gives_up_early_leaves_the_store_as_it_was() {
    let f = fixture().await;
    f.filled().await;
    // every poll count ends one build a step further on, some of them in the middle of a query
    for polls in 1..120 {
        let context = SessionContext::new(f.memory.clone(), f.boards.clone());
        abandon_after(&context, "/work/arches", polls).await;
    }
    // the store is one private in-memory database: a cancelled query would have emptied it
    let text = session_text(&f, "/work/arches").await;
    assert!(text.contains("Stay on WAL."), "{text}");
    f.hooks
        .receive(&start(1, "after", "/work/arches", None))
        .await
        .unwrap();
}

#[tokio::test]
async fn a_hung_folder_lookup_holds_no_slot_of_the_service() {
    let f = fixture().await;
    f.filled().await;
    let context = Arc::new(
        SessionContext::new(f.memory.clone(), f.boards.clone()).with_wait(Duration::from_secs(1)),
    );
    // more lookups than the service has slots; the wait drops each one, as it kills git
    let mut hung = tokio::task::JoinSet::new();
    for _ in 0..12 {
        let context = context.clone();
        hung.spawn(async move { context.section("/work/pending").await });
    }
    while let Some(result) = hung.join_next().await {
        let error = result.unwrap().unwrap_err();
        assert_eq!(error.code(), "session-context-slow");
    }
    let section = context.section("/work/arches").await.unwrap().unwrap();
    assert!(section.contains("Stay on WAL."), "{section}");
}

#[tokio::test]
async fn a_start_with_no_wait_left_starts_no_store_read() {
    let f = fixture().await;
    f.filled().await;
    // a held write keeps every store read waiting for the one connection
    let held = MemoryRepository::begin(f.store.as_ref(), &nullradix_domain::Revision::person())
        .await
        .unwrap();
    let context = SessionContext::new(f.memory.clone(), f.boards.clone()).with_wait(Duration::ZERO);
    let tasks = || {
        tokio::runtime::Handle::current()
            .metrics()
            .num_alive_tasks()
    };
    let before = tasks();
    // more starts than the service has slots, each with its folder located at once
    for _ in 0..12 {
        let error = context.section("/work/arches").await.unwrap_err();
        assert_eq!(error.code(), "session-context-slow");
    }
    assert_eq!(tasks(), before);
    drop(held);
}

#[tokio::test]
async fn a_failing_memory_build_leaves_the_code_map_hint_in_place() {
    let f = fixture().await;
    f.filled().await;
    let hooks = hasty(&f, Told(String::from("the code is mapped"), Duration::ZERO));
    hooks
        .receive(&start(1, "first", "/work/arches", None))
        .await
        .unwrap();
    f.sessions.settled().await;
    // the folder of this start is never located, so the build cannot finish
    let reply = hooks
        .receive(&start(2, "first", "/work/pending", None))
        .await
        .unwrap();
    assert_eq!(
        reply.additional_context,
        Some(format!("{}\nthe code is mapped", lines()))
    );
}

#[tokio::test]
async fn the_code_map_hint_and_the_memory_are_looked_up_at_once() {
    let f = fixture().await;
    f.filled().await;
    // each takes 1.5 s, one after the other they would take 3 s
    let pause = Duration::from_millis(1500);
    let context = SessionContext::new(f.memory.clone(), f.boards.clone()).with_wait(pause);
    let hooks = HookService::new(f.store.clone(), Arc::new(SystemClock))
        .with_sessions(f.sessions.clone())
        .with_hints(Arc::new(Told(String::from("the code is mapped"), pause)))
        .with_context(Arc::new(context));
    hooks
        .receive(&start(1, "first", "/work/arches", None))
        .await
        .unwrap();
    f.sessions.settled().await;
    // the folder of the second start is never located, so its memory waits out its 1.5 s
    let began = std::time::Instant::now();
    let reply = hooks
        .receive(&start(2, "first", "/work/pending", None))
        .await
        .unwrap();
    let took = began.elapsed();
    assert_eq!(
        reply.additional_context,
        Some(format!("{}\nthe code is mapped", lines()))
    );
    assert!(took < pause.mul_f32(1.5), "took {took:?}");
}

#[tokio::test]
async fn a_replayed_start_is_recorded_without_building_anything() {
    let f = fixture().await;
    f.filled().await;
    let event = start(1, "kept", "/work/arches", None);
    let reply = f.hooks.replay(&event).await.unwrap();
    assert_eq!(reply.additional_context, None);
    assert!(reply.env.is_empty(), "{reply:?}");
    // the event is on record all the same, once
    assert!(f.sessions.get("kept").await.is_ok());
    let again = f.hooks.receive(&event).await.unwrap();
    assert!(again.additional_context.is_some());
}

#[tokio::test]
async fn a_run_gets_the_code_map_hint_alone_under_its_own_name() {
    let f = fixture().await;
    f.filled().await;
    f.hooks
        .receive(&start(1, "run-session", "/work/arches", None))
        .await
        .unwrap();
    f.sessions.settled().await;
    let reply = f
        .hooks
        .receive(&start(2, "run-session", "/work/arches", Some("run-1")))
        .await
        .unwrap();
    assert_eq!(
        reply.additional_context.as_deref(),
        Some("NULLRADIX code map: the code is mapped")
    );
}
