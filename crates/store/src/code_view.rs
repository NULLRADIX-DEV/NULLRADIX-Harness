//! What the tools and the web read from the code map: modules, outlines and exact lookups.

use async_trait::async_trait;
use nullradix_app::AppError;
use nullradix_app::code_query::CodeViewRepository;
use nullradix_domain::{
    CodeIndexId, CodeLanguage, Dependency, EntryKind, FolderEntry, FolderRead, FoundSymbol,
    ModuleCount, ModuleLink, ModuleLinks, OutlineSymbol, SymbolId, SymbolKind, SymbolLookup,
    SymbolSite,
};
use sqlx::{Executor, Sqlite};

use crate::Store;
use crate::StoreError;
use crate::code_map::{EdgeRow, corrupt, count, line};
use crate::error::database;

/// The text of a symbol row as the lookups select it.
struct FoundRow {
    id: i64,
    kind: String,
    name: String,
    qualified_name: String,
    path: String,
    start_line: i64,
    end_line: i64,
    signature: String,
    doc: String,
}

impl FoundRow {
    fn into_found(self) -> Result<FoundSymbol, StoreError> {
        Ok(FoundSymbol {
            site: SymbolSite {
                id: SymbolId::new(self.id),
                kind: SymbolKind::parse(&self.kind).map_err(|_| corrupt("symbol kind"))?,
                qualified_name: self.qualified_name,
                path: self.path,
                line: line(self.start_line)?,
            },
            name: self.name,
            end_line: line(self.end_line)?,
            signature: self.signature,
            doc: self.doc,
        })
    }
}

/// The bounds of the paths below `folder` as a range of file paths; none bounds the root.
fn below_folder(folder: &str) -> (String, Option<String>) {
    if folder == "." {
        return (String::new(), None);
    }
    let prefix = format!("{folder}/");
    // '0' follows '/', so the range ends where the folder's paths do
    let end = format!("{folder}0");
    (prefix, Some(end))
}

#[async_trait]
impl CodeViewRepository for Store {
    async fn lookup(
        &self,
        index: CodeIndexId,
        lookup: &SymbolLookup,
        limit: u32,
    ) -> Result<Vec<FoundSymbol>, AppError> {
        let index = index.value();
        let limit = i64::from(limit);
        let rows = match lookup {
            SymbolLookup::Named(text) if text.chars().count() >= 3 => {
                // the trigram index narrows the names, the equality then keeps the exact ones
                let phrase = format!("\"{}\"", text.replace('"', "\"\""));
                sqlx::query_as!(
                    FoundRow,
                    r#"SELECT s.id AS "id!: i64", s.kind, s.name, s.qualified_name, f.path,
                              s.start_line, s.end_line, s.signature, s.doc
                       FROM code_symbols s JOIN code_files f ON f.id = s.file_id
                       WHERE f.index_id = ?1
                         AND s.id IN (SELECT rowid FROM code_symbol_search
                                      WHERE code_symbol_search MATCH ?2)
                         AND (s.name = ?3 OR s.qualified_name = ?3)
                       ORDER BY (s.qualified_name = ?3) DESC, s.id LIMIT ?4"#,
                    index,
                    phrase,
                    text,
                    limit,
                )
                .fetch_all(&self.reader)
                .await
            }
            SymbolLookup::Named(text) => {
                sqlx::query_as!(
                    FoundRow,
                    r#"SELECT s.id AS "id!: i64", s.kind, s.name, s.qualified_name, f.path,
                              s.start_line, s.end_line, s.signature, s.doc
                       FROM code_symbols s JOIN code_files f ON f.id = s.file_id
                       WHERE f.index_id = ?1 AND (s.name = ?2 OR s.qualified_name = ?2)
                       ORDER BY (s.qualified_name = ?2) DESC, s.id LIMIT ?3"#,
                    index,
                    text,
                    limit,
                )
                .fetch_all(&self.reader)
                .await
            }
            SymbolLookup::At { path, line } => {
                let line = i64::from(*line);
                sqlx::query_as!(
                    FoundRow,
                    r#"SELECT s.id AS "id!: i64", s.kind, s.name, s.qualified_name, f.path,
                              s.start_line, s.end_line, s.signature, s.doc
                       FROM code_files f JOIN code_symbols s ON s.file_id = f.id
                       WHERE f.index_id = ?1 AND f.path = ?2 AND s.start_line = ?3
                       ORDER BY s.id LIMIT ?4"#,
                    index,
                    path,
                    line,
                    limit,
                )
                .fetch_all(&self.reader)
                .await
            }
        }
        .map_err(database)?;
        rows.into_iter()
            .map(|row| row.into_found().map_err(AppError::from))
            .collect()
    }

