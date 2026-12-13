//! The code map: what a repository's files define and how the definitions refer to each other.

use std::fmt::Write as _;

use sha2::{Digest, Sha256};
use strum::{EnumIter, EnumString, IntoStaticStr};

use crate::{Id, Repository, TextError, Timestamp, Version, required_text, utf16_prefix};

/// Files of one repository the map holds at most; a change needs a new `SCAN_RULES_VERSION`.
pub const CODE_FILES_MAX: usize = 20_000;
/// Largest file in bytes the map parses; a change needs a new `SCAN_RULES_VERSION`.
pub const CODE_FILE_BYTES_MAX: u64 = 1024 * 1024;
/// Symbols one file yields at most.
pub const SYMBOLS_PER_FILE_MAX: usize = 10_000;
/// References one file yields at most.
pub const EDGES_PER_FILE_MAX: usize = 50_000;
pub const SYMBOL_NAME_MAX: usize = 500;
pub const QUALIFIED_NAME_MAX: usize = 1000;
pub const SIGNATURE_MAX: usize = 300;
pub const DOC_LINE_MAX: usize = 300;
pub const CODE_ERROR_MAX: usize = 2000;
pub const CODE_PATH_MAX: usize = 1000;
/// Longest part of an index stamp; the columns check the same bound.
const INDEX_STAMP_MAX: usize = 300;
pub const CODE_QUERY_MAX: usize = 200;
pub const CODE_LIMIT_DEFAULT: u32 = 50;
pub const CODE_LIMIT_MAX: u32 = 200;
pub const CODE_DEPTH_MAX: u8 = 3;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CodeMapError {
    #[error("the root {0}")]
    Root(TextError),
    #[error("the query {0}")]
    Query(TextError),
    #[error("the query has control characters")]
    QueryControl,
    #[error("the path {0}")]
    Path(TextError),
    #[error("the path has control characters")]
    PathControl,
    #[error("the folder to continue after {0}")]
    After(TextError),
    #[error("the folder to continue after has control characters")]
    AfterControl,
    #[error("the limit is a number from 1 to {CODE_LIMIT_MAX}")]
    Limit,
    #[error("the depth is a number from 1 to {CODE_DEPTH_MAX}")]
    Depth,
    #[error("the repository is being indexed already")]
    AlreadyIndexing,
    #[error("the parsed file is invalid: {0}")]
    Invalid(&'static str),
}

/// A language the map parses; JSX files are JavaScript.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, IntoStaticStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum CodeLanguage {
    Rust,
    #[strum(serialize = "typescript")]
    TypeScript,
    Tsx,
    #[strum(serialize = "javascript")]
    JavaScript,
    #[strum(serialize = "csharp")]
    CSharp,
    Python,
}

/// Languages whose references and definitions may match each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CodeFamily {
    Rust,
    /// TypeScript, TSX and JavaScript.
    Script,
    CSharp,
    Python,
}

impl CodeLanguage {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }

    /// The language of a file by its extension; a change needs a new `SCAN_RULES_VERSION`.
    #[must_use]
    pub fn of_path(path: &str) -> Option<Self> {
        let name = path.rsplit('/').next().unwrap_or(path);
        if name.ends_with(".d.ts") || name.ends_with(".d.mts") || name.ends_with(".d.cts") {
            return None;
        }
        let (_, extension) = name.rsplit_once('.')?;
        match extension.to_ascii_lowercase().as_str() {
            "rs" => Some(Self::Rust),
            "ts" | "mts" | "cts" => Some(Self::TypeScript),
            "tsx" => Some(Self::Tsx),
            "js" | "jsx" | "mjs" | "cjs" => Some(Self::JavaScript),
            "cs" => Some(Self::CSharp),
            "py" => Some(Self::Python),
            _ => None,
        }
    }

    #[must_use]
    pub const fn family(self) -> CodeFamily {
        match self {
            Self::Rust => CodeFamily::Rust,
            Self::TypeScript | Self::Tsx | Self::JavaScript => CodeFamily::Script,
            Self::CSharp => CodeFamily::CSharp,
            Self::Python => CodeFamily::Python,
        }
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, IntoStaticStr, EnumString, EnumIter,
)]
#[strum(serialize_all = "kebab-case")]
pub enum SymbolKind {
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

impl SymbolKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }

    pub fn parse(text: &str) -> Result<Self, CodeMapError> {
        text.parse()
            .map_err(|_| CodeMapError::Invalid("unknown symbol kind"))
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, IntoStaticStr, EnumString, EnumIter,
)]
#[strum(serialize_all = "kebab-case")]
pub enum EdgeKind {
    Imports,
    Calls,
    Extends,
    Implements,
    UsesType,
}

