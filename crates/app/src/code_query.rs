//! Questions put to the code map: which repositories a request means and what their maps answer.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use nullradix_domain::{
    CodeIndex, CodeIndexId, Dependency, DepsQuery, Direction, EdgeKind, FolderEntry, FolderGraph,
    FolderRead, FoundSymbol, GRAPH_FOLDERS_MAX, GRAPH_LINKS_PER_FOLDER, Id, IndexState,
    MODULE_LINKS_MAX, Module, ModuleCount, ModuleDependency, ModuleLinks, ModulesQuery,
    OutlineSymbol, Project, Repository, Run, SymbolId, SymbolKind, SymbolLookup, SymbolQuery,
    normalize_path,
};

use crate::boards::BoardService;
use crate::code_map::{CodeIndexRepository, invalid_query};
use crate::late_work::LateWork;
use crate::projects::ProjectService;
use crate::repositories::RunnerService;
use crate::runs::RunService;
use crate::sessions::SessionService;
use crate::{AppError, ErrorKind, FieldProblem};

/// Repositories one request reaches at most; a project with more is cut and says so.
pub const SCOPE_REPOSITORIES_MAX: usize = 8;
/// Symbols of one file an outline lists at most.
pub const OUTLINE_SYMBOLS_MAX: u32 = 500;
/// Symbols listed when a name fits several.
pub const CANDIDATES_MAX: u32 = 10;
/// How long the hint to a starting session may take before it is left out.
const HINT_WAIT: Duration = Duration::from_millis(150);
/// Store lookups of the hint running at once in this service, not per user.
const HINT_LOOKUPS: usize = 8;

/// What the views of the map read; none of it writes.
#[async_trait]
pub trait CodeViewRepository: Send + Sync {
    /// The symbols a lookup names, at most `limit`.
    async fn lookup(
        &self,
        index: CodeIndexId,
        lookup: &SymbolLookup,
        limit: u32,
    ) -> Result<Vec<FoundSymbol>, AppError>;
    /// Calls on a receiver of unknown type to a method `name`, which never reach a symbol.
    async fn name_only_callers(
        &self,
        index: CodeIndexId,
        name: &str,
        limit: u32,
    ) -> Result<Vec<Dependency>, AppError>;
    /// Folders by name after `after`, with the files directly in them.
    async fn modules(
        &self,
        index: CodeIndexId,
        after: Option<&str>,
        limit: u32,
    ) -> Result<Vec<ModuleCount>, AppError>;
    /// Exact references out of `from`, most first, `per_folder` at most.
    async fn module_links(
        &self,
        index: CodeIndexId,
        from: &[String],
        per_folder: u32,
    ) -> Result<ModuleLinks, AppError>;
    /// The first `folders` folders by name and the links among them, all from one snapshot.
    async fn folder_read(
        &self,
        index: CodeIndexId,
        folders: u32,
        per_folder: u32,
    ) -> Result<FolderRead, AppError>;
    /// The symbols of a file by position, at most `limit`; none when the file is not in the map.
    async fn file_symbols(
        &self,
        index: CodeIndexId,
        path: &str,
        limit: u32,
    ) -> Result<Option<Vec<OutlineSymbol>>, AppError>;
    /// What lies directly in a folder by name after `after`; empty when no file is below it.
    async fn folder_entries(
        &self,
        index: CodeIndexId,
        folder: &str,
        after: Option<&str>,
        limit: u32,
    ) -> Result<Vec<FolderEntry>, AppError>;
}

/// Asks for a repository to be indexed.
pub trait IndexRequests: Send + Sync {
    /// Returns at once; the worker indexes later.
    fn request(&self, repository: Id<Repository>);
}

/// What a request names to find its repositories.
#[derive(Debug, Clone, Copy, Default)]
pub struct ScopeRequest<'a> {
    /// A project key or id.
    pub project: Option<&'a str>,
    /// The run the request comes from.
    pub run: Option<&'a str>,
    /// The session the request comes from.
    pub session: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopedRepository {
    pub id: Id<Repository>,
    pub name: String,
}

/// The repositories a request reaches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeScope {
    /// Key of the project, when the request named one.
    pub project: Option<String>,
    /// By name, at least one.
    pub repositories: Vec<ScopedRepository>,
    /// Repositories of the project left out beyond [`SCOPE_REPOSITORIES_MAX`].
    pub omitted: usize,
}

