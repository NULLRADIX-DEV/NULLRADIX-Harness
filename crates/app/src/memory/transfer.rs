//! Markdown export and import of memory entries.

use std::borrow::Cow;
use std::collections::HashMap;

use nullradix_domain::{
    Id, MemoryChanges, MemoryDetails, MemoryDraft, MemoryEntry, MemoryError, MemoryKind,
    MemoryScope, MemorySourceKind, MemoryState, OriginRef, Timestamp, Validity, content_hash,
    parse_source_file, split_why_how,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{MemoryActor, MemoryService, MemoryView, MemoryWrite, ScopeFilter, ScopeInput, field};
use crate::memory_secrets::{draft_fields, scan_fields};
use crate::{AppError, Change};

/// Largest import document in bytes.
pub const IMPORT_MAX: usize = 64 * 1024 * 1024;
/// Longest name of an imported file in characters.
pub const IMPORT_NAME_MAX: usize = 1024;
/// Largest export document in bytes.
const EXPORT_MAX: usize = 64 * 1024 * 1024;
const OPEN: &str = "<!-- memory";
const CLOSE: &str = "<!-- /memory";
const TITLE: &str = "# NULLRADIX memory\n\n";

/// What an import did, entry by entry.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub added: u64,
    pub updated: u64,
    pub unchanged: u64,
    /// Blocks that were damaged, invalid or hit a rejected entry; files that were left out.
    pub skipped: u64,
    /// Entries left out because their title, text or tags seem to hold a secret.
    pub skipped_secrets: u64,
}

/// Where an import puts its entries and what the document is called.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportOptions {
    /// Replaces the scope of every entry; none keeps block scopes and puts files everywhere.
    pub scope: Option<ScopeInput>,
    /// File name or relative path as the client read it; a re-import of it updates one entry.
    pub name: Option<String>,
}

/// The fields an export writes on the opening line of an entry.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Header<'a> {
    id: String,
    scope: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    board: Option<String>,
    kind: &'static str,
    state: &'static str,
    title: &'a str,
    tags: &'a [String],
    always: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    valid_from: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    valid_until: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    why: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    how_to_apply: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    origin_ref: Option<String>,
    /// Format mark: the fields above are complete, the text holds no Why or How lines to move.
    details: u8,
}

/// The fields an import reads; anything else on the line is ignored.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Fields {
    id: Option<String>,
    scope: Option<String>,
    project: Option<String>,
    board: Option<String>,
    kind: Option<String>,
    title: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    always: bool,
    valid_from: Option<i64>,
    valid_until: Option<i64>,
    why: Option<String>,
    how_to_apply: Option<String>,
    description: Option<String>,
    origin_ref: Option<String>,
    details: Option<u8>,
}

fn is_marker(line: &str) -> bool {
    line.starts_with(OPEN) || line.starts_with(CLOSE)
}

/// A body line that would read as a marker gets one more backslash in front.
fn escape_line(line: &str) -> Cow<'_, str> {
    if is_marker(line.trim_start_matches('\\')) {
        Cow::Owned(format!("\\{line}"))
    } else {
        Cow::Borrowed(line)
    }
}

/// The line as it was before [`escape_line`]: one backslash less in front of a marker.
fn unescape_line(line: &str) -> &str {
    let plain = line.trim_start_matches('\\');
    if plain.len() < line.len() && is_marker(plain) {
        &line[1..]
    } else {
        line
    }
}

/// Why a document was not written.
#[derive(Debug)]
pub(super) enum RenderError {
    TooLarge,
    Json(serde_json::Error),
}