impl EdgeKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }

    pub fn parse(text: &str) -> Result<Self, CodeMapError> {
        text.parse()
            .map_err(|_| CodeMapError::Invalid("unknown edge kind"))
    }
}

/// Where a reference ends once it is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum EdgeEnd {
    /// A symbol of the repository.
    Symbol,
    /// A package or path outside the repository.
    External,
    /// A method called on a receiver of unknown type, known by its bare name only.
    NameOnly,
    /// Meant for a symbol of the repository, none found.
    Unmatched,
}

impl EdgeEnd {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }

    /// From the stored match mode, 0 to 2; a reference with a target is a symbol whatever its mode.
    pub fn of_mode(mode: i64, has_target: bool) -> Result<Self, CodeMapError> {
        match (has_target, mode) {
            (true, _) => Ok(Self::Symbol),
            (false, 0) => Ok(Self::Unmatched),
            (false, 1) => Ok(Self::External),
            (false, 2) => Ok(Self::NameOnly),
            (false, _) => Err(CodeMapError::Invalid("unknown match mode")),
        }
    }
}

/// How an edge found its target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum Resolution {
    Exact,
    ByName,
}

impl Resolution {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }

    pub fn parse(text: &str) -> Result<Self, CodeMapError> {
        text.parse()
            .map_err(|_| CodeMapError::Invalid("unknown resolution"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum IndexState {
    Idle,
    Indexing,
    Failed,
}

impl IndexState {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }

    pub fn parse(text: &str) -> Result<Self, CodeMapError> {
        text.parse()
            .map_err(|_| CodeMapError::Invalid("unknown index state"))
    }
}

/// Direction of a dependency lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum Direction {
    /// What refers to the symbol.
    In,
    /// What the symbol refers to.
    Out,
    Both,
}

impl Direction {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }

    pub fn parse(text: &str) -> Result<Self, CodeMapError> {
        text.parse()
            .map_err(|_| CodeMapError::Invalid("unknown direction"))
    }
}

macro_rules! row_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(i64);

        impl $name {
            #[must_use]
            pub const fn new(value: i64) -> Self {
                Self(value)
            }

            #[must_use]
            pub const fn value(self) -> i64 {
                self.0
            }
        }
    };
}

row_id!(
    /// Row id of a code index.
    CodeIndexId
);
row_id!(
    /// Row id of an indexed symbol.
    SymbolId
);
row_id!(
    /// Row id of an indexed reference.
    EdgeId
);

/// What an index holds, counted from its rows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IndexCounts {
    pub files: u64,
    pub symbols: u64,
    pub edges: u64,
    pub skipped: u64,
}

/// What a complete run stood on; a later start compares it with the checkout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexStamp {
    /// The state of the checkout the run started from.
    pub fingerprint: String,
    /// The extractor versions the run parsed with.
    pub extractors: String,
}

impl IndexStamp {
    /// None when a part is empty or too long to be stored.
    #[must_use]
    pub fn new(fingerprint: &str, extractors: &str) -> Option<Self> {
        let fits = |text: &str| (1..=INDEX_STAMP_MAX).contains(&text.chars().count());
        (fits(fingerprint) && fits(extractors)).then(|| Self {
            fingerprint: fingerprint.to_owned(),
            extractors: extractors.to_owned(),
        })
    }
}

/// Every field of a stored code index, for persistence adapters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeIndexRecord {
    pub id: CodeIndexId,
    pub repository: Id<Repository>,
    pub root: String,
    pub commit: Option<String>,
    pub state: IndexState,
    pub last_error: Option<String>,
    pub indexed_at: Option<Timestamp>,
    pub counts: IndexCounts,
    /// Set when a run ends well; every claim clears it.
    pub stamp: Option<IndexStamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub version: Version,
}

/// An index before it is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCodeIndex {
    pub repository: Id<Repository>,
    pub root: String,
    pub created_at: Timestamp,
}

/// The map of one repository's main checkout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeIndex(CodeIndexRecord);

impl CodeIndex {
    pub fn initial(
        repository: Id<Repository>,
        root: &str,
        now: Timestamp,
    ) -> Result<NewCodeIndex, CodeMapError> {
        let root = required_text(root, CODE_PATH_MAX).map_err(CodeMapError::Root)?;
        Ok(NewCodeIndex {
            repository,
            root: root.to_owned(),
            created_at: now,
        })
    }

    #[must_use]
    pub const fn restore(record: CodeIndexRecord) -> Self {
        Self(record)
    }

    #[must_use]
    pub const fn record(&self) -> &CodeIndexRecord {
        &self.0
    }

    #[must_use]
    pub const fn id(&self) -> CodeIndexId {
        self.0.id
    }

    #[must_use]
    pub const fn repository(&self) -> Id<Repository> {
        self.0.repository
    }

