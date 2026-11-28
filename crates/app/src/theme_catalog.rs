//! Theme catalogs: sources the person added, the themes they offer and installing one.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use async_trait::async_trait;
use futures_util::StreamExt;
use nullradix_domain::{
    Availability, CatalogEntry, CatalogError, CatalogKey, CatalogPreview, CatalogSource,
    CatalogUrl, EntryDraft, KeyError, MAX_INDEX_BYTES, MAX_INDEX_ENTRIES, MAX_PACKAGE_BYTES,
    MAX_SIGNATURE_BYTES, MAX_SOURCES, Reach, SignatureError, SourceId, THEME_ID_MAX, ThemeId,
    Timestamp, Version, verify_file,
};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::flights::Flights;
use crate::themes::{Installed, Origin, ThemeService};
use crate::{AppError, Change, ChangeSignal, Clock, ErrorKind, FieldProblem};

/// Entity id of the catalog sources in the change feed; the feed takes only UUIDs.
pub const SOURCES_FEED_ID: Uuid = Uuid::from_u128(0x6e75_6c6c_7261_6469_7800_6361_7461_6c67);
/// Sources asked at the same time.
const PARALLEL_SOURCES: usize = 10;

/// Why a download failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchError {
    /// The address, a redirect or the resolved host is outside what is allowed.
    Refused,
    Timeout,
    Unreachable,
    /// The server answered with this status.
    Status(u16),
    TooLarge,
}

/// Downloads a file; adapters enforce https, public hosts, redirects, time and size.
#[async_trait]
pub trait CatalogFetcher: Send + Sync {
    /// The body of the address; more than `max_bytes` fails with `TooLarge`.
    async fn fetch(&self, url: &CatalogUrl, max_bytes: u64) -> Result<Vec<u8>, FetchError>;
}

/// Fetcher for hosts that cannot reach the network: every download is refused.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoNetwork;

#[async_trait]
impl CatalogFetcher for NoNetwork {
    async fn fetch(&self, _url: &CatalogUrl, _max_bytes: u64) -> Result<Vec<u8>, FetchError> {
        Err(FetchError::Unreachable)
    }
}

/// The stored sources and the version of their row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredSources {
    pub sources: Vec<CatalogSource>,
    pub version: Version,
}

/// The sources in the order they were added; `version` is `None` while the list was never stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceList {
    pub sources: Vec<CatalogSource>,
    pub version: Option<Version>,
}

/// One write; dropping it without commit rolls back.
#[async_trait]
pub trait SourcesWrite: Send {
    async fn sources(&mut self) -> Result<Option<StoredSources>, AppError>;
    /// Replaces the list when the row is at `expected`, `None` for no row yet, else a conflict.
    async fn put(
        &mut self,
        sources: &[CatalogSource],
        expected: Option<Version>,
        at: Timestamp,
    ) -> Result<(Version, Change), AppError>;
    async fn commit(self: Box<Self>) -> Result<(), AppError>;
}

#[async_trait]
pub trait SourcesRepository: Send + Sync {
    async fn begin(&self) -> Result<Box<dyn SourcesWrite>, AppError>;
    async fn sources(&self) -> Result<Option<StoredSources>, AppError>;
}

/// The sources as the JSON that is stored.
#[must_use]
pub fn sources_json(sources: &[CatalogSource]) -> Value {
    Value::Array(
        sources
            .iter()
            .map(|source| {
                let mut object = Map::new();
                object.insert(String::from("url"), Value::from(source.url().as_str()));
                object.insert(
                    String::from("addedAt"),
                    Value::from(source.added_at().as_millis()),
                );
                if let Some(key) = source.stored_key() {
                    object.insert(String::from("publicKey"), Value::from(key.as_str()));
                }
                Value::Object(object)
            })
            .collect(),
    )
}

/// Reads the stored JSON; `None` when it is not what `sources_json` writes.
#[must_use]
pub fn parse_sources(text: &str) -> Option<Vec<CatalogSource>> {
    let Value::Array(items) = serde_json::from_str::<Value>(text).ok()? else {
        return None;
    };
    items
        .iter()
        .map(|item| {
            let url = CatalogUrl::parse(item.get("url")?.as_str()?, Reach::Anywhere).ok()?;
            let added = Timestamp::from_millis(item.get("addedAt")?.as_i64()?);
            match item.get("publicKey") {
                None | Some(Value::Null) => Some(CatalogSource::new(url, added)),
                Some(key) => {
                    let key = CatalogKey::parse(key.as_str()?).ok()?;
                    // the official address keeps its built-in key whatever is stored
                    Some(
                        CatalogSource::signed(url.clone(), key, added)
                            .unwrap_or_else(|_| CatalogSource::new(url, added)),
                    )
                }
            }
        })
        .collect()
}

/// An index entry that was left out and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedEntry {
    /// Position in the index.
    pub index: usize,
    pub id: Option<String>,
    pub reason: String,
}

/// The valid entries of an index and the skipped ones.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedIndex {
    pub entries: Vec<CatalogEntry>,
    pub skipped: Vec<SkippedEntry>,
}

/// Why a whole index is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct IndexError(String);

fn text_field(fields: &Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match fields.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(format!("{key} must be text")),
    }
}

fn draft(item: &Value) -> Result<EntryDraft, String> {
    let Value::Object(fields) = item else {
        return Err(String::from("the entry is not an object"));
    };
    Ok(EntryDraft {
        id: text_field(fields, "id")?,
        name: text_field(fields, "name")?,
        version: text_field(fields, "version")?,
        sdk_version: text_field(fields, "sdkVersion")?,
        download_url: text_field(fields, "downloadUrl")?,
        sha256: text_field(fields, "sha256")?,
        preview: text_field(fields, "preview")?,
        description: text_field(fields, "description")?,
    })
}

/// Reads an index; bad entries are skipped with a reason, a bad list is refused.
pub fn parse_index(bytes: &[u8], reach: Reach) -> Result<ParsedIndex, IndexError> {
    if bytes.len() as u64 > MAX_INDEX_BYTES {
        return Err(IndexError(String::from("the index is too large")));
    }
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|_| IndexError(String::from("the index is not valid JSON")))?;
    let Value::Array(items) = value else {
        return Err(IndexError(String::from("the index must be a JSON list")));
    };
    if items.len() > MAX_INDEX_ENTRIES {
        return Err(IndexError(format!(
            "the index has more than {MAX_INDEX_ENTRIES} entries"
        )));
    }
    let mut parsed = ParsedIndex::default();
    let mut seen = HashSet::new();
    for (index, item) in items.iter().enumerate() {
        let id = item
            .get("id")
            .and_then(Value::as_str)
            .map(|id| id.chars().take(THEME_ID_MAX).collect::<String>());
        let built = draft(item).and_then(|draft| CatalogEntry::build(&draft, reach));
        match built {
            Ok(entry) if seen.insert(entry.id.clone()) => parsed.entries.push(entry),
            Ok(_) => parsed.skipped.push(SkippedEntry {
                index,
                id,
                reason: String::from("the id appears twice in this index"),
            }),
            Err(reason) => parsed.skipped.push(SkippedEntry { index, id, reason }),
        }
    }
    Ok(parsed)
}