    async fn name_only_callers(
        &self,
        index: CodeIndexId,
        name: &str,
        limit: u32,
    ) -> Result<Vec<Dependency>, AppError> {
        let index = index.value();
        let limit = i64::from(limit);
        // the partial index on match mode 2 serves the name; its rowid order is the edge order
        let rows = sqlx::query_as!(
            EdgeRow,
            r#"SELECT e.kind, e.line, e.resolution, e.match_mode, e.target_name,
                      fs.id AS "from_id!: i64", fs.kind AS from_kind,
                      fs.qualified_name AS from_qualified, ff.path AS from_path,
                      fs.start_line AS from_line,
                      NULL AS "to_id?: i64", NULL AS "to_kind?: String",
                      NULL AS "to_qualified?: String", NULL AS "to_path?: String",
                      NULL AS "to_line?: i64"
               FROM code_edges e
               JOIN code_symbols fs ON fs.id = e.from_symbol
               JOIN code_files ff ON ff.id = fs.file_id
               WHERE e.index_id = ?1 AND e.match_mode = 2 AND e.to_symbol IS NULL
                 AND e.kind = 'calls' AND e.target_name = ?2
               ORDER BY e.id LIMIT ?3"#,
            index,
            name,
            limit,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        rows.into_iter()
            .map(|row| row.into_dependency(1, true).map_err(AppError::from))
            .collect()
    }

    async fn modules(
        &self,
        index: CodeIndexId,
        after: Option<&str>,
        limit: u32,
    ) -> Result<Vec<ModuleCount>, AppError> {
        read_modules(&self.reader, index, after, limit).await
    }

    async fn module_links(
        &self,
        index: CodeIndexId,
        from: &[String],
        per_folder: u32,
    ) -> Result<ModuleLinks, AppError> {
        read_links(&self.reader, index, from, None, per_folder).await
    }

    async fn folder_read(
        &self,
        index: CodeIndexId,
        folders: u32,
        per_folder: u32,
    ) -> Result<FolderRead, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let counts = read_modules(&mut *read, index, None, folders).await?;
        let total = read_folder_total(&mut *read, index).await?;
        let names: Vec<String> = counts.iter().map(|count| count.folder.clone()).collect();
        let links = read_links(&mut *read, index, &names, Some(&names), per_folder).await?;
        read.commit().await.map_err(database)?;
        Ok(FolderRead {
            counts,
            total,
            links,
        })
    }

