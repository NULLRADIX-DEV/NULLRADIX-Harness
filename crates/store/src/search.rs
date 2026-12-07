//! Global search over the FTS5 indexes of tickets, questions, notes and comments, and over runs.

use std::collections::HashMap;

use async_trait::async_trait;
use nullradix_app::AppError;
use nullradix_app::search::SearchRepository;
use nullradix_app::search_logs::LogRun;
use nullradix_domain::{
    Board, Id, LogCursor, Project, ProjectKey, QuestionKey, SearchField, SearchFilter, SearchHit,
    SearchKind, SearchResults, SearchStatus, Timestamp, locate,
};
use sqlx::{QueryBuilder, Row as _, Sqlite, SqliteConnection};
use uuid::Uuid;

use crate::error::database;
use crate::search_runs;
use crate::tickets::ticket_key;
use crate::{Store, StoreError, id_list};

fn corrupt(what: &str) -> StoreError {
    StoreError::Corrupt(format!("invalid search {what}"))
}

/// The SQL pieces of one kind; every piece is a literal, values are bound.
pub(crate) struct Shape {
    fts: &'static str,
    weights: &'static str,
    /// The table of the items with its alias.
    items: &'static str,
    /// Joins the filters on project, board and status need.
    joins: &'static str,
    rid: &'static str,
    id: &'static str,
    text: &'static str,
    project: &'static str,
    board: Option<&'static str>,
    status: &'static str,
    at: &'static str,
    /// Table, column of the item and column of the label of the label rows.
    labels: (&'static str, &'static str, &'static str),
    /// How a comment belongs to an item; none when the kind has no comments.
    comment_of: Option<&'static str>,
}

pub(crate) const TICKET: Shape = Shape {
    fts: "ticket_search",
    weights: "10.0, 2.0, 2.0, 1.0, 1.0",
    items: "tickets t",
    joins: "",
    rid: "t.rid",
    id: "t.id",
    text: "t.title || ' ' || t.description || ' ' || t.acceptance || ' ' || t.plan \
           || ' ' || t.handbook",
    project: "t.project_id",
    board: Some("t.board_id"),
    status: "t.status",
    at: "t.updated_at",
    labels: ("ticket_labels", "ticket_id", "label"),
    comment_of: Some("c.ticket_id = t.id"),
};

pub(crate) const QUESTION: Shape = Shape {
    fts: "question_search",
    weights: "10.0, 2.0, 2.0, 1.0",
    items: "questions q",
    joins: "",
    rid: "q.rid",
    id: "q.id",
    text: "q.title || ' ' || q.description || ' ' || COALESCE(q.decision_text, '') \
           || ' ' || COALESCE(q.decision_reason, '')",
    project: "q.project_id",
    board: None,
    status: "q.state",
    at: "q.updated_at",
    labels: ("question_tags", "question_id", "tag"),
    comment_of: Some("c.question_id = q.id"),
};

const NOTE: Shape = Shape {
    fts: "note_search",
    weights: "10.0, 1.0",
    items: "notes n",
    joins: "JOIN boards b ON b.id = n.board_id",
    rid: "n.rid",
    id: "n.id",
    text: "n.title || ' ' || n.body",
    project: "b.project_id",
    board: Some("n.board_id"),
    status: "n.state",
    at: "n.updated_at",
    labels: ("note_labels", "note_id", "label"),
    comment_of: None,
};

/// The shape of the kinds the full text indexes hold; runs are read by `search_runs`.
fn shape(kind: SearchKind) -> Option<&'static Shape> {
    match kind {
        SearchKind::Ticket => Some(&TICKET),
        SearchKind::Question => Some(&QUESTION),
        SearchKind::Note => Some(&NOTE),
        SearchKind::Run => None,
    }
}

