use std::collections::{HashMap, HashSet};

use async_trait::async_trait;
use nullradix_app::AppError;
use nullradix_app::code_map::{CodeIndexRepository, StoredFile};
use nullradix_domain::{
    CodeIndex, CodeIndexId, CodeIndexRecord, CodeLanguage, Dependency, DepsQuery, Direction,
    EdgeEnd, EdgeId, EdgeKind, EdgeTarget, EdgeToResolve, FoundSymbol, Id, IndexCounts, IndexStamp,
    IndexState, IndexedFile, NewCodeIndex, Repository, Resolution, SymbolId, SymbolKind,
    SymbolQuery, SymbolRef, SymbolSite, Timestamp, Version,
};
use sqlx::{QueryBuilder, Row as _, Sqlite, SqliteConnection};
use uuid::Uuid;

use crate::error::database;
use crate::{Store, StoreError};

pub(crate) fn corrupt(what: &str) -> StoreError {
    StoreError::Corrupt(format!("invalid code map {what}"))
}

pub(crate) fn count(value: i64, what: &str) -> Result<u64, StoreError> {
    u64::try_from(value).map_err(|_| corrupt(what))
}

pub(crate) fn line(value: i64) -> Result<u32, StoreError> {
    u32::try_from(value).map_err(|_| corrupt("line"))
}

fn number(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// The values as a JSON array for `json_each`.
fn json_list<T: serde::Serialize>(values: &[T]) -> String {
    serde_json::to_string(values).unwrap_or_else(|_| "[]".to_owned())
}

struct IndexRow {
    id: i64,
    repository_id: Uuid,
    root: String,
    indexed_commit: Option<String>,
    state: String,
    last_error: Option<String>,
    indexed_at: Option<i64>,
    file_count: i64,
    symbol_count: i64,
    edge_count: i64,
    skipped_count: i64,
    stamp_fingerprint: Option<String>,
    stamp_extractors: Option<String>,
    created_at: i64,
    updated_at: i64,
    version: i64,
}

impl IndexRow {
    fn into_index(self) -> Result<CodeIndex, StoreError> {
        Ok(CodeIndex::restore(CodeIndexRecord {
            id: CodeIndexId::new(self.id),
            repository: Id::from_uuid(self.repository_id),
            root: self.root,
            commit: self.indexed_commit,
            state: IndexState::parse(&self.state).map_err(|_| corrupt("state"))?,
            last_error: self.last_error,
            indexed_at: self.indexed_at.map(Timestamp::from_millis),
            counts: IndexCounts {
                files: count(self.file_count, "file count")?,
                symbols: count(self.symbol_count, "symbol count")?,
                edges: count(self.edge_count, "edge count")?,
                skipped: count(self.skipped_count, "skipped count")?,
            },
            stamp: self.stamp_fingerprint.zip(self.stamp_extractors).map(
                |(fingerprint, extractors)| IndexStamp {
                    fingerprint,
                    extractors,
                },
            ),
            created_at: Timestamp::from_millis(self.created_at),
            updated_at: Timestamp::from_millis(self.updated_at),
            version: Version::from_stored(self.version),
        }))
    }
}

async fn index_of(
    connection: &mut SqliteConnection,
    repository: Uuid,
) -> Result<Option<IndexRow>, sqlx::Error> {
    sqlx::query_as!(
        IndexRow,
        r#"SELECT id AS "id!: i64", repository_id AS "repository_id: Uuid", root, indexed_commit,
                  state, last_error, indexed_at, file_count, symbol_count, edge_count,
                  skipped_count, stamp_fingerprint, stamp_extractors, created_at, updated_at,
                  version
           FROM code_indexes WHERE repository_id = ?"#,
        repository,
    )
    .fetch_optional(&mut *connection)
    .await
}

/// Names of the symbols the files at `paths` hold.
async fn names_at(
    connection: &mut SqliteConnection,
    index: i64,
    paths: &str,
) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT DISTINCT s.name AS "name!: String"
           FROM code_symbols s JOIN code_files f ON f.id = s.file_id
           WHERE f.index_id = ?1 AND f.path IN (SELECT value FROM json_each(?2))"#,
        index,
        paths,
    )
    .fetch_all(&mut *connection)
    .await
}

