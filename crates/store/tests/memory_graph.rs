#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

mod common;

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::memory::{
    AreaCount, GraphFilter, GraphLookup, GraphRows, MemoryActor, MemoryFilter, MemoryGraph,
    MemoryInput, MemoryPage, MemoryRepository, MemoryService, MemoryView, MemoryWrite, ScopeFilter,
    ScopeInput, SourceFileState, VersionDetail, VersionPage,
};
use nullradix_app::memory_sources::{MemorySourceRepository, MemorySourceService};
use nullradix_app::projects::ProjectService;
use nullradix_app::{
    AppError, Change, ChangeFeed, ChangeSignal, Clock, IdGenerator, SystemClock, UuidV7Generator,
};
use nullradix_domain::{
    Board, GRAPH_EDGES_MAX, GRAPH_EDGES_PER_ENTRY_MAX, GRAPH_NODES_MAX, Id, MemoryDraft,
    MemoryEdgeKind, MemoryEntry, MemoryKind, MemoryScope, MemorySource, MemorySourceKind,
    MemoryState, Project, Revision, Timestamp, Validity, Version, source_path,
};
use nullradix_store::Store;

struct Fixture {
    memory: Arc<MemoryService>,
    store: Arc<Store>,
    signal: ChangeSignal,
    project: Id<Project>,
    board: Id<Board>,
    _dir: nullradix_testkit::TestDir,
}

async fn fixture() -> Fixture {
    let dir = nullradix_testkit::tempdir();
    let store = Arc::new(Store::open(&dir.path().join("nullradix.db")).await.unwrap());
    let signal = ChangeSignal::new();
    let projects = ProjectService::new(
        store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    );
    let boards = BoardService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        common::runners(&store, &signal).await,
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    );
    let person = local_person(store.as_ref(), "anna", &UuidV7Generator, &SystemClock)
        .await
        .unwrap();
    let project = projects.create("ARC", "Arc").await.unwrap();
    let board = boards.create(project.id(), "Main", &person).await.unwrap();
    Fixture {
        memory: Arc::new(MemoryService::new(
            store.clone(),
            store.clone(),
            store.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            signal.clone(),
        )),
        store,
        signal,
        project: project.id(),
        board: board.board.id(),
        _dir: dir,
    }
}

const PERSON: MemoryActor = MemoryActor::Person;

fn agent() -> MemoryActor {
    MemoryActor::Agent {
        writer: Some(String::from("run:r1")),
    }
}

fn entry(kind: &str, title: &str, body: &str) -> MemoryInput {
    MemoryInput {
        scope: ScopeInput {
            scope: String::from("global"),
            ..ScopeInput::default()
        },
        kind: kind.to_owned(),
        title: title.to_owned(),
        body: body.to_owned(),
        ..MemoryInput::default()
    }
}

/// Stores a global rule as agents proposed them before they wrote at once.
async fn leave_a_proposal(fx: &Fixture, title: &str, body: &str) -> Id<MemoryEntry> {
    let draft = MemoryDraft::new(
        MemoryScope::Global,
        MemoryKind::Rule,
        title,
        body,
        &[] as &[&str],
        false,
        Validity::default(),
    )
    .unwrap();
    let id = Id::from_uuid(uuid::Uuid::now_v7());
    let mut record = MemoryEntry::by_agent(id, draft, String::from("run:old"), SystemClock.now())
        .record()
        .clone();
    record.state = MemoryState::Proposed;
    let mut write =
        MemoryRepository::begin(fx.store.as_ref(), &nullradix_domain::Revision::person())
            .await
            .unwrap();
    write.insert(&MemoryEntry::restore(record)).await.unwrap();
    write.commit().await.unwrap();
    id
}

async fn create(fx: &Fixture, title: &str, body: &str) -> Id<MemoryEntry> {
    fx.memory
        .create(&PERSON, &entry("knowledge", title, body))
        .await
        .unwrap()
        .entry
        .id()
}

fn actives() -> GraphFilter {
    GraphFilter {
        states: vec![MemoryState::Active, MemoryState::Proposed],
        ..GraphFilter::default()
    }
}

async fn graph(fx: &Fixture, filter: &GraphFilter) -> MemoryGraph {
    fx.memory.graph(&PERSON, filter).await.unwrap()
}

fn edges_of(graph: &MemoryGraph) -> Vec<(Id<MemoryEntry>, Id<MemoryEntry>, MemoryEdgeKind)> {
    graph
        .edges
        .iter()
        .map(|edge| (edge.from, edge.to, edge.kind))
        .collect()
}