impl CodeScope {
    /// The scope cut to one repository by its name or id; the scope itself when none is named.
    pub fn only(self, repository: Option<&str>) -> Result<Self, AppError> {
        let Some(name) = repository.map(str::trim).filter(|name| !name.is_empty()) else {
            return Ok(self);
        };
        let found = self.repositories.iter().find(|candidate| {
            candidate.name.eq_ignore_ascii_case(name) || candidate.id.to_string() == name
        });
        match found {
            Some(found) => Ok(Self {
                project: self.project.clone(),
                repositories: vec![found.clone()],
                omitted: 0,
            }),
            None => Err(repository_unknown(name, &self.repositories)),
        }
    }
}

/// The map of one repository, if it has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapState {
    pub repository: ScopedRepository,
    pub index: Option<CodeIndex>,
}

/// An answer of one repository's map; `found` is none while the repository has no map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mapped<T> {
    pub repository: ScopedRepository,
    pub index: Option<CodeIndex>,
    pub found: Option<T>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolsFound {
    pub symbols: Vec<FoundSymbol>,
    pub more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModulesFound {
    pub modules: Vec<Module>,
    pub more: bool,
}

/// What a path or module name led to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outline {
    /// Nothing of the map lies there.
    Unknown,
    File {
        path: String,
        symbols: Vec<OutlineSymbol>,
        more: bool,
    },
    Folder {
        path: String,
        entries: Vec<FolderEntry>,
        more: bool,
    },
    /// The symbols below a module, namespace or type named by its qualified name.
    Symbol {
        symbol: FoundSymbol,
        symbols: Vec<OutlineSymbol>,
        more: bool,
        /// Further symbols of the same qualified name, in other files.
        others: usize,
    },
}

/// What refers to a symbol and what it refers to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolDeps {
    pub symbol: FoundSymbol,
    pub dependencies: Vec<Dependency>,
    pub more: bool,
    /// Calls to a method of that name on a receiver of unknown type; they are not matched.
    pub name_only: Vec<Dependency>,
    pub name_only_more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DepsFound {
    /// No symbol has that name or starts there.
    Unknown,
    /// Several symbols answer to it and none was picked.
    Ambiguous(Vec<FoundSymbol>),
    Found(Box<SymbolDeps>),
}

/// The lookup of a symbol's dependencies as a request words it.
#[derive(Debug, Clone)]
pub struct DepsRequest<'a> {
    /// A name, a qualified name or `path:line`.
    pub symbol: &'a str,
    /// The symbol to take when `symbol` names several; ignored when it is none of them.
    pub pick: Option<SymbolId>,
    pub direction: Direction,
    pub kinds: Vec<EdgeKind>,
    pub depth: Option<u8>,
    pub limit: Option<u32>,
}

#[must_use]
pub fn scope_missing() -> AppError {
    AppError::invalid(
        "code-scope-missing",
        "name the project: the request names none and comes from no run or session of a repository",
    )
    .with_fields(vec![FieldProblem {
        field: "project".to_owned(),
        message: "a project key or id is needed".to_owned(),
    }])
}

fn project_unknown(text: &str) -> AppError {
    let message = format!("there is no project {text}");
    AppError::invalid("code-project-unknown", message.clone()).with_fields(vec![FieldProblem {
        field: "project".to_owned(),
        message,
    }])
}

/// The refusal of a project in a URL, as the other routes of a project refuse it.
#[must_use]
pub fn project_not_found(text: &str) -> AppError {
    AppError::not_found("project-not-found", format!("there is no project {text}"))
}

#[must_use]
pub fn repository_unknown(name: &str, known: &[ScopedRepository]) -> AppError {
    let names: Vec<&str> = known
        .iter()
        .map(|repository| repository.name.as_str())
        .collect();
    let message = format!(
        "there is no repository {name} in the scope; it has {}",
        names.join(", ")
    );
    AppError::invalid("code-repository-unknown", message.clone()).with_fields(vec![FieldProblem {
        field: "repository".to_owned(),
        message,
    }])
}

#[must_use]
pub fn after_needs_repository() -> AppError {
    let message = "the project has several repositories: name the one the cursor belongs to";
    AppError::invalid("code-after-needs-repository", message).with_fields(vec![FieldProblem {
        field: "repository".to_owned(),
        message: message.to_owned(),
    }])
}

#[must_use]
pub fn graph_needs_repository() -> AppError {
    let message = "the project has several repositories: name the one to draw";
    AppError::invalid("code-graph-needs-repository", message).with_fields(vec![FieldProblem {
        field: "repository".to_owned(),
        message: message.to_owned(),
    }])
}

#[must_use]
pub fn repository_missing(project: &str) -> AppError {
    AppError::not_found(
        "code-repository-missing",
        format!("project {project} has no repository; point one of its boards to a repository"),
    )
}

#[must_use]
pub fn path_unknown(path: &str) -> AppError {
    AppError::not_found(
        "code-path-unknown",
        format!("no file, folder or module {path} in the map"),
    )
}