/// Stores one file with its symbols and references in three statements.
async fn insert_file(
    connection: &mut SqliteConnection,
    index: i64,
    file: &IndexedFile,
    next_symbol: &mut i64,
) -> Result<(), sqlx::Error> {
    let language = file.language.as_str();
    let size = number(file.size);
    let file_id = sqlx::query_scalar!(
        r#"INSERT INTO code_files (index_id, path, language, hash, size)
           VALUES (?, ?, ?, ?, ?) RETURNING id AS "id!: i64""#,
        index,
        file.path,
        language,
        file.hash,
        size,
    )
    .fetch_one(&mut *connection)
    .await?;
    // the one writer holds the lock, so the next ids are free
    let mut id = *next_symbol;
    let ids: Vec<i64> = file
        .parsed
        .symbols
        .iter()
        .map(|_| {
            id += 1;
            id - 1
        })
        .collect();
    *next_symbol = id;
    if !ids.is_empty() {
        let rows: Vec<serde_json::Value> = file
            .parsed
            .symbols
            .iter()
            .zip(&ids)
            .map(|(symbol, id)| {
                serde_json::json!([
                    id,
                    symbol.parent.and_then(|at| ids.get(at)),
                    symbol.kind.as_str(),
                    symbol.name,
                    symbol.qualified_name,
                    symbol.start_line,
                    symbol.end_line,
                    symbol.signature,
                    symbol.doc,
                    symbol.body_hash,
                ])
            })
            .collect();
        let rows = serde_json::Value::Array(rows).to_string();
        sqlx::query!(
            "INSERT INTO code_symbols (id, file_id, parent_id, kind, name, qualified_name,
                                       start_line, end_line, signature, doc, body_hash)
             SELECT json_extract(value, '$[0]'), ?1, json_extract(value, '$[1]'),
                    json_extract(value, '$[2]'), json_extract(value, '$[3]'),
                    json_extract(value, '$[4]'), json_extract(value, '$[5]'),
                    json_extract(value, '$[6]'), json_extract(value, '$[7]'),
                    json_extract(value, '$[8]'), json_extract(value, '$[9]')
             FROM json_each(?2)",
            file_id,
            rows,
        )
        .execute(&mut *connection)
        .await?;
    }
    insert_edges(connection, index, file, &ids).await?;
    Ok(())
}

/// Stores the references of one file, each marked for how it may be matched later.
async fn insert_edges(
    connection: &mut SqliteConnection,
    index: i64,
    file: &IndexedFile,
    ids: &[i64],
) -> Result<(), sqlx::Error> {
    let edges: Vec<serde_json::Value> = file
        .parsed
        .edges
        .iter()
        .filter_map(|edge| {
            Some(serde_json::json!([
                ids.get(edge.from)?,
                edge.target_name,
                edge.target_path,
                edge.kind.as_str(),
                edge.line,
            ]))
        })
        .collect();
    if !edges.is_empty() {
        let edges = serde_json::Value::Array(edges).to_string();
        sqlx::query!(
            "INSERT INTO code_edges (index_id, from_symbol, target_name, target_path, kind, line,
                                     match_mode)
             SELECT ?1, json_extract(value, '$[0]'), json_extract(value, '$[1]'),
                    json_extract(value, '$[2]'), json_extract(value, '$[3]'),
                    json_extract(value, '$[4]'),
                    CASE
                      -- a call on a receiver of unknown type is known by its name only
                      WHEN json_extract(value, '$[2]') IS NULL
                           AND json_extract(value, '$[3]') = 'calls'
                           AND instr(json_extract(value, '$[1]'), '::') = 0 THEN 2
                      -- a package, or a path with its module in the name, is no symbol of ours
                      WHEN json_extract(value, '$[2]') IS NULL
                           AND (instr(json_extract(value, '$[1]'), '::') > 0
                                OR json_extract(value, '$[3]') = 'imports') THEN 1
                      ELSE 0
                    END
             FROM json_each(?2)",
            index,
            edges,
        )
        .execute(&mut *connection)
        .await?;
    }
    Ok(())
}