#[tokio::test]
async fn titles_and_ids_in_the_text_make_the_edges_newest_entry_first() {
    let fx = fixture().await;
    let first = create(&fx, "Release notes", "Nothing here.").await;
    let second = create(&fx, "Plan", "Follows [[Release Notes]] and [[Missing]].").await;
    let third = create(&fx, "Review", &format!("Mentions {first} and {second}.")).await;
    let graph = graph(&fx, &actives()).await;
    let nodes: Vec<_> = graph.nodes.iter().map(|node| node.id).collect();
    assert_eq!(nodes, [third, second, first]);
    assert_eq!(
        edges_of(&graph),
        [
            (third, first, MemoryEdgeKind::Mention),
            (third, second, MemoryEdgeKind::Mention),
            (second, first, MemoryEdgeKind::Link),
        ]
    );
    assert_eq!(graph.unresolved, 1);
    assert!(!graph.truncated);
    assert!(!graph.edges_truncated);
}

#[tokio::test]
async fn the_filters_pick_the_nodes_and_a_link_to_a_filtered_out_entry_is_no_edge_and_no_broken_link()
 {
    let fx = fixture().await;
    let archived = create(&fx, "Old", "Gone soon.").await;
    create(&fx, "New", "See [[Old]].").await;
    let view = fx.memory.get(&PERSON, &archived.to_string()).await.unwrap();
    fx.memory
        .archive(&PERSON, &archived.to_string(), view.entry.record().version)
        .await
        .unwrap();
    let by_default = graph(&fx, &actives()).await;
    assert_eq!(by_default.nodes.len(), 1);
    assert_eq!(by_default.edges, []);
    assert_eq!(by_default.unresolved, 0);
    let everything = graph(&fx, &GraphFilter::default()).await;
    assert_eq!(everything.nodes.len(), 2);
    assert_eq!(everything.edges.len(), 1);
    assert_eq!(everything.unresolved, 0);
    let only_archived = graph(
        &fx,
        &GraphFilter {
            states: vec![MemoryState::Archived],
            ..GraphFilter::default()
        },
    )
    .await;
    assert_eq!(only_archived.nodes.len(), 1);
}

#[tokio::test]
async fn kind_tag_and_scope_narrow_the_graph() {
    let fx = fixture().await;
    let mut rule = entry("rule", "Rule", "Plain.");
    rule.tags = vec![String::from("store")];
    fx.memory.create(&PERSON, &rule).await.unwrap();
    create(&fx, "Fact", "Plain.").await;
    let mut project = entry("knowledge", "Project fact", "Plain.");
    project.scope = ScopeInput {
        scope: String::from("project"),
        project: Some(String::from("ARC")),
        board: None,
    };
    fx.memory.create(&PERSON, &project).await.unwrap();
    let titles = |graph: MemoryGraph| -> Vec<String> {
        graph.nodes.into_iter().map(|node| node.title).collect()
    };
    let by_kind = GraphFilter {
        kind: Some(nullradix_domain::MemoryKind::Rule),
        ..actives()
    };
    assert_eq!(titles(graph(&fx, &by_kind).await), ["Rule"]);
    let by_tag = GraphFilter {
        tag: Some(String::from("store")),
        ..actives()
    };
    assert_eq!(titles(graph(&fx, &by_tag).await), ["Rule"]);
    let by_project = GraphFilter {
        scope: ScopeFilter::Project(fx.project),
        ..actives()
    };
    assert_eq!(titles(graph(&fx, &by_project).await), ["Project fact"]);
    let by_board = GraphFilter {
        scope: ScopeFilter::Board(fx.board),
        ..actives()
    };
    assert_eq!(graph(&fx, &by_board).await.nodes, []);
    let global = GraphFilter {
        scope: ScopeFilter::Global,
        ..actives()
    };
    assert_eq!(titles(graph(&fx, &global).await), ["Fact", "Rule"]);
}

#[tokio::test]
async fn journal_days_stay_out_of_the_graph_unless_the_kind_is_asked() {
    let fx = fixture().await;
    create(&fx, "Fact", "Plain.").await;
    let mut day = entry("journal", "2026-12-12", "- 13:05 run:r1: started");
    day.scope = ScopeInput {
        scope: String::from("project"),
        project: Some(String::from("ARC")),
        board: None,
    };
    fx.memory.create(&PERSON, &day).await.unwrap();
    let titles = |graph: MemoryGraph| -> Vec<String> {
        graph.nodes.into_iter().map(|node| node.title).collect()
    };
    assert_eq!(titles(graph(&fx, &actives()).await), ["Fact"]);
    let journal = GraphFilter {
        kind: Some(nullradix_domain::MemoryKind::Journal),
        ..actives()
    };
    assert_eq!(titles(graph(&fx, &journal).await), ["2026-12-12"]);
}