/// A source that could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceProblem {
    pub code: &'static str,
    pub message: String,
}

/// What asking one source gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceStatus {
    pub source: CatalogSource,
    pub problem: Option<SourceProblem>,
    pub offered: usize,
    pub skipped: Vec<SkippedEntry>,
}

/// A theme a source offers, with what it means for this installation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogTheme {
    pub source: SourceId,
    pub entry: CatalogEntry,
    pub availability: Availability,
    /// The index was signed with the key of its source.
    pub verified: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Catalog {
    /// Sorted by name, then id, then source.
    pub themes: Vec<CatalogTheme>,
    pub sources: Vec<SourceStatus>,
}

fn fetch_problem(error: FetchError, what: &str) -> SourceProblem {
    match error {
        FetchError::Refused => SourceProblem {
            code: "catalog-address-refused",
            message: format!("the address of {what} is not allowed"),
        },
        FetchError::Timeout => SourceProblem {
            code: "catalog-timeout",
            message: format!("{what} did not answer in time"),
        },
        FetchError::Unreachable => SourceProblem {
            code: "catalog-unreachable",
            message: format!("{what} cannot be reached"),
        },
        FetchError::Status(status) => SourceProblem {
            code: "catalog-http-error",
            message: format!("{what} answered with HTTP {status}"),
        },
        FetchError::TooLarge => SourceProblem {
            code: "catalog-too-large",
            message: format!("{what} is larger than allowed"),
        },
    }
}

pub(crate) fn fetch_failed(error: FetchError, what: &str) -> AppError {
    let problem = fetch_problem(error, what);
    match error {
        FetchError::TooLarge | FetchError::Refused => {
            AppError::invalid(problem.code, problem.message)
        }
        _ => AppError::unavailable(problem.code, problem.message),
    }
}

fn source_invalid(error: &CatalogError) -> AppError {
    AppError::invalid("catalog-source-invalid", error.to_string())
}

/// A refusal that asks for a confirmation names the checksum the confirmation must repeat.
fn with_checksum(error: AppError, sha256: &str) -> AppError {
    let Some(mut facts) = error.confirmation().cloned() else {
        return error;
    };
    facts.sha256 = Some(sha256.to_owned());
    AppError::conflict(error.code(), error.message()).with_confirmation(facts)
}

/// A refused index is invalid input and any other failure is unavailable.
fn index_failed(problem: SourceProblem) -> AppError {
    match problem.code {
        "catalog-address-refused"
        | "catalog-too-large"
        | "catalog-index-invalid"
        | "catalog-signature-missing"
        | "catalog-signature-invalid" => AppError::invalid(problem.code, problem.message),
        _ => AppError::unavailable(problem.code, problem.message),
    }
}

fn key_invalid(error: &KeyError) -> AppError {
    let message = error.to_string();
    AppError::invalid("catalog-key-invalid", message.clone()).with_fields(vec![FieldProblem {
        field: String::from("publicKey"),
        message,
    }])
}

const SOURCE_NOT_FOUND: &str = "catalog-source-not-found";

fn source_not_found() -> AppError {
    AppError::not_found(SOURCE_NOT_FOUND, "no such catalog source")
}

/// Why a file of a signed source cannot be trusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SignedError {
    /// The signature file is not there.
    Missing,
    Oversized,
    /// The check itself could not run.
    Broken,
    Fetch(FetchError),
    Bad(SignatureError),
}

impl SignedError {
    pub(crate) fn problem(self, what: &str) -> SourceProblem {
        match self {
            Self::Missing => SourceProblem {
                code: "catalog-signature-missing",
                message: format!("{what} has no signature"),
            },
            Self::Oversized => SourceProblem {
                code: "catalog-signature-invalid",
                message: format!("the signature of {what} is larger than allowed"),
            },
            Self::Bad(error) => SourceProblem {
                code: "catalog-signature-invalid",
                message: format!("the signature of {what} is refused: {error}"),
            },
            Self::Broken => SourceProblem {
                code: "catalog-signature-failed",
                message: format!("the signature of {what} could not be checked"),
            },
            Self::Fetch(error) => fetch_problem(error, "the signature"),
        }
    }

    pub(crate) fn app_error(self, what: &str) -> AppError {
        index_failed(self.problem(what))
    }
}

/// Checks `bytes` against the `.minisig` next to `url`; the bytes come back when they hold.
pub(crate) async fn verify_download(
    fetcher: &dyn CatalogFetcher,
    reach: Reach,
    key: &CatalogKey,
    url: &CatalogUrl,
    bytes: Vec<u8>,
    sha256: Option<String>,
) -> Result<Vec<u8>, SignedError> {
    let address = url
        .signature(reach)
        .map_err(|_| SignedError::Fetch(FetchError::Refused))?;
    let signature = match fetcher.fetch(&address, MAX_SIGNATURE_BYTES).await {
        Ok(signature) => signature,
        Err(FetchError::Status(404 | 410)) => return Err(SignedError::Missing),
        Err(FetchError::TooLarge) => return Err(SignedError::Oversized),
        Err(error) => return Err(SignedError::Fetch(error)),
    };
    let file = url
        .file_name()
        .ok_or(SignedError::Bad(SignatureError::NoFileName))?;
    let key = key.clone();
    // hashing a package takes a moment
    tokio::task::spawn_blocking(move || {
        verify_file(&key, &bytes, &signature, &file, sha256.as_deref()).map(|()| bytes)
    })
    .await
    .map_err(|_| SignedError::Broken)?
    .map_err(SignedError::Bad)
}

fn sha256_hex(bytes: &[u8]) -> String {
    crate::auth::hex(&Sha256::digest(bytes))
}

/// The previews of the last read index, `None` for a theme without one.
type Offered = HashMap<ThemeId, Option<CatalogPreview>>;

/// How often each source was added or removed.
type Epochs = HashMap<SourceId, u64>;

