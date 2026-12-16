use std::collections::HashMap;

use async_trait::async_trait;
use nullradix_app::memory::{
    AreaCount, CONTEXT_BUDGET_FEED_ID, CodeTarget, DuplicateCandidates, GapRow, GraphCodeRows,
    GraphFilter, GraphLookup, GraphNode, GraphRows, MATCH_END, MATCH_START, MemoryCursor,
    MemoryFilter, MemoryPage, MemoryRepository, MemorySummary, MemoryView, MemoryWrite,
    ScopeFilter, SourceFileState, Undescribed, UpkeepList, UsageRow, VersionDetail, VersionPage,
    WriteTotals, missing,
};
use nullradix_app::{AppError, Change, ChangeOp, Entity};
use nullradix_domain::{
    Board, BodyReferences, CONTEXT_BUDGET_MAX, CONTEXT_BUDGET_MIN, CodeLink, CodeLinkId,
    CodeLinkTarget, EntrySource, GraphEntry, GraphSource, Id, LinkCheck, MemoryDetails,
    MemoryEntry, MemoryKind, MemoryOrigin, MemoryRecord, MemoryScope, MemorySource, MemoryState,
    NewCodeLink, OriginRef, Project, Repository, Revision, SOURCE_KEPT_NOTE, SourceFrontMatter,
    Timestamp, Validity, Version, memory_summary,
};
use sqlx::{QueryBuilder, Row as _, Sqlite, SqliteConnection, Transaction};
use uuid::Uuid;

use crate::error::{database, missed_guard};
use crate::{
    Store, StoreError, change_feed, memory_code_links, memory_duplicates, memory_history,
    memory_upkeep, memory_usage,
};

/// Key of the row in the settings table that holds the context budgets of the projects.
const BUDGET_KEY: &str = "memory-context";

/// The budgets a stored row holds by project id; damaged or out-of-range ones are none.
fn budgets_in(text: &str) -> std::collections::BTreeMap<String, usize> {
    serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|value| {
            value.get("budgets")?.as_object().map(|map| {
                map.iter()
                    .filter_map(|(key, value)| {
                        let tokens = usize::try_from(value.as_u64()?).ok()?;
                        (CONTEXT_BUDGET_MIN..=CONTEXT_BUDGET_MAX)
                            .contains(&tokens)
                            .then(|| (key.clone(), tokens))
                    })
                    .collect()
            })
        })
        .unwrap_or_default()
}

fn budget_of(text: &str, project: Id<Project>) -> Option<usize> {
    budgets_in(text)
        .get(&project.as_uuid().to_string())
        .copied()
}

/// Entries other than the always ones that one prompt index reads, by kind then recency.
pub(crate) const PROMPT_LINES_MAX: i64 = 400;
/// Characters of a body a prompt index line is read from.
const PROMPT_BODY_HEAD: i64 = 400;
/// Characters read from a body that opens with front matter, so the block can close.
const PROMPT_FRONT_HEAD: i64 = SUMMARY_HEAD_CHARS;
/// Characters of a body a list shows.
const EXCERPT_CHARS: i64 = 300;
/// Characters of a body the summary is read from.
const SUMMARY_HEAD_CHARS: i64 = 4096;
/// Entries one read of the export loads at once.
const EXPORT_CHUNK: usize = 500;
/// Trigram tokens a search snippet spans.
const SNIPPET_TOKENS: u8 = 16;
/// Letters a snippet spans: each trigram token adds one letter to its first three.
const SNIPPET_CHARS: usize = SNIPPET_TOKENS as usize + 2;

pub(crate) fn corrupt(what: &str) -> StoreError {
    StoreError::Corrupt(format!("invalid memory entry {what}"))
}

pub(crate) fn scope_of(
    scope: &str,
    project: Option<Uuid>,
    board: Option<Uuid>,
) -> Result<MemoryScope, StoreError> {
    match (scope, project, board) {
        ("global", None, None) => Ok(MemoryScope::Global),
        ("project", Some(project), None) => Ok(MemoryScope::Project(Id::from_uuid(project))),
        ("board", Some(project), Some(board)) => Ok(MemoryScope::Board {
            project: Id::from_uuid(project),
            board: Id::from_uuid(board),
        }),
        _ => Err(corrupt("scope")),
    }
}

fn tags_of(tags: &str) -> Vec<String> {
    tags.split(' ')
        .filter(|tag| !tag.is_empty())
        .map(str::to_owned)
        .collect()
}

fn validity_of(from: Option<i64>, until: Option<i64>) -> Validity {
    Validity {
        from: from.map(Timestamp::from_millis),
        until: until.map(Timestamp::from_millis),
    }
}

/// The seqs as the JSON array the reads by seq take.
fn seq_list(seqs: &[i64]) -> String {
    let items: Vec<String> = seqs.iter().map(i64::to_string).collect();
    format!("[{}]", items.join(","))
}

struct Row {
    id: Uuid,
    scope: String,
    project_id: Option<Uuid>,
    board_id: Option<Uuid>,
    kind: String,
    state: String,
    title: String,
    body: String,
    tags: String,
    always: i64,
    origin: String,
    proposed_by: Option<String>,
    source_id: Option<Uuid>,
    source_path: Option<String>,
    source_hash: Option<String>,
    valid_from: Option<i64>,
    valid_until: Option<i64>,
    decided_at: Option<i64>,
    decision_note: Option<String>,
    created_at: i64,
    updated_at: i64,
    version: i64,
    why: Option<String>,
    how_to_apply: Option<String>,
    description: Option<String>,
    review_at: Option<i64>,
    origin_ref: Option<String>,
    project_key: Option<String>,
}

impl Row {
    fn into_view(self) -> Result<MemoryView, StoreError> {
        let entry = MemoryEntry::restore(MemoryRecord {
            id: Id::from_uuid(self.id),
            scope: scope_of(&self.scope, self.project_id, self.board_id)?,
            kind: MemoryKind::parse(&self.kind).map_err(|_| corrupt("kind"))?,
            state: MemoryState::parse(&self.state).map_err(|_| corrupt("state"))?,
            title: self.title,
            body: self.body,
            tags: tags_of(&self.tags),
            always: self.always != 0,
            origin: MemoryOrigin::parse(&self.origin).map_err(|_| corrupt("origin"))?,
            proposed_by: self.proposed_by,
            source: match (self.source_id, self.source_path, self.source_hash) {
                (Some(id), Some(path), Some(hash)) => Some(EntrySource {
                    source: Id::from_uuid(id),
                    path,
                    hash,
                }),
                _ => None,
            },
            validity: validity_of(self.valid_from, self.valid_until),
            details: MemoryDetails {
                why: self.why,
                how_to_apply: self.how_to_apply,
                description: self.description,
                review_at: self.review_at.map(Timestamp::from_millis),
                origin_ref: self
                    .origin_ref
                    .map(|text| OriginRef::parse(&text).map_err(|_| corrupt("origin reference")))
                    .transpose()?,
            },
            decided_at: self.decided_at.map(Timestamp::from_millis),
            decision_note: self.decision_note,
            created_at: Timestamp::from_millis(self.created_at),
            updated_at: Timestamp::from_millis(self.updated_at),
            version: Version::from_stored(self.version),
        });
        Ok(MemoryView {
            entry,
            project_key: self.project_key,
        })
    }
}