#[tokio::test]
async fn an_agent_sees_only_entries_in_force_whatever_the_filter_asks_for() {
    let fx = fixture().await;
    create(&fx, "Active", "Plain.").await;
    leave_a_proposal(&fx, "Proposal", "Plain.").await;
    let asking = GraphFilter {
        states: vec![MemoryState::Proposed],
        ..GraphFilter::default()
    };
    let seen = fx.memory.graph(&agent(), &asking).await.unwrap();
    let titles: Vec<_> = seen.nodes.iter().map(|node| node.title.as_str()).collect();
    assert_eq!(titles, ["Active"]);
    let person = fx.memory.graph(&PERSON, &asking).await.unwrap();
    assert_eq!(person.nodes.len(), 1);
    assert_eq!(person.nodes[0].title, "Proposal");
}

#[tokio::test]
async fn links_to_what_an_agent_may_not_see_are_broken_for_it_and_fine_for_the_person() {
    let fx = fixture().await;
    create(&fx, "One", "See [[Draft]] and [[Expired]] and [[Fine]].").await;
    create(&fx, "Fine", "Plain.").await;
    leave_a_proposal(&fx, "Draft", "Plain.").await;
    let mut expired = entry("knowledge", "Expired", "Plain.");
    expired.valid_until = Some(1);
    fx.memory.create(&PERSON, &expired).await.unwrap();
    let asking = GraphFilter {
        states: vec![MemoryState::Active],
        ..GraphFilter::default()
    };

    let seen = fx.memory.graph(&agent(), &asking).await.unwrap();
    assert_eq!(seen.edges.len(), 1, "only Fine is in reach");
    assert_eq!(seen.unresolved, 2, "a proposal and an entry out of force");
    let person = fx.memory.graph(&PERSON, &asking).await.unwrap();
    assert_eq!(person.unresolved, 0, "the person sees every entry");
}

#[tokio::test]
async fn a_lookup_cut_by_its_cap_is_said_apart_from_a_cut_of_references() {
    let fx = fixture().await;
    create(&fx, "One", "See [[Two]].").await;
    create(&fx, "Two", "Plain.").await;
    let plain = fx.memory.graph(&PERSON, &actives()).await.unwrap();
    assert!(!plain.lookup_truncated);
    let racing = MemoryService::new(
        Arc::new(Racing {
            inner: fx.store.clone(),
            victim: Id::from_uuid(UuidV7Generator.next_uuid()),
            armed: AtomicBool::new(false),
            more_visible: true,
        }),
        fx.store.clone(),
        fx.store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        fx.signal.clone(),
    );
    let cut = racing.graph(&PERSON, &actives()).await.unwrap();
    assert!(cut.lookup_truncated);
    assert!(!cut.edges_truncated);
    assert_eq!(cut.edges.len(), 1);
}

#[tokio::test]
async fn reading_the_graph_writes_nothing() {
    let fx = fixture().await;
    create(&fx, "One", "See [[Two]].").await;
    create(&fx, "Two", "Plain.").await;
    let before = ChangeFeed::head(fx.store.as_ref()).await.unwrap();
    graph(&fx, &actives()).await;
    assert_eq!(ChangeFeed::head(fx.store.as_ref()).await.unwrap(), before);
}

#[tokio::test]
async fn the_graph_holds_the_newest_nodes_and_says_when_more_matched() {
    let fx = fixture().await;
    let mut previous = create(&fx, "E0", "First.").await;
    let mut ids = vec![previous];
    for n in 1..GRAPH_NODES_MAX {
        previous = create(&fx, &format!("E{n}"), &format!("After {previous}.")).await;
        ids.push(previous);
    }
    let at_cap = graph(&fx, &actives()).await;
    assert_eq!(at_cap.nodes.len(), GRAPH_NODES_MAX);
    assert!(!at_cap.truncated);
    // the references of the chain cross every chunk of bodies the service reads
    assert_eq!(at_cap.edges.len(), GRAPH_NODES_MAX - 1);
    let newest = create(&fx, "Newest", &format!("After {previous}.")).await;
    let over = graph(&fx, &actives()).await;
    assert_eq!(over.nodes.len(), GRAPH_NODES_MAX);
    assert!(over.truncated);
    assert_eq!(over.nodes[0].id, newest);
    assert!(
        over.nodes.iter().all(|node| node.id != ids[0]),
        "the oldest entry is the one left out"
    );
    // the oldest node is gone, so the link from the second oldest to it is no edge
    assert_eq!(over.edges.len(), GRAPH_NODES_MAX - 1);
}