#[must_use]
pub fn symbol_unknown(symbol: &str) -> AppError {
    AppError::not_found(
        "code-symbol-unknown",
        format!("no symbol {symbol} in the map; code_find searches by name"),
    )
}

#[must_use]
pub fn index_needs_person() -> AppError {
    AppError::forbidden(
        "code-index-needs-person",
        "only the person in the app asks for a new indexing",
    )
}

/// Most words a list of kinds holds; there are fewer kinds than that.
const KINDS_MAX: usize = 16;

fn words(text: Option<&str>) -> Vec<&str> {
    text.map_or_else(Vec::new, |text| {
        text.split(',')
            .map(str::trim)
            .filter(|word| !word.is_empty())
            .take(KINDS_MAX + 1)
            .collect()
    })
}

fn kind_problem(code: &'static str, field: &str, message: String) -> AppError {
    AppError::invalid(code, message.clone()).with_fields(vec![FieldProblem {
        field: field.to_owned(),
        message,
    }])
}

/// The symbol kinds of a comma separated list; none for no list.
pub fn symbol_kinds_of(text: Option<&str>) -> Result<Vec<SymbolKind>, AppError> {
    let words = words(text);
    if words.len() > KINDS_MAX {
        return Err(kind_problem(
            "code-kind-invalid",
            "kind",
            format!("name at most {KINDS_MAX} kinds"),
        ));
    }
    let mut kinds = Vec::with_capacity(words.len());
    for word in words {
        let kind = SymbolKind::parse(word).map_err(|_| {
            kind_problem(
                "code-kind-invalid",
                "kind",
                format!("{word} is no symbol kind"),
            )
        })?;
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    Ok(kinds)
}

/// The reference kinds of a comma separated list; none for no list.
pub fn edge_kinds_of(text: Option<&str>) -> Result<Vec<EdgeKind>, AppError> {
    let words = words(text);
    if words.len() > KINDS_MAX {
        return Err(kind_problem(
            "code-edge-kind-invalid",
            "kinds",
            format!("name at most {KINDS_MAX} kinds"),
        ));
    }
    let mut kinds = Vec::with_capacity(words.len());
    for word in words {
        let kind = EdgeKind::parse(word).map_err(|_| {
            kind_problem(
                "code-edge-kind-invalid",
                "kinds",
                format!("{word} is no reference kind"),
            )
        })?;
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    Ok(kinds)
}

/// The direction of a lookup; both when none is named.
pub fn direction_of(text: Option<&str>) -> Result<Direction, AppError> {
    match text.map(str::trim).filter(|text| !text.is_empty()) {
        None => Ok(Direction::Both),
        Some(text) => Direction::parse(text).map_err(|_| {
            kind_problem(
                "code-direction-invalid",
                "direction",
                format!("{text} is none of in, out and both"),
            )
        }),
    }
}

/// The questions the tools and the web ask of the maps.
pub struct CodeQueryService {
    indexes: Arc<dyn CodeIndexRepository>,
    views: Arc<dyn CodeViewRepository>,
    requests: Arc<dyn IndexRequests>,
    projects: Arc<ProjectService>,
    boards: Arc<BoardService>,
    runners: Arc<RunnerService>,
    runs: Arc<RunService>,
    sessions: Arc<SessionService>,
    hint_wait: Duration,
    hint_lookups: LateWork,
}

/// What the service is built from.
pub struct CodeQueryParts {
    pub indexes: Arc<dyn CodeIndexRepository>,
    pub views: Arc<dyn CodeViewRepository>,
    pub requests: Arc<dyn IndexRequests>,
    pub projects: Arc<ProjectService>,
    pub boards: Arc<BoardService>,
    pub runners: Arc<RunnerService>,
    pub runs: Arc<RunService>,
    pub sessions: Arc<SessionService>,
}

impl std::fmt::Debug for CodeQueryService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodeQueryService").finish_non_exhaustive()
    }
}

impl CodeQueryService {
    #[must_use]
    pub fn new(parts: CodeQueryParts) -> Self {
        Self {
            indexes: parts.indexes,
            views: parts.views,
            requests: parts.requests,
            projects: parts.projects,
            boards: parts.boards,
            runners: parts.runners,
            runs: parts.runs,
            sessions: parts.sessions,
            hint_wait: HINT_WAIT,
            hint_lookups: LateWork::new(HINT_LOOKUPS),
        }
    }

    /// Leaves the hint out after `wait` instead of the default.
    #[must_use]
    pub fn with_hint_wait(mut self, wait: Duration) -> Self {
        self.hint_wait = wait;
        self
    }