/// The conditions after a `WHERE`: words under three characters, then the filters.
fn push_conditions(
    builder: &mut QueryBuilder<Sqlite>,
    shape: &Shape,
    kind: SearchKind,
    filter: &SearchFilter,
    text: &str,
    at: &str,
) {
    for variants in filter.query.short_terms() {
        builder.push(" AND (");
        for (n, variant) in variants.into_iter().enumerate() {
            if n > 0 {
                builder.push(" OR ");
            }
            builder
                .push(format!("instr({text}, "))
                .push_bind(variant)
                .push(") > 0");
        }
        builder.push(")");
    }
    push_scope(builder, shape, filter);
    push_status(builder, shape.status, kind, filter);
    push_time(builder, at, filter);
}

/// The conditions on the project, the board and the labels of an item.
pub(crate) fn push_scope(builder: &mut QueryBuilder<Sqlite>, shape: &Shape, filter: &SearchFilter) {
    if let Some(project) = filter.project {
        builder
            .push(format!(" AND {} = ", shape.project))
            .push_bind(project.as_uuid());
    }
    if let (Some(board), Some(column)) = (filter.board, shape.board) {
        builder
            .push(format!(" AND {column} = "))
            .push_bind(board.as_uuid());
    }
    let (table, key, label) = shape.labels;
    for wanted in &filter.labels {
        builder
            .push(format!(
                " AND EXISTS (SELECT 1 FROM {table} l WHERE l.{key} = {} AND l.{label} = ",
                shape.id
            ))
            .push_bind(wanted.clone())
            .push(" COLLATE NOCASE)");
    }
}

/// The condition on the statuses listed for `kind`.
pub(crate) fn push_status(
    builder: &mut QueryBuilder<Sqlite>,
    column: &str,
    kind: SearchKind,
    filter: &SearchFilter,
) {
    if let Some(statuses) = filter.statuses_for(kind) {
        builder.push(format!(" AND {column} IN ("));
        let mut list = builder.separated(", ");
        for status in statuses {
            list.push_bind(status.as_str());
        }
        builder.push(")");
    }
}

/// The conditions on the time of a hit.
pub(crate) fn push_time(builder: &mut QueryBuilder<Sqlite>, at: &str, filter: &SearchFilter) {
    if let Some(from) = filter.from {
        builder
            .push(format!(" AND {at} >= "))
            .push_bind(from.as_millis());
    }
    if let Some(to) = filter.to {
        builder
            .push(format!(" AND {at} < "))
            .push_bind(to.as_millis());
    }
}

/// The hits as candidates: an item by its own text (source 0) and by each of its comments (1).
fn candidates(shape: &Shape, kind: SearchKind, filter: &SearchFilter) -> QueryBuilder<Sqlite> {
    let expression = filter.query.fts_match();
    let mut builder =
        QueryBuilder::<Sqlite>::new("WITH hit(rid, iid, source, comment, score, at) AS (");
    builder.push(format!("SELECT {}, {}, 0, NULL, ", shape.rid, shape.id));
    match &expression {
        Some(expression) => builder
            .push(format!(
                "bm25({fts}, {weights}), {at} FROM {fts} JOIN {items} ON {rid} = {fts}.rowid \
                 {joins} WHERE {fts} MATCH ",
                fts = shape.fts,
                weights = shape.weights,
                at = shape.at,
                items = shape.items,
                rid = shape.rid,
                joins = shape.joins,
            ))
            .push_bind(expression.clone()),
        None => builder.push(format!(
            "0.0, {} FROM {} {} WHERE 1 = 1",
            shape.at, shape.items, shape.joins
        )),
    };
    push_conditions(&mut builder, shape, kind, filter, shape.text, shape.at);
    if let Some(comment_of) = shape.comment_of {
        builder.push(format!(
            " UNION ALL SELECT {}, {}, 1, c.rid, ",
            shape.rid, shape.id
        ));
        match &expression {
            Some(expression) => builder
                .push(format!(
                    "bm25(comment_search, 1.0), c.created_at FROM comment_search \
                     JOIN comments c ON c.rid = comment_search.rowid \
                     JOIN {items} ON {comment_of} {joins} WHERE comment_search MATCH ",
                    items = shape.items,
                    joins = shape.joins,
                ))
                .push_bind(expression.clone()),
            None => builder.push(format!(
                "0.0, c.created_at FROM comments c JOIN {} ON {comment_of} {} WHERE 1 = 1",
                shape.items, shape.joins
            )),
        };
        push_conditions(&mut builder, shape, kind, filter, "c.body", "c.created_at");
    }
    builder.push(
        ") SELECT rid, comment, at FROM (
           SELECT rid, iid, source, comment, at,
                  MIN(score) OVER (PARTITION BY rid, source) AS rank,
                  ROW_NUMBER() OVER (PARTITION BY rid
                                     ORDER BY source, at DESC, comment DESC) AS place
           FROM hit)
         WHERE place = 1
         ORDER BY source, rank, at DESC, iid DESC LIMIT ",
    );
    builder.push_bind(i64::from(filter.limit) + 1);
    builder
}

