//! Sources that find themselves, each of which the person can switch off.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use nullradix_domain::{
    DISCOVERED_PER_AREA_MAX, DiscoveredSource, DiscoveryFinding, DiscoveryOrigin, DiscoveryState,
    FolderRules, IMPORT_DEPTH_MAX, Id, MemoryScope, MemorySource, MemorySourceKind, Project,
    Revision, Timestamp, claude_folder_name, import_targets, judge_areas, parent_folder, path_key,
    resolve_import, source_path,
};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::{
    FileText, MemorySourceService, Running, SourceInput, SourceProblem, SourceState, SourceView,
    parse_id, running,
};

/// Folders whose git remote one search asks for; more are matched by their names only.
const REMOTE_PROBES_MAX: usize = 300;

/// How long a remote asked for stays known; a folder's origin rarely changes.
const REMOTE_TTL: Duration = Duration::from_hours(1);

/// How long a switch waits for a sync of its source that runs, before it tries once more.
const SWITCH_SYNC_WAIT: Duration = Duration::from_millis(500);
use crate::boards::BoardService;
use crate::memory::{MemoryActor, ScopeInput};
use crate::repositories::RunnerService;
use crate::{AppError, Change, ErrorKind};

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
    /// Deletes the row with every switch in it; none when there was no row.
    async fn reset(&self, at: Timestamp) -> Result<Option<Change>, AppError>;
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
    /// Whether `path` is a link, which discovery never follows.
    async fn is_link(&self, path: &str) -> bool;
    /// The folders in Claude Code's `projects` folder, each with the folder its sessions ran in.
    async fn claude_folders(&self, _projects: &str) -> Result<Vec<ClaudeFolder>, SourceProblem> {
        Ok(Vec::new())
    }
}

/// A folder of Claude Code's `projects` folder, one for each working folder it ran in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeFolder {
    /// The folder's own name, the working folder with its separators replaced.
    pub name: String,
    /// The working folder the newest session names; none when no session says.
    pub cwd: Option<String>,
}

/// A project with the folders of its repositories on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRoots {
    pub key: String,
    pub roots: Vec<String>,
    /// The normalized git remote of the project's repository; none when it has none.
    pub remote: Option<String>,
}

#[async_trait]
pub trait DiscoveryTargets: Send + Sync {
    async fn projects(&self) -> Result<Vec<ProjectRoots>, AppError>;
    /// The normalized git remote of the folder on this computer; none when it has none or is gone.
    async fn remote_of(&self, _path: &str) -> Option<String> {
        None
    }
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
        let mut projects: BTreeMap<String, (Id<Project>, Vec<String>)> = BTreeMap::new();
        for summary in self.boards.list(None).await? {
            let project = summary.board.project();
            let (_, roots) = projects
                .entry(summary.project_key)
                .or_insert_with(|| (project, Vec::new()));
            if let Some(repository) = summary.board.repository() {
                for path in folders.get(&repository).into_iter().flatten() {
                    if !roots.contains(path) {
                        roots.push(path.clone());
                    }
                }
            }
        }
        let mut found = Vec::with_capacity(projects.len());
        for (key, (id, roots)) in projects {
            let remote = self.identity(id, &roots).await;
            found.push(ProjectRoots { key, roots, remote });
        }
        Ok(found)
    }

    async fn remote_of(&self, path: &str) -> Option<String> {
        self.runners
            .remote_of(self.runners.local().id(), path)
            .await
    }
}

impl BoardTargets {
    /// The first checkout's remote, kept on the project; later repositories of it add none.
    async fn identity(&self, project: Id<Project>, roots: &[String]) -> Option<String> {
        let local = self.runners.local().id();
        let mut live = None;
        for root in roots {
            live = self.runners.remote_of(local, root).await;
            if live.is_some() {
                break;
            }
        }
        match live {
            Some(remote) => {
                self.boards.keep_remote(project, &remote).await;
                Some(remote)
            }
            None => self.boards.project_remote(project).await.ok().flatten(),
        }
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
    /// Remotes asked for before, by lower-case working folder, so passes do not ask again.
    probed: Mutex<HashMap<String, (Instant, Option<String>)>>,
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
            probed: Mutex::new(HashMap::new()),
        }
    }

    /// The state; a damaged row is an error, so nothing that writes goes on.
    pub(super) async fn state(&self) -> Result<DiscoveryState, AppError> {
        parse_state(self.records.read().await?.as_deref())
    }

    /// The state for reading and whether the row is damaged; a damaged row counts as none.
    pub(super) async fn view(&self) -> Result<(DiscoveryState, bool), AppError> {
        let text = self.records.read().await?;
        if let Some(state) = read_state(text.as_deref()) {
            return Ok((state, false));
        }
        log_damaged();
        Ok((DiscoveryState::default(), true))
    }

    /// The state for reading: a damaged row counts as none, and says so in the log.
    pub(super) async fn state_or_plain(&self) -> Result<DiscoveryState, AppError> {
        Ok(self.view().await?.0)
    }
}