    /// The repositories of the project named, else of the run, else of the session asking.
    pub async fn scope(&self, request: &ScopeRequest<'_>) -> Result<CodeScope, AppError> {
        if let Some(text) = request
            .project
            .map(str::trim)
            .filter(|text| !text.is_empty())
        {
            return self.project_scope(text, project_unknown).await;
        }
        if let Some(repository) = self.run_repository(request.run).await? {
            return self.single(repository).await;
        }
        if let Some(repository) = self.session_repository(request.session).await? {
            return self.single(repository).await;
        }
        Err(scope_missing())
    }

    async fn project(
        &self,
        text: &str,
        missing: fn(&str) -> AppError,
    ) -> Result<Project, AppError> {
        if let Ok(id) = text.parse::<Id<Project>>() {
            return match self.projects.get(id).await {
                Ok(project) => Ok(project),
                Err(error) if error.kind() == ErrorKind::NotFound => Err(missing(text)),
                Err(error) => Err(error),
            };
        }
        self.projects
            .list()
            .await?
            .into_iter()
            .find(|project| project.key().as_str().eq_ignore_ascii_case(text))
            .ok_or_else(|| missing(text))
    }

    /// The repositories of the project a URL names, by id or key.
    pub async fn scope_of_path(&self, text: &str) -> Result<CodeScope, AppError> {
        self.project_scope(text.trim(), project_not_found).await
    }

    async fn project_scope(
        &self,
        text: &str,
        missing: fn(&str) -> AppError,
    ) -> Result<CodeScope, AppError> {
        let project = self.project(text, missing).await?;
        let key = project.key().as_str().to_owned();
        let boards = self.boards.list(Some(project.id())).await?;
        let mut named: BTreeSet<(String, Id<Repository>)> = BTreeSet::new();
        for summary in &boards {
            if let (Some(id), Some(name)) =
                (summary.board.repository(), summary.repository_name.as_ref())
            {
                named.insert((name.clone(), id));
            }
        }
        let mut repositories: Vec<ScopedRepository> = named
            .into_iter()
            .map(|(name, id)| ScopedRepository { id, name })
            .collect();
        if repositories.is_empty() {
            return Err(repository_missing(&key));
        }
        let omitted = repositories.len().saturating_sub(SCOPE_REPOSITORIES_MAX);
        repositories.truncate(SCOPE_REPOSITORIES_MAX);
        Ok(CodeScope {
            project: Some(key),
            repositories,
            omitted,
        })
    }

    async fn single(&self, repository: Id<Repository>) -> Result<CodeScope, AppError> {
        let summaries = self.runners.repositories().await?;
        let name = summaries
            .iter()
            .find(|summary| summary.repository.id() == repository)
            .map(|summary| summary.repository.name().as_str().to_owned())
            .ok_or_else(scope_missing)?;
        Ok(CodeScope {
            project: None,
            repositories: vec![ScopedRepository {
                id: repository,
                name,
            }],
            omitted: 0,
        })
    }

