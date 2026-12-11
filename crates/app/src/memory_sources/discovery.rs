//! Sources that find themselves, each of which the person can switch off.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use nullradix_domain::{
    DISCOVERED_PER_AREA_MAX, DiscoveredSource, DiscoveryOrigin, DiscoveryState, FolderRules,
    IMPORT_DEPTH_MAX, Id, MemorySource, MemorySourceKind, Timestamp, claude_folder_name,
    import_targets, parent_folder, path_key, resolve_import, source_path,
};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::{
    FileText, MemorySourceService, SourceInput, SourceProblem, SourceState, SourceView, parse_id,
};
use crate::boards::BoardService;
use crate::memory::{MemoryActor, ScopeInput};
use crate::repositories::RunnerService;
use crate::{AppError, Change};

/// Key of the settings row that keeps what the person decided about discovered sources.
pub const DISCOVERY_KEY: &str = "memory-discovery";
/// Entity id of the row in the change feed; the feed takes only UUIDs.
pub const DISCOVERY_FEED_ID: Uuid = Uuid::from_u128(0x6e75_6c6c_7261_6469_7800_6d65_6d64_6973);

/// The next stored text from the current one.
pub type DiscoveryEdit<'a> = dyn Fn(Option<&str>) -> Result<String, AppError> + Send + Sync + 'a;

#[async_trait]
pub trait DiscoveryRepository: Send + Sync {
    /// The stored JSON; none until discovery first ran.
    async fn read(&self) -> Result<Option<String>, AppError>;
    /// Reads the row, writes what `edit` answers and records the change; none when it is equal.
    async fn edit(
        &self,
        edit: &DiscoveryEdit<'_>,
        at: Timestamp,
    ) -> Result<(String, Option<Change>), AppError>;
}

/// The `CLAUDE.md` files below a folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoundFiles {
    /// Absolute paths.
    pub files: Vec<String>,
    /// The search saw every folder: nothing stopped at a limit or could not be read.
    pub complete: bool,
}

/// What discovery looks at on disk; the real one never follows links and works off the runtime.
#[async_trait]
pub trait DiscoveryFiles: Send + Sync {
    /// The `CLAUDE.md` files below `root`.
    async fn claude_md_files(&self, root: &str) -> Result<FoundFiles, SourceProblem>;
    /// The text of one plain file; gone for a link, a folder and nothing.
    async fn read_text(&self, path: &str) -> FileText;
    /// Whether the folder holds a Markdown file the rules pick; a missing folder holds none.
    async fn has_markdown(&self, path: &str, rules: FolderRules) -> Result<bool, SourceProblem>;
    /// The folder in `parent` called `name` in any letter case.
    async fn folder_named(&self, parent: &str, name: &str)
    -> Result<Option<String>, SourceProblem>;
}

/// A project with the folders of its repositories on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRoots {
    pub key: String,
    pub roots: Vec<String>,
}

#[async_trait]
pub trait DiscoveryTargets: Send + Sync {
    async fn projects(&self) -> Result<Vec<ProjectRoots>, AppError>;
}

/// The projects whose boards point to a repository checked out on the local runner.
pub struct BoardTargets {
    pub boards: Arc<BoardService>,
    pub runners: Arc<RunnerService>,
}

#[async_trait]
impl DiscoveryTargets for BoardTargets {
    async fn projects(&self) -> Result<Vec<ProjectRoots>, AppError> {
        let local = self.runners.local().id();
        let mut folders: HashMap<_, Vec<String>> = HashMap::new();
        for summary in self.runners.repositories().await? {
            let paths = summary
                .checkouts
                .iter()
                .filter(|checkout| checkout.runner() == local)
                .map(|checkout| checkout.path().as_str().to_owned())
                .collect();
            folders.insert(summary.repository.id(), paths);
        }
        let mut projects: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for summary in self.boards.list(None).await? {
            let roots = projects.entry(summary.project_key).or_default();
            if let Some(repository) = summary.board.repository() {
                for path in folders.get(&repository).into_iter().flatten() {
                    if !roots.contains(path) {
                        roots.push(path.clone());
                    }
                }
            }
        }
        Ok(projects
            .into_iter()
            .map(|(key, roots)| ProjectRoots { key, roots })
            .collect())
    }
}