struct SiteRow {
    id: i64,
    kind: String,
    qualified_name: String,
    path: String,
    line: i64,
}

impl SiteRow {
    fn into_site(self) -> Result<SymbolSite, StoreError> {
        Ok(SymbolSite {
            id: SymbolId::new(self.id),
            kind: SymbolKind::parse(&self.kind).map_err(|_| corrupt("symbol kind"))?,
            qualified_name: self.qualified_name,
            path: self.path,
            line: line(self.line)?,
        })
    }
}

/// One edge with the symbols at its ends.
pub(crate) struct EdgeRow {
    pub(crate) kind: String,
    pub(crate) line: i64,
    pub(crate) resolution: Option<String>,
    pub(crate) match_mode: i64,
    pub(crate) target_name: String,
    pub(crate) from_id: i64,
    pub(crate) from_kind: String,
    pub(crate) from_qualified: String,
    pub(crate) from_path: String,
    pub(crate) from_line: i64,
    pub(crate) to_id: Option<i64>,
    pub(crate) to_kind: Option<String>,
    pub(crate) to_qualified: Option<String>,
    pub(crate) to_path: Option<String>,
    pub(crate) to_line: Option<i64>,
}

impl EdgeRow {
    /// `path_proven` says every step up to the symbol this edge leaves (or reaches) was exact.
    pub(crate) fn into_dependency(
        self,
        depth: u8,
        path_proven: bool,
    ) -> Result<Dependency, StoreError> {
        let to = match (
            self.to_id,
            self.to_kind,
            self.to_qualified,
            self.to_path,
            self.to_line,
        ) {
            (Some(id), Some(kind), Some(qualified_name), Some(path), Some(at)) => Some(
                SiteRow {
                    id,
                    kind,
                    qualified_name,
                    path,
                    line: at,
                }
                .into_site()?,
            ),
            _ => None,
        };
        let resolution = match (&to, self.resolution) {
            (Some(_), Some(text)) => {
                Some(Resolution::parse(&text).map_err(|_| corrupt("resolution"))?)
            }
            _ => None,
        };
        let end =
            EdgeEnd::of_mode(self.match_mode, to.is_some()).map_err(|_| corrupt("match mode"))?;
        let proven =
            path_proven && resolution != Some(Resolution::ByName) && end != EdgeEnd::NameOnly;
        Ok(Dependency {
            depth,
            kind: EdgeKind::parse(&self.kind).map_err(|_| corrupt("edge kind"))?,
            from: SiteRow {
                id: self.from_id,
                kind: self.from_kind,
                qualified_name: self.from_qualified,
                path: self.from_path,
                line: self.from_line,
            }
            .into_site()?,
            to,
            target_name: self.target_name,
            line: line(self.line)?,
            resolution,
            end,
            proven,
        })
    }
}

/// The edges leaving `frontier`, oldest first.
async fn edges_out(
    connection: &mut SqliteConnection,
    index: i64,
    frontier: &str,
    kinds: &str,
    limit: i64,
) -> Result<Vec<EdgeRow>, sqlx::Error> {
    sqlx::query_as!(
        EdgeRow,
        r#"SELECT e.kind, e.line, e.resolution, e.match_mode, e.target_name,
                  fs.id AS "from_id!: i64", fs.kind AS from_kind,
                  fs.qualified_name AS from_qualified, ff.path AS from_path,
                  fs.start_line AS from_line,
                  ts.id AS to_id, ts.kind AS to_kind, ts.qualified_name AS to_qualified,
                  tf.path AS to_path, ts.start_line AS to_line
           FROM code_edges e
           JOIN code_symbols fs ON fs.id = e.from_symbol
           JOIN code_files ff ON ff.id = fs.file_id
           LEFT JOIN code_symbols ts ON ts.id = e.to_symbol
           LEFT JOIN code_files tf ON tf.id = ts.file_id
           WHERE e.index_id = ?1
             AND e.from_symbol IN (SELECT value FROM json_each(?2))
             AND (?3 = '[]' OR e.kind IN (SELECT value FROM json_each(?3)))
           ORDER BY e.id LIMIT ?4"#,
        index,
        frontier,
        kinds,
        limit,
    )
    .fetch_all(&mut *connection)
    .await
}