/// An item of the answer with the texts its hit can show.
struct Item {
    rid: i64,
    id: Uuid,
    key: Option<String>,
    number: Option<i64>,
    title: String,
    fields: Vec<(SearchField, String)>,
    project_id: Uuid,
    project_key: String,
    board: Option<(Uuid, String)>,
    status: String,
}

async fn tickets(connection: &mut SqliteConnection, rids: &str) -> Result<Vec<Item>, StoreError> {
    let rows = sqlx::query!(
        r#"SELECT t.rid AS "rid!", t.id AS "id: Uuid", t.number, t.title, t.description,
                  t.acceptance, t.plan, t.handbook, t.status,
                  p.id AS "project_id: Uuid", p.key AS project_key,
                  b.id AS "board_id: Uuid", b.name AS board_name
           FROM tickets t
           JOIN projects p ON p.id = t.project_id
           JOIN boards b ON b.id = t.board_id
           WHERE t.rid IN (SELECT value FROM json_each(?1))"#,
        rids,
    )
    .fetch_all(connection)
    .await?;
    rows.into_iter()
        .map(|row| {
            Ok(Item {
                rid: row.rid,
                id: row.id,
                key: Some(ticket_key(&row.project_key, row.number)?.to_string()),
                number: None,
                fields: vec![
                    (SearchField::Title, row.title.clone()),
                    (SearchField::Description, row.description),
                    (SearchField::Acceptance, row.acceptance),
                    (SearchField::Plan, row.plan),
                    (SearchField::Handbook, row.handbook),
                ],
                title: row.title,
                project_id: row.project_id,
                project_key: row.project_key,
                board: Some((row.board_id, row.board_name)),
                status: row.status,
            })
        })
        .collect()
}

async fn questions(connection: &mut SqliteConnection, rids: &str) -> Result<Vec<Item>, StoreError> {
    let rows = sqlx::query!(
        r#"SELECT q.rid AS "rid!", q.id AS "id: Uuid", q.number, q.title, q.description,
                  q.decision_text, q.decision_reason, q.state,
                  p.id AS "project_id: Uuid", p.key AS project_key
           FROM questions q
           JOIN projects p ON p.id = q.project_id
           WHERE q.rid IN (SELECT value FROM json_each(?1))"#,
        rids,
    )
    .fetch_all(connection)
    .await?;
    rows.into_iter()
        .map(|row| {
            let project =
                ProjectKey::parse(&row.project_key).map_err(|_| corrupt("project key"))?;
            let number = u32::try_from(row.number).map_err(|_| corrupt("question number"))?;
            Ok(Item {
                rid: row.rid,
                id: row.id,
                key: Some(QuestionKey::new(project, number).to_string()),
                number: None,
                fields: vec![
                    (SearchField::Title, row.title.clone()),
                    (SearchField::Description, row.description),
                    (
                        SearchField::DecisionText,
                        row.decision_text.unwrap_or_default(),
                    ),
                    (
                        SearchField::DecisionReason,
                        row.decision_reason.unwrap_or_default(),
                    ),
                ],
                title: row.title,
                project_id: row.project_id,
                project_key: row.project_key,
                board: None,
                status: row.state,
            })
        })
        .collect()
}

