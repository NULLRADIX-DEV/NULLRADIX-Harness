#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

use async_trait::async_trait;
use nullradix_app::memory::{
    AreaCount, GAPS_MAX, GapRow, GraphFilter, GraphLookup, GraphRows, MemoryActor, MemoryFilter,
    MemoryInput, MemoryPage, MemoryRepository, MemoryService, MemoryView, MemoryWrite, ScopeFilter,
    ScopeInput, SourceFileState, UsageRow, VersionDetail, VersionPage,
};
use nullradix_app::{AppError, Change, ChangeSignal, Clock, ErrorKind, UuidV7Generator};
use nullradix_domain::{
    Board, Id, MemoryEntry, MemoryQuery, MemorySource, Project, Revision, SectionLimit, Timestamp,
    Version,
};
use nullradix_store::Store;

const DAY: i64 = 24 * 60 * 60 * 1000;
const START: i64 = 1_800_000_000_000;

struct MovingClock(Arc<AtomicI64>);

impl Clock for MovingClock {
    fn now(&self) -> Timestamp {
        Timestamp::from_millis(self.0.load(Ordering::SeqCst))
    }
}

struct Fixture {
    memory: MemoryService,
    store: Arc<Store>,
    clock: Arc<AtomicI64>,
    _dir: nullradix_testkit::TestDir,
}

impl Fixture {
    fn at(&self, millis: i64) {
        self.clock.store(millis, Ordering::SeqCst);
    }
}

fn service(
    repository: Arc<dyn MemoryRepository>,
    store: &Arc<Store>,
    clock: &Arc<AtomicI64>,
) -> MemoryService {
    MemoryService::new(
        repository,
        store.clone(),
        store.clone(),
        Arc::new(MovingClock(clock.clone())),
        Arc::new(UuidV7Generator),
        ChangeSignal::new(),
    )
}

async fn fixture() -> Fixture {
    let dir = nullradix_testkit::tempdir();
    let store = Arc::new(Store::open(&dir.path().join("nullradix.db")).await.unwrap());
    let clock = Arc::new(AtomicI64::new(START));
    Fixture {
        memory: service(store.clone(), &store, &clock),
        store,
        clock,
        _dir: dir,
    }
}

fn agent() -> MemoryActor {
    MemoryActor::Agent {
        writer: Some(String::from("run:1")),
    }
}

fn input(title: &str, body: &str, always: bool) -> MemoryInput {
    MemoryInput {
        scope: ScopeInput {
            scope: String::from("global"),
            ..ScopeInput::default()
        },
        kind: String::from("knowledge"),
        title: title.to_owned(),
        body: body.to_owned(),
        always,
        ..MemoryInput::default()
    }
}

async fn create(fx: &Fixture, title: &str, body: &str, always: bool) -> Id<MemoryEntry> {
    fx.memory
        .create(&MemoryActor::Person, &input(title, body, always))
        .await
        .unwrap()
        .entry
        .id()
}

fn search(words: &str) -> MemoryFilter {
    MemoryFilter {
        query: MemoryQuery::parse(words).unwrap(),
        limit: 50,
        ..MemoryFilter::default()
    }
}

async fn counts(fx: &Fixture) -> HashMap<Id<MemoryEntry>, (u64, i64)> {
    fx.memory
        .usage(&MemoryActor::Person)
        .await
        .unwrap()
        .into_iter()
        .map(|row| (row.entry, (row.count, row.last_used_at.as_millis())))
        .collect()
}

async fn gaps_of(fx: &Fixture) -> Vec<GapRow> {
    fx.memory.gaps(&MemoryActor::Person).await.unwrap()
}