/// One Markdown document of at most `limit` bytes with every entry between its markers.
pub(super) fn render(views: &[MemoryView], limit: usize) -> Result<String, RenderError> {
    let mut text = String::from(TITLE);
    for view in views {
        if text.len() > limit {
            return Err(RenderError::TooLarge);
        }
        let record = view.entry.record();
        let header = Header {
            id: record.id.to_string(),
            scope: record.scope.name(),
            project: view.project_key.as_deref(),
            board: record.scope.board().map(|board| board.to_string()),
            kind: record.kind.as_str(),
            state: record.state.as_str(),
            title: &record.title,
            tags: &record.tags,
            always: record.always,
            valid_from: record.validity.from.map(Timestamp::as_millis),
            valid_until: record.validity.until.map(Timestamp::as_millis),
            why: record.details.why.as_deref(),
            how_to_apply: record.details.how_to_apply.as_deref(),
            description: record.details.description.as_deref(),
            origin_ref: record.details.origin_ref.as_ref().map(ToString::to_string),
            details: 1,
        };
        text.push_str(OPEN);
        text.push(' ');
        text.push_str(&serde_json::to_string(&header).map_err(RenderError::Json)?);
        text.push_str(" -->\n");
        for (n, line) in record.body.split('\n').enumerate() {
            if n > 0 {
                text.push('\n');
            }
            text.push_str(&escape_line(line));
        }
        text.push('\n');
        text.push_str(CLOSE);
        text.push_str(" -->\n\n");
    }
    if text.len() > limit {
        return Err(RenderError::TooLarge);
    }
    Ok(text)
}

/// One entry of a document: the fields of its opening line and its body.
struct Block {
    fields: Fields,
    body: String,
}

struct Parsed {
    blocks: Vec<Block>,
    /// Blocks whose opening line or ending was damaged.
    damaged: u64,
}

fn fields_of(line: &str) -> Option<Fields> {
    let json = line
        .strip_prefix(OPEN)?
        .trim()
        .strip_suffix("-->")?
        .trim_end();
    serde_json::from_str(json).ok()
}

/// The blocks of a document; text outside them is ignored.
fn parse(text: &str) -> Parsed {
    let mut parsed = Parsed {
        blocks: Vec::new(),
        damaged: 0,
    };
    // the fields of the open block, none when its opening line was damaged
    let mut open: Option<(Option<Fields>, Vec<&str>)> = None;
    for raw in text.split('\n') {
        let line = raw.trim_end_matches('\r');
        match open.take() {
            None => {
                if line.starts_with(OPEN) {
                    open = Some((fields_of(line), Vec::new()));
                }
            }
            Some((fields, lines)) if line.starts_with(CLOSE) => match fields {
                Some(fields) => parsed.blocks.push(Block {
                    fields,
                    body: lines.join("\n"),
                }),
                None => parsed.damaged += 1,
            },
            Some(_) if line.starts_with(OPEN) => {
                parsed.damaged += 1;
                open = Some((fields_of(line), Vec::new()));
            }
            Some((fields, mut lines)) => {
                lines.push(unescape_line(line));
                open = Some((fields, lines));
            }
        }
    }
    if open.is_some() {
        parsed.damaged += 1;
    }
    parsed
}

#[must_use]
pub fn import_too_large() -> AppError {
    field(
        "memory-import-too-large",
        "body",
        format!("the import has more than {IMPORT_MAX} bytes"),
    )
}

#[must_use]
pub fn export_too_large() -> AppError {
    field(
        "memory-export-too-large",
        "scope",
        format!(
            "the export has more than {EXPORT_MAX} bytes; narrow it with scope=global, \
             project=KEY or board=ID"
        ),
    )
}

fn not_text() -> AppError {
    field(
        "memory-import-invalid",
        "body",
        String::from("the import is not UTF-8 text"),
    )
}

/// An entry of a document that passed every check.
struct Prepared {
    id: Id<MemoryEntry>,
    draft: MemoryDraft,
    /// A plain file brings its title and text only; the rest stays as the person left it.
    text_only: bool,
    /// Under a target scope: the id of the copy, and whether the block itself names the target.
    copy: Option<Copy>,
}

struct Copy {
    id: Id<MemoryEntry>,
    declared_here: bool,
}