/// Whole entries by seq, in the order given.
async fn views(
    connection: &mut SqliteConnection,
    seqs: &[i64],
) -> Result<Vec<MemoryView>, StoreError> {
    let list = seq_list(seqs);
    let rows = sqlx::query_as!(
        Row,
        r#"SELECT m.id AS "id: Uuid", m.scope, m.project_id AS "project_id: Uuid",
               m.board_id AS "board_id: Uuid", m.kind, m.state, m.title, m.body, m.tags,
               m.always, m.origin, m.proposed_by, m.source_id AS "source_id: Uuid", m.source_path,
               m.source_hash, m.valid_from, m.valid_until, m.decided_at,
               m.decision_note, m.created_at, m.updated_at, m.version, m.why, m.how_to_apply,
               m.description, m.review_at, m.origin_ref, p.key AS "project_key?"
           FROM json_each(?1) j
           JOIN memory_entries m ON m.seq = j.value
           LEFT JOIN projects p ON p.id = m.project_id
           ORDER BY j.key"#,
        list,
    )
    .fetch_all(&mut *connection)
    .await?;
    rows.into_iter().map(Row::into_view).collect()
}

pub(crate) async fn load(
    connection: &mut SqliteConnection,
    id: Id<MemoryEntry>,
) -> Result<Option<MemoryView>, StoreError> {
    let id = id.as_uuid();
    let seq = sqlx::query_scalar!("SELECT seq FROM memory_entries WHERE id = ?", id)
        .fetch_optional(&mut *connection)
        .await?;
    match seq {
        Some(seq) => Ok(views(connection, &[seq]).await?.pop()),
        None => Ok(None),
    }
}

struct SummaryRow {
    seq: i64,
    id: Uuid,
    scope: String,
    project_id: Option<Uuid>,
    board_id: Option<Uuid>,
    kind: String,
    state: String,
    title: String,
    excerpt: String,
    head: String,
    tags: String,
    always: i64,
    origin: String,
    proposed_by: Option<String>,
    source_path: Option<String>,
    valid_from: Option<i64>,
    valid_until: Option<i64>,
    updated_at: i64,
    version: i64,
    project_key: Option<String>,
}

impl SummaryRow {
    fn into_summary(self, snippet: Option<String>) -> Result<MemorySummary, StoreError> {
        Ok(MemorySummary {
            id: Id::from_uuid(self.id),
            scope: scope_of(&self.scope, self.project_id, self.board_id)?,
            project_key: self.project_key,
            kind: MemoryKind::parse(&self.kind).map_err(|_| corrupt("kind"))?,
            state: MemoryState::parse(&self.state).map_err(|_| corrupt("state"))?,
            title: self.title,
            excerpt: self.excerpt,
            summary: memory_summary(&self.head),
            tags: tags_of(&self.tags),
            always: self.always != 0,
            origin: MemoryOrigin::parse(&self.origin).map_err(|_| corrupt("origin"))?,
            proposed_by: self.proposed_by,
            source_path: self.source_path,
            validity: validity_of(self.valid_from, self.valid_until),
            updated_at: Timestamp::from_millis(self.updated_at),
            version: Version::from_stored(self.version),
            snippet,
        })
    }
}

/// The page of entries by seq, each with the start of its body.
async fn summaries(
    connection: &mut SqliteConnection,
    seqs: &[i64],
) -> Result<Vec<SummaryRow>, StoreError> {
    let list = seq_list(seqs);
    Ok(sqlx::query_as!(
        SummaryRow,
        r#"SELECT m.seq AS "seq!: i64", m.id AS "id: Uuid", m.scope,
               m.project_id AS "project_id: Uuid", m.board_id AS "board_id: Uuid", m.kind,
               m.state, m.title, substr(m.body, 1, ?2) AS "excerpt!: String",
               substr(m.body, 1, ?3) AS "head!: String", m.tags, m.always, m.origin,
               m.proposed_by, m.source_path, m.valid_from, m.valid_until,
               m.updated_at, m.version, p.key AS "project_key?"
           FROM json_each(?1) j
           JOIN memory_entries m ON m.seq = j.value
           LEFT JOIN projects p ON p.id = m.project_id
           ORDER BY j.key"#,
        list,
        EXCERPT_CHARS,
        SUMMARY_HEAD_CHARS,
    )
    .fetch_all(&mut *connection)
    .await?)
}

struct LookupRow {
    id: Uuid,
    scope: String,
    project_id: Option<Uuid>,
    board_id: Option<Uuid>,
    title: String,
    source_id: Option<Uuid>,
    source_path: Option<String>,
}

impl LookupRow {
    fn into_entry(self) -> Result<GraphEntry, StoreError> {
        Ok(GraphEntry {
            id: Id::from_uuid(self.id),
            scope: scope_of(&self.scope, self.project_id, self.board_id)?,
            title: self.title,
            source: match (self.source_id, self.source_path) {
                (Some(source), Some(path)) => Some(GraphSource {
                    source: Id::from_uuid(source),
                    path,
                }),
                _ => None,
            },
            references: BodyReferences::default(),
        })
    }
}

/// The lookup entries by seq, in the order given.
async fn lookup_rows(
    connection: &mut SqliteConnection,
    seqs: &[i64],
) -> Result<Vec<LookupRow>, StoreError> {
    let list = seq_list(seqs);
    Ok(sqlx::query_as!(
        LookupRow,
        r#"SELECT m.id AS "id: Uuid", m.scope, m.project_id AS "project_id: Uuid",
               m.board_id AS "board_id: Uuid", m.title,
               m.source_id AS "source_id: Uuid", m.source_path
           FROM json_each(?1) j
           JOIN memory_entries m ON m.seq = j.value
           ORDER BY j.key"#,
        list,
    )
    .fetch_all(&mut *connection)
    .await?)
}

/// The seqs of the newest `limit` entries of the filter, and whether more matched.
async fn graph_seqs(
    connection: &mut SqliteConnection,
    filter: &GraphFilter,
    limit: usize,
) -> Result<(Vec<i64>, bool), AppError> {
    let conditions = MemoryFilter {
        kind: filter.kind,
        kind_not: filter.kind_not,
        tag: filter.tag.clone(),
        scope: filter.scope,
        in_force_at: filter.in_force_at,
        ..MemoryFilter::default()
    };
    let mut builder = QueryBuilder::<Sqlite>::new("SELECT m.seq FROM memory_entries m WHERE 1 = 1");
    push_conditions(&mut builder, &conditions);
    if !filter.states.is_empty() {
        builder.push(" AND m.state IN (");
        let mut states = builder.separated(", ");
        for state in &filter.states {
            states.push_bind(state.as_str());
        }
        states.push_unseparated(")");
    }
    builder
        .push(" ORDER BY m.updated_at DESC, m.seq DESC LIMIT ")
        .push_bind(i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX));
    let rows = builder
        .build()
        .fetch_all(&mut *connection)
        .await
        .map_err(database)?;
    let mut seqs = rows
        .iter()
        .map(|row| row.try_get::<i64, _>(0))
        .collect::<Result<Vec<i64>, _>>()
        .map_err(database)?;
    let more = seqs.len() > limit;
    seqs.truncate(limit);
    Ok((seqs, more))
}