#[tokio::test]
async fn bodies_of_the_largest_size_are_read_in_chunks() {
    let fx = fixture().await;
    let target = create(&fx, "Target", "Plain.").await;
    let filler = "x".repeat(nullradix_domain::MEMORY_BODY_MAX - 100);
    for n in 0..40 {
        create(&fx, &format!("Big {n}"), &format!("{filler}\n{target}")).await;
    }
    let graph = graph(&fx, &actives()).await;
    assert_eq!(graph.nodes.len(), 41);
    assert_eq!(graph.edges.len(), 40);
    assert!(graph.edges.iter().all(|edge| edge.to == target));
}

async fn targets_and_linkers(fx: &Fixture, linkers: usize) -> Vec<Id<MemoryEntry>> {
    let mut targets = Vec::new();
    for n in 0..GRAPH_EDGES_PER_ENTRY_MAX {
        targets.push(create(fx, &format!("Target {n}"), "Plain.").await);
    }
    let body = targets
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" ");
    for n in 0..linkers {
        create(fx, &format!("Linker {n}"), &body).await;
    }
    targets
}

#[tokio::test]
async fn an_entry_sends_at_most_the_edges_of_its_cap() {
    let fx = fixture().await;
    let targets = targets_and_linkers(&fx, 1).await;
    let at_cap = graph(&fx, &actives()).await;
    assert_eq!(at_cap.edges.len(), GRAPH_EDGES_PER_ENTRY_MAX);
    assert!(!at_cap.edges_truncated);
    let extra = create(&fx, "Extra", "Plain.").await;
    let body = targets
        .iter()
        .chain([&extra])
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" ");
    create(&fx, "Linker over", &body).await;
    let over = graph(&fx, &actives()).await;
    assert_eq!(over.edges.len(), 2 * GRAPH_EDGES_PER_ENTRY_MAX);
    assert!(over.edges_truncated);
}

#[tokio::test]
async fn a_graph_holds_at_most_the_edges_of_its_cap() {
    let fx = fixture().await;
    let linkers = GRAPH_EDGES_MAX / GRAPH_EDGES_PER_ENTRY_MAX;
    let targets = targets_and_linkers(&fx, linkers).await;
    let at_cap = graph(&fx, &actives()).await;
    assert_eq!(at_cap.edges.len(), GRAPH_EDGES_MAX);
    assert!(!at_cap.edges_truncated);
    let body = targets
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" ");
    create(&fx, "Linker over", &body).await;
    let over = graph(&fx, &actives()).await;
    assert_eq!(over.edges.len(), GRAPH_EDGES_MAX);
    assert!(over.edges_truncated);
}

fn write(root: &Path, relative: &str, text: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

async fn sync_folder(fx: &Fixture, dir: &Path) {
    let source = MemorySource::new(
        Id::from_uuid(UuidV7Generator.next_uuid()),
        MemorySourceKind::DocRepo,
        source_path(dir.to_str().unwrap()).unwrap(),
        nullradix_domain::MemoryScope::Global,
        SystemClock.now(),
    );
    MemorySourceRepository::insert(fx.store.as_ref(), &source)
        .await
        .unwrap();
    let sources = MemorySourceService::new(
        fx.store.clone(),
        fx.store.clone(),
        fx.store.clone(),
        fx.memory.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        fx.signal.clone(),
    );
    sources
        .sync(&PERSON, &source.id().to_string())
        .await
        .unwrap();
}

#[tokio::test]
async fn files_of_a_source_link_by_stem_name_and_relative_path() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(
        dir.path(),
        "guide/start.md",
        "# Start\nSee [[Setup]], [[quoting rule]] and [next](../ref/next.md#top).\n",
    );
    write(dir.path(), "guide/setup.md", "# Setup\nPlain.\n");
    write(
        dir.path(),
        "memory/heredoc.md",
        "---\nname: Quoting Rule\n---\nPlain.\n",
    );
    write(
        dir.path(),
        "ref/next.md",
        "# Next\nBack to [start](../guide/start.md).\n",
    );
    sync_folder(&fx, dir.path()).await;
    let graph = graph(&fx, &actives()).await;
    let titles = |id: Id<MemoryEntry>| {
        graph
            .nodes
            .iter()
            .find(|node| node.id == id)
            .map(|node| node.title.clone())
            .unwrap()
    };
    let mut pairs: Vec<(String, String)> = graph
        .edges
        .iter()
        .map(|edge| (titles(edge.from), titles(edge.to)))
        .collect();
    pairs.sort();
    let mut expected: Vec<(String, String)> = [
        ("Next", "Start"),
        ("Start", "Next"),
        ("Start", "Setup"),
        ("Start", "Quoting Rule"),
    ]
    .into_iter()
    .map(|(from, to)| (from.to_owned(), to.to_owned()))
    .collect();
    expected.sort();
    assert_eq!(pairs, expected);
    assert_eq!(graph.unresolved, 0);
}