    /// The repository of the run's folder; none when the text names no run the daemon knows.
    async fn run_repository(&self, text: Option<&str>) -> Result<Option<Id<Repository>>, AppError> {
        let Some(id) = text.and_then(|text| text.trim().parse::<Id<Run>>().ok()) else {
            return Ok(None);
        };
        let run = match self.runs.get(id).await {
            Ok(run) => run,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        match run.dispatch() {
            Some(dispatch) => self.repository_of_folder(&dispatch.cwd).await,
            None => Ok(None),
        }
    }

    /// The repository of the session's folder; none when the text names no session.
    async fn session_repository(
        &self,
        text: Option<&str>,
    ) -> Result<Option<Id<Repository>>, AppError> {
        let Some(text) = text.map(str::trim).filter(|text| !text.is_empty()) else {
            return Ok(None);
        };
        let line = match self.sessions.get(text).await {
            Ok(line) => line,
            Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::Invalid) => {
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        let record = line.session.record();
        match record.repository {
            Some(repository) => Ok(Some(repository)),
            None => self.repository_of_folder(&record.cwd).await,
        }
    }

    /// The recorded repository a folder of the local runner belongs to.
    async fn repository_of_folder(&self, cwd: &str) -> Result<Option<Id<Repository>>, AppError> {
        let local = self.runners.local().id();
        match self.runners.recorded(local, cwd).await {
            Ok((_, repository)) => Ok(repository.map(|repository| repository.id())),
            Err(error) if error.kind() == ErrorKind::Invalid => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The map of every repository of the scope.
    pub async fn maps(&self, scope: &CodeScope) -> Result<Vec<MapState>, AppError> {
        let mut maps = Vec::with_capacity(scope.repositories.len());
        for repository in &scope.repositories {
            maps.push(MapState {
                repository: repository.clone(),
                index: self.indexes.find(repository.id).await?,
            });
        }
        Ok(maps)
    }

    /// The folders of every map with what each depends on.
    pub async fn overview(
        &self,
        scope: &CodeScope,
        query: &ModulesQuery,
    ) -> Result<Vec<Mapped<ModulesFound>>, AppError> {
        if query.after.is_some() && scope.repositories.len() > 1 {
            return Err(after_needs_repository());
        }
        let mut answers = Vec::with_capacity(scope.repositories.len());
        for MapState { repository, index } in self.maps(scope).await? {
            let found = match &index {
                Some(index) => Some(self.modules(index.id(), query).await?),
                None => None,
            };
            answers.push(Mapped {
                repository,
                index,
                found,
            });
        }
        Ok(answers)
    }

    /// The folder graph of the one repository the scope holds; none while it has no map.
    pub async fn graph(&self, scope: &CodeScope) -> Result<Mapped<FolderGraph>, AppError> {
        let [repository] = scope.repositories.as_slice() else {
            return Err(graph_needs_repository());
        };
        let index = self.indexes.find(repository.id).await?;
        let found = match &index {
            Some(index) => Some(self.folder_graph(index.id()).await?),
            None => None,
        };
        Ok(Mapped {
            repository: repository.clone(),
            index,
            found,
        })
    }

    async fn folder_graph(&self, index: CodeIndexId) -> Result<FolderGraph, AppError> {
        let read = self
            .views
            .folder_read(index, GRAPH_FOLDERS_MAX, GRAPH_LINKS_PER_FOLDER)
            .await?;
        Ok(FolderGraph::build(read))
    }

    async fn modules(
        &self,
        index: CodeIndexId,
        query: &ModulesQuery,
    ) -> Result<ModulesFound, AppError> {
        let limit = query.limit as usize;
        let mut counts = self
            .views
            .modules(index, query.after.as_deref(), query.limit + 1)
            .await?;
        let more = counts.len() > limit;
        counts.truncate(limit);
        let folders: Vec<String> = counts.iter().map(|count| count.folder.clone()).collect();
        let links = self
            .views
            .module_links(index, &folders, MODULE_LINKS_MAX)
            .await?
            .links;
        let modules = counts
            .into_iter()
            .map(|count| Module {
                depends_on: links
                    .iter()
                    .filter(|link| link.from == count.folder)
                    .map(|link| ModuleDependency {
                        folder: link.to.clone(),
                        edges: link.edges,
                    })
                    .collect(),
                folder: count.folder,
                files: count.files,
                symbols: count.symbols,
            })
            .collect();
        Ok(ModulesFound { modules, more })
    }

    /// Symbols by name in every map of the scope.
    pub async fn find(
        &self,
        scope: &CodeScope,
        query: &SymbolQuery,
    ) -> Result<Vec<Mapped<SymbolsFound>>, AppError> {
        let limit = query.limit as usize;
        let wider = SymbolQuery {
            limit: query.limit + 1,
            ..query.clone()
        };
        let mut answers = Vec::with_capacity(scope.repositories.len());
        for MapState { repository, index } in self.maps(scope).await? {
            let found = match &index {
                Some(index) => {
                    let mut symbols = self.indexes.find_symbols(index.id(), &wider).await?;
                    let more = symbols.len() > limit;
                    symbols.truncate(limit);
                    Some(SymbolsFound { symbols, more })
                }
                None => None,
            };
            answers.push(Mapped {
                repository,
                index,
                found,
            });
        }
        Ok(answers)
    }

    /// The outline of a file, folder or symbol in every map; `after` and `limit` page a folder.
    pub async fn outline(
        &self,
        scope: &CodeScope,
        target: &str,
        after: Option<&str>,
        limit: Option<u32>,
    ) -> Result<Vec<Mapped<Outline>>, AppError> {
        if after.is_some() && scope.repositories.len() > 1 {
            return Err(after_needs_repository());
        }
        let path = normalize_path(target).map_err(|error| invalid_query(&error))?;
        let page = ModulesQuery::parse(after, limit).map_err(|error| invalid_query(&error))?;
        let mut answers = Vec::with_capacity(scope.repositories.len());
        for MapState { repository, index } in self.maps(scope).await? {
            let found = match &index {
                Some(index) => Some(self.outline_of(index.id(), &path, &page).await?),
                None => None,
            };
            answers.push(Mapped {
                repository,
                index,
                found,
            });
        }
        if answers.iter().any(|answer| answer.found.is_some())
            && answers
                .iter()
                .all(|answer| matches!(answer.found, None | Some(Outline::Unknown)))
        {
            return Err(path_unknown(&path));
        }
        Ok(answers)
    }

    async fn outline_of(
        &self,
        index: CodeIndexId,
        path: &str,
        page: &ModulesQuery,
    ) -> Result<Outline, AppError> {
        let room = OUTLINE_SYMBOLS_MAX as usize;
        if let Some(mut symbols) = self
            .views
            .file_symbols(index, path, OUTLINE_SYMBOLS_MAX + 1)
            .await?
        {
            let more = symbols.len() > room;
            symbols.truncate(room);
            return Ok(Outline::File {
                path: path.to_owned(),
                symbols,
                more,
            });
        }
        let limit = page.limit as usize;
        let mut entries = self
            .views
            .folder_entries(index, path, page.after.as_deref(), page.limit + 1)
            .await?;
        if !entries.is_empty() {
            let more = entries.len() > limit;
            entries.truncate(limit);
            return Ok(Outline::Folder {
                path: path.to_owned(),
                entries,
                more,
            });
        }
        self.symbol_outline(index, path).await
    }

    /// The symbol whose qualified name is `name`, with the symbols below it.
    async fn symbol_outline(&self, index: CodeIndexId, name: &str) -> Result<Outline, AppError> {
        let found = self
            .views
            .lookup(index, &SymbolLookup::Named(name.to_owned()), CANDIDATES_MAX)
            .await?;
        let mut named = found
            .into_iter()
            .filter(|symbol| symbol.site.qualified_name == name);
        let Some(symbol) = named.next() else {
            return Ok(Outline::Unknown);
        };
        let others = named.count();
        let room = OUTLINE_SYMBOLS_MAX as usize;
        let all = self
            .views
            .file_symbols(index, &symbol.site.path, OUTLINE_SYMBOLS_MAX + 1)
            .await?
            .unwrap_or_default();
        let mut symbols = below(&all, symbol.site.id);
        let more = all.len() > room || symbols.len() > room;
        symbols.truncate(room);
        Ok(Outline::Symbol {
            symbol,
            symbols,
            more,
            others,
        })
    }

    /// What refers to the symbol the request names and what it refers to, in every map.
    pub async fn dependencies(
        &self,
        scope: &CodeScope,
        request: &DepsRequest<'_>,
    ) -> Result<Vec<Mapped<DepsFound>>, AppError> {
        let lookup = SymbolLookup::parse(request.symbol).map_err(|error| invalid_query(&error))?;
        let (depth, limit) = DepsQuery::bounds(request.depth, request.limit)
            .map_err(|error| invalid_query(&error))?;
        let mut answers = Vec::with_capacity(scope.repositories.len());
        for MapState { repository, index } in self.maps(scope).await? {
            let found = match &index {
                Some(index) => Some(
                    self.deps_of(index.id(), &lookup, request, depth, limit)
                        .await?,
                ),
                None => None,
            };
            answers.push(Mapped {
                repository,
                index,
                found,
            });
        }
        if answers.iter().any(|answer| answer.found.is_some())
            && answers
                .iter()
                .all(|answer| matches!(answer.found, None | Some(DepsFound::Unknown)))
        {
            return Err(symbol_unknown(request.symbol));
        }
        Ok(answers)
    }

    async fn deps_of(
        &self,
        index: CodeIndexId,
        lookup: &SymbolLookup,
        request: &DepsRequest<'_>,
        depth: u8,
        limit: u32,
    ) -> Result<DepsFound, AppError> {
        let mut candidates = self.views.lookup(index, lookup, CANDIDATES_MAX + 1).await?;
        let picked = request
            .pick
            .and_then(|pick| candidates.iter().position(|symbol| symbol.site.id == pick));
        let symbol = match (picked, candidates.len()) {
            (Some(at), _) => candidates.remove(at),
            (None, 0) => return Ok(DepsFound::Unknown),
            (None, 1) => candidates.remove(0),
            (None, _) => {
                let exact = |symbol: &FoundSymbol| matches!(lookup, SymbolLookup::Named(text) if symbol.site.qualified_name == *text);
                let named = candidates.iter().filter(|symbol| exact(symbol)).count();
                if let (1, Some(at)) = (named, candidates.iter().position(exact)) {
                    candidates.remove(at)
                } else {
                    candidates.truncate(CANDIDATES_MAX as usize);
                    return Ok(DepsFound::Ambiguous(candidates));
                }
            }
        };
        let room = limit as usize;
        let walk = DepsQuery {
            symbol: symbol.site.id,
            direction: request.direction,
            kinds: request.kinds.clone(),
            depth,
            limit: limit + 1,
        };
        let mut dependencies = self.indexes.dependencies(index, &walk).await?;
        let more = dependencies.len() > room;
        dependencies.truncate(room);
        let asks_callers = matches!(request.direction, Direction::In | Direction::Both)
            && (request.kinds.is_empty() || request.kinds.contains(&EdgeKind::Calls));
        let (name_only, name_only_more) = if asks_callers && symbol.site.kind == SymbolKind::Method
        {
            let mut callers = self
                .views
                .name_only_callers(index, &symbol.name, limit + 1)
                .await?;
            let more = callers.len() > room;
            callers.truncate(room);
            (callers, more)
        } else {
            (Vec::new(), false)
        };
        Ok(DepsFound::Found(Box::new(SymbolDeps {
            symbol,
            dependencies,
            more,
            name_only,
            name_only_more,
        })))
    }

    /// Asks the worker to index every repository of the scope again.
    pub fn request_index(&self, scope: &CodeScope) {
        for repository in &scope.repositories {
            self.requests.request(repository.id);
        }
    }

    /// A line for a session in `repository` when its map has something to ask; no git, no walk.
    pub async fn hint(&self, repository: Id<Repository>) -> Option<String> {
        let indexes = self.indexes.clone();
        let runners = self.runners.clone();
        let lookup = async move {
            let index = indexes.find(repository).await?;
            let Some(index) = index else {
                return Ok(None);
            };
            let name = runners
                .repositories()
                .await?
                .into_iter()
                .find(|summary| summary.repository.id() == repository)
                .map(|summary| summary.repository.name().as_str().to_owned());
            Ok::<_, AppError>(name.and_then(|name| hint_text(&name, &index)))
        };
        // a late lookup ends in the background: dropping it mid-query would drop the connection
        match self.hint_lookups.within(self.hint_wait, lookup).await {
            Ok(Ok(hint)) => hint,
            Ok(Err(error)) => {
                tracing::debug!(%error, %repository, "no code map hint");
                None
            }
            Err(late) => {
                tracing::debug!(?late, %repository, "the code map hint was not ready in time");
                None
            }
        }
    }
}

/// The line telling a session about the map tools; none while the map holds nothing to ask.
#[must_use]
pub fn hint_text(repository: &str, index: &CodeIndex) -> Option<String> {
    let counts = index.counts();
    if counts.files == 0 {
        return None;
    }
    let held = format!(
        "is mapped ({} files, {} symbols)",
        counts.files, counts.symbols
    );
    let state = match index.state() {
        IndexState::Failed => return None,
        IndexState::Idle => held,
        IndexState::Indexing => {
            format!("{held} and is being refreshed, so answers may be a little old")
        }
    };
    Some(format!(
        "The code of {repository} {state}. For definitions, callers and \
         structure ask the MCP tools code_overview, code_find, code_outline and code_deps of the \
         NULLRADIX memory server before you search or read many files."
    ))
}

/// The symbols below `root` in the order of `all`, which holds the symbols of one file.
#[must_use]
pub fn below(all: &[OutlineSymbol], root: SymbolId) -> Vec<OutlineSymbol> {
    let mut inside = std::collections::HashSet::from([root]);
    let mut found = Vec::new();
    // parents come before their children in the order of the file
    let mut ordered: Vec<&OutlineSymbol> = all.iter().collect();
    ordered.sort_by_key(|symbol| symbol.id);
    for symbol in ordered {
        if symbol.parent.is_some_and(|parent| inside.contains(&parent)) {
            inside.insert(symbol.id);
        }
    }
    for symbol in all {
        if symbol.id != root && inside.contains(&symbol.id) {
            found.push(symbol.clone());
        }
    }
    found
}

#[async_trait]
impl crate::hooks::SessionHints for CodeQueryService {
    async fn hint(&self, repository: Id<Repository>) -> Option<String> {
        CodeQueryService::hint(self, repository).await
    }
}

#[cfg(test)]
mod tests {
    use nullradix_domain::{CodeIndexId, CodeIndexRecord, IndexCounts, Timestamp, Version};

    use super::*;

    fn index(state: IndexState, files: u64) -> CodeIndex {
        CodeIndex::restore(CodeIndexRecord {
            id: CodeIndexId::new(1),
            repository: Id::from_uuid(uuid::Uuid::from_u128(1)),
            root: "/work/arches".to_owned(),
            commit: None,
            state,
            last_error: None,
            indexed_at: Some(Timestamp::from_millis(5)),
            counts: IndexCounts {
                files,
                symbols: files * 30,
                edges: 900,
                skipped: 0,
            },
            stamp: None,
            created_at: Timestamp::from_millis(1),
            updated_at: Timestamp::from_millis(5),
            version: Version::from_stored(1),
        })
    }

    #[test]
    fn a_session_is_told_about_a_map_it_can_ask_and_one_being_refreshed() {
        let ready = hint_text("arches", &index(IndexState::Idle, 12)).unwrap();
        assert!(
            ready.contains("arches is mapped (12 files, 360 symbols)"),
            "{ready}"
        );
        for tool in ["code_overview", "code_find", "code_outline", "code_deps"] {
            assert!(ready.contains(tool), "{tool}");
        }
        assert!(ready.is_ascii());
        let building = hint_text("arches", &index(IndexState::Indexing, 12)).unwrap();
        assert!(building.contains("is being refreshed"), "{building}");
        assert!(building.contains("12 files"), "{building}");
    }

    #[test]
    fn a_session_hears_nothing_of_a_map_it_cannot_use() {
        // a failed one, and one that holds nothing yet, also while its first build runs
        assert_eq!(hint_text("arches", &index(IndexState::Failed, 12)), None);
        assert_eq!(hint_text("arches", &index(IndexState::Idle, 0)), None);
        assert_eq!(hint_text("arches", &index(IndexState::Indexing, 0)), None);
        assert_eq!(hint_text("arches", &index(IndexState::Failed, 0)), None);
    }

    fn outline(id: i64, parent: Option<i64>, name: &str) -> OutlineSymbol {
        OutlineSymbol {
            id: SymbolId::new(id),
            parent: parent.map(SymbolId::new),
            kind: SymbolKind::Function,
            name: name.to_owned(),
            start_line: u32::try_from(id).unwrap(),
            end_line: u32::try_from(id).unwrap() + 1,
            signature: String::new(),
        }
    }

    #[test]
    fn the_symbols_below_one_are_its_children_and_theirs_in_file_order() {
        // 1 holds 2 and 4, 2 holds 3; 5 stands apart and holds 6
        let file = [
            outline(1, None, "root"),
            outline(2, Some(1), "child"),
            outline(3, Some(2), "grandchild"),
            outline(4, Some(1), "second"),
            outline(5, None, "apart"),
            outline(6, Some(5), "inside"),
        ];
        let names = |root: i64| -> Vec<String> {
            below(&file, SymbolId::new(root))
                .into_iter()
                .map(|symbol| symbol.name)
                .collect()
        };
        assert_eq!(names(1), ["child", "grandchild", "second"]);
        assert_eq!(names(2), ["grandchild"]);
        assert_eq!(names(5), ["inside"]);
        assert_eq!(names(3), Vec::<String>::new());
        assert_eq!(names(99), Vec::<String>::new());
    }

    #[test]
    fn lists_of_kinds_are_words_without_repeats_and_bounded() {
        assert_eq!(symbol_kinds_of(None).unwrap(), Vec::new());
        assert_eq!(symbol_kinds_of(Some(" , ")).unwrap(), Vec::new());
        assert_eq!(
            symbol_kinds_of(Some("struct, enum,struct")).unwrap(),
            [SymbolKind::Struct, SymbolKind::Enum]
        );
        assert_eq!(
            edge_kinds_of(Some("calls,uses-type")).unwrap(),
            [EdgeKind::Calls, EdgeKind::UsesType]
        );
        let bad = symbol_kinds_of(Some("struct,field")).unwrap_err();
        assert_eq!(
            (bad.code(), bad.fields()[0].field.as_str()),
            ("code-kind-invalid", "kind")
        );
        let bad = edge_kinds_of(Some("reads")).unwrap_err();
        assert_eq!(
            (bad.code(), bad.fields()[0].field.as_str()),
            ("code-edge-kind-invalid", "kinds")
        );
        let many = vec!["struct"; KINDS_MAX + 1].join(",");
        assert_eq!(
            symbol_kinds_of(Some(&many)).unwrap_err().code(),
            "code-kind-invalid"
        );
        let at_most = vec!["struct"; KINDS_MAX].join(",");
        assert_eq!(symbol_kinds_of(Some(&at_most)).unwrap().len(), 1);
        let many = vec!["calls"; KINDS_MAX + 1].join(",");
        assert_eq!(
            edge_kinds_of(Some(&many)).unwrap_err().code(),
            "code-edge-kind-invalid"
        );
    }

    #[test]
    fn a_direction_is_one_of_three_and_both_by_default() {
        assert_eq!(direction_of(None).unwrap(), Direction::Both);
        assert_eq!(direction_of(Some(" ")).unwrap(), Direction::Both);
        assert_eq!(direction_of(Some("in")).unwrap(), Direction::In);
        assert_eq!(direction_of(Some("out")).unwrap(), Direction::Out);
        let bad = direction_of(Some("up")).unwrap_err();
        assert_eq!(
            (bad.code(), bad.fields()[0].field.as_str()),
            ("code-direction-invalid", "direction")
        );
    }
}