struct GraphRow {
    id: Uuid,
    scope: String,
    project_id: Option<Uuid>,
    board_id: Option<Uuid>,
    kind: String,
    state: String,
    title: String,
    tags: String,
    always: i64,
    source_id: Option<Uuid>,
    source_path: Option<String>,
    project_key: Option<String>,
}

impl GraphRow {
    fn into_node(self) -> Result<GraphNode, StoreError> {
        Ok(GraphNode {
            id: Id::from_uuid(self.id),
            scope: scope_of(&self.scope, self.project_id, self.board_id)?,
            project_key: self.project_key,
            kind: MemoryKind::parse(&self.kind).map_err(|_| corrupt("kind"))?,
            state: MemoryState::parse(&self.state).map_err(|_| corrupt("state"))?,
            title: self.title,
            tags: tags_of(&self.tags),
            always: self.always != 0,
            source: match (self.source_id, self.source_path) {
                (Some(source), Some(path)) => Some(GraphSource {
                    source: Id::from_uuid(source),
                    path,
                }),
                _ => None,
            },
        })
    }
}

/// The nodes of a graph by seq, in the order given.
async fn graph_rows(
    connection: &mut SqliteConnection,
    seqs: &[i64],
) -> Result<Vec<GraphRow>, StoreError> {
    let list = seq_list(seqs);
    Ok(sqlx::query_as!(
        GraphRow,
        r#"SELECT m.id AS "id: Uuid", m.scope, m.project_id AS "project_id: Uuid",
               m.board_id AS "board_id: Uuid", m.kind, m.state, m.title, m.tags, m.always,
               m.source_id AS "source_id: Uuid", m.source_path, p.key AS "project_key?"
           FROM json_each(?1) j
           JOIN memory_entries m ON m.seq = j.value
           LEFT JOIN projects p ON p.id = m.project_id
           ORDER BY j.key"#,
        list,
    )
    .fetch_all(&mut *connection)
    .await?)
}

/// The text around the hits of `expression`: body first, then title, then tags; no front matter.
async fn snippets(
    connection: &mut SqliteConnection,
    expression: &str,
    seqs: &[i64],
) -> Result<HashMap<i64, String>, StoreError> {
    let list = seq_list(seqs);
    let start = MATCH_START.to_string();
    let end = MATCH_END.to_string();
    let tokens = i64::from(SNIPPET_TOKENS);
    let rows = sqlx::query!(
        r#"SELECT rowid AS "seq!: i64",
               snippet(memory_search, 0, ?3, ?4, '...', ?5) AS "title!: String",
               highlight(memory_search, 1, ?3, ?4) AS "body!: String",
               snippet(memory_search, 2, ?3, ?4, '...', ?5) AS "tags!: String"
           FROM memory_search
           WHERE memory_search MATCH ?1 AND rowid IN (SELECT value FROM json_each(?2))"#,
        expression,
        list,
        start,
        end,
        tokens,
    )
    .fetch_all(&mut *connection)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|row| {
            let snippet = body_snippet(&row.body)
                .or_else(|| marked(row.title))
                .or_else(|| marked(row.tags))?;
            Some((row.seq, snippet))
        })
        .collect())
}

/// The text when it holds a hit.
fn marked(text: String) -> Option<String> {
    text.contains(MATCH_START).then_some(text)
}

/// A body hit read from the text after front matter, else from the description; else none.
fn body_snippet(body: &str) -> Option<String> {
    // the marks must not hide a fence or a key from the front matter reader
    let plain = without_marks(body);
    let (_, plain_rest) = SourceFrontMatter::split(&plain);
    let rest_at = marked_offset(body, plain.len() - plain_rest.len());
    let rest = &body[rest_at..];
    if rest.contains(MATCH_START) {
        return Some(window(rest));
    }
    // a hit in any other front matter line, such as the name, shows nothing
    let keyed = keys_without_marks(&body[..rest_at]);
    let (front, _) = SourceFrontMatter::split(&keyed);
    front
        .description()
        .filter(|description| description.contains(MATCH_START))
        .map(|description| window(&description))
}

/// The front matter block with no mark in a fence or a key; the values keep their marks.
fn keys_without_marks(block: &str) -> String {
    block
        .split_inclusive('\n')
        .map(line_without_key_marks)
        .collect()
}

/// A line whose fence or key, in the places the front matter reader looks, carries no marks.
fn line_without_key_marks(line: &str) -> String {
    let plain = without_marks(line);
    if matches!(plain.trim_end(), "---" | "...") {
        return plain;
    }
    let Some((key, value)) = line.split_once(':') else {
        return line.to_owned();
    };
    let key_plain = without_marks(key);
    // only a top level key or an indented `description` is read by key; text of a block is not
    if key_plain.starts_with(char::is_whitespace) && key_plain.trim() != "description" {
        return line.to_owned();
    }
    // a hit that runs on from the key into the value keeps its mark in the value
    let open = key.matches(MATCH_START).count() > key.matches(MATCH_END).count();
    let reopen = if open {
        MATCH_START.to_string()
    } else {
        String::new()
    };
    format!("{key_plain}:{reopen}{value}")
}

fn without_marks(text: &str) -> String {
    text.chars()
        .filter(|letter| *letter != MATCH_START && *letter != MATCH_END)
        .collect()
}

/// The byte offset in marked text where the text without marks has used `plain` bytes.
fn marked_offset(marked: &str, plain: usize) -> usize {
    let mut used = 0;
    for (at, letter) in marked.char_indices() {
        let mark = letter == MATCH_START || letter == MATCH_END;
        if used == plain && letter != MATCH_END {
            return at;
        }
        if !mark {
            used += letter.len_utf8();
        }
    }
    marked.len()
}

/// A cut of marked text around its first hit, `SNIPPET_CHARS` letters wide at least.
fn window(text: &str) -> String {
    let letters: Vec<char> = text.chars().collect();
    let visible = |letters: &[char]| {
        letters
            .iter()
            .filter(|letter| **letter != MATCH_START && **letter != MATCH_END)
            .count()
    };
    let Some(start) = letters.iter().position(|letter| *letter == MATCH_START) else {
        return text.to_owned();
    };
    let end = letters[start..]
        .iter()
        .position(|letter| *letter == MATCH_END)
        .map_or(letters.len(), |at| start + at);
    let hit = visible(&letters[start..end]);
    let spare = SNIPPET_CHARS.saturating_sub(hit);
    // the first mark opens the first hit, so every letter before it is plain text
    let after = visible(&letters[end..]).min(spare - start.min(spare / 2));
    let before = start.min(spare - after);
    let limit = before + hit + after;
    let mut out = String::new();
    if before < start {
        out.push_str("...");
    }
    let mut open = false;
    let mut shown = 0;
    for &letter in &letters[start - before..] {
        if shown == limit && letter != MATCH_END {
            if open {
                out.push(MATCH_END);
            }
            out.push_str("...");
            return out;
        }
        match letter {
            MATCH_START => open = true,
            MATCH_END => open = false,
            _ => shown += 1,
        }
        out.push(letter);
    }
    out
}