/// The edges reaching `frontier`, oldest first.
async fn edges_in(
    connection: &mut SqliteConnection,
    index: i64,
    frontier: &str,
    kinds: &str,
    limit: i64,
) -> Result<Vec<EdgeRow>, sqlx::Error> {
    sqlx::query_as!(
        EdgeRow,
        r#"SELECT e.kind, e.line, e.resolution, e.match_mode, e.target_name,
                  fs.id AS "from_id!: i64", fs.kind AS from_kind,
                  fs.qualified_name AS from_qualified, ff.path AS from_path,
                  fs.start_line AS from_line,
                  ts.id AS "to_id?: i64", ts.kind AS "to_kind?: String",
                  ts.qualified_name AS "to_qualified?: String", tf.path AS "to_path?: String",
                  ts.start_line AS "to_line?: i64"
           FROM code_edges e
           JOIN code_symbols fs ON fs.id = e.from_symbol
           JOIN code_files ff ON ff.id = fs.file_id
           JOIN code_symbols ts ON ts.id = e.to_symbol
           JOIN code_files tf ON tf.id = ts.file_id
           WHERE e.index_id = ?1
             AND e.to_symbol IN (SELECT value FROM json_each(?2))
             AND (?3 = '[]' OR e.kind IN (SELECT value FROM json_each(?3)))
           ORDER BY e.id LIMIT ?4"#,
        index,
        frontier,
        kinds,
        limit,
    )
    .fetch_all(&mut *connection)
    .await
}

/// A reference found in a walk as the symbol it leaves from sees it.
struct Step {
    /// Where the reference sits in the answer.
    at: usize,
    /// The symbol it leads on to, if any.
    next: Option<i64>,
    exact: bool,
}

/// One direction of a walk: the symbols reached and those an all-exact path reaches.
struct Side {
    seen: HashSet<i64>,
    frontier: Vec<i64>,
    proven: HashSet<i64>,
    /// The references found leading on from each symbol.
    steps: HashMap<i64, Vec<Step>>,
}

impl Side {
    fn new(start: i64, walks: bool) -> Self {
        Self {
            seen: HashSet::from([start]),
            frontier: if walks { vec![start] } else { Vec::new() },
            proven: HashSet::from([start]),
            steps: HashMap::new(),
        }
    }

    /// Adds the reference from `near` to `next` and returns whether `near` is proven yet.
    fn step(
        &mut self,
        next_frontier: &mut Vec<i64>,
        near: i64,
        next: Option<i64>,
        at: usize,
        exact: bool,
    ) -> bool {
        if let Some(next) = next
            && self.seen.insert(next)
        {
            next_frontier.push(next);
        }
        self.steps
            .entry(near)
            .or_default()
            .push(Step { at, next, exact });
        self.proven.contains(&near)
    }

    /// Marks `node` as reached by an all-exact path and carries that over the references found.
    fn prove(&mut self, node: i64, found: &mut [Dependency]) {
        let mut todo = vec![node];
        while let Some(node) = todo.pop() {
            if !self.proven.insert(node) {
                continue;
            }
            for step in self.steps.get(&node).into_iter().flatten() {
                if !step.exact {
                    continue;
                }
                if let Some(dependency) = found.get_mut(step.at) {
                    dependency.proven = true;
                }
                todo.extend(step.next);
            }
        }
    }
}

/// Whether a reference is matched exactly; only such references keep a path proven.
fn exact_step(dependency: &Dependency) -> bool {
    dependency.resolution != Some(Resolution::ByName) && dependency.end != EdgeEnd::NameOnly
}