/// The offers kept per source and its counters.
#[derive(Default)]
struct Remembered {
    changes: Epochs,
    sources: HashMap<SourceId, Arc<Offered>>,
}

/// The preview an index names for a theme of a source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewTarget {
    pub source: SourceId,
    pub theme: ThemeId,
    pub preview: CatalogPreview,
    /// The key the image must be signed with.
    pub key: Option<CatalogKey>,
}

fn offers(parsed: &ParsedIndex) -> Offered {
    parsed
        .entries
        .iter()
        .map(|entry| (entry.id.clone(), entry.preview.clone()))
        .collect()
}

pub(crate) fn theme_not_offered(theme: &ThemeId) -> AppError {
    AppError::not_found(
        "catalog-theme-not-found",
        format!("the source does not offer {theme}"),
    )
}

fn target_of(
    offered: &Offered,
    source: &CatalogSource,
    theme: ThemeId,
) -> Result<PreviewTarget, AppError> {
    match offered.get(&theme) {
        None => Err(theme_not_offered(&theme)),
        Some(None) => Err(AppError::not_found(
            "catalog-preview-not-found",
            format!("{theme} has no preview"),
        )),
        Some(Some(preview)) => Ok(PreviewTarget {
            source: source.id().clone(),
            theme,
            preview: preview.clone(),
            key: source.key().cloned(),
        }),
    }
}

pub struct CatalogService {
    repository: Arc<dyn SourcesRepository>,
    fetcher: Arc<dyn CatalogFetcher>,
    pub(crate) themes: Arc<ThemeService>,
    clock: Arc<dyn Clock>,
    signal: ChangeSignal,
    reach: Reach,
    /// Offered while no list was ever stored.
    default_source: Option<CatalogSource>,
    /// The newest read of each index, to answer previews without a read.
    offered: parking_lot::Mutex<Remembered>,
    /// One index read per source at a time for early previews.
    reads: Flights<SourceId>,
}

impl std::fmt::Debug for CatalogService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CatalogService").finish_non_exhaustive()
    }
}

impl CatalogService {
    #[must_use]
    pub fn new(
        repository: Arc<dyn SourcesRepository>,
        fetcher: Arc<dyn CatalogFetcher>,
        themes: Arc<ThemeService>,
        clock: Arc<dyn Clock>,
        signal: ChangeSignal,
        reach: Reach,
    ) -> Self {
        Self {
            repository,
            fetcher,
            themes,
            clock,
            signal,
            reach,
            default_source: None,
            offered: parking_lot::Mutex::default(),
            reads: Flights::default(),
        }
    }

    /// Offers the official catalog while no list was ever stored.
    #[must_use]
    pub fn with_default_source(mut self) -> Self {
        self.default_source = CatalogSource::official();
        self
    }

    fn unstored(&self) -> Vec<CatalogSource> {
        self.default_source.iter().cloned().collect()
    }

    pub async fn sources(&self) -> Result<SourceList, AppError> {
        Ok(match self.repository.sources().await? {
            Some(stored) => SourceList {
                sources: stored.sources,
                version: Some(stored.version),
            },
            None => SourceList {
                sources: self.unstored(),
                version: None,
            },
        })
    }

    /// Adds the address as a source; the same address twice or too many sources are refused.
    pub async fn add_source(&self, url: &str) -> Result<CatalogSource, AppError> {
        self.add_keyed_source(url, None).await
    }

    /// Like `add_source`; with a key every file of the source must be signed with it.
    pub async fn add_keyed_source(
        &self,
        url: &str,
        public_key: Option<&str>,
    ) -> Result<CatalogSource, AppError> {
        let url = CatalogUrl::parse(url, self.reach).map_err(|error| source_invalid(&error))?;
        let source = match public_key {
            None => CatalogSource::new(url, self.clock.now()),
            Some(raw) => {
                let key = CatalogKey::parse(raw).map_err(|error| key_invalid(&error))?;
                CatalogSource::signed(url, key, self.clock.now())
                    .map_err(|error| key_invalid(&error))?
            }
        };
        let mut write = self.repository.begin().await?;
        let stored = write.sources().await?;
        let mut sources = stored
            .as_ref()
            .map_or_else(|| self.unstored(), |stored| stored.sources.clone());
        if sources.iter().any(|known| known.id() == source.id()) {
            return Err(AppError::conflict(
                "catalog-source-exists",
                "this address is already a source",
            )
            .with_existing(source.id().to_string()));
        }
        if sources.len() >= MAX_SOURCES {
            return Err(AppError::invalid(
                "catalog-source-limit",
                format!("at most {MAX_SOURCES} sources are allowed"),
            ));
        }
        sources.push(source.clone());
        let (_, change) = write
            .put(
                &sources,
                stored.map(|stored| stored.version),
                self.clock.now(),
            )
            .await?;
        write.commit().await?;
        self.signal.notify(&change);
        self.forget_offered(source.id());
        Ok(source)
    }

    /// Removes the source; `expected` is the version of the list the caller read.
    pub async fn remove_source(&self, id: &str, expected: Option<Version>) -> Result<(), AppError> {
        let id = SourceId::parse(id).ok_or_else(source_not_found)?;
        let mut write = self.repository.begin().await?;
        let stored = write.sources().await?;
        let current = stored.as_ref().map(|stored| stored.version);
        let sources = stored.map_or_else(|| self.unstored(), |stored| stored.sources);
        if !sources.iter().any(|source| source.id() == &id) {
            return Err(source_not_found());
        }
        if current != expected {
            return Err(AppError::version_conflict("catalog sources", &id));
        }
        let remaining: Vec<CatalogSource> = sources
            .into_iter()
            .filter(|source| source.id() != &id)
            .collect();
        let (_, change) = write.put(&remaining, current, self.clock.now()).await?;
        write.commit().await?;
        self.signal.notify(&change);
        self.forget_offered(&id);
        Ok(())
    }

    /// The preview of a theme, reading the index only if none was read.
    pub async fn preview_of(&self, source: &str, theme: &str) -> Result<PreviewTarget, AppError> {
        let id = SourceId::parse(source).ok_or_else(source_not_found)?;
        let theme = ThemeId::parse(theme)
            .map_err(|error| AppError::invalid("theme-id-invalid", error.to_string()))?;
        let started = self.changes();
        let known = self.source(&id).await?;
        let offered = if let Some(offered) = self.offered_by(&id) {
            offered
        } else {
            let _read = self.reads.enter(id.clone()).await;
            // whoever was ahead may have read it meanwhile
            match self.offered_by(&id) {
                Some(offered) => offered,
                None => Arc::new(offers(
                    &self
                        .read_index(&known, &started)
                        .await
                        .map_err(index_failed)?,
                )),
            }
        };
        target_of(&offered, &known, theme)
    }