/// What one discovery found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiscoveryReport {
    /// Sources it found, new or known.
    pub found: u64,
    /// New sources it made.
    pub added: u64,
    /// Known sources it did not find again.
    pub missing: u64,
    /// Places it left out on purpose, such as a link.
    pub skipped: Vec<SkippedSource>,
}

/// A place discovery did not look at, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedSource {
    pub path: String,
    /// `link` (never followed), `temp` (below a temp folder) or `empty` (no Markdown file).
    pub reason: &'static str,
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

const DAMAGED_CODE: &str = "memory-discovery-damaged";

fn log_damaged() {
    tracing::error!("the saved choices about discovered memory sources cannot be read");
}

fn discovery_damaged() -> AppError {
    log_damaged();
    AppError::new(
        ErrorKind::Internal,
        DAMAGED_CODE,
        "the saved choices about discovered memory sources cannot be read; nothing was changed",
    )
}

/// The state as the settings row holds it; a row nobody can read is refused, never replaced.
fn parse_state(text: Option<&str>) -> Result<DiscoveryState, AppError> {
    read_state(text).ok_or_else(discovery_damaged)
}

/// The keys of the sources a row names, even when the rest of the row is damaged.
fn known_keys(text: Option<&str>) -> Option<HashSet<String>> {
    let Some(text) = text else {
        return Some(HashSet::new());
    };
    match serde_json::from_str::<Value>(text).ok()?.get("sources")? {
        Value::Object(listed) => Some(listed.keys().cloned().collect()),
        _ => None,
    }
}

/// The texts of a JSON array; none for anything else.
fn text_set(value: Option<&Value>) -> BTreeSet<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

/// The state of the row; none when the row is damaged.
fn read_state(text: Option<&str>) -> Option<DiscoveryState> {
    let Some(text) = text else {
        return Some(DiscoveryState::default());
    };
    let Ok(Value::Object(root)) = serde_json::from_str::<Value>(text) else {
        return None;
    };
    let mut sources = BTreeMap::new();
    let listed = match root.get("sources") {
        None => None,
        Some(Value::Object(listed)) => Some(listed),
        Some(_) => return None,
    };
    for (key, value) in listed.into_iter().flatten() {
        let origin = value
            .get("origin")
            .and_then(Value::as_str)
            .and_then(DiscoveryOrigin::parse)?;
        sources.insert(
            key.clone(),
            DiscoveredSource {
                origin,
                from: value.get("from").and_then(Value::as_str).map(str::to_owned),
                off: value.get("off").and_then(Value::as_bool).unwrap_or(false),
                found: value.get("found").and_then(Value::as_bool).unwrap_or(true),
                areas: text_set(value.get("areas")),
                pending: text_set(value.get("pending")),
                approved: text_set(value.get("approved")),
            },
        );
    }
    Some(DiscoveryState::from_sources(sources))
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
                "areas": source.areas,
                "pending": source.pending,
                "approved": source.approved,
            }),
        );
    }
    json!({ "sources": sources }).to_string()
}

/// A source discovery wants, with the areas that want it.
struct Wanted {
    path: String,
    kind: MemorySourceKind,
    origin: DiscoveryOrigin,
    from: Option<String>,
    /// [`GENERAL`] and the keys of the projects whose files lead to it.
    areas: BTreeSet<String>,
    /// The areas that found it themselves: their own file or folder, not by an import.
    direct: BTreeSet<String>,
    /// Keys of the files this one imports.
    children: Vec<String>,
}

impl Wanted {
    fn new(
        path: String,
        kind: MemorySourceKind,
        origin: DiscoveryOrigin,
        from: Option<String>,
    ) -> Self {
        Self {
            path,
            kind,
            origin,
            from,
            areas: BTreeSet::new(),
            direct: BTreeSet::new(),
            children: Vec::new(),
        }
    }
}