    #[must_use]
    pub fn root(&self) -> &str {
        &self.0.root
    }

    #[must_use]
    pub const fn state(&self) -> IndexState {
        self.0.state
    }

    #[must_use]
    pub const fn version(&self) -> Version {
        self.0.version
    }

    #[must_use]
    pub const fn counts(&self) -> IndexCounts {
        self.0.counts
    }

    /// Whether the index was built from another folder than `root`.
    #[must_use]
    pub fn is_elsewhere(&self, root: &str) -> bool {
        self.0.root != root.trim()
    }

    /// The index taken for one indexing run; refused while a run holds it.
    pub fn claimed(&self, root: &str, now: Timestamp) -> Result<Self, CodeMapError> {
        if self.0.state == IndexState::Indexing {
            return Err(CodeMapError::AlreadyIndexing);
        }
        let root = required_text(root, CODE_PATH_MAX).map_err(CodeMapError::Root)?;
        let mut next = self.0.clone();
        if next.root != root {
            root.clone_into(&mut next.root);
            next.commit = None;
            next.indexed_at = None;
            next.counts = IndexCounts::default();
        }
        next.state = IndexState::Indexing;
        next.last_error = None;
        next.stamp = None;
        next.updated_at = changed_at(self.0.updated_at, now);
        next.version = next.version.next();
        Ok(Self(next))
    }

    /// Whether the last run ended well on `root` and stood on exactly `stamp`.
    #[must_use]
    pub fn is_unchanged(&self, root: &str, stamp: &IndexStamp) -> bool {
        self.0.state == IndexState::Idle
            && !self.is_elsewhere(root)
            && self.0.stamp.as_ref() == Some(stamp)
    }

    /// The index after a run that ended well, with what the run stood on when that is known.
    #[must_use]
    pub fn finished(
        &self,
        commit: Option<&str>,
        counts: IndexCounts,
        stamp: Option<IndexStamp>,
        now: Timestamp,
    ) -> Self {
        let mut next = self.0.clone();
        next.state = IndexState::Idle;
        next.stamp = stamp;
        next.commit = commit.map(str::to_owned);
        next.last_error = None;
        next.indexed_at = Some(now);
        next.counts = counts;
        next.updated_at = changed_at(self.0.updated_at, now);
        next.version = next.version.next();
        Self(next)
    }

    /// The index after a run that failed; what it held stays.
    #[must_use]
    pub fn failed(&self, error: &str, counts: IndexCounts, now: Timestamp) -> Self {
        let mut next = self.0.clone();
        next.state = IndexState::Failed;
        next.last_error = Some(utf16_prefix(error.trim(), CODE_ERROR_MAX));
        next.counts = counts;
        next.stamp = None;
        next.updated_at = changed_at(self.0.updated_at, now);
        next.version = next.version.next();
        Self(next)
    }

    /// An index found indexing at start: the daemon that held it is gone.
    #[must_use]
    pub fn interrupted(&self, now: Timestamp) -> Self {
        self.failed("indexing was interrupted by a restart", self.0.counts, now)
    }
}

/// A change time after `before` even when the clock stepped back; the web watches it move.
fn changed_at(before: Timestamp, now: Timestamp) -> Timestamp {
    now.max(Timestamp::from_millis(before.as_millis().saturating_add(1)))
}

/// The text cut to `max` characters, so a stored column never exceeds its bound.
#[must_use]
pub fn clamp_chars(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// Hex SHA-256 of the source bytes of a symbol, the fingerprint of a code link to it.
#[must_use]
pub fn symbol_body_hash(source: &[u8]) -> String {
    Sha256::digest(source)
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

/// Whether the text is a hash as [`symbol_body_hash`] writes it.
#[must_use]
pub fn is_hex_hash(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// One definition found in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedSymbol {
    pub kind: SymbolKind,
    pub name: String,
    pub qualified_name: String,
    /// Position of the parent in the symbols of the file; parents come first.
    pub parent: Option<usize>,
    pub start_line: u32,
    pub end_line: u32,
    pub signature: String,
    pub doc: String,
    /// Hex SHA-256 of the source bytes of the whole definition.
    pub body_hash: String,
}

/// One reference found in a file, still unresolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedEdge {
    /// Position of the referring symbol in the symbols of the file.
    pub from: usize,
    pub kind: EdgeKind,
    /// The name looked up when the exact path is unknown; a path when no name may match.
    pub target_name: String,
    /// Qualified name of the target when the file tells where it lives, or several joined by `|`.
    pub target_path: Option<String>,
    pub line: u32,
}

/// What a parser makes of one file; the first symbol is the file's module.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedFile {
    pub symbols: Vec<ParsedSymbol>,
    pub edges: Vec<ParsedEdge>,
    /// Whether symbols or references beyond the limits of a file were dropped.
    pub truncated: bool,
}