    async fn file_symbols(
        &self,
        index: CodeIndexId,
        path: &str,
        limit: u32,
    ) -> Result<Option<Vec<OutlineSymbol>>, AppError> {
        let index = index.value();
        let limit = i64::from(limit);
        let mut read = self.reader.begin().await.map_err(database)?;
        let file = sqlx::query_scalar!(
            r#"SELECT id AS "id!: i64" FROM code_files WHERE index_id = ? AND path = ?"#,
            index,
            path,
        )
        .fetch_optional(&mut *read)
        .await
        .map_err(database)?;
        let Some(file) = file else {
            return Ok(None);
        };
        let rows = sqlx::query!(
            r#"SELECT id AS "id!: i64", parent_id, kind, name, start_line, end_line, signature
               FROM code_symbols WHERE file_id = ? ORDER BY start_line, id LIMIT ?"#,
            file,
            limit,
        )
        .fetch_all(&mut *read)
        .await
        .map_err(database)?;
        read.commit().await.map_err(database)?;
        let symbols = rows
            .into_iter()
            .map(|row| {
                Ok(OutlineSymbol {
                    id: SymbolId::new(row.id),
                    parent: row.parent_id.map(SymbolId::new),
                    kind: SymbolKind::parse(&row.kind).map_err(|_| corrupt("symbol kind"))?,
                    name: row.name,
                    start_line: line(row.start_line)?,
                    end_line: line(row.end_line)?,
                    signature: row.signature,
                })
            })
            .collect::<Result<_, StoreError>>()?;
        Ok(Some(symbols))
    }

    async fn folder_entries(
        &self,
        index: CodeIndexId,
        folder: &str,
        after: Option<&str>,
        limit: u32,
    ) -> Result<Vec<FolderEntry>, AppError> {
        let index = index.value();
        let limit = i64::from(limit);
        let (prefix, end) = below_folder(folder);
        let skip = i64::try_from(prefix.len()).unwrap_or(i64::MAX);
        // a range of paths on the unique (index, path) key reads only the files below the folder
        let rows = sqlx::query!(
            r#"SELECT name AS "name!: String", max(is_folder) AS "is_folder!: i64",
                      min(language) AS "language!: String", count(*) AS "files!: i64",
                      sum(symbols) AS "symbols!: i64"
               FROM (SELECT CASE WHEN instr(rest, '/') > 0 THEN substr(rest, 1, instr(rest, '/') - 1)
                                 ELSE rest END AS name,
                            instr(rest, '/') > 0 AS is_folder, language, symbols
                     FROM (SELECT substr(f.path, ?2 + 1) AS rest, f.language,
                                  (SELECT count(*) FROM code_symbols s WHERE s.file_id = f.id)
                                  AS symbols
                           FROM code_files f
                           WHERE f.index_id = ?1 AND f.path >= ?3 AND (?4 IS NULL OR f.path < ?4)))
               WHERE ?5 IS NULL OR name > ?5
               GROUP BY name ORDER BY name LIMIT ?6"#,
            index,
            skip,
            prefix,
            end,
            after,
            limit,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        rows.into_iter()
            .map(|row| {
                let kind = if row.is_folder == 0 {
                    EntryKind::File(
                        row.language
                            .parse::<CodeLanguage>()
                            .map_err(|_| corrupt("language"))?,
                    )
                } else {
                    EntryKind::Folder
                };
                Ok(FolderEntry {
                    name: row.name,
                    kind,
                    files: count(row.files, "file count")?,
                    symbols: count(row.symbols, "symbol count")?,
                })
            })
            .collect::<Result<_, StoreError>>()
            .map_err(AppError::from)
    }
}

async fn read_modules<'e, E>(
    db: E,
    index: CodeIndexId,
    after: Option<&str>,
    limit: u32,
) -> Result<Vec<ModuleCount>, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let index = index.value();
    let limit = i64::from(limit);
    let rows = sqlx::query!(
        r#"SELECT folder AS "folder!: String", count(*) AS "files!: i64",
                  sum(symbols) AS "symbols!: i64"
           FROM (SELECT CASE WHEN instr(f.path, '/') = 0 THEN '.'
                             ELSE rtrim(rtrim(f.path, replace(f.path, '/', '')), '/') END
                        AS folder,
                        (SELECT count(*) FROM code_symbols s WHERE s.file_id = f.id)
                        AS symbols
                 FROM code_files f WHERE f.index_id = ?1)
           WHERE ?2 IS NULL OR folder > ?2
           GROUP BY folder ORDER BY folder LIMIT ?3"#,
        index,
        after,
        limit,
    )
    .fetch_all(db)
    .await
    .map_err(database)?;
    rows.into_iter()
        .map(|row| {
            Ok(ModuleCount {
                folder: row.folder,
                files: count(row.files, "file count")?,
                symbols: count(row.symbols, "symbol count")?,
            })
        })
        .collect::<Result<_, StoreError>>()
        .map_err(AppError::from)
}