/// Where Claude Code keeps its files on this computer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiscoveryEnvironment {
    /// Claude Code's own folder, `~/.claude`; none when no home is known.
    pub config_dir: Option<String>,
    /// The home folder `~/` stands for in an import.
    pub home: Option<String>,
    /// Folders below which a repository is temporary and left out.
    pub temp_dirs: Vec<String>,
}

pub struct Discovery {
    records: Arc<dyn DiscoveryRepository>,
    files: Arc<dyn DiscoveryFiles>,
    targets: Arc<dyn DiscoveryTargets>,
    env: DiscoveryEnvironment,
    running: Arc<AtomicBool>,
}

impl Discovery {
    #[must_use]
    pub fn new(
        records: Arc<dyn DiscoveryRepository>,
        files: Arc<dyn DiscoveryFiles>,
        targets: Arc<dyn DiscoveryTargets>,
        env: DiscoveryEnvironment,
    ) -> Self {
        Self {
            records,
            files,
            targets,
            env,
            running: Arc::new(AtomicBool::new(false)),
        }
    }

    pub(super) async fn state(&self) -> Result<DiscoveryState, AppError> {
        Ok(parse_state(self.records.read().await?.as_deref()))
    }
}

/// What one discovery found.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DiscoveryReport {
    /// Sources it found, new or known.
    pub found: u64,
    /// New sources it made.
    pub added: u64,
    /// Known sources it did not find again.
    pub missing: u64,
}

#[must_use]
pub fn source_discovered(path: &str) -> AppError {
    AppError::conflict(
        "memory-source-discovered",
        format!("{path} was found on its own: switch it off instead of changing it"),
    )
}

#[must_use]
pub fn source_not_discovered(path: &str) -> AppError {
    AppError::invalid(
        "memory-source-not-discovered",
        format!("{path} was added by hand: remove it instead of switching it"),
    )
}

fn discovery_running() -> AppError {
    AppError::conflict(
        "memory-discovery-running",
        "memory sources are being searched for right now",
    )
}

/// Holds the place of the one running discovery until it is dropped.
struct Pass(Arc<AtomicBool>);

impl Pass {
    fn take(flag: &Arc<AtomicBool>) -> Option<Self> {
        (!flag.swap(true, Ordering::SeqCst)).then(|| Self(flag.clone()))
    }
}

impl Drop for Pass {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// The state as the settings row holds it; a row nobody can read counts as empty.
fn parse_state(text: Option<&str>) -> DiscoveryState {
    let Some(text) = text else {
        return DiscoveryState::default();
    };
    let Ok(Value::Object(root)) = serde_json::from_str::<Value>(text) else {
        tracing::warn!("the memory discovery row is damaged");
        return DiscoveryState::default();
    };
    let mut sources = BTreeMap::new();
    for (key, value) in root
        .get("sources")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let Some(origin) = value
            .get("origin")
            .and_then(Value::as_str)
            .and_then(DiscoveryOrigin::parse)
        else {
            continue;
        };
        sources.insert(
            key.clone(),
            DiscoveredSource {
                origin,
                from: value.get("from").and_then(Value::as_str).map(str::to_owned),
                off: value.get("off").and_then(Value::as_bool).unwrap_or(false),
                found: value.get("found").and_then(Value::as_bool).unwrap_or(true),
            },
        );
    }
    DiscoveryState::from_sources(sources)
}

fn render_state(state: &DiscoveryState) -> String {
    let mut sources = Map::new();
    for (key, source) in state.sources() {
        sources.insert(
            key.clone(),
            json!({
                "origin": source.origin.as_str(),
                "from": source.from,
                "off": source.off,
                "found": source.found,
            }),
        );
    }
    json!({ "sources": sources }).to_string()
}

/// A source discovery wants, with the area it belongs to.
struct Wanted {
    path: String,
    kind: MemorySourceKind,
    origin: DiscoveryOrigin,
    from: Option<String>,
    scope: ScopeInput,
}

/// What one search found, before anything is written.
#[derive(Default)]
struct Plan {
    wanted: Vec<Wanted>,
    seen: HashSet<String>,
    per_area: HashMap<String, usize>,
    /// Areas whose search did not see everything: nothing in them counts as lost.
    incomplete: HashSet<String>,
}