type ScopeKey = (String, Option<String>, Option<String>);

/// A parsed document: the blocks of an export, or the one entry of a plain file.
enum Document {
    Export(Parsed),
    Plain(Box<Result<Option<Prepared>, MemoryError>>),
}

fn file_invalid(error: &MemoryError) -> AppError {
    field("memory-import-file-invalid", "body", error.to_string())
}

/// An export starts with its title or holds a well-formed block; anything else is one file.
fn is_export(text: &str, parsed: &Parsed) -> bool {
    let first = text.trim_start().lines().next().unwrap_or("");
    first.trim_end() == TITLE.trim_end() || !parsed.blocks.is_empty()
}

fn name_invalid(message: String) -> AppError {
    field("memory-import-name-invalid", "name", message)
}

/// The trimmed name; none when it is blank.
fn checked_name(name: Option<&str>) -> Result<Option<&str>, AppError> {
    let Some(name) = name.map(str::trim).filter(|name| !name.is_empty()) else {
        return Ok(None);
    };
    let length = name.chars().count();
    if length > IMPORT_NAME_MAX {
        return Err(name_invalid(format!(
            "the name has {length} characters, at most {IMPORT_NAME_MAX}"
        )));
    }
    if name.chars().any(char::is_control) {
        return Err(name_invalid(String::from(
            "the name holds a control character",
        )));
    }
    Ok(Some(name))
}

/// The entries without a secret in them, and how many had one; the scan runs off the runtime.
async fn without_secrets(entries: Vec<Prepared>) -> Result<(Vec<Prepared>, u64), AppError> {
    tokio::task::spawn_blocking(move || {
        let mut skipped = 0;
        let kept = entries
            .into_iter()
            .filter(|entry| {
                let fields = draft_fields(&entry.draft);
                let hit = scan_fields(fields.iter().map(|(field, text)| (*field, text.as_str())));
                if let Some(hit) = hit {
                    tracing::info!(
                        entry = %entry.id,
                        field = hit.field,
                        kind = hit.kind.as_str(),
                        "import skips a secret"
                    );
                    skipped += 1;
                }
                hit.is_none()
            })
            .collect();
        (kept, skipped)
    })
    .await
    .map_err(AppError::internal)
}

/// The id of an import in a scope: the same scope and key give the same entry.
fn scoped_id(scope: MemoryScope, key: &str) -> Id<MemoryEntry> {
    let place = match scope {
        MemoryScope::Global => String::from("global"),
        MemoryScope::Project(project) => format!("project:{project}"),
        MemoryScope::Board { project, board } => format!("board:{project}:{board}"),
    };
    let digest = Sha256::digest(format!("nullradix-memory-import\0{place}\0{key}").as_bytes());
    let mut bytes = [0u8; 16];
    for (slot, byte) in bytes.iter_mut().zip(digest.iter()) {
        *slot = *byte;
    }
    Id::from_uuid(uuid::Builder::from_custom_bytes(bytes).into_uuid())
}

/// The entry of a plain file; none when it is left out, an error when it cannot be an entry.
fn plain_entry(
    scope: MemoryScope,
    name: Option<&str>,
    text: &str,
) -> Result<Option<Prepared>, MemoryError> {
    let file = name.map_or("", |name| name.rsplit(['/', '\\']).next().unwrap_or(name));
    if file.eq_ignore_ascii_case("MEMORY.md") || text.trim().is_empty() {
        return Ok(None);
    }
    let kind = if file.eq_ignore_ascii_case("CLAUDE.md") {
        MemorySourceKind::ClaudeMd
    } else {
        MemorySourceKind::ClaudeMemory
    };
    let parsed = parse_source_file(kind, name.unwrap_or(""), text)?;
    let draft = MemoryDraft::new::<&str>(
        scope,
        parsed.kind,
        &parsed.title,
        &parsed.body,
        &[],
        parsed.always,
        Validity::default(),
    )?
    .with_details(parsed.details);
    // only a path names a file for good; a bare name is told apart by its content
    let key = match name {
        Some(path) if path.contains(['/', '\\']) => format!("path:{path}"),
        Some(bare) => format!("file:{bare}\0{}", content_hash(text)),
        None => format!("hash:{}", content_hash(text)),
    };
    Ok(Some(Prepared {
        id: scoped_id(scope, &key),
        draft,
        text_only: true,
        copy: None,
    }))
}