async fn notes(connection: &mut SqliteConnection, rids: &str) -> Result<Vec<Item>, StoreError> {
    let rows = sqlx::query!(
        r#"SELECT n.rid AS "rid!", n.id AS "id: Uuid", n.title, n.body, n.state,
                  p.id AS "project_id: Uuid", p.key AS project_key,
                  b.id AS "board_id: Uuid", b.name AS board_name
           FROM notes n
           JOIN boards b ON b.id = n.board_id
           JOIN projects p ON p.id = b.project_id
           WHERE n.rid IN (SELECT value FROM json_each(?1))"#,
        rids,
    )
    .fetch_all(connection)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Item {
            rid: row.rid,
            id: row.id,
            key: None,
            number: Some(row.rid),
            fields: vec![
                (SearchField::Title, row.title.clone()),
                (SearchField::Body, row.body),
            ],
            title: row.title,
            project_id: row.project_id,
            project_key: row.project_key,
            board: Some((row.board_id, row.board_name)),
            status: row.state,
        })
        .collect())
}

/// The labels of the items by row id, in the order the person set them.
async fn labels(
    connection: &mut SqliteConnection,
    kind: SearchKind,
    rids: &str,
) -> Result<HashMap<i64, Vec<String>>, StoreError> {
    let pairs: Vec<(i64, String)> = match kind {
        SearchKind::Ticket => sqlx::query!(
            r#"SELECT t.rid AS "rid!", l.label
               FROM tickets t JOIN ticket_labels l ON l.ticket_id = t.id
               WHERE t.rid IN (SELECT value FROM json_each(?1))
               ORDER BY t.rid, l.position"#,
            rids,
        )
        .fetch_all(connection)
        .await?
        .into_iter()
        .map(|row| (row.rid, row.label))
        .collect(),
        SearchKind::Question => sqlx::query!(
            r#"SELECT q.rid AS "rid!", l.tag AS label
               FROM questions q JOIN question_tags l ON l.question_id = q.id
               WHERE q.rid IN (SELECT value FROM json_each(?1))
               ORDER BY q.rid, l.position"#,
            rids,
        )
        .fetch_all(connection)
        .await?
        .into_iter()
        .map(|row| (row.rid, row.label))
        .collect(),
        SearchKind::Note => sqlx::query!(
            r#"SELECT n.rid AS "rid!", l.label
               FROM notes n JOIN note_labels l ON l.note_id = n.id
               WHERE n.rid IN (SELECT value FROM json_each(?1))
               ORDER BY n.rid, l.position"#,
            rids,
        )
        .fetch_all(connection)
        .await?
        .into_iter()
        .map(|row| (row.rid, row.label))
        .collect(),
        SearchKind::Run => Vec::new(),
    };
    let mut found: HashMap<i64, Vec<String>> = HashMap::new();
    for (rid, label) in pairs {
        found.entry(rid).or_default().push(label);
    }
    Ok(found)
}

struct CommentText {
    id: Uuid,
    body: String,
}

async fn comments(
    connection: &mut SqliteConnection,
    rids: &str,
) -> Result<HashMap<i64, CommentText>, StoreError> {
    let rows = sqlx::query!(
        r#"SELECT rid AS "rid!", id AS "id: Uuid", body
           FROM comments WHERE rid IN (SELECT value FROM json_each(?1))"#,
        rids,
    )
    .fetch_all(connection)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            (
                row.rid,
                CommentText {
                    id: row.id,
                    body: row.body,
                },
            )
        })
        .collect())
}

/// One row of the candidates after one hit per item is left.
struct Found {
    rid: i64,
    comment: Option<i64>,
    at: i64,
}

async fn found(
    connection: &mut SqliteConnection,
    shape: &Shape,
    kind: SearchKind,
    filter: &SearchFilter,
) -> Result<Vec<Found>, StoreError> {
    let rows = candidates(shape, kind, filter)
        .build()
        .fetch_all(&mut *connection)
        .await?;
    rows.iter()
        .map(|row| {
            Ok(Found {
                rid: row.try_get(0)?,
                comment: row.try_get(1)?,
                at: row.try_get(2)?,
            })
        })
        .collect()
}