async fn walk(
    connection: &mut SqliteConnection,
    index: i64,
    query: &DepsQuery,
) -> Result<Vec<Dependency>, StoreError> {
    let kinds: Vec<&str> = query.kinds.iter().map(|kind| kind.as_str()).collect();
    let kinds = json_list(&kinds);
    let limit = usize::try_from(query.limit).unwrap_or(usize::MAX);
    // each direction walks its own way, so a step out is never a step back in
    let start = query.symbol.value();
    let mut out = Side::new(
        start,
        matches!(query.direction, Direction::Out | Direction::Both),
    );
    let mut inward = Side::new(
        start,
        matches!(query.direction, Direction::In | Direction::Both),
    );
    let mut found: Vec<Dependency> = Vec::new();
    for depth in 1..=query.depth {
        if (out.frontier.is_empty() && inward.frontier.is_empty()) || found.len() >= limit {
            break;
        }
        if !out.frontier.is_empty() {
            let list = json_list(&out.frontier);
            let room = i64::try_from(limit - found.len()).unwrap_or(i64::MAX);
            let mut next = Vec::new();
            for row in edges_out(connection, index, &list, &kinds, room).await? {
                let (near, far) = (row.from_id, row.to_id);
                let dependency = row.into_dependency(depth, out.proven.contains(&near))?;
                let exact = exact_step(&dependency);
                found.push(dependency);
                if out.step(&mut next, near, far, found.len() - 1, exact)
                    && exact
                    && let Some(far) = far
                {
                    out.prove(far, &mut found);
                }
            }
            out.frontier = next;
        }
        if !inward.frontier.is_empty() && found.len() < limit {
            let list = json_list(&inward.frontier);
            let room = i64::try_from(limit - found.len()).unwrap_or(i64::MAX);
            let mut next = Vec::new();
            for row in edges_in(connection, index, &list, &kinds, room).await? {
                let (near, far) = (row.to_id, row.from_id);
                let before = near.is_some_and(|near| inward.proven.contains(&near));
                let dependency = row.into_dependency(depth, before)?;
                let exact = exact_step(&dependency);
                found.push(dependency);
                if let Some(near) = near
                    && inward.step(&mut next, near, Some(far), found.len() - 1, exact)
                    && exact
                {
                    inward.prove(far, &mut found);
                }
            }
            inward.frontier = next;
        } else {
            inward.frontier.clear();
        }
    }
    Ok(found)
}

/// The phrase an FTS5 match takes for `text`.
fn phrase(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

/// Escapes `text` for a LIKE pattern with `\` as the escape character.
fn like_prefix(text: &str) -> String {
    let mut pattern = String::new();
    for letter in text.chars() {
        if matches!(letter, '%' | '_' | '\\') {
            pattern.push('\\');
        }
        pattern.push(letter);
    }
    pattern.push('%');
    pattern
}

async fn search(
    connection: &mut SqliteConnection,
    index: i64,
    query: &SymbolQuery,
) -> Result<Vec<FoundSymbol>, StoreError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT s.id, s.kind, s.name, s.qualified_name, f.path, s.start_line, s.end_line,
                s.signature, s.doc
         FROM code_symbols s JOIN code_files f ON f.id = s.file_id
         WHERE f.index_id = ",
    );
    builder.push_bind(index);
    // the trigram index needs three characters; shorter text matches a name's start
    if query.text.chars().count() >= 3 {
        builder
            .push(" AND s.id IN (SELECT rowid FROM code_symbol_search WHERE code_symbol_search MATCH ")
            .push_bind(phrase(&query.text))
            .push(")");
    } else {
        builder
            .push(" AND s.name LIKE ")
            .push_bind(like_prefix(&query.text))
            .push(" ESCAPE '\\'");
    }
    if !query.kinds.is_empty() {
        builder.push(" AND s.kind IN (");
        let mut separated = builder.separated(", ");
        for kind in &query.kinds {
            separated.push_bind(kind.as_str());
        }
        builder.push(")");
    }
    builder
        .push(" ORDER BY (lower(s.name) = lower(")
        .push_bind(query.text.clone())
        .push(")) DESC, length(s.qualified_name), s.id LIMIT ")
        .push_bind(i64::from(query.limit));
    let rows = builder.build().fetch_all(&mut *connection).await?;
    rows.iter()
        .map(|row| {
            let kind: String = row.try_get(1)?;
            Ok(FoundSymbol {
                site: SymbolSite {
                    id: SymbolId::new(row.try_get(0)?),
                    kind: SymbolKind::parse(&kind).map_err(|_| corrupt("symbol kind"))?,
                    qualified_name: row.try_get(3)?,
                    path: row.try_get(4)?,
                    line: line(row.try_get(5)?)?,
                },
                name: row.try_get(2)?,
                end_line: line(row.try_get(6)?)?,
                signature: row.try_get(7)?,
                doc: row.try_get(8)?,
            })
        })
        .collect()
}