    /// The preview of a theme without ever reading an index.
    pub async fn offered_preview(
        &self,
        source: &SourceId,
        theme: &ThemeId,
    ) -> Result<PreviewTarget, AppError> {
        let known = self.source(source).await?;
        let offered = self
            .offered_by(source)
            .ok_or_else(|| theme_not_offered(theme))?;
        target_of(&offered, &known, theme.clone())
    }

    /// Whether a failed offer check means the source was removed, even if it came back since.
    #[must_use]
    pub fn source_dropped(&self, source: &SourceId, error: &AppError) -> bool {
        error.code() == SOURCE_NOT_FOUND
            || (error.kind() == ErrorKind::NotFound && self.offered_by(source).is_none())
    }

    #[cfg(test)]
    pub(crate) fn reads_are_idle(&self) -> bool {
        self.reads.is_empty()
    }

    pub(crate) const fn reach(&self) -> Reach {
        self.reach
    }

    fn offered_by(&self, source: &SourceId) -> Option<Arc<Offered>> {
        self.offered.lock().sources.get(source).cloned()
    }

    /// Drops the offers of a source and bars reads in flight from restoring them.
    fn forget_offered(&self, source: &SourceId) {
        let mut remembered = self.offered.lock();
        *remembered.changes.entry(source.clone()).or_default() += 1;
        remembered.sources.remove(source);
    }

    async fn source(&self, id: &SourceId) -> Result<CatalogSource, AppError> {
        self.sources()
            .await?
            .sources
            .into_iter()
            .find(|known| known.id() == id)
            .ok_or_else(source_not_found)
    }

    /// Asks every source for its themes; a failing source shows as a problem, not an error.
    pub async fn browse(&self) -> Result<Catalog, AppError> {
        let started = self.changes();
        let sources = self.sources().await?.sources;
        let installed: BTreeMap<String, String> = self
            .themes
            .list()
            .await?
            .themes
            .iter()
            .map(|theme| {
                let record = theme.record().manifest.record();
                (record.id.to_string(), record.version.clone())
            })
            .collect();
        let origins = self.themes.origins().await?;
        let started = &started;
        let answers: Vec<(CatalogSource, Result<ParsedIndex, SourceProblem>)> =
            futures_util::stream::iter(sources)
                .map(|source| async move {
                    let result = self.read_index(&source, started).await;
                    (source, result)
                })
                .buffered(PARALLEL_SOURCES)
                .collect()
                .await;
        let mut themes = Vec::new();
        let mut statuses = Vec::new();
        for (source, result) in answers {
            match result {
                Ok(parsed) => {
                    statuses.push(SourceStatus {
                        source: source.clone(),
                        problem: None,
                        offered: parsed.entries.len(),
                        skipped: parsed.skipped,
                    });
                    for entry in parsed.entries {
                        let availability = Availability::of(
                            installed.get(entry.id.as_str()).map(String::as_str),
                            origins.get(&entry.id) == Some(source.id()),
                            &entry.version,
                        );
                        themes.push(CatalogTheme {
                            source: source.id().clone(),
                            entry,
                            availability,
                            verified: source.key().is_some(),
                        });
                    }
                }
                Err(problem) => statuses.push(SourceStatus {
                    source,
                    problem: Some(problem),
                    offered: 0,
                    skipped: Vec::new(),
                }),
            }
        }
        themes.sort_by(|a, b| {
            a.entry
                .name
                .to_lowercase()
                .cmp(&b.entry.name.to_lowercase())
                .then_with(|| a.entry.id.cmp(&b.entry.id))
                .then_with(|| a.source.cmp(&b.source))
        });
        Ok(Catalog {
            themes,
            sources: statuses,
        })
    }

    /// Installs the offered theme; `confirmed` is the checksum of the package the person saw.
    pub async fn install(
        &self,
        source: &str,
        theme: &str,
        replace: bool,
        confirmed: Option<&str>,
        by_person: bool,
    ) -> Result<Installed, AppError> {
        let id = SourceId::parse(source).ok_or_else(source_not_found)?;
        let theme_id = ThemeId::parse(theme)
            .map_err(|error| AppError::invalid("theme-id-invalid", error.to_string()))?;
        let started = self.changes();
        let source = self.source(&id).await?;
        let parsed = self
            .read_index(&source, &started)
            .await
            .map_err(index_failed)?;
        let entry = parsed
            .entries
            .into_iter()
            .find(|entry| entry.id == theme_id)
            .ok_or_else(|| {
                AppError::not_found(
                    "catalog-theme-not-found",
                    format!("the source does not offer {theme}"),
                )
            })?;
        if !entry.compatible {
            return Err(AppError::conflict(
                "catalog-theme-incompatible",
                format!(
                    "{theme} needs SDK {} and does not fit this version",
                    entry.sdk_version
                ),
            ));
        }
        // the address was checked when the index was read; the fetcher checks every hop again
        let bytes = self
            .fetcher
            .fetch(&entry.download_url, MAX_PACKAGE_BYTES)
            .await
            .map_err(|error| fetch_failed(error, "the package"))?;
        let bytes = match source.key() {
            Some(key) => verify_download(
                self.fetcher.as_ref(),
                self.reach,
                key,
                &entry.download_url,
                bytes,
                Some(entry.sha256.clone()),
            )
            .await
            .map_err(|error| error.app_error("the package"))?,
            None => bytes,
        };
        if sha256_hex(&bytes) != entry.sha256 {
            return Err(AppError::invalid(
                "catalog-checksum-mismatch",
                "the package does not match the checksum of the index",
            ));
        }
        let confirmed = confirmed.is_some_and(|sha| sha.eq_ignore_ascii_case(&entry.sha256));
        self.themes
            .install_expecting(
                bytes,
                Some((&entry.id, &entry.version)),
                Some(Origin {
                    source: source.id(),
                    replace,
                }),
                confirmed,
                by_person,
            )
            .await
            .map_err(|error| with_checksum(error, &entry.sha256))
    }