/// The area of General in a plan; a project is named by its key.
const GENERAL: &str = "";

impl Plan {
    fn knows(&self, path: &str) -> bool {
        self.seen.contains(&path_key(path))
    }

    /// Adds a source unless another area or an earlier find has it; false at the area's limit.
    fn add(&mut self, area: &str, mut wanted: Wanted) -> bool {
        let Ok(path) = source_path(&wanted.path) else {
            return false;
        };
        wanted.path = path;
        if self.knows(&wanted.path) {
            return false;
        }
        let count = self.per_area.entry(area.to_owned()).or_default();
        if *count >= DISCOVERED_PER_AREA_MAX {
            self.incomplete.insert(area.to_owned());
            return false;
        }
        *count += 1;
        self.seen.insert(path_key(&wanted.path));
        self.wanted.push(wanted);
        true
    }
}

fn join(folder: &str, name: &str) -> String {
    format!("{}/{name}", folder.trim_end_matches(['/', '\\']))
}

/// Whether `path` is `folder` or lies below it, letter cases of drive paths aside.
fn inside(path: &str, folder: &str) -> bool {
    let key = |text: &str| {
        source_path(text)
            .ok()
            .map(|path| path_key(&path).replace('\\', "/"))
    };
    let (Some(path), Some(folder)) = (key(path), key(folder)) else {
        return false;
    };
    let folder = folder.trim_end_matches('/');
    path == folder || path.starts_with(&format!("{folder}/"))
}

impl Discovery {
    fn in_temp(&self, root: &str) -> bool {
        self.env.temp_dirs.iter().any(|dir| inside(root, dir))
    }

    /// Files of the queue and the `@path` imports they name, below `area`.
    async fn follow_imports(
        &self,
        plan: &mut Plan,
        area: &str,
        scope: &ScopeInput,
        mut queue: VecDeque<(String, usize, FileText)>,
    ) {
        while let Some((path, depth, text)) = queue.pop_front() {
            let FileText::Text(text) = text else {
                continue;
            };
            if depth >= IMPORT_DEPTH_MAX {
                continue;
            }
            let folder = parent_folder(&path);
            for target in import_targets(&text) {
                let Some(resolved) = resolve_import(&folder, &target, self.env.home.as_deref())
                else {
                    continue;
                };
                if plan.knows(&resolved) {
                    continue;
                }
                let imported = self.files.read_text(&resolved).await;
                if imported == FileText::Gone {
                    continue;
                }
                let wanted = Wanted {
                    path: resolved.clone(),
                    kind: MemorySourceKind::ClaudeMd,
                    origin: DiscoveryOrigin::Import,
                    from: Some(path.clone()),
                    scope: scope.clone(),
                };
                if plan.add(area, wanted) {
                    queue.push_back((resolved, depth + 1, imported));
                }
            }
        }
    }

    async fn plan_general(&self, plan: &mut Plan) {
        let Some(config) = &self.env.config_dir else {
            plan.incomplete.insert(GENERAL.to_owned());
            return;
        };
        let Ok(path) = source_path(&join(config, "CLAUDE.md")) else {
            plan.incomplete.insert(GENERAL.to_owned());
            return;
        };
        let text = self.files.read_text(&path).await;
        if text == FileText::Gone {
            return;
        }
        let scope = ScopeInput {
            scope: String::from("global"),
            project: None,
            board: None,
        };
        let wanted = Wanted {
            path: path.clone(),
            kind: MemorySourceKind::ClaudeMd,
            origin: DiscoveryOrigin::UserClaudeMd,
            from: None,
            scope: scope.clone(),
        };
        if plan.add(GENERAL, wanted) {
            let queue = VecDeque::from([(path, 0, text)]);
            self.follow_imports(plan, GENERAL, &scope, queue).await;
        }
    }

    async fn plan_project(&self, project: &ProjectRoots, plan: &mut Plan) {
        let area = project.key.as_str();
        let scope = ScopeInput {
            scope: String::from("project"),
            project: Some(project.key.clone()),
            board: None,
        };
        let mut done: HashSet<String> = HashSet::new();
        for given in &project.roots {
            let Ok(root) = source_path(given) else {
                plan.incomplete.insert(area.to_owned());
                continue;
            };
            if !done.insert(path_key(&root)) || self.in_temp(&root) {
                continue;
            }
            self.plan_claude_md(plan, area, &scope, &root).await;
            let remember = join(&root, ".remember");
            self.plan_folder(
                plan,
                area,
                &scope,
                &remember,
                MemorySourceKind::DocRepo,
                DiscoveryOrigin::Remember,
            )
            .await;
            self.plan_claude_memory(plan, area, &scope, given).await;
        }
    }