/// One project that alone wants a source scopes it to the project, else it is General's.
fn scope_input(areas: &BTreeSet<String>) -> ScopeInput {
    match (areas.len(), areas.first()) {
        (1, Some(area)) if area != GENERAL => ScopeInput {
            scope: String::from("project"),
            project: Some(area.clone()),
            board: None,
        },
        _ => ScopeInput {
            scope: String::from("global"),
            project: None,
            board: None,
        },
    }
}

/// What a search says about a source it found.
struct Found {
    path: String,
    origin: DiscoveryOrigin,
    from: Option<String>,
    inside: BTreeSet<String>,
    outside: BTreeSet<String>,
    /// The areas a new source is scoped by: the ones that want it from inside, else all.
    birth: BTreeSet<String>,
}

/// A known source whose scope follows what the search found.
struct ScopeMove {
    id: Id<MemorySource>,
    scope: MemoryScope,
    path: String,
}

/// What one search found, before anything is written.
#[derive(Default)]
struct Plan {
    wanted: Vec<Wanted>,
    /// Where a path (by its key) stands in `wanted`.
    index: HashMap<String, usize>,
    per_area: HashMap<String, usize>,
    /// Areas whose search did not see everything: nothing in them counts as lost.
    incomplete: HashSet<String>,
    /// Files that exist but could not be read, so their imports are not known.
    unreadable: HashSet<String>,
    /// The folders of each project's repositories.
    roots: HashMap<String, Vec<String>>,
    skipped: Vec<SkippedSource>,
    /// Names of the Claude Code folders a project's own folder already led to, in lower case.
    claimed: HashSet<String>,
}

/// The area of General in a plan; a project is named by its key.
const GENERAL: &str = "";

impl Plan {
    fn knows(&self, path: &str) -> bool {
        self.index.contains_key(&path_key(path))
    }

    /// Adds a source for `area`; false when it was known (the area joins it) or at its limit.
    fn add(&mut self, area: &str, mut wanted: Wanted) -> bool {
        let Ok(path) = source_path(&wanted.path) else {
            return false;
        };
        wanted.path = path;
        if self.knows(&wanted.path) {
            self.claim(area, &wanted.path);
            if wanted.origin != DiscoveryOrigin::Import {
                self.found_directly(area, &wanted.path, wanted.origin);
            }
            return false;
        }
        let count = self.per_area.entry(area.to_owned()).or_default();
        if *count >= DISCOVERED_PER_AREA_MAX {
            self.incomplete.insert(area.to_owned());
            return false;
        }
        *count += 1;
        wanted.areas.insert(area.to_owned());
        if wanted.origin != DiscoveryOrigin::Import {
            wanted.direct.insert(area.to_owned());
        }
        self.index.insert(path_key(&wanted.path), self.wanted.len());
        self.wanted.push(wanted);
        true
    }

    /// A known source is found by `area` itself as well: it is inside for it.
    fn found_directly(&mut self, area: &str, path: &str, origin: DiscoveryOrigin) {
        if let Some(&at) = self.index.get(&path_key(path)) {
            let known = &mut self.wanted[at];
            known.direct.insert(area.to_owned());
            if known.origin == DiscoveryOrigin::Import {
                known.origin = origin;
                known.from = None;
            }
        }
    }

    /// `area` also wants a known source and everything that source imports.
    fn claim(&mut self, area: &str, path: &str) {
        let mut stack = vec![path_key(path)];
        while let Some(key) = stack.pop() {
            let Some(&at) = self.index.get(&key) else {
                continue;
            };
            if !self.wanted[at].areas.insert(area.to_owned()) {
                continue;
            }
            if self.unreadable.contains(&key) {
                self.incomplete.insert(area.to_owned());
            }
            stack.extend(self.wanted[at].children.iter().cloned());
        }
    }

    /// `parent` imports `child`.
    fn link(&mut self, parent: &str, child: &str) {
        let Some(&at) = self.index.get(&path_key(parent)) else {
            return;
        };
        let key = path_key(child);
        if !self.wanted[at].children.contains(&key) {
            self.wanted[at].children.push(key);
        }
    }

    /// A file that is there but cannot be read: the areas that want it do not know its imports.
    fn unreadable(&mut self, path: &str) {
        let key = path_key(path);
        if let Some(&at) = self.index.get(&key) {
            self.incomplete
                .extend(self.wanted[at].areas.iter().cloned());
        }
        self.unreadable.insert(key);
    }