/// The store, but an entry is deleted between the read of the nodes and the read of the bodies.
struct Racing {
    inner: Arc<Store>,
    victim: Id<MemoryEntry>,
    armed: AtomicBool,
    // the lookup says more entries are visible than it holds
    more_visible: bool,
}

#[async_trait]
impl MemoryRepository for Racing {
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
        let mut lookup = MemoryRepository::graph_lookup(self.inner.as_ref(), filter, limit).await?;
        lookup.more |= self.more_visible;
        Ok(lookup)
    }

    async fn bodies(
        &self,
        ids: &[Id<MemoryEntry>],
    ) -> Result<Vec<(Id<MemoryEntry>, String)>, AppError> {
        if self.armed.swap(false, Ordering::SeqCst) {
            let mut write =
                MemoryRepository::begin(self.inner.as_ref(), &nullradix_domain::Revision::person())
                    .await?;
            let version = write.entry(self.victim).await?.unwrap().record().version;
            write
                .delete(self.victim, version, SystemClock.now())
                .await?;
            write.commit().await?;
        }
        MemoryRepository::bodies(self.inner.as_ref(), ids).await
    }
}

#[tokio::test]
async fn an_entry_deleted_while_the_graph_is_read_stays_a_node_without_references() {
    let fx = fixture().await;
    let target = create(&fx, "Target", "Plain.").await;
    let victim = create(&fx, "Victim", &format!("Mentions {target}.")).await;
    let racing = Arc::new(MemoryService::new(
        Arc::new(Racing {
            inner: fx.store.clone(),
            victim,
            armed: AtomicBool::new(true),
            more_visible: false,
        }),
        fx.store.clone(),
        fx.store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        fx.signal.clone(),
    ));
    let graph = racing.graph(&PERSON, &actives()).await.unwrap();
    let nodes: Vec<_> = graph.nodes.iter().map(|node| node.id).collect();
    assert_eq!(nodes, [victim, target]);
    assert_eq!(graph.edges, []);
    assert_eq!(graph.unresolved, 0);
}

#[tokio::test]
async fn a_link_to_an_archived_file_does_not_fall_back_to_a_title_nor_count_as_broken() {
    let fx = fixture().await;
    let dir = nullradix_testkit::tempdir();
    write(
        dir.path(),
        "docs/one.md",
        "# One
See [[two]], [[nowhere]] and [[a/note]].
",
    );
    write(
        dir.path(),
        "docs/two.md",
        "# Old two
Plain.
",
    );
    write(
        dir.path(),
        "a/note.md",
        "# Far note
Plain.
",
    );
    write(
        dir.path(),
        "docs/note.md",
        "# Near note
Plain.
",
    );
    sync_folder(&fx, dir.path()).await;
    create(&fx, "Two", "An unrelated entry with the same title.").await;
    let all = graph(&fx, &GraphFilter::default()).await;
    let archive = |title: &str| {
        let node = all.nodes.iter().find(|node| node.title == title).unwrap();
        node.id
    };
    for title in ["Old two", "Far note"] {
        let id = archive(title);
        let view = fx.memory.get(&PERSON, &id.to_string()).await.unwrap();
        fx.memory
            .archive(&PERSON, &id.to_string(), view.entry.record().version)
            .await
            .unwrap();
    }
    let active = graph(
        &fx,
        &GraphFilter {
            states: vec![MemoryState::Active],
            ..GraphFilter::default()
        },
    )
    .await;
    let titles: Vec<_> = active
        .nodes
        .iter()
        .map(|node| node.title.as_str())
        .collect();
    assert!(!titles.contains(&"Old two") && titles.contains(&"Two"));
    assert_eq!(
        active.edges,
        [],
        "no edge to the title, the near note or anything"
    );
    assert_eq!(active.unresolved, 1, "only the link with no target at all");
}