#[tokio::test]
async fn an_agent_get_counts_a_person_get_does_not() {
    let fx = fixture().await;
    let id = create(&fx, "Deploy steps", "Run the pipeline", false).await;
    fx.memory
        .get(&MemoryActor::Person, &id.to_string())
        .await
        .unwrap();
    assert!(counts(&fx).await.is_empty());
    fx.at(START + 5);
    fx.memory.get(&agent(), &id.to_string()).await.unwrap();
    fx.memory.get(&agent(), &id.to_string()).await.unwrap();
    assert_eq!(counts(&fx).await[&id], (2, START + 5));
    // the counts add up over writes, and the last use only moves forward
    fx.at(START + 9);
    fx.memory.get(&agent(), &id.to_string()).await.unwrap();
    assert_eq!(counts(&fx).await[&id], (3, START + 9));
}

#[tokio::test]
async fn a_read_of_an_entry_the_agent_cannot_see_counts_nothing() {
    let fx = fixture().await;
    let id = create(&fx, "Old rule", "Gone by now", false).await;
    fx.memory
        .archive(&MemoryActor::Person, &id.to_string(), Version::INITIAL)
        .await
        .unwrap();
    let refused = fx.memory.get(&agent(), &id.to_string()).await.unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::NotFound);
    assert!(counts(&fx).await.is_empty());
}