async fn save_index(
    store: &Store,
    next: &CodeIndex,
    expected: Version,
) -> Result<bool, sqlx::Error> {
    let record = next.record();
    let (id, version) = (record.id.value(), record.version.value());
    let state = record.state.as_str();
    let indexed_at = record.indexed_at.map(Timestamp::as_millis);
    let updated_at = record.updated_at.as_millis();
    let (files, symbols, edges, skipped) = (
        number(record.counts.files),
        number(record.counts.symbols),
        number(record.counts.edges),
        number(record.counts.skipped),
    );
    let expected = expected.value();
    let fingerprint = record
        .stamp
        .as_ref()
        .map(|stamp| stamp.fingerprint.as_str());
    let extractors = record.stamp.as_ref().map(|stamp| stamp.extractors.as_str());
    let saved = sqlx::query!(
        "UPDATE code_indexes
         SET root = ?, indexed_commit = ?, state = ?, last_error = ?, indexed_at = ?,
             file_count = ?, symbol_count = ?, edge_count = ?, skipped_count = ?,
             stamp_fingerprint = ?, stamp_extractors = ?, updated_at = ?, version = ?
         WHERE id = ? AND version = ?",
        record.root,
        record.commit,
        state,
        record.last_error,
        indexed_at,
        files,
        symbols,
        edges,
        skipped,
        fingerprint,
        extractors,
        updated_at,
        version,
        id,
        expected,
    )
    .execute(&store.writer)
    .await?;
    Ok(saved.rows_affected() == 1)
}

#[async_trait]
impl CodeIndexRepository for Store {
    async fn find(&self, repository: Id<Repository>) -> Result<Option<CodeIndex>, AppError> {
        let mut connection = self.reader.acquire().await.map_err(database)?;
        let row = index_of(&mut connection, repository.as_uuid())
            .await
            .map_err(database)?;
        Ok(row.map(IndexRow::into_index).transpose()?)
    }