/// The details after an import: what it names wins, the rest stays as the person left it.
// an import keeps a field its block leaves out, so it cannot clear one; originRef is taken as is
fn merged_details(current: &MemoryDetails, incoming: MemoryDetails) -> MemoryDetails {
    MemoryDetails {
        why: incoming.why.or_else(|| current.why.clone()),
        how_to_apply: incoming
            .how_to_apply
            .or_else(|| current.how_to_apply.clone()),
        description: incoming.description.or_else(|| current.description.clone()),
        review_at: current.review_at,
        origin_ref: incoming.origin_ref.or_else(|| current.origin_ref.clone()),
    }
}

/// What an import sets on an entry that exists: a plain file brings its title, text and details.
fn changes_of(
    draft: MemoryDraft,
    text_only: bool,
    keep_scope: bool,
    current: &MemoryDetails,
) -> MemoryChanges {
    let details = Some(merged_details(current, draft.details));
    if text_only {
        return MemoryChanges {
            title: Some(draft.title),
            body: Some(draft.body),
            details,
            ..MemoryChanges::default()
        };
    }
    MemoryChanges {
        // a copy the person moved stays where it is
        scope: (!keep_scope).then_some(draft.scope),
        kind: Some(draft.kind),
        title: Some(draft.title),
        body: Some(draft.body),
        tags: Some(draft.tags),
        always: Some(draft.always),
        validity: Some(draft.validity),
        details,
    }
}

/// An entry with the id it writes to and what is stored under that id now.
struct Resolved {
    id: Id<MemoryEntry>,
    /// The entry keeps its own id; false for a copy.
    direct: bool,
    current: Option<MemoryEntry>,
    entry: Prepared,
}

/// Where each entry goes: its own id, or under a target the id of its copy; rejected ones drop out.
async fn resolve(
    write: &mut dyn MemoryWrite,
    entries: Vec<Prepared>,
    skipped: &mut u64,
) -> Result<Vec<Resolved>, AppError> {
    let mut resolved = Vec::with_capacity(entries.len());
    for mut entry in entries {
        let own = write.entry(entry.id).await?;
        let Some(copy) = entry.copy.take() else {
            let id = entry.id;
            resolved.push(Resolved {
                id,
                direct: true,
                current: own,
                entry,
            });
            continue;
        };
        if own
            .as_ref()
            .is_some_and(|own| own.record().state == MemoryState::Rejected)
        {
            *skipped += 1;
            continue;
        }
        // the entry itself when it lives in the target now or, if it is new, names the target
        let direct = own.as_ref().map_or(copy.declared_here, |own| {
            own.record().scope == entry.draft.scope
        });
        let (id, current) = if direct {
            (entry.id, own)
        } else {
            (copy.id, write.entry(copy.id).await?)
        };
        resolved.push(Resolved {
            id,
            direct,
            current,
            entry,
        });
    }
    Ok(resolved)
}

/// Per entry whether it is the one written to its id: the last direct one, else the last copy.
fn winners(resolved: &[Resolved]) -> Vec<bool> {
    let mut best: HashMap<Id<MemoryEntry>, (usize, bool)> = HashMap::new();
    for (index, item) in resolved.iter().enumerate() {
        let slot = best.entry(item.id).or_insert((index, item.direct));
        if item.direct || !slot.1 {
            *slot = (index, item.direct);
        }
    }
    resolved
        .iter()
        .enumerate()
        .map(|(index, item)| best.get(&item.id).is_some_and(|(won, _)| *won == index))
        .collect()
}