/// The stored columns of an entry, in the order the writes bind them.
struct Columns {
    scope: &'static str,
    project: Option<Uuid>,
    board: Option<Uuid>,
    kind: &'static str,
    state: &'static str,
    tags: String,
    origin: &'static str,
    valid_from: Option<i64>,
    valid_until: Option<i64>,
    decided_at: Option<i64>,
    review_at: Option<i64>,
    origin_ref: Option<String>,
}

fn columns(record: &MemoryRecord) -> Columns {
    Columns {
        scope: record.scope.name(),
        project: record.scope.project().map(|id| id.as_uuid()),
        board: record.scope.board().map(|id| id.as_uuid()),
        kind: record.kind.as_str(),
        state: record.state.as_str(),
        tags: record.tags.join(" "),
        origin: record.origin.as_str(),
        valid_from: record.validity.from.map(Timestamp::as_millis),
        valid_until: record.validity.until.map(Timestamp::as_millis),
        decided_at: record.decided_at.map(Timestamp::as_millis),
        review_at: record.details.review_at.map(Timestamp::as_millis),
        origin_ref: record.details.origin_ref.as_ref().map(ToString::to_string),
    }
}

pub(crate) struct Write(Transaction<'static, Sqlite>, Revision);

impl Write {
    /// Updates the guarded row; `keep` saves its old state in the history too.
    async fn write_update(
        &mut self,
        entry: &MemoryEntry,
        previous: Version,
        keep: bool,
    ) -> Result<Change, AppError> {
        let record = entry.record();
        let id = record.id.as_uuid();
        let values = columns(record);
        let updated_at = record.updated_at.as_millis();
        let version = record.version.value();
        let previous = previous.value();
        let source_hash = record.source.as_ref().map(|source| source.hash.as_str());
        let old = if keep {
            load(&mut self.0, record.id).await?
        } else {
            None
        };
        let updated = sqlx::query!(
            "UPDATE memory_entries
             SET scope = ?, project_id = ?, board_id = ?, kind = ?, state = ?, title = ?,
                 body = ?, tags = ?, always = ?, source_hash = COALESCE(?, source_hash),
                 valid_from = ?, valid_until = ?, decided_at = ?, decision_note = ?,
                 updated_at = ?, version = ?, why = ?, how_to_apply = ?, description = ?,
                 review_at = ?, origin_ref = ?
             WHERE id = ? AND version = ?",
            values.scope,
            values.project,
            values.board,
            values.kind,
            values.state,
            record.title,
            record.body,
            values.tags,
            record.always,
            source_hash,
            values.valid_from,
            values.valid_until,
            values.decided_at,
            record.decision_note,
            updated_at,
            version,
            record.details.why,
            record.details.how_to_apply,
            record.details.description,
            values.review_at,
            values.origin_ref,
            id,
            previous,
        )
        .execute(&mut *self.0)
        .await
        .map_err(database)?;
        if updated.rows_affected() == 0 {
            let present =
                sqlx::query_scalar!("SELECT version FROM memory_entries WHERE id = ?", id)
                    .fetch_optional(&mut *self.0)
                    .await;
            return Err(missed_guard(
                present,
                AppError::version_conflict("memory entry", record.id),
                missing(record.id),
            ));
        }
        // the old state of the guarded row, kept in the same transaction
        if let (true, Some(old)) = (keep, old) {
            memory_history::keep(&mut self.0, old.entry.record(), record, &self.1).await?;
        }
        Ok(change_feed::record(
            &mut self.0,
            Entity::Memory,
            id,
            ChangeOp::Update,
            record.updated_at,
        )
        .await?)
    }
}

#[async_trait]
impl MemoryWrite for Write {
    async fn entry(&mut self, id: Id<MemoryEntry>) -> Result<Option<MemoryEntry>, AppError> {
        Ok(load(&mut self.0, id).await?.map(|view| view.entry))
    }

    async fn written_by(
        &mut self,
        writer: &str,
        since: Timestamp,
    ) -> Result<WriteTotals, AppError> {
        let since = since.as_millis();
        let totals = sqlx::query!(
            r#"SELECT COUNT(*) AS "count!: i64",
                   COALESCE(SUM(length(CAST(body AS BLOB))), 0) AS "bytes!: i64"
               FROM memory_entries
               WHERE proposed_by = ? AND origin = 'agent' AND created_at > ?"#,
            writer,
            since,
        )
        .fetch_one(&mut *self.0)
        .await
        .map_err(database)?;
        Ok(WriteTotals {
            count: u64::try_from(totals.count).map_err(|_| corrupt("count"))?,
            bytes: u64::try_from(totals.bytes).map_err(|_| corrupt("size"))?,
        })
    }

    async fn insert(&mut self, entry: &MemoryEntry) -> Result<Change, AppError> {
        let record = entry.record();
        let id = record.id.as_uuid();
        let values = columns(record);
        let created_at = record.created_at.as_millis();
        let updated_at = record.updated_at.as_millis();
        let version = record.version.value();
        let source = record.source.as_ref();
        let source_id = source.map(|source| source.source.as_uuid());
        let source_path = source.map(|source| source.path.as_str());
        let source_hash = source.map(|source| source.hash.as_str());
        sqlx::query!(
            "INSERT INTO memory_entries (id, scope, project_id, board_id, kind, state, title,
                 body, tags, always, origin, proposed_by, source_id, source_path, source_hash,
                 valid_from, valid_until, decided_at, decision_note, created_at, updated_at,
                 version, why, how_to_apply, description, review_at, origin_ref)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?,
                 ?)",
            id,
            values.scope,
            values.project,
            values.board,
            values.kind,
            values.state,
            record.title,
            record.body,
            values.tags,
            record.always,
            values.origin,
            record.proposed_by,
            source_id,
            source_path,
            source_hash,
            values.valid_from,
            values.valid_until,
            values.decided_at,
            record.decision_note,
            created_at,
            updated_at,
            version,
            record.details.why,
            record.details.how_to_apply,
            record.details.description,
            values.review_at,
            values.origin_ref,
        )
        .execute(&mut *self.0)
        .await
        .map_err(database)?;
        Ok(change_feed::record(
            &mut self.0,
            Entity::Memory,
            id,
            ChangeOp::Insert,
            record.created_at,
        )
        .await?)
    }

    async fn update(&mut self, entry: &MemoryEntry, previous: Version) -> Result<Change, AppError> {
        self.write_update(entry, previous, true).await
    }

    async fn append(&mut self, entry: &MemoryEntry, previous: Version) -> Result<Change, AppError> {
        self.write_update(entry, previous, false).await
    }

    async fn journal_day(
        &mut self,
        project: Id<Project>,
        day: &str,
    ) -> Result<Option<MemoryEntry>, AppError> {
        let project = project.as_uuid();
        let seq = sqlx::query_scalar!(
            "SELECT seq FROM memory_entries
             WHERE kind = 'journal' AND scope = 'project' AND project_id = ? AND title = ?
             ORDER BY (state = 'active') DESC, seq DESC LIMIT 1",
            project,
            day,
        )
        .fetch_optional(&mut *self.0)
        .await
        .map_err(database)?;
        match seq {
            Some(seq) => Ok(views(&mut self.0, &[seq])
                .await?
                .pop()
                .map(|view| view.entry)),
            None => Ok(None),
        }
    }

    async fn delete(
        &mut self,
        id: Id<MemoryEntry>,
        expected: Version,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        let uuid = id.as_uuid();
        let expected = expected.value();
        let deleted = sqlx::query!(
            "DELETE FROM memory_entries WHERE id = ? AND version = ?",
            uuid,
            expected,
        )
        .execute(&mut *self.0)
        .await
        .map_err(database)?;
        if deleted.rows_affected() == 0 {
            let present =
                sqlx::query_scalar!("SELECT version FROM memory_entries WHERE id = ?", uuid)
                    .fetch_optional(&mut *self.0)
                    .await
                    .map_err(database)?;
            return match present {
                Some(_) => Err(AppError::version_conflict("memory entry", id)),
                None => Ok(None),
            };
        }
        Ok(Some(
            change_feed::record(&mut self.0, Entity::Memory, uuid, ChangeOp::Delete, at).await?,
        ))
    }

    async fn source_entry(
        &mut self,
        source: Id<MemorySource>,
        path: &str,
    ) -> Result<Option<MemoryEntry>, AppError> {
        let source = source.as_uuid();
        let seq = sqlx::query_scalar!(
            "SELECT seq FROM memory_entries WHERE source_id = ? AND source_path = ?",
            source,
            path,
        )
        .fetch_optional(&mut *self.0)
        .await
        .map_err(database)?;
        match seq {
            Some(seq) => Ok(views(&mut self.0, &[seq])
                .await?
                .pop()
                .map(|view| view.entry)),
            None => Ok(None),
        }
    }

    async fn source_exists(&mut self, source: Id<MemorySource>) -> Result<bool, AppError> {
        let source = source.as_uuid();
        let found = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "count!: i64" FROM memory_sources WHERE id = ?"#,
            source,
        )
        .fetch_one(&mut *self.0)
        .await
        .map_err(database)?;
        Ok(found > 0)
    }

    async fn supersede(
        &mut self,
        keeper: Id<MemoryEntry>,
        replaced: Id<MemoryEntry>,
        at: Timestamp,
    ) -> Result<(), AppError> {
        memory_duplicates::supersede(&mut self.0, keeper, replaced, at).await
    }

    async fn code_link_count(&mut self, entry: Id<MemoryEntry>) -> Result<usize, AppError> {
        memory_code_links::count(&mut self.0, entry).await
    }

    async fn code_target(
        &mut self,
        project: Id<Project>,
        repository: Id<Repository>,
        target: &CodeLinkTarget,
    ) -> Result<CodeTarget, AppError> {
        memory_code_links::target(&mut self.0, project, repository, target).await
    }

    async fn add_code_link(
        &mut self,
        entry: Id<MemoryEntry>,
        link: &NewCodeLink,
    ) -> Result<Option<CodeLink>, AppError> {
        memory_code_links::insert(&mut self.0, entry, link).await
    }

    async fn remove_code_link(
        &mut self,
        entry: Id<MemoryEntry>,
        link: CodeLinkId,
    ) -> Result<bool, AppError> {
        memory_code_links::remove(&mut self.0, entry, link).await
    }

    async fn code_link_checks(
        &mut self,
        entry: Id<MemoryEntry>,
        repository: Id<Repository>,
    ) -> Result<Vec<(CodeLink, CodeTarget)>, AppError> {
        memory_code_links::checks(&mut self.0, entry, repository).await
    }

    async fn settle_code_link(
        &mut self,
        link: CodeLinkId,
        check: &LinkCheck,
        now: Timestamp,
    ) -> Result<(), AppError> {
        memory_code_links::settle(&mut self.0, link, check, now).await
    }

    async fn project_repositories(
        &mut self,
        project: Id<Project>,
    ) -> Result<Vec<(Id<Repository>, String)>, AppError> {
        memory_code_links::project_repositories(&mut self.0, project).await
    }

    async fn commit(self: Box<Self>) -> Result<(), AppError> {
        self.0.commit().await.map_err(database)
    }
}