    async fn ensure(&self, new: &NewCodeIndex) -> Result<CodeIndex, AppError> {
        let repository = new.repository.as_uuid();
        let at = new.created_at.as_millis();
        let mut tx = self.begin().await?;
        sqlx::query!(
            "INSERT INTO code_indexes (repository_id, root, state, created_at, updated_at)
             VALUES (?, ?, 'idle', ?, ?)
             ON CONFLICT (repository_id) DO NOTHING",
            repository,
            new.root,
            at,
            at,
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        let row = index_of(&mut tx, repository).await.map_err(database)?;
        tx.commit().await.map_err(database)?;
        row.ok_or_else(|| AppError::internal(corrupt("index vanished")))
            .and_then(|row| Ok(row.into_index()?))
    }

    async fn save(&self, next: &CodeIndex, expected: Version) -> Result<bool, AppError> {
        save_index(self, next, expected).await.map_err(database)
    }

    async fn forget_files(&self, index: CodeIndexId, limit: u32) -> Result<u64, AppError> {
        let index = index.value();
        let limit = i64::from(limit);
        let mut tx = self.begin().await?;
        let gone = sqlx::query!(
            "DELETE FROM code_files
             WHERE id IN (SELECT id FROM code_files WHERE index_id = ?1 LIMIT ?2)",
            index,
            limit,
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        tx.commit().await.map_err(database)?;
        Ok(gone.rows_affected())
    }

    async fn files(&self, index: CodeIndexId) -> Result<Vec<StoredFile>, AppError> {
        let index = index.value();
        let rows = sqlx::query!(
            "SELECT path, hash FROM code_files WHERE index_id = ? ORDER BY path",
            index
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        Ok(rows
            .into_iter()
            .map(|row| StoredFile {
                path: row.path,
                hash: row.hash,
            })
            .collect())
    }

    async fn replace_files(
        &self,
        index: CodeIndexId,
        removed: &[String],
        files: &[IndexedFile],
    ) -> Result<Vec<String>, AppError> {
        let index = index.value();
        let mut paths: Vec<&str> = removed.iter().map(String::as_str).collect();
        paths.extend(files.iter().map(|file| file.path.as_str()));
        let paths = json_list(&paths);
        let mut tx = self.begin().await?;
        let dropped = names_at(&mut tx, index, &paths).await.map_err(database)?;
        sqlx::query!(
            "DELETE FROM code_files
             WHERE index_id = ?1 AND path IN (SELECT value FROM json_each(?2))",
            index,
            paths,
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        // the sequence only grows, so an id of a dropped symbol is never given again
        let mut next_symbol = sqlx::query_scalar!(
            r#"SELECT coalesce((SELECT seq FROM sqlite_sequence WHERE name = 'code_symbols'), 0) + 1
               AS "next!: i64""#
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(database)?;
        for file in files {
            insert_file(&mut tx, index, file, &mut next_symbol)
                .await
                .map_err(database)?;
        }
        tx.commit().await.map_err(database)?;
        Ok(dropped)
    }

    async fn symbols(&self, index: CodeIndexId) -> Result<Vec<SymbolRef>, AppError> {
        let index = index.value();
        let rows = sqlx::query!(
            r#"SELECT s.id AS "id!: i64", s.kind, f.language, s.name, s.qualified_name
               FROM code_symbols s JOIN code_files f ON f.id = s.file_id
               WHERE f.index_id = ?"#,
            index
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        rows.into_iter()
            .map(|row| {
                Ok(SymbolRef {
                    id: SymbolId::new(row.id),
                    kind: SymbolKind::parse(&row.kind).map_err(|_| corrupt("symbol kind"))?,
                    language: row
                        .language
                        .parse::<CodeLanguage>()
                        .map_err(|_| corrupt("language"))?,
                    name: row.name,
                    qualified_name: row.qualified_name,
                })
            })
            .collect::<Result<_, StoreError>>()
            .map_err(AppError::from)
    }

    async fn unresolved(
        &self,
        index: CodeIndexId,
        after: Option<EdgeId>,
        limit: u32,
    ) -> Result<Vec<EdgeToResolve>, AppError> {
        let index = index.value();
        let after = after.map_or(0, EdgeId::value);
        let limit = i64::from(limit);
        let rows = sqlx::query!(
            r#"SELECT e.id AS "id!: i64", e.kind, f.language, e.target_name, e.target_path
               FROM code_edges e INDEXED BY ix_code_edges_open
               JOIN code_symbols s ON s.id = e.from_symbol
               JOIN code_files f ON f.id = s.file_id
               WHERE e.index_id = ? AND e.to_symbol IS NULL AND e.match_mode = 0 AND e.id > ?
               ORDER BY e.id LIMIT ?"#,
            index,
            after,
            limit,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        rows.into_iter()
            .map(|row| {
                Ok(EdgeToResolve {
                    id: EdgeId::new(row.id),
                    kind: EdgeKind::parse(&row.kind).map_err(|_| corrupt("edge kind"))?,
                    language: row
                        .language
                        .parse::<CodeLanguage>()
                        .map_err(|_| corrupt("language"))?,
                    target_name: row.target_name,
                    target_path: row.target_path,
                })
            })
            .collect::<Result<_, StoreError>>()
            .map_err(AppError::from)
    }

    async fn set_targets(&self, targets: &[EdgeTarget]) -> Result<(), AppError> {
        let rows: Vec<serde_json::Value> = targets
            .iter()
            .filter_map(|target| {
                let (symbol, resolution) = target.target?;
                Some(serde_json::json!([
                    target.edge.value(),
                    symbol.value(),
                    resolution.as_str()
                ]))
            })
            .collect();
        if rows.is_empty() {
            return Ok(());
        }
        let rows = serde_json::Value::Array(rows).to_string();
        let mut tx = self.begin().await?;
        sqlx::query!(
            "UPDATE code_edges SET to_symbol = j.symbol, resolution = j.resolution
             FROM (SELECT json_extract(value, '$[0]') AS edge,
                          json_extract(value, '$[1]') AS symbol,
                          json_extract(value, '$[2]') AS resolution
                   FROM json_each(?1)) AS j
             WHERE code_edges.id = j.edge",
            rows,
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        tx.commit().await.map_err(database)?;
        Ok(())
    }

    async fn release_by_name(&self, index: CodeIndexId, names: &[String]) -> Result<u64, AppError> {
        let index = index.value();
        let names = json_list(names);
        let mut tx = self.begin().await?;
        let released = sqlx::query!(
            "UPDATE code_edges SET to_symbol = NULL, resolution = NULL
             WHERE index_id = ?1 AND resolution = 'by-name'
               AND target_name IN (SELECT value FROM json_each(?2))",
            index,
            names,
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        tx.commit().await.map_err(database)?;
        Ok(released.rows_affected())
    }

    async fn counts(&self, index: CodeIndexId) -> Result<IndexCounts, AppError> {
        let index = index.value();
        let row = sqlx::query!(
            r#"SELECT (SELECT count(*) FROM code_files WHERE index_id = ?1) AS "files!: i64",
                      (SELECT count(*) FROM code_symbols s
                         JOIN code_files f ON f.id = s.file_id WHERE f.index_id = ?1)
                        AS "symbols!: i64",
                      (SELECT count(*) FROM code_edges WHERE index_id = ?1) AS "edges!: i64""#,
            index,
        )
        .fetch_one(&self.reader)
        .await
        .map_err(database)?;
        Ok(IndexCounts {
            files: count(row.files, "file count")?,
            symbols: count(row.symbols, "symbol count")?,
            edges: count(row.edges, "edge count")?,
            skipped: 0,
        })
    }

    async fn interrupted(&self, now: Timestamp) -> Result<u64, AppError> {
        let rows = sqlx::query_as!(
            IndexRow,
            r#"SELECT id AS "id!: i64", repository_id AS "repository_id: Uuid", root,
                      indexed_commit, state, last_error, indexed_at, file_count, symbol_count,
                      edge_count, skipped_count, stamp_fingerprint, stamp_extractors, created_at,
                      updated_at, version
               FROM code_indexes WHERE state = 'indexing'"#,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        let mut reset = 0;
        for row in rows {
            let held = row.into_index()?;
            if save_index(self, &held.interrupted(now), held.version())
                .await
                .map_err(database)?
            {
                reset += 1;
            }
        }
        Ok(reset)
    }

    async fn find_symbols(
        &self,
        index: CodeIndexId,
        query: &SymbolQuery,
    ) -> Result<Vec<FoundSymbol>, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let found = search(&mut read, index.value(), query).await?;
        read.commit().await.map_err(database)?;
        Ok(found)
    }

    async fn dependencies(
        &self,
        index: CodeIndexId,
        query: &DepsQuery,
    ) -> Result<Vec<Dependency>, AppError> {
        // one read transaction keeps every level on the same snapshot
        let mut read = self.reader.begin().await.map_err(database)?;
        let found = walk(&mut read, index.value(), query).await?;
        read.commit().await.map_err(database)?;
        Ok(found)
    }
}

#[cfg(test)]
mod tests;