    async fn plan_claude_md(&self, plan: &mut Plan, area: &str, scope: &ScopeInput, root: &str) {
        let Ok(found) = self.files.claude_md_files(root).await else {
            plan.incomplete.insert(area.to_owned());
            return;
        };
        if !found.complete {
            plan.incomplete.insert(area.to_owned());
        }
        let mut queue = VecDeque::new();
        for path in found.files {
            let wanted = Wanted {
                path: path.clone(),
                kind: MemorySourceKind::ClaudeMd,
                origin: DiscoveryOrigin::RepositoryClaudeMd,
                from: None,
                scope: scope.clone(),
            };
            if plan.add(area, wanted) {
                let text = self.files.read_text(&path).await;
                queue.push_back((path, 0, text));
            }
        }
        self.follow_imports(plan, area, scope, queue).await;
    }

    /// Adds the folder when it holds Markdown its kind reads; an empty one counts for nothing.
    async fn plan_folder(
        &self,
        plan: &mut Plan,
        area: &str,
        scope: &ScopeInput,
        folder: &str,
        kind: MemorySourceKind,
        origin: DiscoveryOrigin,
    ) {
        let Some(rules) = kind.folder_rules() else {
            return;
        };
        match self.files.has_markdown(folder, rules).await {
            Ok(true) => {
                let Ok(path) = source_path(folder) else {
                    return;
                };
                let wanted = Wanted {
                    path,
                    kind,
                    origin,
                    from: None,
                    scope: scope.clone(),
                };
                plan.add(area, wanted);
            }
            Ok(false) => {}
            Err(_) => {
                plan.incomplete.insert(area.to_owned());
            }
        }
    }

    async fn plan_claude_memory(
        &self,
        plan: &mut Plan,
        area: &str,
        scope: &ScopeInput,
        root: &str,
    ) {
        let Some(config) = &self.env.config_dir else {
            return;
        };
        let projects = join(config, "projects");
        match self
            .files
            .folder_named(&projects, &claude_folder_name(root))
            .await
        {
            Ok(Some(name)) => {
                let memory = join(&join(&projects, &name), "memory");
                self.plan_folder(
                    plan,
                    area,
                    scope,
                    &memory,
                    MemorySourceKind::ClaudeMemory,
                    DiscoveryOrigin::ClaudeMemory,
                )
                .await;
            }
            Ok(None) => {}
            Err(_) => {
                plan.incomplete.insert(area.to_owned());
            }
        }
    }

    async fn plan(&self) -> Result<Plan, AppError> {
        let projects = self.targets.projects().await?;
        let mut plan = Plan::default();
        self.plan_general(&mut plan).await;
        for project in &projects {
            self.plan_project(project, &mut plan).await;
        }
        Ok(plan)
    }
}

impl MemorySourceService {
    /// A person asks for a search now; one already running is a conflict.
    pub async fn discover_now(&self, actor: &MemoryActor) -> Result<DiscoveryReport, AppError> {
        actor.require_person("searching for memory sources")?;
        self.discover().await
    }