    /// The raw index; with a key it is verified, a mismatch gets one more try as a pair.
    async fn index_bytes(
        &self,
        source: &CatalogSource,
        url: &CatalogUrl,
    ) -> Result<Vec<u8>, SourceProblem> {
        let mut again = true;
        loop {
            let bytes = self
                .fetcher
                .fetch(url, MAX_INDEX_BYTES)
                .await
                .map_err(|error| fetch_problem(error, "the source"))?;
            let Some(key) = source.key() else {
                return Ok(bytes);
            };
            match verify_download(self.fetcher.as_ref(), self.reach, key, url, bytes, None).await {
                Ok(bytes) => return Ok(bytes),
                // a publish may have swapped index and signature in between
                Err(SignedError::Bad(error)) if error.is_mismatch() && again => again = false,
                Err(error) => return Err(error.problem("the index")),
            }
        }
    }

    /// The counters to take before the sources are looked at, for `read_index`.
    fn changes(&self) -> Epochs {
        self.offered.lock().changes.clone()
    }

    async fn read_index(
        &self,
        source: &CatalogSource,
        started: &Epochs,
    ) -> Result<ParsedIndex, SourceProblem> {
        // a stored address that the current reach refuses is never fetched
        let url = CatalogUrl::parse(source.url().as_str(), self.reach)
            .map_err(|_| fetch_problem(FetchError::Refused, "the source"))?;
        let bytes = self.index_bytes(source, &url).await?;
        let parsed = parse_index(&bytes, self.reach).map_err(|error| SourceProblem {
            code: "catalog-index-invalid",
            message: error.to_string(),
        })?;
        let mut remembered = self.offered.lock();
        if remembered.changes.get(source.id()) == started.get(source.id()) {
            remembered
                .sources
                .insert(source.id().clone(), Arc::new(offers(&parsed)));
        }
        Ok(parsed)
    }
}

#[cfg(test)]
mod signed;

#[cfg(test)]
pub(crate) mod tests {
    use nullradix_domain::DEFAULT_SOURCE_URL;
    use std::collections::VecDeque;

    use parking_lot::Mutex;

    use super::*;
    use crate::theme_package::tests::package;
    use crate::themes::tests::{archive, fixture};
    use crate::{ChangeOp, Entity, SystemClock};

    #[derive(Default)]
    pub(crate) struct MemorySources {
        stored: Mutex<Option<StoredSources>>,
        feed: Mutex<i64>,
        down: Mutex<bool>,
    }

    struct SourcesTx {
        memory: Arc<MemorySources>,
        pending: Option<StoredSources>,
    }

    #[async_trait]
    impl SourcesWrite for SourcesTx {
        async fn sources(&mut self) -> Result<Option<StoredSources>, AppError> {
            Ok(self.memory.stored.lock().clone())
        }

        async fn put(
            &mut self,
            sources: &[CatalogSource],
            expected: Option<Version>,
            _at: Timestamp,
        ) -> Result<(Version, Change), AppError> {
            let current = self
                .memory
                .stored
                .lock()
                .as_ref()
                .map(|stored| stored.version);
            if current != expected {
                return Err(AppError::version_conflict("catalog sources", "list"));
            }
            let version = current.map_or(Version::INITIAL, Version::next);
            self.pending = Some(StoredSources {
                sources: sources.to_vec(),
                version,
            });
            let mut feed = self.memory.feed.lock();
            *feed += 1;
            Ok((
                version,
                Change {
                    seq: *feed,
                    entity: Entity::Setting,
                    entity_id: SOURCES_FEED_ID,
                    op: ChangeOp::Update,
                    at: Timestamp::from_millis(0),
                },
            ))
        }

        async fn commit(self: Box<Self>) -> Result<(), AppError> {
            if let Some(pending) = self.pending {
                *self.memory.stored.lock() = Some(pending);
            }
            Ok(())
        }
    }

    #[async_trait]
    impl SourcesRepository for Arc<MemorySources> {
        async fn begin(&self) -> Result<Box<dyn SourcesWrite>, AppError> {
            Ok(Box::new(SourcesTx {
                memory: self.clone(),
                pending: None,
            }))
        }

        async fn sources(&self) -> Result<Option<StoredSources>, AppError> {
            if *self.down.lock() {
                return Err(AppError::internal(std::io::Error::other("database down")));
            }
            Ok(self.stored.lock().clone())
        }
    }

    type Fetched = Result<Vec<u8>, FetchError>;

    /// Answers by address; a missing answer is unreachable.
    #[derive(Default)]
    pub(crate) struct FakeFetcher {
        answers: Mutex<BTreeMap<String, Result<Vec<u8>, FetchError>>>,
        /// Answers used up in order before `answers` counts.
        queued: Mutex<BTreeMap<String, VecDeque<Fetched>>>,
        pub(crate) asked: Mutex<Vec<(String, u64)>>,
    }

    impl FakeFetcher {
        pub(crate) fn answer(&self, url: &str, result: Result<Vec<u8>, FetchError>) {
            self.answers.lock().insert(url.to_owned(), result);
        }

        pub(crate) fn answer_next(&self, url: &str, result: Result<Vec<u8>, FetchError>) {
            self.queued
                .lock()
                .entry(url.to_owned())
                .or_default()
                .push_back(result);
        }
    }

    #[async_trait]
    impl CatalogFetcher for FakeFetcher {
        async fn fetch(&self, url: &CatalogUrl, max_bytes: u64) -> Result<Vec<u8>, FetchError> {
            self.asked.lock().push((url.to_string(), max_bytes));
            let next = self
                .queued
                .lock()
                .get_mut(url.as_str())
                .and_then(VecDeque::pop_front);
            if let Some(next) = next {
                return next;
            }
            self.answers
                .lock()
                .get(url.as_str())
                .cloned()
                .unwrap_or(Err(FetchError::Unreachable))
        }
    }

    pub(crate) struct World {
        pub(crate) service: Arc<CatalogService>,
        pub(crate) fetcher: Arc<FakeFetcher>,
        pub(crate) themes: Arc<ThemeService>,
        pub(crate) sources: Arc<MemorySources>,
    }

    impl World {
        /// Lets reads of the stored sources fail like a broken database.
        pub(crate) fn database_down(&self, down: bool) {
            *self.sources.down.lock() = down;
        }
    }

    pub(crate) fn world(reach: Reach) -> World {
        world_with(reach, |fetcher| fetcher)
    }

    /// A world whose service asks `front` instead of the fake itself, for gates.
    pub(crate) fn world_with(
        reach: Reach,
        front: impl FnOnce(Arc<FakeFetcher>) -> Arc<dyn CatalogFetcher>,
    ) -> World {
        let themes = fixture().service;
        let fetcher = Arc::new(FakeFetcher::default());
        let sources = Arc::new(MemorySources::default());
        let service = Arc::new(CatalogService::new(
            Arc::new(sources.clone()),
            front(fetcher.clone()),
            themes.clone(),
            Arc::new(SystemClock),
            ChangeSignal::new(),
            reach,
        ));
        World {
            service,
            fetcher,
            themes,
            sources,
        }
    }