impl ParsedFile {
    /// Checks what a store relies on: bounds, order and positions.
    pub fn validate(&self) -> Result<(), CodeMapError> {
        if self.symbols.len() > SYMBOLS_PER_FILE_MAX || self.edges.len() > EDGES_PER_FILE_MAX {
            return Err(CodeMapError::Invalid("too many symbols or references"));
        }
        for (position, symbol) in self.symbols.iter().enumerate() {
            let named = !symbol.name.is_empty()
                && symbol.name.chars().count() <= SYMBOL_NAME_MAX
                && !symbol.qualified_name.is_empty()
                && symbol.qualified_name.chars().count() <= QUALIFIED_NAME_MAX;
            if !named {
                return Err(CodeMapError::Invalid("symbol name out of bounds"));
            }
            if symbol.signature.chars().count() > SIGNATURE_MAX
                || symbol.doc.chars().count() > DOC_LINE_MAX
            {
                return Err(CodeMapError::Invalid("signature or doc out of bounds"));
            }
            if !is_hex_hash(&symbol.body_hash) {
                return Err(CodeMapError::Invalid("body hash is not a SHA-256"));
            }
            if symbol.start_line == 0 || symbol.end_line < symbol.start_line {
                return Err(CodeMapError::Invalid("symbol lines out of order"));
            }
            if symbol.parent.is_some_and(|parent| parent >= position) {
                return Err(CodeMapError::Invalid("parent does not come first"));
            }
        }
        for edge in &self.edges {
            if edge.from >= self.symbols.len() {
                return Err(CodeMapError::Invalid("reference from an unknown symbol"));
            }
            let named = !edge.target_name.is_empty()
                && edge.target_name.chars().count() <= SYMBOL_NAME_MAX
                && edge
                    .target_path
                    .as_ref()
                    .is_none_or(|path| path.chars().count() <= QUALIFIED_NAME_MAX);
            if !named || edge.line == 0 {
                return Err(CodeMapError::Invalid("reference out of bounds"));
            }
        }
        Ok(())
    }
}

/// A file ready to be stored with what was found in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedFile {
    /// Relative to the root with forward slashes.
    pub path: String,
    pub language: CodeLanguage,
    /// Hex SHA-256 of the content.
    pub hash: String,
    pub size: u64,
    pub parsed: ParsedFile,
}

impl IndexedFile {
    pub fn validate(&self) -> Result<(), CodeMapError> {
        if self.path.is_empty() || self.path.chars().count() > CODE_PATH_MAX {
            return Err(CodeMapError::Invalid("path out of bounds"));
        }
        if !is_hex_hash(&self.hash) {
            return Err(CodeMapError::Invalid("hash is not a SHA-256"));
        }
        self.parsed.validate()
    }
}

/// A symbol as the lookups and the resolution see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolRef {
    pub id: SymbolId,
    pub kind: SymbolKind,
    /// Language of the file the symbol is in.
    pub language: CodeLanguage,
    pub name: String,
    pub qualified_name: String,
}

/// Where a symbol is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolSite {
    pub id: SymbolId,
    pub kind: SymbolKind,
    pub qualified_name: String,
    pub path: String,
    pub line: u32,
}

/// A symbol a search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundSymbol {
    pub site: SymbolSite,
    pub name: String,
    pub end_line: u32,
    pub signature: String,
    pub doc: String,
}

/// A search for symbols by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolQuery {
    pub text: String,
    pub kinds: Vec<SymbolKind>,
    pub limit: u32,
}

impl SymbolQuery {
    pub fn parse(
        text: &str,
        kinds: Vec<SymbolKind>,
        limit: Option<u32>,
    ) -> Result<Self, CodeMapError> {
        let text = query_text(text)?;
        Ok(Self {
            text: text.to_owned(),
            kinds,
            limit: checked_limit(limit)?,
        })
    }
}

/// The trimmed text of a symbol query; a name never holds a control character.
pub(crate) fn query_text(text: &str) -> Result<&str, CodeMapError> {
    let text = required_text(text, CODE_QUERY_MAX).map_err(CodeMapError::Query)?;
    if text.chars().any(char::is_control) {
        return Err(CodeMapError::QueryControl);
    }
    Ok(text)
}

pub(crate) fn checked_limit(limit: Option<u32>) -> Result<u32, CodeMapError> {
    match limit {
        None => Ok(CODE_LIMIT_DEFAULT),
        Some(limit) if (1..=CODE_LIMIT_MAX).contains(&limit) => Ok(limit),
        Some(_) => Err(CodeMapError::Limit),
    }
}

