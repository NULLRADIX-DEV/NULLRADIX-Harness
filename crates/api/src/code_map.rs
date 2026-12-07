//! The code map of a project: its state and what the maps answer about definitions and references.

use axum::Json;
use axum::extract::{Extension, State};
use axum::http::StatusCode;
use nullradix_app::auth::Principal;
use nullradix_app::code_query::{
    CodeScope, DepsFound, DepsRequest, MapState, Mapped, ModulesFound, Outline, ScopedRepository,
    SymbolsFound, direction_of, edge_kinds_of, index_needs_person, symbol_kinds_of,
};
use nullradix_domain::{
    CodeIndex, CodeLanguage, Dependency, EdgeEnd, EdgeKind, EntryKind, FolderEdge, FolderEntry,
    FolderGraph, FoundSymbol, IndexState, Module, ModuleCount, ModulesQuery, OutlineSymbol,
    Resolution, SymbolId, SymbolKind, SymbolQuery, SymbolSite, Timestamp,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::{AgentContext, require_person};
use crate::{ApiError, ApiPath, ApiQuery, ApiState, Problem};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CodeSymbolKindDto {
    Module,
    Namespace,
    Class,
    Struct,
    Enum,
    Trait,
    Interface,
    Function,
    Method,
    Type,
    Const,
    Impl,
}

impl From<SymbolKind> for CodeSymbolKindDto {
    fn from(kind: SymbolKind) -> Self {
        match kind {
            SymbolKind::Module => Self::Module,
            SymbolKind::Namespace => Self::Namespace,
            SymbolKind::Class => Self::Class,
            SymbolKind::Struct => Self::Struct,
            SymbolKind::Enum => Self::Enum,
            SymbolKind::Trait => Self::Trait,
            SymbolKind::Interface => Self::Interface,
            SymbolKind::Function => Self::Function,
            SymbolKind::Method => Self::Method,
            SymbolKind::Type => Self::Type,
            SymbolKind::Const => Self::Const,
            SymbolKind::Impl => Self::Impl,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CodeEdgeKindDto {
    Imports,
    Calls,
    Extends,
    Implements,
    UsesType,
}

impl From<EdgeKind> for CodeEdgeKindDto {
    fn from(kind: EdgeKind) -> Self {
        match kind {
            EdgeKind::Imports => Self::Imports,
            EdgeKind::Calls => Self::Calls,
            EdgeKind::Extends => Self::Extends,
            EdgeKind::Implements => Self::Implements,
            EdgeKind::UsesType => Self::UsesType,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CodeDirectionDto {
    /// What refers to the symbol.
    In,
    /// What the symbol refers to.
    Out,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CodeResolutionDto {
    /// Found through the path the code names.
    Exact,
    /// Found through the name alone; unproven.
    ByName,
}

impl From<Resolution> for CodeResolutionDto {
    fn from(resolution: Resolution) -> Self {
        match resolution {
            Resolution::Exact => Self::Exact,
            Resolution::ByName => Self::ByName,
        }
    }
}

/// Where a reference ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CodeEdgeEndDto {
    /// A symbol of the repository.
    Symbol,
    /// A package or path outside the repository.
    External,
    /// A method called on a receiver of unknown type, known by its bare name only.
    NameOnly,
    /// Meant for a symbol of the repository, none found.
    Unmatched,
}

impl From<EdgeEnd> for CodeEdgeEndDto {
    fn from(end: EdgeEnd) -> Self {
        match end {
            EdgeEnd::Symbol => Self::Symbol,
            EdgeEnd::External => Self::External,
            EdgeEnd::NameOnly => Self::NameOnly,
            EdgeEnd::Unmatched => Self::Unmatched,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CodeLanguageDto {
    Rust,
    Typescript,
    Tsx,
    Javascript,
    Csharp,
    Python,
}

impl From<CodeLanguage> for CodeLanguageDto {
    fn from(language: CodeLanguage) -> Self {
        match language {
            CodeLanguage::Rust => Self::Rust,
            CodeLanguage::TypeScript => Self::Typescript,
            CodeLanguage::Tsx => Self::Tsx,
            CodeLanguage::JavaScript => Self::Javascript,
            CodeLanguage::CSharp => Self::Csharp,
            CodeLanguage::Python => Self::Python,
        }
    }
}

/// How far the map of a repository is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CodeMapStateKind {
    /// Never indexed.
    Missing,
    Idle,
    /// Being built or rebuilt; what it answers may be old or incomplete.
    Indexing,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CodeRepositoryDto {
    pub id: Uuid,
    pub name: String,
}

impl From<&ScopedRepository> for CodeRepositoryDto {
    fn from(repository: &ScopedRepository) -> Self {
        Self {
            id: repository.id.as_uuid(),
            name: repository.name.clone(),
        }
    }
}

/// The map of one repository; timestamps are Unix milliseconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CodeIndexDto {
    pub state: CodeMapStateKind,
    /// The commit the map was last built at.
    pub commit: Option<String>,
    pub indexed_at: Option<i64>,
    /// When the state last changed, also on a failure like the one before; none while missing.
    pub updated_at: Option<i64>,
    /// Why the last indexing failed.
    pub last_error: Option<String>,
    pub files: u64,
    pub symbols: u64,
    pub edges: u64,
    /// Files left out: too big, generated or beyond the file limit.
    pub skipped: u64,
}

impl From<Option<&CodeIndex>> for CodeIndexDto {
    fn from(index: Option<&CodeIndex>) -> Self {
        let Some(index) = index else {
            return Self {
                state: CodeMapStateKind::Missing,
                commit: None,
                indexed_at: None,
                updated_at: None,
                last_error: None,
                files: 0,
                symbols: 0,
                edges: 0,
                skipped: 0,
            };
        };
        let record = index.record();
        Self {
            state: match record.state {
                IndexState::Idle => CodeMapStateKind::Idle,
                IndexState::Indexing => CodeMapStateKind::Indexing,
                IndexState::Failed => CodeMapStateKind::Failed,
            },
            commit: record.commit.clone(),
            indexed_at: record.indexed_at.map(Timestamp::as_millis),
            updated_at: Some(record.updated_at.as_millis()),
            last_error: record.last_error.clone(),
            files: record.counts.files,
            symbols: record.counts.symbols,
            edges: record.counts.edges,
            skipped: record.counts.skipped,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryMapDto {
    pub repository: CodeRepositoryDto,
    pub map: CodeIndexDto,
}

impl From<&MapState> for RepositoryMapDto {
    fn from(state: &MapState) -> Self {
        Self {
            repository: (&state.repository).into(),
            map: state.index.as_ref().into(),
        }
    }
}

/// The maps of the repositories a project's boards point to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CodeMapDto {
    /// Key of the project.
    pub project: String,
    pub repositories: Vec<RepositoryMapDto>,
    /// Repositories of the project left out beyond the first 8 by name.
    pub omitted: u32,
}

/// Repositories asked to be indexed again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CodeIndexRequestedDto {
    pub repositories: Vec<CodeRepositoryDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CodeSiteDto {
    /// Id of the symbol; ids are never handed out again.
    pub id: i64,
    pub kind: CodeSymbolKindDto,
    pub qualified_name: String,
    /// Relative to the repository root with forward slashes.
    pub path: String,
    /// First line of the symbol.
    pub line: u32,
}

impl From<&SymbolSite> for CodeSiteDto {
    fn from(site: &SymbolSite) -> Self {
        Self {
            id: site.id.value(),
            kind: site.kind.into(),
            qualified_name: site.qualified_name.clone(),
            path: site.path.clone(),
            line: site.line,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CodeSymbolDto {
    #[serde(flatten)]
    pub site: CodeSiteDto,
    pub name: String,
    pub end_line: u32,
    pub signature: String,
    /// The first line of its documentation.
    pub doc: String,
}

impl From<&FoundSymbol> for CodeSymbolDto {
    fn from(symbol: &FoundSymbol) -> Self {
        Self {
            site: (&symbol.site).into(),
            name: symbol.name.clone(),
            end_line: symbol.end_line,
            signature: symbol.signature.clone(),
            doc: symbol.doc.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RepositorySymbolsDto {
    pub repository: CodeRepositoryDto,
    pub map: CodeIndexDto,
    pub symbols: Vec<CodeSymbolDto>,
    /// Whether more symbols match than the limit lets through.
    pub more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CodeSymbolList {
    pub items: Vec<RepositorySymbolsDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModuleDependencyDto {
    pub folder: String,
    /// References from the module's files into that folder.
    pub edges: u64,
}

/// A folder, which the map treats as a module.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CodeModuleDto {
    /// Relative to the repository root; `.` is the root.
    pub folder: String,
    /// Files directly in the folder.
    pub files: u64,
    pub symbols: u64,
    /// The folders its files refer to by exact matches, the most referred to first, at most 8.
    pub depends_on: Vec<ModuleDependencyDto>,
}

impl From<&Module> for CodeModuleDto {
    fn from(module: &Module) -> Self {
        Self {
            folder: module.folder.clone(),
            files: module.files,
            symbols: module.symbols,
            depends_on: module
                .depends_on
                .iter()
                .map(|link| ModuleDependencyDto {
                    folder: link.folder.clone(),
                    edges: link.edges,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryModulesDto {
    pub repository: CodeRepositoryDto,
    pub map: CodeIndexDto,
    /// By folder name.
    pub modules: Vec<CodeModuleDto>,
    pub more: bool,
    /// Pass as `after` for the next page; none on the last page.
    pub next: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CodeModuleList {
    pub items: Vec<RepositoryModulesDto>,
}

/// A folder of the graph with the files directly in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CodeGraphNodeDto {
    /// Relative to the repository root; `.` is the root.
    pub folder: String,
    pub files: u64,
    pub symbols: u64,
}

impl From<&ModuleCount> for CodeGraphNodeDto {
    fn from(count: &ModuleCount) -> Self {
        Self {
            folder: count.folder.clone(),
            files: count.files,
            symbols: count.symbols,
        }
    }
}

/// The folder `to` refers to the folder `from`, so `to` depends on `from`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CodeGraphEdgeDto {
    /// The folder referred to.
    pub from: String,
    /// The folder whose files refer to it.
    pub to: String,
    /// Exact references from the files of `to` into `from`.
    pub references: u64,
}

impl From<&FolderEdge> for CodeGraphEdgeDto {
    fn from(edge: &FolderEdge) -> Self {
        Self {
            from: edge.from.clone(),
            to: edge.to.clone(),
            references: edge.references,
        }
    }
}

/// The folders of one repository and how they refer to each other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CodeGraphDto {
    pub repository: CodeRepositoryDto,
    pub map: CodeIndexDto,
    /// By folder name, the first 2000 at most.
    pub nodes: Vec<CodeGraphNodeDto>,
    /// Free of cycles, by the folder referring and then the one referred to.
    pub edges: Vec<CodeGraphEdgeDto>,
    /// References each closing a cycle of folders; missing in `edges`.
    pub cycle_edges: Vec<CodeGraphEdgeDto>,
    /// Folders left out beyond the first 2000.
    pub folders_left_out: u64,
    /// Links between shown folders left out beyond the 16 most referred to per folder.
    pub edges_left_out: u64,
}

impl CodeGraphDto {
    fn of(answer: &Mapped<FolderGraph>) -> Self {
        let found = answer.found.as_ref();
        Self {
            repository: (&answer.repository).into(),
            map: answer.index.as_ref().into(),
            nodes: found.map_or_default(|graph| graph.nodes.iter().map(Into::into).collect()),
            edges: found.map_or_default(|graph| graph.edges.iter().map(Into::into).collect()),
            cycle_edges: found
                .map_or_default(|graph| graph.cycle_edges.iter().map(Into::into).collect()),
            folders_left_out: found.map_or(0, |graph| graph.folders_left_out),
            edges_left_out: found.map_or(0, |graph| graph.edges_left_out),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CodeOutlineSymbolDto {
    pub id: i64,
    /// Id of the symbol it lies in; none at the top of the file.
    pub parent: Option<i64>,
    pub kind: CodeSymbolKindDto,
    pub name: String,
    pub start_line: u32,
    pub end_line: u32,
    pub signature: String,
}

impl From<&OutlineSymbol> for CodeOutlineSymbolDto {
    fn from(symbol: &OutlineSymbol) -> Self {
        Self {
            id: symbol.id.value(),
            parent: symbol.parent.map(SymbolId::value),
            kind: symbol.kind.into(),
            name: symbol.name.clone(),
            start_line: symbol.start_line,
            end_line: symbol.end_line,
            signature: symbol.signature.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CodeEntryDto {
    pub name: String,
    pub folder: bool,
    /// The language of a file; none for a folder.
    pub language: Option<CodeLanguageDto>,
    /// Files below a folder, 1 for a file.
    pub files: u64,
    pub symbols: u64,
}

impl From<&FolderEntry> for CodeEntryDto {
    fn from(entry: &FolderEntry) -> Self {
        let (folder, language) = match entry.kind {
            EntryKind::Folder => (true, None),
            EntryKind::File(language) => (false, Some(language.into())),
        };
        Self {
            name: entry.name.clone(),
            folder,
            language,
            files: entry.files,
            symbols: entry.symbols,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CodeOutlineKind {
    /// Nothing of this map lies there.
    Unknown,
    File,
    Folder,
    /// A symbol named by its qualified name, such as a module, namespace or type.
    Symbol,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CodeOutlineDto {
    pub kind: CodeOutlineKind,
    pub path: String,
    /// The symbols of a file or symbol by position; parents come before their children.
    pub symbols: Vec<CodeOutlineSymbolDto>,
    /// The files and folders in a folder by name.
    pub entries: Vec<CodeEntryDto>,
    /// The symbol a symbol outline is of.
    pub symbol: Option<CodeSymbolDto>,
    /// Further symbols of the same qualified name in other files.
    pub others: u32,
    /// Whether more symbols or entries exist than are listed.
    pub more: bool,
    /// Pass as `after` for the next page of entries; none on the last page.
    pub next: Option<String>,
}

impl CodeOutlineDto {
    fn empty(kind: CodeOutlineKind, path: &str) -> Self {
        Self {
            kind,
            path: path.to_owned(),
            symbols: Vec::new(),
            entries: Vec::new(),
            symbol: None,
            others: 0,
            more: false,
            next: None,
        }
    }

    fn of(outline: &Outline, asked: &str) -> Self {
        match outline {
            Outline::Unknown => Self::empty(CodeOutlineKind::Unknown, asked),
            Outline::File {
                path,
                symbols,
                more,
            } => Self {
                symbols: symbols.iter().map(Into::into).collect(),
                more: *more,
                ..Self::empty(CodeOutlineKind::File, path)
            },
            Outline::Folder {
                path,
                entries,
                more,
            } => Self {
                entries: entries.iter().map(Into::into).collect(),
                more: *more,
                next: more
                    .then(|| entries.last().map(|entry| entry.name.clone()))
                    .flatten(),
                ..Self::empty(CodeOutlineKind::Folder, path)
            },
            Outline::Symbol {
                symbol,
                symbols,
                more,
                others,
            } => Self {
                symbols: symbols.iter().map(Into::into).collect(),
                symbol: Some(symbol.into()),
                others: u32::try_from(*others).unwrap_or(u32::MAX),
                more: *more,
                ..Self::empty(CodeOutlineKind::Symbol, &symbol.site.path)
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryOutlineDto {
    pub repository: CodeRepositoryDto,
    pub map: CodeIndexDto,
    /// None while the repository has no map.
    pub outline: Option<CodeOutlineDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CodeOutlineList {
    pub items: Vec<RepositoryOutlineDto>,
}

/// One reference between two symbols, `depth` steps from the symbol asked about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CodeDependencyDto {
    pub depth: u8,
    pub kind: CodeEdgeKindDto,
    pub from: CodeSiteDto,
    /// The symbol referred to; none for external, name-only and unmatched references.
    pub to: Option<CodeSiteDto>,
    /// The name the code uses for the target.
    pub target_name: String,
    /// Line of the reference in the file of `from`.
    pub line: u32,
    /// How the target was found; set exactly when `to` is.
    pub resolution: Option<CodeResolutionDto>,
    pub end: CodeEdgeEndDto,
    /// Every symbol step from the symbol asked about to this reference was matched exactly.
    pub proven: bool,
}

impl From<&Dependency> for CodeDependencyDto {
    fn from(dependency: &Dependency) -> Self {
        Self {
            depth: dependency.depth,
            kind: dependency.kind.into(),
            from: (&dependency.from).into(),
            to: dependency.to.as_ref().map(Into::into),
            target_name: dependency.target_name.clone(),
            line: dependency.line,
            resolution: dependency.resolution.map(Into::into),
            end: dependency.end.into(),
            proven: dependency.proven,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CodeDepsOutcome {
    /// The symbol was found; its references follow.
    Found,
    /// No symbol of that name or place; `symbol` is none.
    Unknown,
    /// Several symbols answer to it; `candidates` lists them and no references follow.
    Ambiguous,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CodeDepsDto {
    pub outcome: CodeDepsOutcome,
    pub symbol: Option<CodeSymbolDto>,
    pub candidates: Vec<CodeSymbolDto>,
    /// References that reach a symbol or leave the repository; by-name matches are marked.
    pub dependencies: Vec<CodeDependencyDto>,
    pub more: bool,
    /// Calls to a method of that name on a receiver of unknown type; they never count as callers.
    pub name_only: Vec<CodeDependencyDto>,
    pub name_only_more: bool,
}

impl CodeDepsDto {
    fn empty(outcome: CodeDepsOutcome) -> Self {
        Self {
            outcome,
            symbol: None,
            candidates: Vec::new(),
            dependencies: Vec::new(),
            more: false,
            name_only: Vec::new(),
            name_only_more: false,
        }
    }
}

impl From<&DepsFound> for CodeDepsDto {
    fn from(found: &DepsFound) -> Self {
        match found {
            DepsFound::Unknown => Self::empty(CodeDepsOutcome::Unknown),
            DepsFound::Ambiguous(candidates) => Self {
                candidates: candidates.iter().map(Into::into).collect(),
                ..Self::empty(CodeDepsOutcome::Ambiguous)
            },
            DepsFound::Found(found) => Self {
                symbol: Some((&found.symbol).into()),
                dependencies: found.dependencies.iter().map(Into::into).collect(),
                more: found.more,
                name_only: found.name_only.iter().map(Into::into).collect(),
                name_only_more: found.name_only_more,
                ..Self::empty(CodeDepsOutcome::Found)
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryDepsDto {
    pub repository: CodeRepositoryDto,
    pub map: CodeIndexDto,
    /// None while the repository has no map.
    pub result: Option<CodeDepsDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CodeDepsList {
    pub items: Vec<RepositoryDepsDto>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Path)]
pub(crate) struct CodeProjectPath {
    /// Id of the project.
    id: String,
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub(crate) struct ModulesParams {
    /// Name or id of the repository the cursor belongs to; needed with `after` for several.
    repository: Option<String>,
    /// The `next` of the page before.
    after: Option<String>,
    /// 1 to 200, 50 when left out.
    limit: Option<u32>,
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub(crate) struct GraphParams {
    /// Name or id of the repository to draw; needed when the project has several.
    repository: Option<String>,
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub(crate) struct SymbolsParams {
    /// Part of a name or qualified name, 3 or more characters match anywhere, at most 200.
    q: String,
    /// Only symbols of these kinds, separated by commas.
    kind: Option<String>,
    /// 1 to 200, 50 when left out.
    limit: Option<u32>,
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub(crate) struct OutlineParams {
    /// Name or id of the repository the cursor belongs to; needed with `after` for several.
    repository: Option<String>,
    /// A file or folder of the repository (`.` is the root), or the qualified name of a symbol.
    path: String,
    /// The `next` of the page of entries before.
    after: Option<String>,
    /// Entries of a folder, 1 to 200, 50 when left out.
    limit: Option<u32>,
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub(crate) struct DepsParams {
    /// A name, a qualified name or `path:line`.
    symbol: String,
    /// Id of the symbol to take when `symbol` names several, as an answer gave it.
    id: Option<i64>,
    /// `in` for what refers to it, `out` for what it refers to, `both` when left out.
    #[param(value_type = Option<CodeDirectionDto>)]
    direction: Option<String>,
    /// Only references of these kinds, separated by commas.
    kinds: Option<String>,
    /// 1 to 3, 1 when left out.
    depth: Option<u8>,
    /// References to return, 1 to 200, 50 when left out.
    limit: Option<u32>,
}

async fn scope_of(state: &ApiState, project: &str) -> Result<CodeScope, ApiError> {
    Ok(state.code_query.scope_of_path(project).await?)
}

/// The next page's `after`: the last folder, when the page was cut.
fn next_folder(found: &ModulesFound) -> Option<String> {
    found
        .more
        .then(|| found.modules.last().map(|module| module.folder.clone()))
        .flatten()
}

#[utoipa::path(
    get,
    path = "/projects/{id}/code-map",
    tag = "code-map",
    params(CodeProjectPath),
    responses(
        (status = 200, description = "The map of each repository the project's boards point to", body = CodeMapDto),
        (status = 401, body = Problem),
        (status = 404, description = "`project-not-found` or `code-repository-missing`: no board of the project points to a repository", body = Problem),
    )
)]
pub(crate) async fn get_code_map(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<CodeProjectPath>,
) -> Result<Json<CodeMapDto>, ApiError> {
    let scope = scope_of(&state, &path.id).await?;
    let maps = state.code_query.maps(&scope).await?;
    Ok(Json(CodeMapDto {
        project: scope.project.clone().unwrap_or_default(),
        repositories: maps.iter().map(Into::into).collect(),
        omitted: u32::try_from(scope.omitted).unwrap_or(u32::MAX),
    }))
}

#[utoipa::path(
    post,
    path = "/projects/{id}/code-map/index",
    tag = "code-map",
    params(CodeProjectPath),
    responses(
        (status = 202, description = "The repositories were queued; the map changes when the worker is done", body = CodeIndexRequestedDto),
        (status = 401, body = Problem),
        (status = 403, description = "`code-index-needs-person`: tokens and requests of agents cannot ask", body = Problem),
        (status = 404, description = "`project-not-found` or `code-repository-missing`", body = Problem),
    )
)]
pub(crate) async fn index_code_map(
    State(state): State<ApiState>,
    Extension(principal): Extension<Principal>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<CodeProjectPath>,
) -> Result<(StatusCode, Json<CodeIndexRequestedDto>), ApiError> {
    require_person(&principal, context, index_needs_person)?;
    let scope = scope_of(&state, &path.id).await?;
    state.code_query.request_index(&scope);
    Ok((
        StatusCode::ACCEPTED,
        Json(CodeIndexRequestedDto {
            repositories: scope.repositories.iter().map(Into::into).collect(),
        }),
    ))
}

#[utoipa::path(
    get,
    path = "/projects/{id}/code-map/modules",
    tag = "code-map",
    params(CodeProjectPath, ModulesParams),
    responses(
        (status = 200, description = "Per repository the folders by name with the files directly in them and the folders they refer to", body = CodeModuleList),
        (status = 401, body = Problem),
        (status = 404, description = "`project-not-found` or `code-repository-missing`", body = Problem),
        (status = 422, description = "`limit-invalid`, `code-repository-unknown`, `code-after-needs-repository` or a bad `after`", body = Problem),
    )
)]
pub(crate) async fn list_code_modules(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<CodeProjectPath>,
    ApiQuery(params): ApiQuery<ModulesParams>,
) -> Result<Json<CodeModuleList>, ApiError> {
    let scope = scope_of(&state, &path.id)
        .await?
        .only(params.repository.as_deref())?;
    let query = ModulesQuery::parse(params.after.as_deref(), params.limit)
        .map_err(|error| nullradix_app::code_map::invalid_query(&error))?;
    let answers = state.code_query.overview(&scope, &query).await?;
    Ok(Json(CodeModuleList {
        items: answers.iter().map(modules_dto).collect(),
    }))
}

fn modules_dto(answer: &Mapped<ModulesFound>) -> RepositoryModulesDto {
    let found = answer.found.as_ref();
    RepositoryModulesDto {
        repository: (&answer.repository).into(),
        map: answer.index.as_ref().into(),
        modules: found.map_or_default(|found| found.modules.iter().map(Into::into).collect()),
        more: found.is_some_and(|found| found.more),
        next: found.and_then(next_folder),
    }
}

#[utoipa::path(
    get,
    path = "/projects/{id}/code-map/graph",
    tag = "code-map",
    params(CodeProjectPath, GraphParams),
    responses(
        (status = 200, description = "The folders of one repository and the exact references between them, cycles split off", body = CodeGraphDto),
        (status = 401, body = Problem),
        (status = 404, description = "`project-not-found` or `code-repository-missing`", body = Problem),
        (status = 422, description = "`code-repository-unknown` or `code-graph-needs-repository`", body = Problem),
    )
)]
pub(crate) async fn code_graph(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<CodeProjectPath>,
    ApiQuery(params): ApiQuery<GraphParams>,
) -> Result<Json<CodeGraphDto>, ApiError> {
    let scope = scope_of(&state, &path.id)
        .await?
        .only(params.repository.as_deref())?;
    let answer = state.code_query.graph(&scope).await?;
    Ok(Json(CodeGraphDto::of(&answer)))
}

#[utoipa::path(
    get,
    path = "/projects/{id}/code-map/symbols",
    tag = "code-map",
    params(CodeProjectPath, SymbolsParams),
    responses(
        (status = 200, description = "Per repository the symbols whose name or qualified name contains the text, exact names first", body = CodeSymbolList),
        (status = 401, body = Problem),
        (status = 404, description = "`project-not-found` or `code-repository-missing`", body = Problem),
        (status = 422, description = "`query-empty`, `query-control`, `limit-invalid`, `code-kind-invalid`", body = Problem),
    )
)]
pub(crate) async fn find_code_symbols(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<CodeProjectPath>,
    ApiQuery(params): ApiQuery<SymbolsParams>,
) -> Result<Json<CodeSymbolList>, ApiError> {
    let scope = scope_of(&state, &path.id).await?;
    let kinds = symbol_kinds_of(params.kind.as_deref())?;
    let query = SymbolQuery::parse(&params.q, kinds, params.limit)
        .map_err(|error| nullradix_app::code_map::invalid_query(&error))?;
    let answers = state.code_query.find(&scope, &query).await?;
    Ok(Json(CodeSymbolList {
        items: answers.iter().map(symbols_dto).collect(),
    }))
}

fn symbols_dto(answer: &Mapped<SymbolsFound>) -> RepositorySymbolsDto {
    let found = answer.found.as_ref();
    RepositorySymbolsDto {
        repository: (&answer.repository).into(),
        map: answer.index.as_ref().into(),
        symbols: found.map_or_default(|found| found.symbols.iter().map(Into::into).collect()),
        more: found.is_some_and(|found| found.more),
    }
}

#[utoipa::path(
    get,
    path = "/projects/{id}/code-map/outline",
    tag = "code-map",
    params(CodeProjectPath, OutlineParams),
    responses(
        (status = 200, description = "Per repository the outline of the file, folder or symbol", body = CodeOutlineList),
        (status = 401, body = Problem),
        (status = 404, description = "`project-not-found` or `code-repository-missing`, or `code-path-unknown` when no map holds the path", body = Problem),
        (status = 422, description = "`path-empty`, `path-control`, `limit-invalid`, `code-repository-unknown` or `code-after-needs-repository`", body = Problem),
    )
)]
pub(crate) async fn code_outline(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<CodeProjectPath>,
    ApiQuery(params): ApiQuery<OutlineParams>,
) -> Result<Json<CodeOutlineList>, ApiError> {
    let scope = scope_of(&state, &path.id)
        .await?
        .only(params.repository.as_deref())?;
    let answers = state
        .code_query
        .outline(&scope, &params.path, params.after.as_deref(), params.limit)
        .await?;
    Ok(Json(CodeOutlineList {
        items: answers
            .iter()
            .map(|answer| RepositoryOutlineDto {
                repository: (&answer.repository).into(),
                map: answer.index.as_ref().into(),
                outline: answer
                    .found
                    .as_ref()
                    .map(|outline| CodeOutlineDto::of(outline, &params.path)),
            })
            .collect(),
    }))
}

#[utoipa::path(
    get,
    path = "/projects/{id}/code-map/dependencies",
    tag = "code-map",
    params(CodeProjectPath, DepsParams),
    responses(
        (status = 200, description = "Per repository what refers to the symbol and what it refers to; name-only callers are listed apart", body = CodeDepsList),
        (status = 401, body = Problem),
        (status = 404, description = "`project-not-found` or `code-repository-missing`, or `code-symbol-unknown` when no map holds the symbol", body = Problem),
        (status = 422, description = "`query-empty`, `query-control`, `limit-invalid`, `depth-invalid`, `code-direction-invalid`, `code-edge-kind-invalid`", body = Problem),
    )
)]
pub(crate) async fn code_dependencies(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<CodeProjectPath>,
    ApiQuery(params): ApiQuery<DepsParams>,
) -> Result<Json<CodeDepsList>, ApiError> {
    let scope = scope_of(&state, &path.id).await?;
    let request = DepsRequest {
        symbol: &params.symbol,
        pick: params.id.map(SymbolId::new),
        direction: direction_of(params.direction.as_deref())?,
        kinds: edge_kinds_of(params.kinds.as_deref())?,
        depth: params.depth,
        limit: params.limit,
    };
    let answers = state.code_query.dependencies(&scope, &request).await?;
    Ok(Json(CodeDepsList {
        items: answers
            .iter()
            .map(|answer| RepositoryDepsDto {
                repository: (&answer.repository).into(),
                map: answer.index.as_ref().into(),
                result: answer.found.as_ref().map(Into::into),
            })
            .collect(),
    }))
}

#[cfg(test)]
pub(crate) mod fixture;
#[cfg(test)]
mod tests;