#[tokio::test]
async fn search_hits_count_for_agents_and_not_for_the_person() {
    let fx = fixture().await;
    let hit = create(&fx, "Deploy steps", "Run the pipeline", false).await;
    let other = create(&fx, "Naming", "Use snake case", false).await;
    fx.memory
        .list(&MemoryActor::Person, &search("pipeline"))
        .await
        .unwrap();
    assert!(counts(&fx).await.is_empty());
    let page = fx.memory.list(&agent(), &search("pipeline")).await.unwrap();
    assert_eq!(page.items.len(), 1);
    let counted = counts(&fx).await;
    assert_eq!(counted[&hit].0, 1);
    assert!(!counted.contains_key(&other));
    // a list without words is no search
    fx.memory
        .list(
            &agent(),
            &MemoryFilter {
                limit: 50,
                ..MemoryFilter::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(counts(&fx).await.len(), 1);
    assert_eq!(gaps_of(&fx).await, Vec::new());
}

#[tokio::test]
async fn a_search_without_a_hit_is_kept_once_per_normalized_query_and_scope() {
    let fx = fixture().await;
    create(&fx, "Naming", "Use snake case", false).await;
    fx.memory
        .list(&agent(), &search("Docker  Compose"))
        .await
        .unwrap();
    fx.at(START + 7);
    fx.memory
        .list(&agent(), &search("compose docker"))
        .await
        .unwrap();
    fx.memory
        .list(&agent(), &search("docker compose"))
        .await
        .unwrap();
    // the same words in another scope are another gap
    let mut narrowed = search("docker compose");
    narrowed.scope = ScopeFilter::Global;
    fx.memory.list(&agent(), &narrowed).await.unwrap();
    // a person's search is no gap
    fx.memory
        .list(&MemoryActor::Person, &search("kubernetes"))
        .await
        .unwrap();
    let gaps = fx.memory.gaps(&MemoryActor::Person).await.unwrap();
    assert_eq!(gaps.len(), 2, "{gaps:?}");
    let any = gaps.iter().find(|gap| gap.scope == "any").unwrap();
    assert_eq!(any.query, "compose docker");
    assert_eq!(any.count, 3);
    assert_eq!(any.last_seen_at.as_millis(), START + 7);
    let global = gaps.iter().find(|gap| gap.scope == "global").unwrap();
    assert_eq!(global.query, "compose docker");
    assert_eq!(global.count, 1);
}

#[tokio::test]
async fn a_search_that_applies_to_a_place_is_its_own_gap_scope() {
    let fx = fixture().await;
    let project: Id<Project> = Id::from_uuid(uuid::Uuid::from_u128(1));
    let board: Id<Board> = Id::from_uuid(uuid::Uuid::from_u128(2));
    let scopes = [
        ScopeFilter::Board(board),
        ScopeFilter::Project(project),
        ScopeFilter::AppliesTo {
            project: None,
            board: None,
        },
        ScopeFilter::AppliesTo {
            project: Some(project),
            board: None,
        },
        ScopeFilter::AppliesTo {
            project: None,
            board: Some(board),
        },
        ScopeFilter::AppliesTo {
            project: Some(project),
            board: Some(board),
        },
        ScopeFilter::Any,
    ];
    for scope in scopes {
        let mut filter = search("lonely words");
        filter.scope = scope;
        fx.memory.list(&agent(), &filter).await.unwrap();
    }
    let gaps = fx.memory.gaps(&MemoryActor::Person).await.unwrap();
    let mut names: Vec<&str> = gaps.iter().map(|gap| gap.scope.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names.len(), scopes.len(), "{names:?}");
    assert!(names.contains(&"applies:global"));
    assert!(names.contains(&"any"));
    let both = format!("applies:project:{project}/board:{board}");
    assert!(names.contains(&both.as_str()));
    assert!(gaps.iter().all(|gap| gap.count == 1));
}

#[tokio::test]
async fn the_second_page_of_a_search_is_no_gap() {
    let fx = fixture().await;
    create(&fx, "Naming", "Use snake case", false).await;
    let mut filter = search("deploy");
    filter.before = Some(nullradix_app::memory::MemoryCursor::Ranked { rank: 0, seq: 0 });
    fx.memory.list(&agent(), &filter).await.unwrap();
    assert_eq!(gaps_of(&fx).await, Vec::new());
}

#[tokio::test]
async fn a_query_that_looks_like_a_secret_is_not_kept_as_a_gap() {
    let fx = fixture().await;
    let token = ["ghp", "_", "R7kP2mXq9LzV4nB8tWc1YdF6hJsA3eGu0oIx"].concat();
    fx.memory.list(&agent(), &search(&token)).await.unwrap();
    fx.memory
        .list(&agent(), &search(&format!("token {token}")))
        .await
        .unwrap();
    fx.memory
        .list(&agent(), &search("harmless words"))
        .await
        .unwrap();
    let gaps = fx.memory.gaps(&MemoryActor::Person).await.unwrap();
    assert_eq!(gaps.len(), 1);
    assert_eq!(gaps[0].query, "harmless words");
    assert!(!format!("{gaps:?}").contains(&token));
}

#[tokio::test]
async fn raw_secrets_are_not_kept_as_gaps_in_any_case_or_order() {
    let fx = fixture().await;
    let aws = ["AKIA", "Q3XK7MZP2VR9T4WB"].concat();
    let jwt = [
        "eyJhbGciOiJIUzI1NiJ9",
        "eyJzdWIiOiJ1c2VyMTIzNDU2In0",
        "k9Xq2LmZpR7vT4wBn8Yc",
    ]
    .join(".");
    let assignment = ["password: ", "Zq7!mK2vXp9Lw"].concat();
    for text in [&aws, &jwt, &assignment] {
        fx.memory.list(&agent(), &search(text)).await.unwrap();
        fx.memory
            .list(&agent(), &search(&format!("deploy {text} notes")))
            .await
            .unwrap();
    }
    fx.memory
        .list(&agent(), &search("deploy notes"))
        .await
        .unwrap();
    let gaps = fx.memory.gaps(&MemoryActor::Person).await.unwrap();
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    assert_eq!(gaps[0].query, "deploy notes");
    let kept = format!("{gaps:?}").to_lowercase();
    for secret in [&aws, &jwt, &assignment] {
        assert!(!kept.contains(&secret.to_lowercase()));
    }
}

#[tokio::test]
async fn prompt_and_session_text_count_full_entries_but_not_index_lines_or_a_preview() {
    let fx = fixture().await;
    let full = create(&fx, "Always rule", "Applies everywhere", true).await;
    let line = create(&fx, "Deploy steps", "Run the pipeline", false).await;
    fx.memory
        .preview_section(None, None)
        .await
        .unwrap()
        .unwrap();
    assert!(counts(&fx).await.is_empty());
    fx.at(START + 3);
    fx.memory.prompt_section(None, None).await.unwrap().unwrap();
    let counted = counts(&fx).await;
    assert_eq!(counted[&full], (1, START + 3));
    assert!(!counted.contains_key(&line), "an index line is no use");
    fx.memory
        .section_within(None, None, SectionLimit::PROMPT)
        .await
        .unwrap();
    let again = counts(&fx).await;
    assert_eq!(again[&full].0, 2);
    assert!(!again.contains_key(&line));
}

#[tokio::test]
async fn use_of_a_deleted_entry_is_dropped_without_an_error() {
    let fx = fixture().await;
    let id = create(&fx, "Short lived", "Soon deleted", false).await;
    fx.memory.get(&agent(), &id.to_string()).await.unwrap();
    fx.memory.flush_usage().await.unwrap();
    assert_eq!(counts(&fx).await.len(), 1);
    fx.memory.get(&agent(), &id.to_string()).await.unwrap();
    fx.memory
        .delete(&MemoryActor::Person, &id.to_string(), Version::INITIAL)
        .await
        .unwrap();
    fx.memory.flush_usage().await.unwrap();
    assert!(counts(&fx).await.is_empty());
}

#[tokio::test]
async fn only_the_person_reads_and_clears_the_statistics() {
    let fx = fixture().await;
    fx.memory
        .list(&agent(), &search("nothing here"))
        .await
        .unwrap();
    for refused in [
        fx.memory.usage(&agent()).await.map(drop),
        fx.memory.gaps(&agent()).await.map(drop),
        fx.memory.dismiss_gap(&agent(), "nothing here", "any").await,
        fx.memory.clear_gaps(&agent()).await.map(drop),
    ] {
        assert_eq!(refused.unwrap_err().code(), "decision-needs-person");
    }
    assert_eq!(fx.memory.gaps(&MemoryActor::Person).await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_gap_is_dismissed_and_all_gaps_cleared() {
    let fx = fixture().await;
    for words in ["alpha words", "beta words", "gamma words"] {
        fx.memory.list(&agent(), &search(words)).await.unwrap();
    }
    fx.memory
        .dismiss_gap(&MemoryActor::Person, "beta words", "any")
        .await
        .unwrap();
    let left = fx.memory.gaps(&MemoryActor::Person).await.unwrap();
    assert_eq!(left.len(), 2);
    assert!(left.iter().all(|gap| gap.query != "beta words"));
    let missing = fx
        .memory
        .dismiss_gap(&MemoryActor::Person, "beta words", "any")
        .await
        .unwrap_err();
    assert_eq!(missing.code(), "memory-gap-not-found");
    assert_eq!(fx.memory.clear_gaps(&MemoryActor::Person).await.unwrap(), 2);
    assert_eq!(gaps_of(&fx).await, Vec::new());
}

#[tokio::test]
async fn gaps_older_than_ninety_days_and_beyond_the_cap_are_pruned() {
    let fx = fixture().await;
    let row = |query: &str, at: i64| GapRow {
        query: query.to_owned(),
        scope: String::from("any"),
        count: 1,
        last_seen_at: Timestamp::from_millis(at),
    };
    fx.store
        .add_gaps(
            &[
                row("old", START),
                row("middle", START + DAY),
                row("new", START + 2 * DAY),
            ],
            GAPS_MAX,
        )
        .await
        .unwrap();
    // the cap keeps the newest
    fx.store
        .add_gaps(&[row("newest", START + 3 * DAY)], 3)
        .await
        .unwrap();
    let names = |rows: Vec<GapRow>| rows.into_iter().map(|gap| gap.query).collect::<Vec<_>>();
    assert_eq!(
        names(fx.store.gaps(GAPS_MAX).await.unwrap()),
        ["newest", "new", "middle"]
    );
    // the periodic pass drops what is older than the keep time
    fx.at(START + DAY + 91 * DAY);
    assert_eq!(fx.memory.prune_gaps().await.unwrap(), 1);
    assert_eq!(
        names(fx.store.gaps(GAPS_MAX).await.unwrap()),
        ["newest", "new"]
    );
    assert_eq!(
        fx.store
            .prune_gaps(Timestamp::from_millis(0), 1)
            .await
            .unwrap(),
        1
    );
    assert_eq!(names(fx.store.gaps(GAPS_MAX).await.unwrap()), ["newest"]);
}

/// The store, but writing the usage can be made to fail.
struct Flaky {
    inner: Arc<Store>,
    failing: AtomicBool,
}

impl Flaky {
    fn failure() -> AppError {
        AppError::unavailable("memory-usage-test", "the store is busy")
    }
}

#[async_trait]
impl MemoryRepository for Flaky {
    async fn begin(&self, revision: &Revision) -> Result<Box<dyn MemoryWrite>, AppError> {
        MemoryRepository::begin(self.inner.as_ref(), revision).await
    }

    async fn versions(
        &self,
        id: Id<MemoryEntry>,
        before: Option<Version>,
        limit: u32,
    ) -> Result<VersionPage, AppError> {
        MemoryRepository::versions(self.inner.as_ref(), id, before, limit).await
    }

    async fn version(
        &self,
        id: Id<MemoryEntry>,
        version: Version,
    ) -> Result<Option<VersionDetail>, AppError> {
        MemoryRepository::version(self.inner.as_ref(), id, version).await
    }

    async fn prune_history(&self, now: Timestamp) -> Result<u64, AppError> {
        MemoryRepository::prune_history(self.inner.as_ref(), now).await
    }

    async fn get(&self, id: Id<MemoryEntry>) -> Result<Option<MemoryView>, AppError> {
        MemoryRepository::get(self.inner.as_ref(), id).await
    }

    async fn list(&self, filter: &MemoryFilter) -> Result<MemoryPage, AppError> {
        MemoryRepository::list(self.inner.as_ref(), filter).await
    }

    async fn count_by_area(&self, filter: &MemoryFilter) -> Result<Vec<AreaCount>, AppError> {
        MemoryRepository::count_by_area(self.inner.as_ref(), filter).await
    }

    async fn prompt_entries(
        &self,
        project: Option<Id<Project>>,
        board: Option<Id<Board>>,
        now: Timestamp,
    ) -> Result<Vec<MemoryView>, AppError> {
        MemoryRepository::prompt_entries(self.inner.as_ref(), project, board, now).await
    }

    async fn prompt_unlisted(
        &self,
        project: Option<Id<Project>>,
        board: Option<Id<Board>>,
        now: Timestamp,
    ) -> Result<usize, AppError> {
        MemoryRepository::prompt_unlisted(self.inner.as_ref(), project, board, now).await
    }

    async fn context_budget(&self, project: Id<Project>) -> Result<Option<usize>, AppError> {
        MemoryRepository::context_budget(self.inner.as_ref(), project).await
    }

    async fn set_context_budget(
        &self,
        project: Id<Project>,
        budget: Option<usize>,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        MemoryRepository::set_context_budget(self.inner.as_ref(), project, budget, at).await
    }

    async fn source_files(
        &self,
        source: Id<MemorySource>,
    ) -> Result<Vec<SourceFileState>, AppError> {
        MemoryRepository::source_files(self.inner.as_ref(), source).await
    }

    async fn export_entries(&self, scope: ScopeFilter) -> Result<Vec<MemoryView>, AppError> {
        MemoryRepository::export_entries(self.inner.as_ref(), scope).await
    }

    async fn graph_nodes(&self, filter: &GraphFilter, limit: usize) -> Result<GraphRows, AppError> {
        MemoryRepository::graph_nodes(self.inner.as_ref(), filter, limit).await
    }

    async fn graph_lookup(
        &self,
        filter: &GraphFilter,
        limit: usize,
    ) -> Result<GraphLookup, AppError> {
        MemoryRepository::graph_lookup(self.inner.as_ref(), filter, limit).await
    }

    async fn bodies(
        &self,
        ids: &[Id<MemoryEntry>],
    ) -> Result<Vec<(Id<MemoryEntry>, String)>, AppError> {
        MemoryRepository::bodies(self.inner.as_ref(), ids).await
    }

    async fn add_usage(&self, rows: &[UsageRow]) -> Result<(), AppError> {
        if self.failing.load(Ordering::SeqCst) {
            return Err(Self::failure());
        }
        MemoryRepository::add_usage(self.inner.as_ref(), rows).await
    }

    async fn usage(&self) -> Result<Vec<UsageRow>, AppError> {
        MemoryRepository::usage(self.inner.as_ref()).await
    }

    async fn add_gaps(&self, rows: &[GapRow], cap: u32) -> Result<(), AppError> {
        if self.failing.load(Ordering::SeqCst) {
            return Err(Self::failure());
        }
        MemoryRepository::add_gaps(self.inner.as_ref(), rows, cap).await
    }

    async fn gaps(&self, limit: u32) -> Result<Vec<GapRow>, AppError> {
        MemoryRepository::gaps(self.inner.as_ref(), limit).await
    }
}

#[tokio::test]
async fn counts_survive_a_failed_write_and_are_written_by_the_next() {
    let fx = fixture().await;
    let flaky = Arc::new(Flaky {
        inner: fx.store.clone(),
        failing: AtomicBool::new(true),
    });
    let memory = service(flaky.clone(), &fx.store, &fx.clock);
    let id = memory
        .create(
            &MemoryActor::Person,
            &input("Deploy steps", "Run the pipeline", false),
        )
        .await
        .unwrap()
        .entry
        .id();
    memory.get(&agent(), &id.to_string()).await.unwrap();
    memory
        .list(&agent(), &search("nothing here"))
        .await
        .unwrap();
    assert!(memory.flush_usage().await.is_err());
    // reads go on, and a later count is added to the one that waited
    memory.get(&agent(), &id.to_string()).await.unwrap();
    assert!(memory.flush_usage().await.is_err());
    flaky.failing.store(false, Ordering::SeqCst);
    memory.flush_usage().await.unwrap();
    assert_eq!(counts(&fx).await[&id].0, 2);
    let gaps = fx.memory.gaps(&MemoryActor::Person).await.unwrap();
    assert_eq!((gaps.len(), gaps[0].count), (1, 1));
}

#[tokio::test]
async fn the_writer_flushes_on_its_timer_and_once_more_at_shutdown() {
    let fx = fixture().await;
    let memory = Arc::new(service(fx.store.clone(), &fx.store, &fx.clock));
    let id = memory
        .create(
            &MemoryActor::Person,
            &input("Deploy steps", "Run the pipeline", false),
        )
        .await
        .unwrap()
        .entry
        .id();
    let stop = tokio_util::sync::CancellationToken::new();
    let task = memory.spawn_usage_flush(stop.clone(), std::time::Duration::from_millis(20));
    memory.get(&agent(), &id.to_string()).await.unwrap();
    // read the store itself: the service would flush on its own
    let mut waited = 0;
    while MemoryRepository::usage(fx.store.as_ref())
        .await
        .unwrap()
        .is_empty()
    {
        waited += 1;
        assert!(waited < 250, "the timer never wrote the use");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    // a long timer leaves the last count to the flush at shutdown
    stop.cancel();
    task.await.unwrap();
    let stop = tokio_util::sync::CancellationToken::new();
    let task = memory.spawn_usage_flush(stop.clone(), std::time::Duration::from_secs(3600));
    memory.get(&agent(), &id.to_string()).await.unwrap();
    stop.cancel();
    task.await.unwrap();
    assert_eq!(
        MemoryRepository::usage(fx.store.as_ref()).await.unwrap()[0].count,
        2
    );
}