/// One row of the first step: where it sits in the order of the list.
struct Placed {
    seq: i64,
    /// `updated_at` for lists, the bm25 rank for searches.
    order: Order,
}

#[derive(Clone, Copy)]
enum Order {
    Changed(i64),
    Ranked(f64),
}

impl Placed {
    fn cursor(&self) -> MemoryCursor {
        match self.order {
            Order::Changed(updated_at) => MemoryCursor::Changed {
                updated_at: Timestamp::from_millis(updated_at),
                seq: self.seq,
            },
            Order::Ranked(rank) => MemoryCursor::Ranked {
                rank: rank.to_bits(),
                seq: self.seq,
            },
        }
    }
}

/// The filter conditions after a `WHERE`; every value is bound.
fn push_conditions(builder: &mut QueryBuilder<Sqlite>, filter: &MemoryFilter) {
    for variants in filter.query.short_terms() {
        builder.push(" AND (");
        for (n, variant) in variants.into_iter().enumerate() {
            if n > 0 {
                builder.push(" OR ");
            }
            builder
                .push("instr(m.title || ' ' || m.body || ' ' || m.tags, ")
                .push_bind(variant)
                .push(") > 0");
        }
        builder.push(")");
    }
    if let Some(kind) = filter.kind {
        builder.push(" AND m.kind = ").push_bind(kind.as_str());
    }
    if let Some(kind) = filter.kind_not {
        builder.push(" AND m.kind <> ").push_bind(kind.as_str());
    }
    if let Some(state) = filter.state {
        builder.push(" AND m.state = ").push_bind(state.as_str());
    }
    if let Some(origin) = filter.origin {
        builder.push(" AND m.origin = ").push_bind(origin.as_str());
    }
    if let Some(always) = filter.always {
        builder
            .push(" AND m.always = ")
            .push_bind(i64::from(always));
    }
    if let Some(tag) = &filter.tag {
        builder
            .push(" AND instr(' ' || m.tags || ' ', ")
            .push_bind(format!(" {tag} "))
            .push(") > 0");
    }
    match filter.scope {
        ScopeFilter::Any => {}
        ScopeFilter::Global => {
            builder.push(" AND m.scope = 'global'");
        }
        ScopeFilter::Project(project) => {
            builder
                .push(" AND m.project_id = ")
                .push_bind(project.as_uuid());
        }
        ScopeFilter::Board(board) => {
            builder
                .push(" AND m.board_id = ")
                .push_bind(board.as_uuid());
        }
        ScopeFilter::AppliesTo { project, board } => {
            builder
                .push(" AND (m.scope = 'global' OR (m.scope = 'project' AND m.project_id = ")
                .push_bind(project.map(|id| id.as_uuid()))
                .push(") OR (m.scope = 'board' AND m.board_id = ")
                .push_bind(board.map(|id| id.as_uuid()))
                .push("))");
        }
    }
    if let Some(now) = filter.in_force_at {
        let now = now.as_millis();
        builder
            .push(" AND m.state = 'active' AND (m.valid_from IS NULL OR m.valid_from <= ")
            .push_bind(now)
            .push(") AND (m.valid_until IS NULL OR m.valid_until > ")
            .push_bind(now)
            .push(")");
    }
}