impl MemoryService {
    /// The entries of `scope` that are not rejected as one Markdown document; the person only.
    pub async fn export(
        &self,
        actor: &MemoryActor,
        scope: ScopeFilter,
    ) -> Result<String, AppError> {
        self.export_within(actor, scope, EXPORT_MAX).await
    }

    async fn export_within(
        &self,
        actor: &MemoryActor,
        scope: ScopeFilter,
        limit: usize,
    ) -> Result<String, AppError> {
        actor.require_person("exporting memory entries")?;
        let views = self.repository.export_entries(scope).await?;
        let rendered = tokio::task::spawn_blocking(move || render(&views, limit))
            .await
            .map_err(AppError::internal)?;
        match rendered {
            Ok(text) => Ok(text),
            Err(RenderError::TooLarge) => Err(export_too_large()),
            Err(RenderError::Json(error)) => Err(AppError::internal(error)),
        }
    }

    /// The scope a block names, resolved once per distinct spelling; none when it is invalid.
    async fn imported_scope(
        &self,
        cache: &mut HashMap<ScopeKey, Option<MemoryScope>>,
        fields: &Fields,
    ) -> Result<Option<MemoryScope>, AppError> {
        // a block that names a project or board but no scope means that scope
        let scope = fields.scope.clone().unwrap_or_else(|| {
            String::from(match (&fields.project, &fields.board) {
                (_, Some(_)) => "board",
                (Some(_), None) => "project",
                (None, None) => "global",
            })
        });
        let key = (scope, fields.project.clone(), fields.board.clone());
        if let Some(known) = cache.get(&key) {
            return Ok(*known);
        }
        let input = ScopeInput {
            scope: key.0.clone(),
            project: key.1.clone(),
            board: key.2.clone(),
        };
        let resolved = match self.scope(&input).await {
            Ok(scope) => Some(scope),
            Err(error) if error.fields().is_empty() => return Err(error),
            Err(_) => None,
        };
        cache.insert(key, resolved);
        Ok(resolved)
    }

    async fn prepared(
        &self,
        cache: &mut HashMap<ScopeKey, Option<MemoryScope>>,
        target: Option<MemoryScope>,
        block: Block,
    ) -> Result<Option<Prepared>, AppError> {
        let Block { fields, body } = block;
        let id = fields
            .id
            .as_deref()
            .and_then(|text| text.trim().parse::<Uuid>().ok())
            .map(Id::from_uuid);
        let kind = fields
            .kind
            .as_deref()
            .and_then(|text| MemoryKind::parse(text).ok());
        let (Some(id), Some(kind), Some(title)) = (id, kind, fields.title.as_deref()) else {
            return Ok(None);
        };
        let own = self.imported_scope(cache, &fields).await?;
        // under a target the write decides between the entry and a copy of it
        let (scope, copy) = match (target, own) {
            (Some(target), own) => (
                target,
                Some(Copy {
                    id: scoped_id(target, &format!("id:{id}")),
                    declared_here: own == Some(target),
                }),
            ),
            (None, Some(own)) => (own, None),
            (None, None) => return Ok(None),
        };
        let Ok(validity) = Validity::new(
            fields.valid_from.map(Timestamp::from_millis),
            fields.valid_until.map(Timestamp::from_millis),
        ) else {
            return Ok(None);
        };
        // a field on the opening line wins; a block without the format mark may hold them in
        // its text, one of an export holds the text as it is
        let split = split_why_how(
            &body,
            fields.details.is_none() && fields.why.is_none(),
            fields.details.is_none() && fields.how_to_apply.is_none(),
        );
        let Ok(details) = MemoryDetails::new(
            fields.why.as_deref().or(split.why.as_deref()),
            fields
                .how_to_apply
                .as_deref()
                .or(split.how_to_apply.as_deref()),
            fields.description.as_deref(),
            None,
            fields
                .origin_ref
                .as_deref()
                .and_then(|text| OriginRef::parse(text).ok()),
        ) else {
            return Ok(None);
        };
        let draft = MemoryDraft::new(
            scope,
            kind,
            title,
            &split.body,
            &fields.tags,
            fields.always,
            validity,
        );
        Ok(draft.ok().map(|draft| Prepared {
            id,
            draft: draft.with_details(details),
            text_only: false,
            copy,
        }))
    }