    /// Finds sources and keeps their record up to date; the person's switches stay.
    pub async fn discover(&self) -> Result<DiscoveryReport, AppError> {
        let Some(discovery) = &self.discovery else {
            return Ok(DiscoveryReport::default());
        };
        let _pass = Pass::take(&discovery.running).ok_or_else(discovery_running)?;
        let plan = discovery.plan().await?;
        let rows = self.sources.list().await?;
        let by_key: HashMap<String, &SourceView> = rows
            .iter()
            .map(|view| (path_key(&view.source.record().path), view))
            .collect();
        let before = discovery.state().await?;
        // a source somebody added by hand stays theirs
        let ours: Vec<&Wanted> = plan
            .wanted
            .iter()
            .filter(|wanted| {
                !by_key.contains_key(&path_key(&wanted.path)) || before.get(&wanted.path).is_some()
            })
            .collect();
        let mut lost: Vec<String> = Vec::new();
        let mut forgotten: Vec<String> = Vec::new();
        for (key, known) in before.sources() {
            if plan.seen.contains(key) {
                continue;
            }
            match by_key.get(key) {
                Some(view) => {
                    let area = view.project_key.as_deref().unwrap_or(GENERAL);
                    if known.found && !plan.incomplete.contains(area) {
                        lost.push(view.source.record().path.clone());
                    }
                }
                // the project and its sources are gone; the switch of a source stays
                None if !known.off => forgotten.push(key.clone()),
                None => {}
            }
        }
        let found: Vec<(String, DiscoveryOrigin, Option<String>)> = ours
            .iter()
            .map(|wanted| (wanted.path.clone(), wanted.origin, wanted.from.clone()))
            .collect();
        let (lost_paths, forgotten_keys) = (lost.clone(), forgotten.clone());
        let edit = move |text: Option<&str>| -> Result<String, AppError> {
            let mut state = parse_state(text);
            for (path, origin, from) in &found {
                state.found(path, *origin, from.as_deref());
            }
            for path in &lost_paths {
                state.missing(path);
            }
            for key in &forgotten_keys {
                state.forget(key);
            }
            Ok(render_state(&state))
        };
        let (_, change) = discovery.records.edit(&edit, self.clock.now()).await?;
        if let Some(change) = change {
            self.signal.notify(&change);
        }
        let mut report = DiscoveryReport {
            found: ours.len() as u64,
            added: 0,
            missing: lost.len() as u64,
        };
        let mut sync: Vec<Id<MemorySource>> = Vec::new();
        for wanted in ours {
            let key = path_key(&wanted.path);
            if let Some(view) = by_key.get(&key) {
                // a source that came back is synced at once, so its entries return with it
                if before.get(&wanted.path).is_some_and(|known| !known.found) {
                    sync.push(view.source.id());
                }
            } else {
                let input = SourceInput {
                    kind: wanted.kind.as_str().to_owned(),
                    path: wanted.path.clone(),
                    scope: wanted.scope.clone(),
                };
                match self.insert_source(&input).await {
                    Ok(view) => {
                        report.added += 1;
                        sync.push(view.source.id());
                    }
                    Err(error) => {
                        tracing::warn!(%error, path = %wanted.path, "cannot add a discovered source");
                    }
                }
            }
        }
        for path in &lost {
            if let Some(view) = by_key.get(&path_key(path)) {
                sync.push(view.source.id());
            }
        }
        self.sync_each(sync).await;
        Ok(report)
    }

    /// Syncs the sources one after the other; one that fails or is busy is left for the next time.
    async fn sync_each(&self, ids: Vec<Id<MemorySource>>) {
        for id in ids {
            match self.sync_source(id).await {
                Ok(_) => {}
                Err(error) if error.code() == "memory-sync-running" => {}
                Err(error) => {
                    tracing::warn!(%error, source = %id, "cannot sync a discovered source");
                }
            }
        }
    }

    /// The person switches a discovered source on or off; its entries follow at once.
    pub async fn set_enabled(
        &self,
        actor: &MemoryActor,
        id: &str,
        enabled: bool,
    ) -> Result<SourceState, AppError> {
        actor.require_person("switching a memory source")?;
        let id = parse_id(id)?;
        let path = self.stored(id).await?.source.record().path.clone();
        let Some(discovery) = &self.discovery else {
            return Err(source_not_discovered(&path));
        };
        let own = path.clone();
        let edit = move |text: Option<&str>| -> Result<String, AppError> {
            let mut state = parse_state(text);
            if !state.switch(&own, enabled) {
                return Err(source_not_discovered(&own));
            }
            Ok(render_state(&state))
        };
        let (_, change) = discovery.records.edit(&edit, self.clock.now()).await?;
        if let Some(change) = change {
            self.signal.notify(&change);
        }
        // a sync running now notices the switch and goes one more round
        match self.sync_source(id).await {
            Ok(_) => {}
            Err(error) if error.code() == "memory-sync-running" => {}
            Err(error) => tracing::warn!(%error, source = %id, "cannot sync a switched source"),
        }
        let view = self.stored(id).await?;
        self.describe(view).await
    }
}