    /// Lost means no area that counted it or waited for it last time was left incomplete.
    fn sees_all_of(&self, known: &DiscoveredSource, own_area: &str) -> bool {
        let areas = if known.areas.is_empty() {
            &known.pending
        } else {
            &known.areas
        };
        if areas.is_empty() {
            // a state from before areas were kept: only General's own file is General's alone
            return !self.incomplete.contains(own_area)
                && (own_area != GENERAL
                    || known.origin == DiscoveryOrigin::UserClaudeMd
                    || self.incomplete.is_empty());
        }
        !areas.iter().any(|area| self.incomplete.contains(area))
    }

    /// Which areas want a source from inside their folders and which from outside.
    fn split(&self, wanted: &Wanted) -> (BTreeSet<String>, BTreeSet<String>) {
        let mut inner = BTreeSet::new();
        let mut outer = BTreeSet::new();
        for area in &wanted.areas {
            let within = area == GENERAL
                || wanted.direct.contains(area)
                || self
                    .roots
                    .get(area)
                    .into_iter()
                    .flatten()
                    .any(|root| inside(&wanted.path, root));
            if within {
                inner.insert(area.clone());
            } else {
                outer.insert(area.clone());
            }
        }
        (inner, outer)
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

    /// Whether the name of a Claude Code folder says its working folder is below a temp folder.
    fn named_in_temp(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        self.env.temp_dirs.iter().any(|dir| {
            let prefix = claude_folder_name(dir.trim_end_matches(['/', '\\'])).to_lowercase();
            name == prefix || name.starts_with(&format!("{prefix}-"))
        })
    }

    /// Notes a place that was left out for `reason`.
    fn leave_out(plan: &mut Plan, path: &str, reason: &'static str) {
        plan.skipped.push(SkippedSource {
            path: path.to_owned(),
            reason,
        });
    }

    /// Whether `folder` is a real folder; a link is none.
    async fn is_folder(&self, folder: &str) -> bool {
        let leaf = folder
            .trim_end_matches(['/', '\\'])
            .rsplit(['/', '\\'])
            .next();
        let Some(leaf) = leaf.filter(|leaf| !leaf.is_empty()) else {
            return false;
        };
        let found = self.files.folder_named(&parent_folder(folder), leaf).await;
        matches!(found, Ok(Some(_)))
    }

    /// Notes a path that was left out because it is a link.
    async fn note_link(&self, plan: &mut Plan, path: &str) {
        if self.files.is_link(path).await {
            plan.skipped.push(SkippedSource {
                path: path.to_owned(),
                reason: "link",
            });
        }
    }

    /// Files of the queue and the `@path` imports they name, for `area`.
    async fn follow_imports(
        &self,
        plan: &mut Plan,
        area: &str,
        mut queue: VecDeque<(String, usize, FileText)>,
    ) {
        while let Some((path, depth, text)) = queue.pop_front() {
            let text = match text {
                FileText::Text(text) => text,
                // it is there, but what it imports is not known: nothing below it counts as lost
                FileText::Skipped => {
                    plan.unreadable(&path);
                    continue;
                }
                FileText::Gone => continue,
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
                    plan.claim(area, &resolved);
                    plan.link(&path, &resolved);
                    continue;
                }
                let imported = self.files.read_text(&resolved).await;
                if imported == FileText::Gone {
                    self.note_link(plan, &resolved).await;
                    continue;
                }
                let wanted = Wanted::new(
                    resolved.clone(),
                    MemorySourceKind::ClaudeMd,
                    DiscoveryOrigin::Import,
                    Some(path.clone()),
                );
                if plan.add(area, wanted) {
                    plan.link(&path, &resolved);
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
        let skills = join(config, "skills");
        self.plan_folder(
            plan,
            GENERAL,
            &skills,
            MemorySourceKind::Skills,
            DiscoveryOrigin::Skills,
        )
        .await;
        let Ok(path) = source_path(&join(config, "CLAUDE.md")) else {
            plan.incomplete.insert(GENERAL.to_owned());
            return;
        };
        let text = self.files.read_text(&path).await;
        if text == FileText::Gone {
            self.note_link(plan, &path).await;
            return;
        }
        let wanted = Wanted::new(
            path.clone(),
            MemorySourceKind::ClaudeMd,
            DiscoveryOrigin::UserClaudeMd,
            None,
        );
        if plan.add(GENERAL, wanted) {
            let queue = VecDeque::from([(path, 0, text)]);
            self.follow_imports(plan, GENERAL, queue).await;
        }
    }

    async fn plan_project(&self, project: &ProjectRoots, plan: &mut Plan) {
        let area = project.key.as_str();
        let mut done: HashSet<String> = HashSet::new();
        let mut roots = Vec::new();
        for given in &project.roots {
            let Ok(root) = source_path(given) else {
                plan.incomplete.insert(area.to_owned());
                continue;
            };
            if !done.insert(path_key(&root)) {
                continue;
            }
            if self.in_temp(&root) {
                Self::leave_out(plan, &root, "temp");
                continue;
            }
            roots.push(root.clone());
            self.plan_claude_md(plan, area, &root).await;
            let remember = join(&root, ".remember");
            self.plan_folder(
                plan,
                area,
                &remember,
                MemorySourceKind::DocRepo,
                DiscoveryOrigin::Remember,
            )
            .await;
            let skills = join(&root, ".claude/skills");
            self.plan_folder(
                plan,
                area,
                &skills,
                MemorySourceKind::Skills,
                DiscoveryOrigin::Skills,
            )
            .await;
            self.plan_claude_memory(plan, area, given).await;
        }
        plan.roots.insert(area.to_owned(), roots);
    }

    async fn plan_claude_md(&self, plan: &mut Plan, area: &str, root: &str) {
        let found = match self.files.claude_md_files(root).await {
            Ok(found) => found,
            Err(problem) => {
                if matches!(problem, SourceProblem::Link) {
                    plan.skipped.push(SkippedSource {
                        path: root.to_owned(),
                        reason: "link",
                    });
                }
                plan.incomplete.insert(area.to_owned());
                return;
            }
        };
        if !found.complete {
            plan.incomplete.insert(area.to_owned());
        }
        let mut queue = VecDeque::new();
        for path in found.files {
            let wanted = Wanted::new(
                path.clone(),
                MemorySourceKind::ClaudeMd,
                DiscoveryOrigin::RepositoryClaudeMd,
                None,
            );
            if plan.add(area, wanted) {
                let text = self.files.read_text(&path).await;
                queue.push_back((path, 0, text));
            }
        }
        self.follow_imports(plan, area, queue).await;
    }

    /// Adds the folder when it holds Markdown its kind reads; an empty one counts for nothing.
    async fn plan_folder(
        &self,
        plan: &mut Plan,
        area: &str,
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
                plan.add(area, Wanted::new(path, kind, origin, None));
            }
            Ok(false) if self.files.is_link(folder).await => {
                Self::leave_out(plan, folder, "link");
            }
            Ok(false) => {
                if self.is_folder(folder).await {
                    Self::leave_out(plan, folder, "empty");
                }
            }
            Err(_) => {
                plan.incomplete.insert(area.to_owned());
            }
        }
    }

    async fn plan_claude_memory(&self, plan: &mut Plan, area: &str, root: &str) {
        let Some(config) = &self.env.config_dir else {
            return;
        };
        let projects = join(config, "projects");
        let name = claude_folder_name(root);
        match self.files.folder_named(&projects, &name).await {
            Ok(Some(name)) => {
                plan.claimed.insert(path_key(&name));
                let memory = join(&join(&projects, &name), "memory");
                self.plan_folder(
                    plan,
                    area,
                    &memory,
                    MemorySourceKind::ClaudeMemory,
                    DiscoveryOrigin::ClaudeMemory,
                )
                .await;
            }
            // a folder that is a link is no folder to the search; say so
            Ok(None) => self.note_link(plan, &join(&projects, &name)).await,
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
        self.plan_found_folders(&projects, &mut plan).await;
        let mut seen = HashSet::new();
        plan.skipped
            .retain(|skipped| seen.insert((path_key(&skipped.path), skipped.reason)));
        Ok(plan)
    }

    /// Claude Code folders no project folder led to, matched to a project by what they ran in.
    async fn plan_found_folders(&self, projects: &[ProjectRoots], plan: &mut Plan) {
        let Some(config) = &self.env.config_dir else {
            return;
        };
        let parent = join(config, "projects");
        let Ok(folders) = self.files.claude_folders(&parent).await else {
            plan.incomplete
                .extend(projects.iter().map(|project| project.key.clone()));
            return;
        };
        let mut probes = 0;
        for folder in folders {
            if plan.claimed.contains(&path_key(&folder.name)) {
                continue;
            }
            let memory = join(&join(&parent, &folder.name), "memory");
            let cwd = folder.cwd.as_deref();
            // the name cannot tell `tmp/x` from `tmp-x`, so a session that names its folder decides
            let temporary =
                cwd.map_or_else(|| self.named_in_temp(&folder.name), |cwd| self.in_temp(cwd));
            if temporary {
                if self.is_folder(&memory).await {
                    Self::leave_out(plan, &memory, "temp");
                }
                continue;
            }
            let mut remote = None;
            // ask git only for a folder with notes and a working folder that still exists
            let has_notes = match MemorySourceKind::ClaudeMemory.folder_rules() {
                Some(rules) => matches!(self.files.has_markdown(&memory, rules).await, Ok(true)),
                None => false,
            };
            if !has_notes && self.is_folder(&memory).await {
                // no owner is asked for: git is not run for a folder that holds nothing to read
                Self::leave_out(plan, &memory, "empty");
                continue;
            }
            if let Some(cwd) = cwd
                && has_notes
                && self.is_folder(cwd).await
            {
                remote = self.remote_cached(cwd, &mut probes, projects, plan).await;
            }
            for owner in owners_of(projects, &folder.name, remote.as_deref(), cwd) {
                self.plan_folder(
                    plan,
                    owner,
                    &memory,
                    MemorySourceKind::ClaudeMemory,
                    DiscoveryOrigin::ClaudeMemory,
                )
                .await;
            }
        }
    }

    /// The remote git reports for `cwd`, from an earlier pass when it is recent enough.
    async fn remote_cached(
        &self,
        cwd: &str,
        probes: &mut usize,
        projects: &[ProjectRoots],
        plan: &mut Plan,
    ) -> Option<String> {
        let key = path_key(cwd);
        let known = {
            let seen = self.probed.lock().unwrap_or_else(PoisonError::into_inner);
            seen.get(&key)
                .filter(|(at, _)| at.elapsed() < REMOTE_TTL)
                .map(|(_, remote)| remote.clone())
        };
        if let Some(remote) = known {
            return remote;
        }
        if *probes >= REMOTE_PROBES_MAX {
            plan.incomplete
                .extend(projects.iter().map(|project| project.key.clone()));
            return None;
        }
        *probes += 1;
        let asked = self.targets.remote_of(cwd).await;
        let mut seen = self.probed.lock().unwrap_or_else(PoisonError::into_inner);
        seen.retain(|_, (at, _)| at.elapsed() < REMOTE_TTL);
        seen.insert(key, (Instant::now(), asked.clone()));
        asked
    }
}

/// Whether two spellings of a folder name or path are one: letter case counts only on Windows.
fn same_place(left: &str, right: &str) -> bool {
    let drive = |text: &str| text.as_bytes().get(1) == Some(&b':');
    if drive(left) || drive(right) {
        left.eq_ignore_ascii_case(right)
    } else {
        left == right
    }
}

/// The projects with the folder's remote, else those it ran in; never one with another remote.
fn owners_of<'a>(
    projects: &'a [ProjectRoots],
    name: &str,
    remote: Option<&str>,
    cwd: Option<&str>,
) -> Vec<&'a str> {
    let by_remote: Vec<&str> = projects
        .iter()
        .filter(|project| remote.is_some() && project.remote.as_deref() == remote)
        .map(|project| project.key.as_str())
        .collect();
    if !by_remote.is_empty() {
        return by_remote;
    }
    projects
        .iter()
        .filter(|project| {
            // a folder of the very root, or named for it, is the person's own link
            let same = project.roots.iter().any(|root| {
                // the name is made from the root, so letter case follows the root's own rule
                let made = claude_folder_name(root);
                (if root.as_bytes().get(1) == Some(&b':') {
                    made.eq_ignore_ascii_case(name)
                } else {
                    made == name
                }) || cwd.is_some_and(|cwd| same_place(cwd, root))
            });
            // one below a root is another repository when its remote says so
            let below = cwd.is_some_and(|cwd| project.roots.iter().any(|root| inside(cwd, root)))
                && !matches!((remote, project.remote.as_deref()), (Some(a), Some(b)) if a != b);
            same || below
        })
        .map(|project| project.key.as_str())
        .collect()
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
            if plan.index.contains_key(key) {
                continue;
            }
            match by_key.get(key) {
                Some(view) => {
                    let own = view.project_key.as_deref().unwrap_or(GENERAL);
                    if known.found && plan.sees_all_of(known, own) {
                        lost.push(view.source.record().path.clone());
                    }
                }
                // the project and its sources are gone; the switch of a source stays
                None if !known.off => forgotten.push(key.clone()),
                None => {}
            }
        }
        let (finds, moves) = self.compare(&plan, &ours, &by_key, &before).await;
        // the sources whose counting this write changes, read from the row it writes over
        let turned: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let edit = |text: Option<&str>| -> Result<String, AppError> {
            let mut state = parse_state(text)?;
            let was = state.clone();
            for find in &finds {
                state.found(DiscoveryFinding {
                    path: &find.path,
                    origin: find.origin,
                    from: find.from.as_deref(),
                    inside: find.inside.clone(),
                    outside: find.outside.clone(),
                });
            }
            for path in &lost {
                state.missing(path);
            }
            // a switch the person flipped since the state was read keeps its source
            for key in &forgotten {
                if state.get(key).is_some_and(|known| !known.off) {
                    state.forget(key);
                }
            }
            let changed = state
                .sources()
                .iter()
                .filter(|(key, now)| {
                    now.active()
                        != was
                            .sources()
                            .get(*key)
                            .is_some_and(DiscoveredSource::active)
                })
                .map(|(key, _)| key.clone())
                .collect();
            *turned.lock().unwrap_or_else(PoisonError::into_inner) = changed;
            Ok(render_state(&state))
        };
        let (_, change) = discovery.records.edit(&edit, self.clock.now()).await?;
        if let Some(change) = change {
            self.signal.notify(&change);
        }
        let turned = turned.into_inner().unwrap_or_else(PoisonError::into_inner);
        let mut report = DiscoveryReport {
            found: ours.len() as u64,
            added: 0,
            missing: lost.len() as u64,
            skipped: plan.skipped.clone(),
        };
        let mut sync = self
            .apply_found(&ours, &finds, &by_key, &before, &moves, &mut report)
            .await;
        // a source the write turned on or off follows at once, whatever the search read first
        sync.extend(
            turned
                .iter()
                .filter_map(|key| by_key.get(key).map(|view| view.source.id())),
        );
        for path in &lost {
            if let Some(view) = by_key.get(&path_key(path)) {
                sync.push(view.source.id());
            }
        }
        self.sync_each(sync).await;
        Ok(report)
    }

    /// What the search found, and the scope moves that follow from the areas that count.
    async fn compare(
        &self,
        plan: &Plan,
        ours: &[&Wanted],
        by_key: &HashMap<String, &SourceView>,
        before: &DiscoveryState,
    ) -> (Vec<Found>, Vec<ScopeMove>) {
        let mut finds = Vec::new();
        let mut moves = Vec::new();
        for wanted in ours {
            let (inside, outside) = plan.split(wanted);
            let approved = before
                .get(&wanted.path)
                .map_or_else(BTreeSet::new, |known| known.approved.clone());
            let (areas, _) = judge_areas(&approved, &inside, &outside);
            if let Some(view) = by_key.get(&path_key(&wanted.path))
                && !areas.is_empty()
            {
                match self.memory.scope(&scope_input(&areas)).await {
                    Ok(scope) if scope != view.source.record().scope => {
                        moves.push(ScopeMove {
                            id: view.source.id(),
                            scope,
                            path: wanted.path.clone(),
                        });
                    }
                    Ok(_) => {}
                    Err(error) => {
                        tracing::warn!(%error, path = %wanted.path, "cannot scope a discovered source");
                    }
                }
            }
            finds.push(Found {
                path: wanted.path.clone(),
                origin: wanted.origin,
                from: wanted.from.clone(),
                birth: if inside.is_empty() {
                    wanted.areas.clone()
                } else {
                    inside.clone()
                },
                inside,
                outside,
            });
        }
        (finds, moves)
    }

    /// Makes the sources discovery found and moves the known ones; returns what to sync.
    async fn apply_found(
        &self,
        ours: &[&Wanted],
        finds: &[Found],
        by_key: &HashMap<String, &SourceView>,
        before: &DiscoveryState,
        moves: &[ScopeMove],
        report: &mut DiscoveryReport,
    ) -> Vec<Id<MemorySource>> {
        let mut sync: Vec<Id<MemorySource>> = Vec::new();
        for (wanted, find) in ours.iter().zip(finds) {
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
                    scope: scope_input(&find.birth),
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
        for step in moves {
            if let Err(error) = self
                .rescope(&Revision::sync(step.id), step.id, step.scope)
                .await
            {
                tracing::warn!(%error, path = %step.path, "cannot rescope a discovered source");
            }
        }
        sync
    }

    /// Deletes the switches and found sources, archiving their entries; a bad row keeps them all.
    pub async fn reset_discovery(&self, actor: &MemoryActor) -> Result<(), AppError> {
        actor.require_person("resetting the switches of discovered memory sources")?;
        let Some(discovery) = &self.discovery else {
            return Ok(());
        };
        let _pass = Pass::take(&discovery.running).ok_or_else(discovery_running)?;
        let stored = discovery.records.read().await?;
        let keys = known_keys(stored.as_deref()).unwrap_or_default();
        let found: Vec<SourceView> = self
            .sources
            .list()
            .await?
            .into_iter()
            .filter(|view| keys.contains(&path_key(&view.source.record().path)))
            .collect();
        // every source is locked first: one that is busy refuses the whole reset
        let mut marks = Vec::with_capacity(found.len());
        for view in &found {
            let id = view.source.id();
            marks.push(Running::acquire(&self.running, id).ok_or_else(|| running(id))?);
        }
        tracing::warn!("the saved switches of discovered memory sources are deleted");
        for view in &found {
            let id = view.source.id();
            // the row may have changed since it was listed: read it again under its lock
            let Some(current) = self.sources.get(id).await? else {
                continue;
            };
            // no file counts, so the entries leave like gone ones; the kept ones go as well
            match self.run(&current.source, false).await {
                Ok(Ok(_)) => {}
                Ok(Err(problem)) => {
                    tracing::warn!(%problem, source = %id, "cannot archive the entries of a source");
                }
                Err(error) => {
                    tracing::warn!(%error, source = %id, "cannot archive the entries of a source");
                }
            }
            if let Err(error) = self.archive_active(id).await {
                tracing::warn!(%error, source = %id, "cannot archive the kept entries of a source");
            }
            let version = current.source.record().version;
            match self.sources.delete(id, version, self.clock.now()).await {
                Ok(Some(change)) => self.signal.notify(&change),
                Ok(None) => {}
                Err(error) if error.code() == "version-conflict" => {
                    tracing::warn!(source = %id, "the source changed while it was reset; it stays");
                }
                Err(error) => return Err(error),
            }
        }
        drop(marks);
        if let Some(change) = discovery.records.reset(self.clock.now()).await? {
            self.signal.notify(&change);
        }
        Ok(())
    }

    /// Syncs the sources one after the other; one that fails or is busy is left for the next time.
    async fn sync_each(&self, mut ids: Vec<Id<MemorySource>>) {
        let mut seen = HashSet::new();
        ids.retain(|id| seen.insert(*id));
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
        approve: Option<&[String]>,
    ) -> Result<SourceState, AppError> {
        actor.require_person("switching a memory source")?;
        let id = parse_id(id)?;
        let path = self.stored(id).await?.source.record().path.clone();
        let Some(discovery) = &self.discovery else {
            return Err(source_not_discovered(&path));
        };
        // switching on approves the projects the person saw, which widens the source once
        let shown: Option<BTreeSet<String>> = approve.map(|list| list.iter().cloned().collect());
        let approving = enabled
            && discovery.state().await?.get(&path).is_some_and(|known| {
                known
                    .pending
                    .iter()
                    .any(|area| shown.as_ref().is_none_or(|only| only.contains(area)))
            });
        let own = path.clone();
        let edit = move |text: Option<&str>| -> Result<String, AppError> {
            let mut state = parse_state(text)?;
            if !state.switch(&own, enabled, shown.as_ref()) {
                return Err(source_not_discovered(&own));
            }
            Ok(render_state(&state))
        };
        let (_, change) = discovery.records.edit(&edit, self.clock.now()).await?;
        if let Some(change) = change {
            self.signal.notify(&change);
        }
        // a sync that runs notices the switch; else the next sync of everything applies it
        let mut tries = 0;
        loop {
            match self.sync_source(id).await {
                Ok(_) => break,
                Err(error) if error.code() == "memory-sync-running" && tries == 0 => {
                    tries += 1;
                    tokio::time::sleep(SWITCH_SYNC_WAIT).await;
                }
                Err(error) if error.code() == "memory-sync-running" => {
                    tracing::info!(source = %id, "the switch waits for the sync that runs");
                    break;
                }
                Err(error) => {
                    tracing::warn!(%error, source = %id, "cannot sync a switched source");
                    break;
                }
            }
        }
        if approving {
            match self.discover().await {
                Ok(_) => {}
                Err(error) if error.code() == "memory-discovery-running" => {
                    tracing::info!(source = %id, "the approval widens the source at the next search");
                }
                Err(error) => {
                    tracing::warn!(%error, source = %id, "cannot widen an approved source");
                }
            }
        }
        let view = self.stored(id).await?;
        self.describe(view).await
    }
}