/// The hits of one kind, best first, and whether more than the limit were found.
async fn hits(
    connection: &mut SqliteConnection,
    kind: SearchKind,
    filter: &SearchFilter,
) -> Result<(Vec<SearchHit>, bool), StoreError> {
    let Some(shape) = shape(kind) else {
        return Ok((Vec::new(), false));
    };
    let mut rows = found(connection, shape, kind, filter).await?;
    let limit = filter.limit as usize;
    let more = rows.len() > limit;
    rows.truncate(limit);
    if rows.is_empty() {
        return Ok((Vec::new(), false));
    }
    let item_rids = id_list(&rows.iter().map(|row| row.rid).collect::<Vec<_>>());
    let mut items: HashMap<i64, Item> = match kind {
        SearchKind::Ticket => tickets(connection, &item_rids).await?,
        SearchKind::Question => questions(connection, &item_rids).await?,
        SearchKind::Note => notes(connection, &item_rids).await?,
        SearchKind::Run => Vec::new(),
    }
    .into_iter()
    .map(|item| (item.rid, item))
    .collect();
    let mut labelled = labels(connection, kind, &item_rids).await?;
    let comment_rids: Vec<i64> = rows.iter().filter_map(|row| row.comment).collect();
    let mut written = if comment_rids.is_empty() {
        HashMap::new()
    } else {
        comments(connection, &id_list(&comment_rids)).await?
    };
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let Some(item) = items.remove(&row.rid) else {
            continue;
        };
        let comment = row.comment.and_then(|rid| written.remove(&rid));
        let located = if let Some(comment) = &comment {
            locate(
                &filter.query,
                &[(SearchField::Comment, comment.body.as_str())],
            )
        } else {
            let fields: Vec<(SearchField, &str)> = item
                .fields
                .iter()
                .map(|(field, text)| (*field, text.as_str()))
                .collect();
            locate(&filter.query, &fields)
        };
        out.push(SearchHit {
            kind,
            id: item.id,
            key: item.key,
            number: item.number,
            title: item.title,
            field: located.field,
            comment_id: comment.map(|comment| comment.id),
            snippet: located.snippet,
            project_id: Some(Id::<Project>::from_uuid(item.project_id)),
            project_key: Some(item.project_key),
            board_id: item
                .board
                .as_ref()
                .map(|(id, _)| Id::<Board>::from_uuid(*id)),
            board_name: item.board.map(|(_, name)| name),
            status: item
                .status
                .parse::<SearchStatus>()
                .map_err(|_| corrupt("status"))?,
            labels: labelled.remove(&row.rid).unwrap_or_default(),
            at: Timestamp::from_millis(row.at),
        });
    }
    Ok((out, more))
}

async fn search(
    connection: &mut SqliteConnection,
    filter: &SearchFilter,
) -> Result<SearchResults, StoreError> {
    let mut results = SearchResults::default();
    for kind in filter.kinds_in_play() {
        let (items, more) = if kind == SearchKind::Run {
            search_runs::hits(connection, filter).await?
        } else {
            hits(connection, kind, filter).await?
        };
        results.items.extend(items);
        if more {
            results.more.push(kind);
        }
    }
    Ok(results)
}

#[async_trait]
impl SearchRepository for Store {
    async fn search(&self, filter: &SearchFilter) -> Result<SearchResults, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let results = search(&mut read, filter).await?;
        read.commit().await.map_err(database)?;
        Ok(results)
    }

    async fn log_runs(
        &self,
        filter: &SearchFilter,
        from: Option<&LogCursor>,
        limit: u32,
    ) -> Result<Vec<LogRun>, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let runs = search_runs::log_runs(&mut read, filter, from, limit).await?;
        read.commit().await.map_err(database)?;
        Ok(runs)
    }

    async fn subject_titles(&self, keys: &[String]) -> Result<HashMap<String, String>, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let titles = search_runs::subject_titles(&mut read, keys).await?;
        read.commit().await.map_err(database)?;
        Ok(titles)
    }
}