/// The rows of one page and the one after it, in the order of the list.
async fn page_rows(
    connection: &mut SqliteConnection,
    filter: &MemoryFilter,
    expression: Option<&str>,
) -> Result<Vec<Placed>, StoreError> {
    let mut builder = QueryBuilder::<Sqlite>::new("SELECT seq, place FROM (SELECT m.seq AS seq, ");
    if let Some(expression) = expression {
        builder
            .push(
                "bm25(memory_search, 10.0, 1.0, 5.0) AS place
                 FROM memory_search JOIN memory_entries m ON m.seq = memory_search.rowid
                 WHERE memory_search MATCH ",
            )
            .push_bind(expression.to_owned());
    } else {
        builder.push("m.updated_at AS place FROM memory_entries m WHERE 1 = 1");
    }
    push_conditions(&mut builder, filter);
    builder.push(") WHERE 1 = 1");
    match filter.before {
        None => {}
        Some(MemoryCursor::Changed { updated_at, seq }) => {
            let at = updated_at.as_millis();
            builder
                .push(" AND (place < ")
                .push_bind(at)
                .push(" OR (place = ")
                .push_bind(at)
                .push(" AND seq < ")
                .push_bind(seq)
                .push("))");
        }
        Some(MemoryCursor::Ranked { rank, seq }) => {
            let rank = f64::from_bits(rank);
            builder
                .push(" AND (place > ")
                .push_bind(rank)
                .push(" OR (place = ")
                .push_bind(rank)
                .push(" AND seq < ")
                .push_bind(seq)
                .push("))");
        }
    }
    if expression.is_some() {
        builder.push(" ORDER BY place, seq DESC");
    } else {
        builder.push(" ORDER BY place DESC, seq DESC");
    }
    builder
        .push(" LIMIT ")
        .push_bind(i64::from(filter.limit) + 1);
    let rows = builder.build().fetch_all(&mut *connection).await?;
    rows.iter()
        .map(|row| {
            let seq = row.try_get::<i64, _>(0)?;
            let order = if expression.is_some() {
                Order::Ranked(row.try_get::<f64, _>(1)?)
            } else {
                Order::Changed(row.try_get::<i64, _>(1)?)
            };
            Ok(Placed { seq, order })
        })
        .collect()
}

async fn search(
    connection: &mut SqliteConnection,
    filter: &MemoryFilter,
) -> Result<MemoryPage, StoreError> {
    let expression = filter.query.fts_match();
    let mut placed = page_rows(connection, filter, expression.as_deref()).await?;
    let limit = filter.limit as usize;
    let more = placed.len() > limit;
    placed.truncate(limit);
    let next = placed.last().filter(|_| more).map(Placed::cursor);
    let seqs: Vec<i64> = placed.iter().map(|row| row.seq).collect();
    let mut found = match &expression {
        Some(expression) => snippets(connection, expression, &seqs).await?,
        None => HashMap::new(),
    };
    let mut items = Vec::with_capacity(seqs.len());
    for row in summaries(connection, &seqs).await? {
        let snippet = found.remove(&row.seq);
        let item = row.into_summary(snippet)?;
        // the same snapshot, checked again so no row of another filter slips in
        if filter.admits(&item) {
            items.push(item);
        }
    }
    Ok(MemoryPage { items, next })
}

#[async_trait]
impl MemoryRepository for Store {
    async fn begin(&self, revision: &Revision) -> Result<Box<dyn MemoryWrite>, AppError> {
        Ok(Box::new(Write(self.begin().await?, revision.clone())))
    }