async fn read_folder_total<'e, E>(db: E, index: CodeIndexId) -> Result<u64, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    let index = index.value();
    let total = sqlx::query_scalar!(
        r#"SELECT count(DISTINCT CASE WHEN instr(f.path, '/') = 0 THEN '.'
                                      ELSE rtrim(rtrim(f.path, replace(f.path, '/', '')), '/')
                                 END) AS "total!: i64"
           FROM code_files f WHERE f.index_id = ?1"#,
        index,
    )
    .fetch_one(db)
    .await
    .map_err(database)?;
    count(total, "folder count").map_err(AppError::from)
}

/// Exact references out of `from`; `to` keeps the links into those folders before the ranking.
async fn read_links<'e, E>(
    db: E,
    index: CodeIndexId,
    from: &[String],
    to: Option<&[String]>,
    per_folder: u32,
) -> Result<ModuleLinks, AppError>
where
    E: Executor<'e, Database = Sqlite>,
{
    if from.is_empty() {
        return Ok(ModuleLinks::default());
    }
    let index = index.value();
    let from = serde_json::to_string(from).map_err(AppError::internal)?;
    let to = to
        .map(serde_json::to_string)
        .transpose()
        .map_err(AppError::internal)?;
    let limit = i64::from(per_folder);
    // the folder of a file is worked out once, not at both ends of every edge
    let rows = sqlx::query!(
        r#"WITH folders AS MATERIALIZED (
                SELECT f.id AS file_id,
                       CASE WHEN instr(f.path, '/') = 0 THEN '.'
                            ELSE rtrim(rtrim(f.path, replace(f.path, '/', '')), '/')
                       END AS folder
                FROM code_files f WHERE f.index_id = ?1)
           SELECT from_folder AS "from_folder!: String", to_folder AS "to_folder!: String",
                  edges AS "edges!: i64", place AS "place!: i64", total AS "total!: i64"
           FROM (SELECT from_folder, to_folder, edges,
                        row_number() OVER (PARTITION BY from_folder
                                           ORDER BY edges DESC, to_folder) AS place,
                        count(*) OVER (PARTITION BY from_folder) AS total
                 FROM (SELECT src.folder AS from_folder, dst.folder AS to_folder,
                              count(*) AS edges
                       FROM folders src
                       JOIN code_symbols fs ON fs.file_id = src.file_id
                       JOIN code_edges e ON e.from_symbol = fs.id AND e.resolution = 'exact'
                       JOIN code_symbols ts ON ts.id = e.to_symbol
                       JOIN folders dst ON dst.file_id = ts.file_id
                       WHERE src.folder IN (SELECT value FROM json_each(?2))
                       GROUP BY src.folder, dst.folder)
                 WHERE from_folder <> to_folder
                   AND (?4 IS NULL OR to_folder IN (SELECT value FROM json_each(?4))))
           WHERE place <= ?3
           ORDER BY from_folder, place"#,
        index,
        from,
        limit,
        to,
    )
    .fetch_all(db)
    .await
    .map_err(database)?;
    let mut left_out = 0_u64;
    let mut links = Vec::with_capacity(rows.len());
    for row in rows {
        if row.place == 1 {
            let total = count(row.total, "link count")?;
            left_out = left_out.saturating_add(total.saturating_sub(u64::from(per_folder)));
        }
        links.push(ModuleLink {
            from: row.from_folder,
            to: row.to_folder,
            edges: count(row.edges, "edge count")?,
        });
    }
    Ok(ModuleLinks { links, left_out })
}