/// A lookup of what refers to a symbol or what it refers to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DepsQuery {
    pub symbol: SymbolId,
    pub direction: Direction,
    pub kinds: Vec<EdgeKind>,
    pub depth: u8,
    pub limit: u32,
}

impl DepsQuery {
    /// The depth and the limit of a lookup, checked and given their defaults.
    pub fn bounds(depth: Option<u8>, limit: Option<u32>) -> Result<(u8, u32), CodeMapError> {
        let depth = match depth {
            None => 1,
            Some(depth) if (1..=CODE_DEPTH_MAX).contains(&depth) => depth,
            Some(_) => return Err(CodeMapError::Depth),
        };
        Ok((depth, checked_limit(limit)?))
    }

    pub fn parse(
        symbol: SymbolId,
        direction: Direction,
        kinds: Vec<EdgeKind>,
        depth: Option<u8>,
        limit: Option<u32>,
    ) -> Result<Self, CodeMapError> {
        let (depth, limit) = Self::bounds(depth, limit)?;
        Ok(Self {
            symbol,
            direction,
            kinds,
            depth,
            limit,
        })
    }
}

/// One reference between two symbols, found `depth` steps from the one asked about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependency {
    pub depth: u8,
    pub kind: EdgeKind,
    pub from: SymbolSite,
    /// None when the reference leaves the repository or could not be matched.
    pub to: Option<SymbolSite>,
    pub target_name: String,
    /// Line of the reference in the file of `from`.
    pub line: u32,
    pub resolution: Option<Resolution>,
    /// Where the reference ends; a symbol exactly when `to` is set.
    pub end: EdgeEnd,
    /// Every symbol step to this reference was exact; a name-only call is never proven.
    pub proven: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repository() -> Id<Repository> {
        Id::from_uuid(uuid::Uuid::from_u128(1))
    }

    fn index() -> CodeIndex {
        CodeIndex::restore(CodeIndexRecord {
            id: CodeIndexId::new(1),
            repository: repository(),
            root: "/work/arches".to_owned(),
            commit: Some("abc".to_owned()),
            state: IndexState::Idle,
            last_error: None,
            indexed_at: Some(Timestamp::from_millis(5)),
            counts: IndexCounts {
                files: 3,
                symbols: 9,
                edges: 12,
                skipped: 1,
            },
            stamp: None,
            created_at: Timestamp::from_millis(1),
            updated_at: Timestamp::from_millis(5),
            version: Version::from_stored(4),
        })
    }

    fn symbol(name: &str) -> ParsedSymbol {
        ParsedSymbol {
            kind: SymbolKind::Function,
            name: name.to_owned(),
            qualified_name: format!("a::{name}"),
            parent: None,
            start_line: 1,
            end_line: 2,
            signature: String::new(),
            doc: String::new(),
            body_hash: symbol_body_hash(name.as_bytes()),
        }
    }

    #[test]
    fn languages_follow_the_extension_and_skip_declaration_files() {
        let language = CodeLanguage::of_path;
        assert_eq!(language("src/lib.rs"), Some(CodeLanguage::Rust));
        assert_eq!(language("a/b.TS"), Some(CodeLanguage::TypeScript));
        assert_eq!(language("a/b.mts"), Some(CodeLanguage::TypeScript));
        assert_eq!(language("a/b.tsx"), Some(CodeLanguage::Tsx));
        for path in ["a.js", "a.jsx", "a.mjs", "a.cjs"] {
            assert_eq!(language(path), Some(CodeLanguage::JavaScript));
        }
        assert_eq!(language("dist/types.d.ts"), None);
        assert_eq!(language("a/README.md"), None);
        assert_eq!(language("Makefile"), None);
        assert_eq!(
            language("src/Billing/Biller.cs"),
            Some(CodeLanguage::CSharp)
        );
        assert_eq!(language("app/Models.CS"), Some(CodeLanguage::CSharp));
        assert_eq!(language("app/models.py"), Some(CodeLanguage::Python));
        assert_eq!(language("app/models.pyi"), None);
        assert_eq!(language("app/models.pyc"), None);
        assert_eq!(CodeLanguage::Tsx.family(), CodeFamily::Script);
        assert_eq!(CodeLanguage::TypeScript.family(), CodeFamily::Script);
        assert_eq!(CodeLanguage::JavaScript.family(), CodeFamily::Script);
        assert_eq!(CodeLanguage::Rust.family(), CodeFamily::Rust);
        assert_eq!(CodeLanguage::CSharp.family(), CodeFamily::CSharp);
        assert_eq!(CodeLanguage::Python.family(), CodeFamily::Python);
    }

    #[test]
    fn names_round_trip_in_kebab_case() {
        assert_eq!(EdgeKind::UsesType.as_str(), "uses-type");
        assert_eq!(EdgeKind::parse("uses-type"), Ok(EdgeKind::UsesType));
        assert_eq!(Resolution::ByName.as_str(), "by-name");
        assert_eq!(SymbolKind::parse("impl"), Ok(SymbolKind::Impl));
        assert_eq!(IndexState::parse("indexing"), Ok(IndexState::Indexing));
        assert_eq!(Direction::parse("both"), Ok(Direction::Both));
        assert_eq!(CodeLanguage::TypeScript.as_str(), "typescript");
        assert_eq!(CodeLanguage::CSharp.as_str(), "csharp");
        assert_eq!(CodeLanguage::Python.as_str(), "python");
        assert_eq!("csharp".parse(), Ok(CodeLanguage::CSharp));
        assert_eq!("python".parse(), Ok(CodeLanguage::Python));
        assert!(SymbolKind::parse("field").is_err());
        assert!(EdgeKind::parse("reads").is_err());
        assert!(Resolution::parse("guess").is_err());
        assert!(IndexState::parse("busy").is_err());
        assert!(Direction::parse("up").is_err());
    }

    #[test]
    fn a_reference_ends_by_its_target_and_its_match_mode() {
        assert_eq!(EdgeEnd::of_mode(0, true), Ok(EdgeEnd::Symbol));
        assert_eq!(EdgeEnd::of_mode(2, true), Ok(EdgeEnd::Symbol));
        assert_eq!(EdgeEnd::of_mode(0, false), Ok(EdgeEnd::Unmatched));
        assert_eq!(EdgeEnd::of_mode(1, false), Ok(EdgeEnd::External));
        assert_eq!(EdgeEnd::of_mode(2, false), Ok(EdgeEnd::NameOnly));
        assert!(EdgeEnd::of_mode(3, false).is_err());
        assert_eq!(EdgeEnd::NameOnly.as_str(), "name-only");
        assert_eq!("external".parse(), Ok(EdgeEnd::External));
    }

    #[test]
    fn a_claim_marks_the_run_and_refuses_a_second_one() {
        let now = Timestamp::from_millis(10);
        let claimed = index().claimed("/work/arches", now).unwrap();
        assert_eq!(claimed.state(), IndexState::Indexing);
        assert_eq!(claimed.version(), Version::from_stored(5));
        assert_eq!(claimed.counts().files, 3);
        assert_eq!(
            claimed.claimed("/work/arches", now),
            Err(CodeMapError::AlreadyIndexing)
        );
    }

    #[test]
    fn a_claim_from_another_folder_starts_from_nothing() {
        let claimed = index()
            .claimed(" /work/moved ", Timestamp::from_millis(10))
            .unwrap();
        assert_eq!(claimed.root(), "/work/moved");
        assert_eq!(claimed.record().commit, None);
        assert_eq!(claimed.record().indexed_at, None);
        assert_eq!(claimed.counts(), IndexCounts::default());
        assert!(index().is_elsewhere("/work/moved"));
        assert!(!index().is_elsewhere(" /work/arches "));
        assert_eq!(
            index().claimed(" ", Timestamp::from_millis(10)),
            Err(CodeMapError::Root(TextError::Empty))
        );
        assert_eq!(
            CodeIndex::initial(repository(), &"a".repeat(1001), Timestamp::from_millis(1)),
            Err(CodeMapError::Root(TextError::TooLong(1000)))
        );
    }

    #[test]
    fn finishing_and_failing_record_the_outcome() {
        let now = Timestamp::from_millis(20);
        let claimed = index().claimed("/work/arches", now).unwrap();
        let counts = IndexCounts {
            files: 5,
            symbols: 6,
            edges: 7,
            skipped: 8,
        };
        let done = claimed.finished(Some("def"), counts, None, now);
        assert_eq!(done.state(), IndexState::Idle);
        assert_eq!(done.record().commit.as_deref(), Some("def"));
        assert_eq!(done.record().indexed_at, Some(now));
        assert_eq!(done.counts(), counts);
        assert_eq!(done.version(), Version::from_stored(6));
        let failed = claimed.failed(&"e".repeat(2500), counts, now);
        assert_eq!(failed.state(), IndexState::Failed);
        assert_eq!(
            failed.record().last_error.as_ref().map(String::len),
            Some(2000)
        );
        let restarted = claimed.interrupted(now);
        assert_eq!(restarted.state(), IndexState::Failed);
        assert!(
            restarted
                .record()
                .last_error
                .as_deref()
                .unwrap()
                .contains("restart")
        );
        assert!(restarted.claimed("/work/arches", now).is_ok());
    }

    #[test]
    fn every_change_moves_the_change_time_on_even_when_the_clock_steps_back() {
        let before = index().record().updated_at;
        let back = Timestamp::from_millis(before.as_millis() - 3);
        let claimed = index().claimed("/work/arches", back).unwrap();
        let failed = claimed.failed("disk full", IndexCounts::default(), back);
        let again = failed.claimed("/work/arches", back).unwrap().failed(
            "disk full",
            IndexCounts::default(),
            back,
        );
        let done = again.finished(None, IndexCounts::default(), None, back);
        let times: Vec<i64> = [&claimed, &failed, &again, &done]
            .iter()
            .map(|index| index.record().updated_at.as_millis())
            .collect();
        assert_eq!(times, [6, 7, 9, 10]);
        // a clock that runs on is taken as it is
        let later = Timestamp::from_millis(500);
        assert_eq!(
            index()
                .claimed("/work/arches", later)
                .unwrap()
                .record()
                .updated_at,
            later
        );
    }

    #[test]
    fn only_an_idle_index_on_the_same_folder_and_stamp_is_unchanged() {
        let now = Timestamp::from_millis(20);
        let stamp = IndexStamp::new("c1|10|99", "rust=1").unwrap();
        let run = index().claimed("/work/arches", now).unwrap();
        let done = run.finished(None, IndexCounts::default(), Some(stamp.clone()), now);
        assert!(done.is_unchanged("/work/arches", &stamp));
        assert!(done.is_unchanged(" /work/arches ", &stamp));
        assert!(!done.is_unchanged("/work/moved", &stamp));
        let other_state = IndexStamp::new("c2|10|99", "rust=1").unwrap();
        assert!(!done.is_unchanged("/work/arches", &other_state));
        let other_extractors = IndexStamp::new("c1|10|99", "rust=2").unwrap();
        assert!(!done.is_unchanged("/work/arches", &other_extractors));
        assert!(!index().is_unchanged("/work/arches", &stamp));
        // a run under way, a failed one and an interrupted one stand on nothing
        let claimed = done.claimed("/work/arches", now).unwrap();
        assert_eq!(claimed.record().stamp, None);
        let failed = done.failed("x", IndexCounts::default(), now);
        assert!(!failed.is_unchanged("/work/arches", &stamp));
        assert_eq!(failed.record().stamp, None);
        let restarted = claimed.interrupted(now);
        assert_eq!(restarted.record().stamp, None);
        // only a finish carries a stamp, and without one the index stands on nothing
        let unstamped = claimed.finished(None, IndexCounts::default(), None, now);
        assert!(!unstamped.is_unchanged("/work/arches", &stamp));
    }

    #[test]
    fn a_stamp_needs_both_parts_and_fits_its_columns() {
        assert!(IndexStamp::new("", "rust=1").is_none());
        assert!(IndexStamp::new("c1", "").is_none());
        let long = "x".repeat(INDEX_STAMP_MAX);
        assert!(IndexStamp::new(&long, &long).is_some());
        assert!(IndexStamp::new(&format!("{long}x"), "rust=1").is_none());
        assert!(IndexStamp::new("c1", &format!("{long}x")).is_none());
    }

    #[test]
    fn a_parsed_file_is_checked_for_what_the_store_relies_on() {
        let mut file = ParsedFile {
            symbols: vec![symbol("a"), symbol("b")],
            edges: vec![ParsedEdge {
                from: 1,
                kind: EdgeKind::Calls,
                target_name: "a".to_owned(),
                target_path: Some("a::a".to_owned()),
                line: 3,
            }],
            truncated: false,
        };
        assert_eq!(file.validate(), Ok(()));
        file.symbols[1].parent = Some(1);
        assert!(file.validate().is_err());
        file.symbols[1].parent = Some(0);
        assert_eq!(file.validate(), Ok(()));
        file.symbols[0].end_line = 0;
        assert!(file.validate().is_err());
        file.symbols[0].end_line = 2;
        file.symbols[0].signature = "s".repeat(301);
        assert!(file.validate().is_err());
        file.symbols[0].signature = "s".repeat(300);
        assert_eq!(file.validate(), Ok(()));
        file.symbols[0].name = String::new();
        assert!(file.validate().is_err());
        file.symbols[0].name = "a".to_owned();
        file.edges[0].from = 2;
        assert!(file.validate().is_err());
        file.edges[0].from = 0;
        file.edges[0].line = 0;
        assert!(file.validate().is_err());
        file.edges[0].line = 1;
        file.edges[0].target_path = Some("p".repeat(1001));
        assert!(file.validate().is_err());
    }

    #[test]
    fn a_file_holds_at_most_the_symbols_and_references_the_limits_allow() {
        let mut file = ParsedFile {
            symbols: vec![symbol("a"); SYMBOLS_PER_FILE_MAX],
            ..ParsedFile::default()
        };
        assert_eq!(file.validate(), Ok(()));
        file.symbols.push(symbol("a"));
        assert!(file.validate().is_err());
        let edge = ParsedEdge {
            from: 0,
            kind: EdgeKind::Calls,
            target_name: "a".to_owned(),
            target_path: None,
            line: 1,
        };
        let file = ParsedFile {
            symbols: vec![symbol("a")],
            edges: vec![edge; EDGES_PER_FILE_MAX + 1],
            truncated: false,
        };
        assert!(file.validate().is_err());
    }

    #[test]
    fn an_indexed_file_needs_a_path_and_a_sha256() {
        let file = IndexedFile {
            path: "src/lib.rs".to_owned(),
            language: CodeLanguage::Rust,
            hash: "a".repeat(64),
            size: 10,
            parsed: ParsedFile::default(),
        };
        assert_eq!(file.validate(), Ok(()));
        let mut bad = file.clone();
        bad.hash = "g".repeat(64);
        assert!(bad.validate().is_err());
        bad.hash = "a".repeat(63);
        assert!(bad.validate().is_err());
        bad = file.clone();
        bad.path = String::new();
        assert!(bad.validate().is_err());
        bad.path = "p".repeat(1001);
        assert!(bad.validate().is_err());
    }

    #[test]
    fn a_symbol_needs_the_sha256_of_its_source_as_body_hash() {
        assert_eq!(
            symbol_body_hash(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_ne!(
            symbol_body_hash(b"fn a() {}"),
            symbol_body_hash(b"fn a() { }")
        );
        let mut file = ParsedFile {
            symbols: vec![symbol("a")],
            ..ParsedFile::default()
        };
        assert_eq!(file.validate(), Ok(()));
        for bad in ["", "g".repeat(64).as_str(), "a".repeat(63).as_str()] {
            bad.clone_into(&mut file.symbols[0].body_hash);
            assert!(file.validate().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_query_with_a_control_character_is_refused() {
        for text in ["abc\0def", "a\0", "a\tb", "a\nb", "x\u{7f}", "x\u{85}y"] {
            assert_eq!(
                SymbolQuery::parse(text, Vec::new(), None),
                Err(CodeMapError::QueryControl),
                "{text:?}"
            );
        }
        // white space around the text is trimmed before the check
        let query = SymbolQuery::parse("\t Card\n", Vec::new(), None).unwrap();
        assert_eq!(query.text, "Card");
    }

    #[test]
    fn queries_are_bounded_as_field_problems() {
        assert_eq!(
            SymbolQuery::parse(" ", Vec::new(), None),
            Err(CodeMapError::Query(TextError::Empty))
        );
        assert_eq!(
            SymbolQuery::parse(&"q".repeat(201), Vec::new(), None),
            Err(CodeMapError::Query(TextError::TooLong(200)))
        );
        assert_eq!(
            SymbolQuery::parse("x", Vec::new(), Some(0)),
            Err(CodeMapError::Limit)
        );
        assert_eq!(
            SymbolQuery::parse("x", Vec::new(), Some(201)),
            Err(CodeMapError::Limit)
        );
        let query = SymbolQuery::parse(" Card ", vec![SymbolKind::Class], Some(200)).unwrap();
        assert_eq!((query.text.as_str(), query.limit), ("Card", 200));
        assert_eq!(
            SymbolQuery::parse("x", Vec::new(), None).unwrap().limit,
            CODE_LIMIT_DEFAULT
        );
        let symbol = SymbolId::new(1);
        assert_eq!(
            DepsQuery::parse(symbol, Direction::In, Vec::new(), Some(0), None),
            Err(CodeMapError::Depth)
        );
        assert_eq!(
            DepsQuery::parse(symbol, Direction::In, Vec::new(), Some(4), None),
            Err(CodeMapError::Depth)
        );
        assert_eq!(
            DepsQuery::parse(symbol, Direction::In, Vec::new(), None, Some(201)),
            Err(CodeMapError::Limit)
        );
        let query = DepsQuery::parse(
            symbol,
            Direction::Both,
            vec![EdgeKind::Calls],
            Some(3),
            None,
        )
        .unwrap();
        assert_eq!((query.depth, query.limit), (3, CODE_LIMIT_DEFAULT));
        assert_eq!(
            DepsQuery::parse(symbol, Direction::Out, Vec::new(), None, None)
                .unwrap()
                .depth,
            1
        );
    }

    #[test]
    fn text_is_cut_by_characters() {
        assert_eq!(clamp_chars("abcdef", 3), "abc");
        assert_eq!(clamp_chars("\u{1f600}\u{1f600}", 1), "\u{1f600}");
        assert_eq!(clamp_chars("ab", 5), "ab");
    }
}