    async fn get(&self, id: Id<MemoryEntry>) -> Result<Option<MemoryView>, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let view = load(&mut read, id).await?;
        read.commit().await.map_err(database)?;
        Ok(view.filter(|view| view.entry.id() == id))
    }

    async fn list(&self, filter: &MemoryFilter) -> Result<MemoryPage, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let page = search(&mut read, filter).await?;
        read.commit().await.map_err(database)?;
        Ok(page)
    }

    async fn count_by_area(&self, filter: &MemoryFilter) -> Result<Vec<AreaCount>, AppError> {
        // the list's own conditions, so a count always matches what the list shows
        let mut builder = QueryBuilder::<Sqlite>::new(
            "SELECT p.key, COUNT(*) FROM memory_entries m
             LEFT JOIN projects p ON p.id = m.project_id WHERE 1 = 1",
        );
        push_conditions(&mut builder, filter);
        builder.push(" GROUP BY p.key ORDER BY p.key IS NOT NULL, p.key");
        let rows = builder
            .build()
            .fetch_all(&self.reader)
            .await
            .map_err(database)?;
        rows.iter()
            .map(|row| {
                Ok(AreaCount {
                    project_key: row.try_get::<Option<String>, _>(0).map_err(database)?,
                    count: u64::try_from(row.try_get::<i64, _>(1).map_err(database)?)
                        .map_err(|_| corrupt("count"))?,
                })
            })
            .collect()
    }

    async fn prompt_entries(
        &self,
        project: Option<Id<Project>>,
        board: Option<Id<Board>>,
        now: Timestamp,
    ) -> Result<Vec<MemoryView>, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let project_id = project.map(|id| id.as_uuid());
        let board_id = board.map(|id| id.as_uuid());
        let at = now.as_millis();
        let always = sqlx::query_scalar!(
            r#"SELECT seq AS "seq!: i64" FROM memory_entries
               WHERE state = 'active' AND always = 1 AND kind <> 'journal'
                 AND NOT EXISTS (SELECT 1 FROM memory_sources s
                     WHERE s.id = memory_entries.source_id AND s.kind IN ('skills', 'scripts'))
                 AND (valid_from IS NULL OR valid_from <= ?3)
                 AND (valid_until IS NULL OR valid_until > ?3)
                 AND (scope = 'global'
                   OR (scope = 'project' AND project_id = ?1)
                   OR (scope = 'board' AND board_id = ?2))
               ORDER BY seq"#,
            project_id,
            board_id,
            at,
        )
        .fetch_all(&mut *read)
        .await
        .map_err(database)?;
        let mut views = views(&mut read, &always).await?;
        // the rest only reaches the index as lines, so a bounded head of each body is enough
        let rows = sqlx::query_as!(
            Row,
            r#"SELECT m.id AS "id: Uuid", m.scope, m.project_id AS "project_id: Uuid",
                   m.board_id AS "board_id: Uuid", m.kind, m.state, m.title,
                   substr(m.body, 1, CASE WHEN substr(m.body, 1, 3) = '---' THEN ?6 ELSE ?5 END)
                       AS "body!: String", m.tags,
                   m.always, m.origin, m.proposed_by, m.source_id AS "source_id: Uuid",
                   m.source_path, m.source_hash, m.valid_from, m.valid_until, m.decided_at,
                   m.decision_note, m.created_at, m.updated_at, m.version, m.why,
                   m.how_to_apply, m.description, m.review_at, m.origin_ref,
                   p.key AS "project_key?"
               FROM memory_entries m
               LEFT JOIN projects p ON p.id = m.project_id
               WHERE m.state = 'active' AND m.always = 0 AND m.kind <> 'journal'
                 AND (m.review_at IS NULL OR m.review_at > ?3)
                 AND NOT EXISTS (SELECT 1 FROM memory_sources s
                     WHERE s.id = m.source_id AND s.kind IN ('skills', 'scripts'))
                 AND (m.valid_from IS NULL OR m.valid_from <= ?3)
                 AND (m.valid_until IS NULL OR m.valid_until > ?3)
                 AND (m.scope = 'global'
                   OR (m.scope = 'project' AND m.project_id = ?1)
                   OR (m.scope = 'board' AND m.board_id = ?2))
               ORDER BY CASE m.kind WHEN 'rule' THEN 0 WHEN 'constraint' THEN 1
                   WHEN 'decision' THEN 2 WHEN 'knowledge' THEN 3 WHEN 'doc' THEN 4
                   ELSE 5 END, m.updated_at DESC, m.id
               LIMIT ?4"#,
            project_id,
            board_id,
            at,
            PROMPT_LINES_MAX,
            PROMPT_BODY_HEAD,
            PROMPT_FRONT_HEAD,
        )
        .fetch_all(&mut *read)
        .await
        .map_err(database)?;
        for row in rows {
            views.push(row.into_view()?);
        }
        read.commit().await.map_err(database)?;
        // the same snapshot, checked again against the place the prompt is for
        Ok(views
            .into_iter()
            .filter(|view| {
                let record = view.entry.record();
                let place = match record.scope {
                    MemoryScope::Global => true,
                    MemoryScope::Project(own) => project == Some(own),
                    MemoryScope::Board { board: own, .. } => board == Some(own),
                };
                place && record.kind.in_prompts() && view.entry.in_force(now)
            })
            .collect())
    }

    async fn prompt_unlisted(
        &self,
        project: Option<Id<Project>>,
        board: Option<Id<Board>>,
        now: Timestamp,
    ) -> Result<usize, AppError> {
        let mut read = self.reader.acquire().await.map_err(database)?;
        let total = sqlx::query_scalar!(
            r#"SELECT COUNT(*) AS "total!: i64" FROM memory_entries m
               WHERE m.state = 'active' AND m.always = 0 AND m.kind <> 'journal'
                 AND (m.review_at IS NULL OR m.review_at > ?3)
                 AND NOT EXISTS (SELECT 1 FROM memory_sources s
                     WHERE s.id = m.source_id AND s.kind IN ('skills', 'scripts'))
                 AND (m.valid_from IS NULL OR m.valid_from <= ?3)
                 AND (m.valid_until IS NULL OR m.valid_until > ?3)
                 AND (m.scope = 'global'
                   OR (m.scope = 'project' AND m.project_id = ?1)
                   OR (m.scope = 'board' AND m.board_id = ?2))"#,
            project.map(|id| id.as_uuid()),
            board.map(|id| id.as_uuid()),
            now.as_millis(),
        )
        .fetch_one(&mut *read)
        .await
        .map_err(database)?;
        Ok(usize::try_from(total)
            .unwrap_or(0)
            .saturating_sub(usize::try_from(PROMPT_LINES_MAX).unwrap_or(0)))
    }

    async fn context_budget(&self, project: Id<Project>) -> Result<Option<usize>, AppError> {
        let mut read = self.reader.acquire().await.map_err(database)?;
        let text = sqlx::query_scalar!("SELECT value FROM settings WHERE key = ?", BUDGET_KEY)
            .fetch_optional(&mut *read)
            .await
            .map_err(database)?;
        Ok(text.and_then(|text| budget_of(&text, project)))
    }

    async fn set_context_budget(
        &self,
        project: Id<Project>,
        budget: Option<usize>,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        let mut write = self.begin().await?;
        let before = sqlx::query_scalar!("SELECT value FROM settings WHERE key = ?", BUDGET_KEY)
            .fetch_optional(&mut *write)
            .await
            .map_err(database)?;
        let mut budgets = before.as_deref().map_or_else(Default::default, budgets_in);
        let key = project.as_uuid().to_string();
        if budgets.get(&key).copied() == budget {
            return Ok(None);
        }
        match budget {
            Some(tokens) => budgets.insert(key, tokens),
            None => budgets.remove(&key),
        };
        let text = serde_json::json!({ "budgets": budgets }).to_string();
        let millis = at.as_millis();
        sqlx::query!(
            "INSERT INTO settings (key, value, version, updated_at) VALUES (?, ?, 1, ?)
             ON CONFLICT (key) DO UPDATE
                 SET value = excluded.value, version = version + 1,
                     updated_at = excluded.updated_at",
            BUDGET_KEY,
            text,
            millis,
        )
        .execute(&mut *write)
        .await
        .map_err(database)?;
        let change = change_feed::record(
            &mut write,
            Entity::Setting,
            CONTEXT_BUDGET_FEED_ID,
            ChangeOp::Update,
            at,
        )
        .await?;
        write.commit().await.map_err(database)?;
        Ok(Some(change))
    }

    async fn source_files(
        &self,
        source: Id<MemorySource>,
    ) -> Result<Vec<SourceFileState>, AppError> {
        let source = source.as_uuid();
        let rows = sqlx::query!(
            r#"SELECT id AS "id: Uuid", source_path AS "path!: String",
                   source_hash AS "hash!: String", state,
                   COALESCE(state = 'active' AND decision_note = ?2, 0) AS "kept!: bool"
               FROM memory_entries
               WHERE source_id = ?1 AND source_path IS NOT NULL AND source_hash IS NOT NULL
               ORDER BY seq"#,
            source,
            SOURCE_KEPT_NOTE,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        rows.into_iter()
            .map(|row| {
                Ok(SourceFileState {
                    entry: Id::from_uuid(row.id),
                    path: row.path,
                    hash: row.hash,
                    state: MemoryState::parse(&row.state).map_err(|_| corrupt("state"))?,
                    kept: row.kept,
                })
            })
            .collect()
    }

    async fn export_entries(&self, scope: ScopeFilter) -> Result<Vec<MemoryView>, AppError> {
        let filter = MemoryFilter {
            scope,
            ..MemoryFilter::default()
        };
        let mut builder = QueryBuilder::<Sqlite>::new(
            "SELECT m.seq FROM memory_entries m WHERE m.state <> 'rejected'",
        );
        push_conditions(&mut builder, &filter);
        builder.push(" ORDER BY m.seq");
        let mut read = self.reader.begin().await.map_err(database)?;
        let rows = builder
            .build()
            .fetch_all(&mut *read)
            .await
            .map_err(database)?;
        let seqs = rows
            .iter()
            .map(|row| row.try_get::<i64, _>(0))
            .collect::<Result<Vec<i64>, _>>()
            .map_err(database)?;
        let mut loaded = Vec::with_capacity(seqs.len());
        for chunk in seqs.chunks(EXPORT_CHUNK) {
            loaded.extend(views(&mut read, chunk).await?);
        }
        read.commit().await.map_err(database)?;
        Ok(loaded)
    }

    async fn graph_nodes(&self, filter: &GraphFilter, limit: usize) -> Result<GraphRows, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let (seqs, more) = graph_seqs(&mut read, filter, limit).await?;
        let nodes = graph_rows(&mut read, &seqs).await?;
        read.commit().await.map_err(database)?;
        Ok(GraphRows {
            items: nodes
                .into_iter()
                .map(GraphRow::into_node)
                .collect::<Result<_, _>>()?,
            more,
        })
    }

    async fn graph_lookup(
        &self,
        filter: &GraphFilter,
        limit: usize,
    ) -> Result<GraphLookup, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let (seqs, more) = graph_seqs(&mut read, filter, limit).await?;
        let rows = lookup_rows(&mut read, &seqs).await?;
        read.commit().await.map_err(database)?;
        Ok(GraphLookup {
            items: rows
                .into_iter()
                .map(LookupRow::into_entry)
                .collect::<Result<_, _>>()?,
            more,
        })
    }

    async fn bodies(
        &self,
        ids: &[Id<MemoryEntry>],
    ) -> Result<Vec<(Id<MemoryEntry>, String)>, AppError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        // the ids as hex text: a JSON list holds no blobs
        let list = ids
            .iter()
            .map(|id| format!("\"{}\"", id.as_uuid().simple()))
            .collect::<Vec<_>>()
            .join(",");
        let rows = sqlx::query!(
            r#"SELECT m.id AS "id: Uuid", m.body
               FROM memory_entries m
               WHERE m.id IN (SELECT unhex(j.value) FROM json_each(?1) j)"#,
            format!("[{list}]"),
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        Ok(rows
            .into_iter()
            .map(|row| (Id::from_uuid(row.id), row.body))
            .collect())
    }

    async fn versions(
        &self,
        id: Id<MemoryEntry>,
        before: Option<Version>,
        limit: u32,
    ) -> Result<VersionPage, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let page = memory_history::versions(&mut read, id, before, limit).await?;
        read.commit().await.map_err(database)?;
        Ok(page)
    }

    async fn version(
        &self,
        id: Id<MemoryEntry>,
        version: Version,
    ) -> Result<Option<VersionDetail>, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let detail = memory_history::version(&mut read, id, version).await?;
        read.commit().await.map_err(database)?;
        Ok(detail)
    }

    async fn prune_history(&self, now: Timestamp) -> Result<u64, AppError> {
        let mut write = self.begin().await?;
        let pruned = memory_history::prune_all(&mut write, now).await?;
        write.commit().await.map_err(database)?;
        Ok(pruned)
    }

    async fn add_usage(&self, rows: &[UsageRow]) -> Result<(), AppError> {
        let mut write = self.begin().await?;
        memory_usage::add_usage(&mut write, rows).await?;
        write.commit().await.map_err(database)?;
        Ok(())
    }

    async fn usage(&self) -> Result<Vec<UsageRow>, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let rows = memory_usage::usage(&mut read).await?;
        read.commit().await.map_err(database)?;
        Ok(rows)
    }

    async fn add_gaps(&self, rows: &[GapRow], cap: u32) -> Result<(), AppError> {
        let mut write = self.begin().await?;
        memory_usage::add_gaps(&mut write, rows, cap).await?;
        write.commit().await.map_err(database)?;
        Ok(())
    }

    async fn gaps(&self, limit: u32) -> Result<Vec<GapRow>, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let rows = memory_usage::gaps(&mut read, limit).await?;
        read.commit().await.map_err(database)?;
        Ok(rows)
    }

    async fn delete_gap(&self, query: &str, scope: &str) -> Result<bool, AppError> {
        let mut write = self.begin().await?;
        let gone = memory_usage::delete_gap(&mut write, query, scope).await?;
        write.commit().await.map_err(database)?;
        Ok(gone)
    }

    async fn clear_gaps(&self) -> Result<u64, AppError> {
        let mut write = self.begin().await?;
        let gone = memory_usage::clear_gaps(&mut write).await?;
        write.commit().await.map_err(database)?;
        Ok(gone)
    }

    async fn prune_gaps(&self, older_than: Timestamp, cap: u32) -> Result<u64, AppError> {
        let mut write = self.begin().await?;
        let gone = memory_usage::prune_gaps(&mut write, older_than, cap).await?;
        write.commit().await.map_err(database)?;
        Ok(gone)
    }

    async fn duplicate_candidates(
        &self,
        limit: usize,
        text_max: usize,
    ) -> Result<DuplicateCandidates, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let found = memory_duplicates::candidates(&mut read, limit, text_max).await?;
        read.commit().await.map_err(database)?;
        Ok(found)
    }

    async fn code_links(&self, id: Id<MemoryEntry>) -> Result<Vec<CodeLink>, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let links = memory_code_links::list(&mut read, id).await?;
        read.commit().await.map_err(database)?;
        Ok(links)
    }

    async fn graph_code_links(
        &self,
        ids: &[Id<MemoryEntry>],
        limit: usize,
    ) -> Result<GraphCodeRows, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let rows = memory_code_links::of_entries(&mut read, ids, limit).await?;
        read.commit().await.map_err(database)?;
        Ok(rows)
    }

    async fn code_linked_entries(
        &self,
        repository: Id<Repository>,
    ) -> Result<Vec<Id<MemoryEntry>>, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let entries = memory_code_links::entries_into(&mut read, repository).await?;
        read.commit().await.map_err(database)?;
        Ok(entries)
    }

    async fn duplicate_dismissals(
        &self,
    ) -> Result<Vec<(Id<MemoryEntry>, Id<MemoryEntry>)>, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let pairs = memory_duplicates::dismissals(&mut read).await?;
        read.commit().await.map_err(database)?;
        Ok(pairs)
    }

    async fn duplicate_stamp(&self) -> Result<Option<String>, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let stamp = memory_duplicates::stamp(&mut read).await?;
        read.commit().await.map_err(database)?;
        Ok(Some(stamp))
    }

    async fn dismiss_duplicates(
        &self,
        pairs: &[(Id<MemoryEntry>, Id<MemoryEntry>)],
        at: Timestamp,
    ) -> Result<(), AppError> {
        let mut write = self.begin().await?;
        memory_duplicates::dismiss(&mut write, pairs, at).await?;
        write.commit().await.map_err(database)?;
        Ok(())
    }

    async fn consolidation_state(&self) -> Result<Option<String>, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let text = memory_upkeep::state(&mut read).await?;
        read.commit().await.map_err(database)?;
        Ok(text)
    }

    async fn set_consolidation_state(
        &self,
        text: &str,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError> {
        let mut write = self.begin().await?;
        let change = memory_upkeep::set_state(&mut write, text, at).await?;
        write.commit().await.map_err(database)?;
        Ok(change)
    }

    async fn upkeep_stale(&self, now: Timestamp, limit: usize) -> Result<UpkeepList, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let found = memory_upkeep::stale(&mut read, now, limit).await?;
        read.commit().await.map_err(database)?;
        Ok(found)
    }

    async fn upkeep_unused(&self, before: Timestamp, limit: usize) -> Result<UpkeepList, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let found = memory_upkeep::unused(&mut read, before, limit).await?;
        read.commit().await.map_err(database)?;
        Ok(found)
    }

    async fn upkeep_undescribed(
        &self,
        after: i64,
        limit: usize,
    ) -> Result<Vec<Undescribed>, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let found = memory_upkeep::undescribed(&mut read, after, limit).await?;
        read.commit().await.map_err(database)?;
        Ok(found)
    }
}