    pub(crate) const SOURCE: &str = "https://themes.example.com/index.json";
    pub(crate) const PACKAGE_URL: &str = "https://themes.example.com/night-blue.nullradix";

    pub(crate) fn night_blue() -> Vec<u8> {
        archive(&package())
    }

    pub(crate) fn entry(version: &str, bytes: &[u8]) -> Value {
        serde_json::json!({
            "id": "night-blue", "name": "Night Blue", "version": version, "sdkVersion": "^2.0",
            "downloadUrl": PACKAGE_URL, "sha256": sha256_hex(bytes)
        })
    }

    #[allow(
        clippy::unnecessary_wraps,
        reason = "shaped as an answer of the fetcher"
    )]
    pub(crate) fn index(entries: &[Value]) -> Result<Vec<u8>, FetchError> {
        Ok(serde_json::to_vec(entries).unwrap())
    }

    #[tokio::test]
    async fn sources_are_added_listed_and_removed() {
        let world = world(Reach::Public);
        let empty = world.service.sources().await.unwrap();
        assert!(empty.sources.is_empty() && empty.version.is_none());

        let added = world
            .service
            .add_source(&format!(" {SOURCE}#x "))
            .await
            .unwrap();
        assert_eq!(added.url().as_str(), SOURCE);
        let other = world
            .service
            .add_source("https://other.example.com/i.json")
            .await
            .unwrap();
        let list = world.service.sources().await.unwrap();
        assert_eq!(list.sources, vec![added.clone(), other.clone()]);
        assert_eq!(list.version, Some(Version::from_stored(2)));

        world
            .service
            .remove_source(added.id().as_str(), Some(Version::from_stored(2)))
            .await
            .unwrap();
        let list = world.service.sources().await.unwrap();
        assert_eq!(list.sources, vec![other]);
        assert_eq!(list.version, Some(Version::from_stored(3)));
    }

    #[tokio::test]
    async fn a_bad_duplicate_or_surplus_source_is_refused() {
        let world = world(Reach::Public);
        for bad in [
            "",
            "http://themes.example.com/i.json",
            "https://127.0.0.1/i.json",
            "https://u:p@x.example.com/",
        ] {
            let error = world.service.add_source(bad).await.unwrap_err();
            assert_eq!(error.code(), "catalog-source-invalid", "{bad}");
        }
        let first = world.service.add_source(SOURCE).await.unwrap();
        let error = world
            .service
            .add_source("HTTPS://Themes.Example.com/index.json")
            .await
            .unwrap_err();
        assert_eq!(error.code(), "catalog-source-exists");
        assert_eq!(error.existing(), Some(first.id().as_str()));
        for number in 0..MAX_SOURCES {
            let result = world
                .service
                .add_source(&format!("https://s{number}.example.com/i.json"))
                .await;
            if let Err(error) = result {
                assert_eq!(error.code(), "catalog-source-limit");
                assert_eq!(
                    world.service.sources().await.unwrap().sources.len(),
                    MAX_SOURCES
                );
                return;
            }
        }
        panic!("the limit was never reached");
    }

    #[tokio::test]
    async fn removing_needs_the_current_version_and_a_known_source() {
        let world = world(Reach::Public);
        let source = world.service.add_source(SOURCE).await.unwrap();
        let stale = world
            .service
            .remove_source(source.id().as_str(), Some(Version::from_stored(9)))
            .await
            .unwrap_err();
        assert_eq!(stale.code(), "version-conflict");
        for id in ["000000000000", "not-an-id"] {
            let error = world
                .service
                .remove_source(id, Some(Version::INITIAL))
                .await
                .unwrap_err();
            assert_eq!(error.code(), "catalog-source-not-found", "{id}");
        }
        assert_eq!(world.service.sources().await.unwrap().sources.len(), 1);
    }

    fn with_default(world: World) -> World {
        let service = Arc::new(
            Arc::into_inner(world.service)
                .unwrap()
                .with_default_source(),
        );
        World { service, ..world }
    }

    #[tokio::test]
    async fn the_official_source_is_listed_until_the_list_is_stored() {
        let world = with_default(world(Reach::Public));
        let list = world.service.sources().await.unwrap();
        assert_eq!(list.version, None);
        assert_eq!(list.sources, vec![CatalogSource::official().unwrap()]);
        assert_eq!(list.sources[0].added_at(), Timestamp::from_millis(0));
        assert!(world.sources.stored.lock().is_none());
    }

    #[tokio::test]
    async fn adding_starts_from_the_official_source() {
        let world = with_default(world(Reach::Public));
        let added = world.service.add_source(SOURCE).await.unwrap();
        let list = world.service.sources().await.unwrap();
        assert_eq!(
            list.sources,
            vec![CatalogSource::official().unwrap(), added]
        );
        assert_eq!(list.version, Some(Version::INITIAL));
        let again = world
            .service
            .add_source(DEFAULT_SOURCE_URL)
            .await
            .unwrap_err();
        assert_eq!(again.code(), "catalog-source-exists");
    }

    #[tokio::test]
    async fn removing_the_official_source_stays_removed_and_can_be_added_again() {
        let world = with_default(world(Reach::Public));
        let id = CatalogSource::official().unwrap().id().to_string();
        let stale = world
            .service
            .remove_source(&id, Some(Version::INITIAL))
            .await
            .unwrap_err();
        assert_eq!(stale.code(), "version-conflict");
        world.service.remove_source(&id, None).await.unwrap();
        let list = world.service.sources().await.unwrap();
        assert_eq!(list.sources, Vec::<CatalogSource>::new());
        assert_eq!(list.version, Some(Version::INITIAL));
        let unknown = world
            .service
            .remove_source(&id, Some(Version::INITIAL))
            .await;
        assert_eq!(unknown.unwrap_err().code(), "catalog-source-not-found");
        world.service.add_source(DEFAULT_SOURCE_URL).await.unwrap();
        assert_eq!(world.service.sources().await.unwrap().sources.len(), 1);
    }

    #[tokio::test]
    async fn the_official_source_is_read_with_its_built_in_key() {
        let world = with_default(world(Reach::Public));
        let index = include_bytes!("../../domain/src/fixtures/official-index.json");
        let signature = include_bytes!("../../domain/src/fixtures/official-index.json.minisig");
        world.fetcher.answer(DEFAULT_SOURCE_URL, Ok(index.to_vec()));
        let catalog = world.service.browse().await.unwrap();
        assert_eq!(catalog.themes.len(), 0);
        assert_eq!(
            catalog.sources[0].problem.as_ref().map(|p| p.code),
            Some("catalog-unreachable")
        );
        world.fetcher.answer(
            &format!("{DEFAULT_SOURCE_URL}.minisig"),
            Ok(signature.to_vec()),
        );
        let catalog = world.service.browse().await.unwrap();
        assert_ne!(catalog.themes.len(), 0);
        assert!(catalog.themes.iter().all(|theme| theme.verified));
    }

    #[tokio::test]
    async fn browsing_lists_themes_with_their_state_and_skips_bad_entries() {
        let world = world(Reach::Public);
        let bytes = night_blue();
        world.service.add_source(SOURCE).await.unwrap();
        world.fetcher.answer(
            SOURCE,
            index(&[
                entry("1.0.0", &bytes),
                serde_json::json!({ "id": "broken" }),
                serde_json::json!(7),
                entry("1.0.0", &bytes),
            ]),
        );
        let catalog = world.service.browse().await.unwrap();
        assert_eq!(catalog.themes.len(), 1);
        assert_eq!(catalog.themes[0].availability, Availability::NotInstalled);
        let status = &catalog.sources[0];
        assert!(status.problem.is_none());
        assert_eq!(status.offered, 1);
        let reasons: Vec<(usize, Option<&str>)> = status
            .skipped
            .iter()
            .map(|skipped| (skipped.index, skipped.id.as_deref()))
            .collect();
        assert_eq!(
            reasons,
            vec![(1, Some("broken")), (2, None), (3, Some("night-blue"))]
        );
        assert_eq!(
            world.fetcher.asked.lock()[0],
            (SOURCE.to_owned(), MAX_INDEX_BYTES)
        );

        world.fetcher.answer(PACKAGE_URL, Ok(bytes.clone()));
        let source = world.service.sources().await.unwrap().sources[0]
            .id()
            .to_string();
        world
            .service
            .install(&source, "night-blue", false, None, true)
            .await
            .unwrap();
        let catalog = world.service.browse().await.unwrap();
        assert_eq!(
            catalog.themes[0].availability,
            Availability::Installed(String::from("1.0.0"))
        );
        world
            .fetcher
            .answer(SOURCE, index(&[entry("1.1.0", &bytes)]));
        let catalog = world.service.browse().await.unwrap();
        assert_eq!(
            catalog.themes[0].availability,
            Availability::Update(String::from("1.0.0"))
        );
    }

    #[tokio::test]
    async fn a_failing_source_does_not_hide_the_others() {
        let world = world(Reach::Public);
        let bytes = night_blue();
        world.service.add_source(SOURCE).await.unwrap();
        world
            .service
            .add_source("https://down.example.com/i.json")
            .await
            .unwrap();
        world
            .service
            .add_source("https://garbage.example.com/i.json")
            .await
            .unwrap();
        world
            .fetcher
            .answer(SOURCE, index(&[entry("1.0.0", &bytes)]));
        world
            .fetcher
            .answer("https://down.example.com/i.json", Err(FetchError::Timeout));
        world
            .fetcher
            .answer("https://garbage.example.com/i.json", Ok(b"{}".to_vec()));
        let catalog = world.service.browse().await.unwrap();
        assert_eq!(catalog.themes.len(), 1);
        let codes: Vec<Option<&str>> = catalog
            .sources
            .iter()
            .map(|status| status.problem.as_ref().map(|problem| problem.code))
            .collect();
        assert_eq!(
            codes,
            vec![None, Some("catalog-timeout"), Some("catalog-index-invalid")]
        );
    }

    #[tokio::test]
    async fn an_index_over_the_bounds_is_refused() {
        let too_many: Vec<Value> = (0..=MAX_INDEX_ENTRIES)
            .map(|number| serde_json::json!({ "id": format!("t{number}") }))
            .collect();
        let bytes = serde_json::to_vec(&too_many).unwrap();
        assert!(parse_index(&bytes, Reach::Public).is_err());
        let huge = vec![b' '; usize::try_from(MAX_INDEX_BYTES).unwrap() + 1];
        assert!(parse_index(&huge, Reach::Public).is_err());
        assert!(parse_index(b"not json", Reach::Public).is_err());
        assert!(parse_index(b"{}", Reach::Public).is_err());
    }

    #[tokio::test]
    async fn a_source_refused_by_the_reach_is_never_fetched() {
        let world = world(Reach::Anywhere);
        world
            .service
            .add_source("http://127.0.0.1:9/i.json")
            .await
            .unwrap();
        let strict = CatalogService::new(
            Arc::new(world.sources.clone()),
            world.fetcher.clone(),
            world.themes.clone(),
            Arc::new(SystemClock),
            ChangeSignal::new(),
            Reach::Public,
        );
        let catalog = strict.browse().await.unwrap();
        assert_eq!(
            catalog.sources[0]
                .problem
                .as_ref()
                .map(|problem| problem.code),
            Some("catalog-address-refused")
        );
        assert!(world.fetcher.asked.lock().is_empty());
    }

    pub(crate) async fn ready(world: &World, bytes: &[u8]) -> String {
        let source = world.service.add_source(SOURCE).await.unwrap();
        world
            .fetcher
            .answer(SOURCE, index(&[entry("1.0.0", bytes)]));
        world.fetcher.answer(PACKAGE_URL, Ok(bytes.to_vec()));
        source.id().to_string()
    }

    #[tokio::test]
    async fn installing_downloads_verifies_and_installs() {
        let world = world(Reach::Public);
        let bytes = night_blue();
        let source = ready(&world, &bytes).await;
        let theme = world
            .service
            .install(&source, "night-blue", false, None, true)
            .await
            .unwrap();
        assert_eq!(theme.theme.id().as_str(), "night-blue");
        assert_eq!(world.themes.list().await.unwrap().themes.len(), 1);
        let asked = world.fetcher.asked.lock().clone();
        assert_eq!(asked[1], (PACKAGE_URL.to_owned(), MAX_PACKAGE_BYTES));
    }

    #[tokio::test]
    async fn a_theme_from_elsewhere_needs_an_explicit_replace() {
        let world = world(Reach::Public);
        let bytes = night_blue();
        let source = ready(&world, &bytes).await;
        world
            .themes
            .install(bytes.clone(), false, true)
            .await
            .unwrap();
        let catalog = world.service.browse().await.unwrap();
        assert_eq!(
            catalog.themes[0].availability,
            Availability::OtherSource(String::from("1.0.0"))
        );
        let error = world
            .service
            .install(&source, "night-blue", false, None, true)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "catalog-theme-installed-elsewhere");

        world
            .service
            .install(&source, "night-blue", true, None, true)
            .await
            .unwrap();
        let catalog = world.service.browse().await.unwrap();
        assert_eq!(
            catalog.themes[0].availability,
            Availability::Installed(String::from("1.0.0"))
        );
        // now it is from this source: no flag needed
        world
            .service
            .install(&source, "night-blue", false, None, true)
            .await
            .unwrap();

        // another source offering the same id sees it as installed elsewhere
        let other = world
            .service
            .add_source("https://other.example.com/i.json")
            .await
            .unwrap();
        world
            .fetcher
            .answer(other.url().as_str(), index(&[entry("1.0.0", &bytes)]));
        let catalog = world.service.browse().await.unwrap();
        let states: Vec<_> = catalog
            .themes
            .iter()
            .map(|theme| (theme.source.to_string(), theme.availability.clone()))
            .collect();
        assert!(states.contains(&(
            other.id().to_string(),
            Availability::OtherSource(String::from("1.0.0"))
        )));
        let error = world
            .service
            .install(other.id().as_str(), "night-blue", false, None, true)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "catalog-theme-installed-elsewhere");

        // an upload and a removal forget where the theme came from
        world
            .themes
            .install(bytes.clone(), false, true)
            .await
            .unwrap();
        assert!(world.themes.origins().await.unwrap().is_empty());
        world
            .service
            .install(&source, "night-blue", true, None, true)
            .await
            .unwrap();
        let theme = world.themes.list().await.unwrap().themes.remove(0);
        world
            .themes
            .remove("night-blue", theme.record().version)
            .await
            .unwrap();
        assert!(world.themes.origins().await.unwrap().is_empty());
    }

    #[test]
    fn skipped_entries_keep_ids_short() {
        let long = "x".repeat(500);
        let parsed = parse_index(
            serde_json::to_vec(&[serde_json::json!({ "id": long })])
                .unwrap()
                .as_slice(),
            Reach::Public,
        )
        .unwrap();
        assert_eq!(
            parsed.skipped[0].id.as_deref().map(str::len),
            Some(THEME_ID_MAX)
        );
    }

    #[tokio::test]
    async fn a_package_that_does_not_match_the_index_is_not_installed() {
        let world = world(Reach::Public);
        let bytes = night_blue();
        let source = ready(&world, &bytes).await;
        world.fetcher.answer(PACKAGE_URL, Ok(b"tampered".to_vec()));
        let error = world
            .service
            .install(&source, "night-blue", false, None, true)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "catalog-checksum-mismatch");

        // right checksum, but the manifest says another version
        let other = world.fetcher.clone();
        other.answers.lock().clear();
        other.answer(SOURCE, index(&[entry("2.0.0", &bytes)]));
        other.answer(PACKAGE_URL, Ok(bytes.clone()));
        let error = world
            .service
            .install(&source, "night-blue", false, None, true)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "theme-package-mismatch");
        assert_eq!(world.themes.list().await.unwrap().themes.len(), 0);
    }

    #[tokio::test]
    async fn installing_refuses_unknown_incompatible_and_failing_downloads() {
        let world = world(Reach::Public);
        let bytes = night_blue();
        let source = ready(&world, &bytes).await;
        let error = world
            .service
            .install(&source, "ghost-theme", false, None, true)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "catalog-theme-not-found");
        let error = world
            .service
            .install("111111111111", "night-blue", false, None, true)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "catalog-source-not-found");
        let error = world
            .service
            .install(&source, "Bad Id", false, None, true)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "theme-id-invalid");

        let mut old = entry("1.0.0", &bytes);
        old["sdkVersion"] = Value::from("^9.0");
        world.fetcher.answers.lock().clear();
        world.fetcher.answer(SOURCE, index(&[old]));
        let error = world
            .service
            .install(&source, "night-blue", false, None, true)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "catalog-theme-incompatible");

        for (failure, code) in [
            (FetchError::Timeout, "catalog-timeout"),
            (FetchError::TooLarge, "catalog-too-large"),
            (FetchError::Status(404), "catalog-http-error"),
            (FetchError::Refused, "catalog-address-refused"),
        ] {
            world.fetcher.answers.lock().clear();
            world
                .fetcher
                .answer(SOURCE, index(&[entry("1.0.0", &bytes)]));
            world.fetcher.answer(PACKAGE_URL, Err(failure));
            let error = world
                .service
                .install(&source, "night-blue", false, None, true)
                .await
                .unwrap_err();
            assert_eq!(error.code(), code);
        }
        assert_eq!(world.themes.list().await.unwrap().themes.len(), 0);
    }

    #[test]
    fn stored_sources_round_trip() {
        let url = CatalogUrl::parse(SOURCE, Reach::Public).unwrap();
        let sources = vec![CatalogSource::new(url, Timestamp::from_millis(5))];
        let text = sources_json(&sources).to_string();
        assert_eq!(parse_sources(&text), Some(sources));
        assert_eq!(parse_sources("{}"), None);
        assert_eq!(parse_sources(r#"[{"url":"https://a.example.com/"}]"#), None);
    }

    #[tokio::test]
    async fn a_catalog_package_with_code_needs_a_confirmation() {
        let world = world(Reach::Public);
        let mut files = package();
        files.push(crate::theme_package::tests::file("main.js", "run()"));
        let bytes = archive(&files);
        let source = ready(&world, &bytes).await;
        let error = world
            .service
            .install(&source, "night-blue", false, None, true)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "theme-confirmation-required");
        let facts = error.confirmation().unwrap().clone();
        assert!(facts.risk.has_code);
        assert_eq!(facts.sha256.as_deref(), Some(sha256_hex(&bytes).as_str()));
        assert_eq!(world.themes.list().await.unwrap().themes.len(), 0);
        let other = Some("0".repeat(64));
        let error = world
            .service
            .install(&source, "night-blue", false, other.as_deref(), true)
            .await
            .unwrap_err();
        assert_eq!(error.code(), "theme-confirmation-required");
        let upper = facts.sha256.as_deref().map(str::to_ascii_uppercase);
        let installed = world
            .service
            .install(&source, "night-blue", false, upper.as_deref(), true)
            .await
            .unwrap();
        assert!(installed.added.code);
    }
}