    /// Imports with the scopes the blocks name and no file name.
    pub async fn import(
        &self,
        actor: &MemoryActor,
        bytes: Vec<u8>,
    ) -> Result<ImportReport, AppError> {
        self.import_with(actor, bytes, &ImportOptions::default())
            .await
    }

    /// Updates the entries named by id and adds the others; a rejected one is skipped.
    pub async fn import_with(
        &self,
        actor: &MemoryActor,
        bytes: Vec<u8>,
        options: &ImportOptions,
    ) -> Result<ImportReport, AppError> {
        actor.require_person("importing memory entries")?;
        if bytes.len() > IMPORT_MAX {
            return Err(import_too_large());
        }
        let name = checked_name(options.name.as_deref())?.map(str::to_owned);
        let target = match &options.scope {
            Some(input) => Some(self.scope(input).await?),
            None => None,
        };
        let text = String::from_utf8(bytes).map_err(|_| not_text())?;
        let plain_scope = target.unwrap_or(MemoryScope::Global);
        let document = tokio::task::spawn_blocking(move || {
            let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
            let parsed = parse(text);
            if is_export(text, &parsed) {
                Document::Export(parsed)
            } else {
                Document::Plain(Box::new(plain_entry(plain_scope, name.as_deref(), text)))
            }
        })
        .await
        .map_err(AppError::internal)?;
        let mut report = ImportReport::default();
        let mut entries = Vec::new();
        match document {
            Document::Plain(plain) => match *plain {
                Err(error) => return Err(file_invalid(&error)),
                Ok(Some(entry)) => entries.push(entry),
                Ok(None) => report.skipped += 1,
            },
            Document::Export(parsed) => {
                // a title with nothing under it still shows that the import saw the file
                let hollow = parsed.blocks.is_empty() && parsed.damaged == 0;
                report.skipped = parsed.damaged + u64::from(hollow);
                let mut cache = HashMap::new();
                for block in parsed.blocks {
                    match self.prepared(&mut cache, target, block).await? {
                        Some(entry) => entries.push(entry),
                        None => report.skipped += 1,
                    }
                }
            }
        }
        let (entries, secrets) = without_secrets(entries).await?;
        report.skipped_secrets = secrets;
        let now = self.clock.now();
        let mut write = self.repository.begin().await?;
        let mut last: Option<Change> = None;
        let resolved = resolve(write.as_mut(), entries, &mut report.skipped).await?;
        let won = winners(&resolved);
        for (item, won) in resolved.into_iter().zip(won) {
            let Resolved {
                id,
                direct,
                current,
                entry: Prepared {
                    draft, text_only, ..
                },
            } = item;
            if !won {
                report.skipped += 1;
                continue;
            }
            let change = match current {
                None => {
                    report.added += 1;
                    Some(write.insert(&MemoryEntry::imported(id, draft, now)).await?)
                }
                Some(current) if current.record().state == MemoryState::Rejected => {
                    report.skipped += 1;
                    None
                }
                Some(current) => {
                    let changes = changes_of(draft, text_only, !direct, &current.record().details);
                    let next = current
                        .edited(changes, now)
                        .map_err(|error| super::memory_invalid(&error))?;
                    if next == current {
                        report.unchanged += 1;
                        None
                    } else {
                        let change = write.update(&next, current.record().version).await?;
                        report.updated += 1;
                        Some(change)
                    }
                }
            };
            if change.is_some() {
                last = change;
            }
        }
        write.commit().await?;
        if let Some(change) = last {
            self.signal.notify(&change);
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u128) -> Id<MemoryEntry> {
        Id::from_uuid(Uuid::from_u128(n))
    }

    fn view(n: u128, scope: MemoryScope, key: Option<&str>, title: &str, body: &str) -> MemoryView {
        let validity = Validity::new(
            Some(Timestamp::from_millis(5)),
            Some(Timestamp::from_millis(9)),
        )
        .unwrap();
        let draft = MemoryDraft::new(
            scope,
            MemoryKind::Rule,
            title,
            body,
            &["b-tag", "a-tag"],
            true,
            validity,
        )
        .unwrap();
        MemoryView {
            entry: MemoryEntry::by_person(id(n), draft, Timestamp::from_millis(1)),
            project_key: key.map(str::to_owned),
        }
    }

    fn bodies_of(views: &[MemoryView]) -> Vec<String> {
        let text = render(views, usize::MAX).unwrap();
        parse(&text)
            .blocks
            .into_iter()
            .map(|block| block.body)
            .collect()
    }

    #[test]
    fn bodies_with_marker_lines_and_backslashes_come_back_as_they_were() {
        let tricky = [
            "plain",
            "ends with a line end\n",
            "<!-- memory {\"id\":\"x\"} -->\nafter",
            "<!-- /memory -->",
            "\\<!-- memory",
            "\\\\<!-- /memory -->\nnext",
            "\\\\\\<!-- memory",
            "a\n<!-- memory\n<!-- /memory\n\\<!-- /memory\nb",
            "not at the start <!-- memory and \\<!-- memory",
            "C:\\dir\\new\\\\ \\n \\",
            "  <!-- memory indented stays",
            "x\n\n\n",
        ];
        let views: Vec<MemoryView> = tricky
            .iter()
            .zip(1u128..)
            .map(|(body, n)| view(n, MemoryScope::Global, None, "T", body))
            .collect();
        let back = bodies_of(&views);
        assert_eq!(back.len(), tricky.len());
        for (expected, got) in tricky.iter().zip(&back) {
            assert_eq!(got, expected);
        }
    }

    #[test]
    fn a_marker_line_gets_one_more_backslash_and_other_lines_stay() {
        let body =
            "<!-- memory a\n\\<!-- /memory b\n\\\\<!-- memory c\nplain \\ line\nx <!-- memory";
        let text = render(&[view(1, MemoryScope::Global, None, "T", body)], usize::MAX).unwrap();
        for line in [
            "\\<!-- memory a",
            "\\\\<!-- /memory b",
            "\\\\\\<!-- memory c",
            "plain \\ line",
            "x <!-- memory",
        ] {
            assert!(
                text.lines().any(|found| found == line),
                "{line:?} in {text}"
            );
        }
        let markers = text
            .lines()
            .filter(|line| line.starts_with(OPEN) || line.starts_with(CLOSE))
            .count();
        assert_eq!(markers, 2, "only the real opening and closing line: {text}");
    }

    #[test]
    fn the_opening_line_names_the_scope_by_project_key_and_board_id() {
        let project = Id::from_uuid(Uuid::from_u128(0x10));
        let board = Id::from_uuid(Uuid::from_u128(0x20));
        let views = [
            view(1, MemoryScope::Global, None, "G", "g"),
            view(2, MemoryScope::Project(project), Some("ARC"), "P", "p"),
            view(
                3,
                MemoryScope::Board { project, board },
                Some("ARC"),
                "B",
                "b",
            ),
        ];
        let text = render(&views, usize::MAX).unwrap();
        let heads: Vec<&str> = text.lines().filter(|l| l.starts_with(OPEN)).collect();
        assert_eq!(heads.len(), 3);
        assert!(heads[0].contains("\"scope\":\"global\"") && !heads[0].contains("project"));
        assert!(heads[1].contains("\"scope\":\"project\",\"project\":\"ARC\""));
        assert!(!heads[1].contains("board"));
        assert!(
            heads[2]
                .contains("\"project\":\"ARC\",\"board\":\"00000000-0000-0000-0000-000000000020\"")
        );
        assert!(heads[0].contains("\"tags\":[\"a-tag\",\"b-tag\"]"));
        assert!(heads[0].contains("\"always\":true"));
        assert!(heads[0].contains("\"validFrom\":5,\"validUntil\":9"));
        assert!(heads[0].ends_with(" -->"));
    }

    #[test]
    fn a_title_with_marker_text_stays_on_its_line() {
        let title = "ends with --> and <!-- /memory --> and \\ and \"quotes\"";
        let text = render(
            &[view(1, MemoryScope::Global, None, title, "body")],
            usize::MAX,
        )
        .unwrap();
        let parsed = parse(&text);
        assert_eq!(parsed.damaged, 0);
        assert_eq!(parsed.blocks.len(), 1);
        assert_eq!(parsed.blocks[0].fields.title.as_deref(), Some(title));
    }

    #[test]
    fn text_around_the_blocks_is_ignored() {
        let text = "# My notes\n\nintro\n<!-- memory {\"id\":\"1\"} -->\nbody\ntrailing\n<!-- /memory -->\nafter\n";
        let parsed = parse(text);
        assert_eq!(parsed.blocks.len(), 1);
        assert_eq!(parsed.blocks[0].body, "body\ntrailing");
        assert_eq!(parsed.damaged, 0);
        let stray = parse("a\n<!-- /memory -->\nb\n");
        assert!(stray.blocks.is_empty());
        assert_eq!(stray.damaged, 0);
    }

    #[test]
    fn damaged_blocks_are_counted_and_do_not_take_their_neighbours_down() {
        let text = "<!-- memory {not json} -->\nlost\n<!-- /memory -->\n\
                    <!-- memory {\"id\":\"2\"} -->\nunterminated\n\
                    <!-- memory {\"id\":\"1\"} -->\nok\n<!-- /memory -->\n\
                    <!-- memory {\"id\":\"3\"} -->\ncut off";
        let parsed = parse(text);
        assert_eq!(parsed.blocks.len(), 1);
        assert_eq!(parsed.blocks[0].body, "ok");
        assert_eq!(parsed.damaged, 3);
    }

    #[test]
    fn windows_line_ends_are_read_like_unix_ones() {
        let text = "<!-- memory {\"id\":\"1\"} -->\r\nline one\r\nline two\r\n<!-- /memory -->\r\n";
        let parsed = parse(text);
        assert_eq!(parsed.blocks.len(), 1);
        assert_eq!(parsed.blocks[0].body, "line one\nline two");
    }

    #[test]
    fn an_empty_document_has_no_blocks() {
        assert!(parse("").blocks.is_empty());
        let none = render(&[], usize::MAX).unwrap();
        assert_eq!(none, TITLE);
        assert!(parse(&none).blocks.is_empty());
    }

    #[test]
    fn the_size_limit_and_the_encoding_are_field_problems() {
        assert_eq!(import_too_large().code(), "memory-import-too-large");
        assert_eq!(import_too_large().fields()[0].field, "body");
        assert_eq!(not_text().code(), "memory-import-invalid");
    }

    #[test]
    fn an_export_one_byte_over_the_limit_is_refused() {
        let views = [view(1, MemoryScope::Global, None, "T", "body")];
        let text = render(&views, usize::MAX).unwrap();
        assert!(render(&views, text.len()).is_ok());
        assert!(matches!(
            render(&views, text.len() - 1),
            Err(RenderError::TooLarge)
        ));
        assert_eq!(export_too_large().code(), "memory-export-too-large");
        assert!(export_too_large().message().contains("scope=global"));
    }

    #[test]
    fn the_caps_are_64_mib() {
        assert_eq!(IMPORT_MAX, 64 * 1024 * 1024);
        assert_eq!(EXPORT_MAX, 64 * 1024 * 1024);
    }
}
