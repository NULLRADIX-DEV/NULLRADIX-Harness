//! Runs in the global search, and the runs a search of their output reads.

use std::collections::HashMap;
use std::str::FromStr as _;

use nullradix_app::search_logs::LogRun;
use nullradix_domain::{
    Board, Id, LogCursor, Project, QuestionKey, RunKind, SearchField, SearchFilter, SearchHit,
    SearchKind, SearchStatus, TextMatcher, TicketKey, Timestamp, locate,
};
use sqlx::{QueryBuilder, Row as _, Sqlite, SqliteConnection};
use uuid::Uuid;

use crate::StoreError;
use crate::search::{QUESTION, TICKET, push_scope, push_status, push_time};

/// Runs a search scans for its words, newest first; older ones are left out and `more` says so.
pub const RUN_SCAN_MAX: usize = 5000;

fn corrupt(what: &str) -> StoreError {
    StoreError::Corrupt(format!("invalid run {what}"))
}

/// The runs the filter picks, newest first, after the cursor.
fn runs_query(
    columns: &str,
    filter: &SearchFilter,
    from: Option<&LogCursor>,
    limit: usize,
) -> QueryBuilder<Sqlite> {
    let mut builder =
        QueryBuilder::<Sqlite>::new(format!("SELECT {columns} FROM runs r WHERE 1 = 1"));
    push_status(&mut builder, "r.status", SearchKind::Run, filter);
    push_time(&mut builder, "r.created_at", filter);
    push_subject(&mut builder, filter);
    if let Some(cursor) = from {
        let order = if cursor.after().is_some() { "<=" } else { "<" };
        builder
            .push(" AND r.created_at <= ")
            .push_bind(cursor.created_at().as_millis())
            .push(" AND (r.created_at < ")
            .push_bind(cursor.created_at().as_millis())
            .push(format!(" OR r.id {order} "))
            .push_bind(cursor.run().as_uuid())
            .push(")");
    }
    builder
        .push(" ORDER BY r.created_at DESC, r.id DESC LIMIT ")
        .push_bind(i64::try_from(limit).unwrap_or(i64::MAX));
    builder
}

/// The conditions on the ticket or question a run belongs to; a board leaves out questions.
fn push_subject(builder: &mut QueryBuilder<Sqlite>, filter: &SearchFilter) {
    if filter.project.is_none() && filter.board.is_none() && filter.labels.is_empty() {
        return;
    }
    builder.push(
        " AND (r.subject_key IN (SELECT p.key || '-' || printf('%04d', t.number) \
         FROM tickets t JOIN projects p ON p.id = t.project_id WHERE 1 = 1",
    );
    push_scope(builder, &TICKET, filter);
    builder.push(")");
    if filter.board.is_none() {
        builder.push(
            " OR r.subject_key IN (SELECT p.key || '-Q' || printf('%04d', q.number) \
             FROM questions q JOIN projects p ON p.id = q.project_id WHERE 1 = 1",
        );
        push_scope(builder, &QUESTION, filter);
        builder.push(")");
    }
    builder.push(")");
}

/// The ticket or question of a run.
struct Subject {
    title: String,
    project_id: Uuid,
    project_key: String,
    board: Option<(Uuid, String)>,
    labels: Vec<String>,
}

async fn subject_of(
    connection: &mut SqliteConnection,
    key: &str,
) -> Result<Option<Subject>, StoreError> {
    if let Ok(key) = TicketKey::parse(key) {
        let project = key.project().to_string();
        let number = i64::from(key.number());
        let Some(row) = sqlx::query!(
            r#"SELECT t.id AS "id: Uuid", t.title,
                      p.id AS "project_id: Uuid", p.key AS project_key,
                      b.id AS "board_id: Uuid", b.name AS board_name
               FROM tickets t
               JOIN projects p ON p.id = t.project_id
               JOIN boards b ON b.id = t.board_id
               WHERE p.key = ?1 AND t.number = ?2"#,
            project,
            number,
        )
        .fetch_optional(&mut *connection)
        .await?
        else {
            return Ok(None);
        };
        let labels = sqlx::query_scalar!(
            "SELECT label FROM ticket_labels WHERE ticket_id = ? ORDER BY position",
            row.id,
        )
        .fetch_all(&mut *connection)
        .await?;
        return Ok(Some(Subject {
            title: row.title,
            project_id: row.project_id,
            project_key: row.project_key,
            board: Some((row.board_id, row.board_name)),
            labels,
        }));
    }
    if let Ok(key) = QuestionKey::parse(key) {
        let project = key.project().to_string();
        let number = i64::from(key.number());
        let Some(row) = sqlx::query!(
            r#"SELECT q.id AS "id: Uuid", q.title,
                      p.id AS "project_id: Uuid", p.key AS project_key
               FROM questions q
               JOIN projects p ON p.id = q.project_id
               WHERE p.key = ?1 AND q.number = ?2"#,
            project,
            number,
        )
        .fetch_optional(&mut *connection)
        .await?
        else {
            return Ok(None);
        };
        let labels = sqlx::query_scalar!(
            "SELECT tag FROM question_tags WHERE question_id = ? ORDER BY position",
            row.id,
        )
        .fetch_all(&mut *connection)
        .await?;
        return Ok(Some(Subject {
            title: row.title,
            project_id: row.project_id,
            project_key: row.project_key,
            board: None,
            labels,
        }));
    }
    Ok(None)
}

/// The run hits of a search and whether more were left: out of the scan or over the limit.
pub(crate) async fn hits(
    connection: &mut SqliteConnection,
    filter: &SearchFilter,
) -> Result<(Vec<SearchHit>, bool), StoreError> {
    let rows = runs_query(
        "r.id, r.label, r.error, r.abort_reason, r.subject_key, r.status, r.created_at",
        filter,
        None,
        RUN_SCAN_MAX + 1,
    )
    .build()
    .fetch_all(&mut *connection)
    .await?;
    let mut more = rows.len() > RUN_SCAN_MAX;
    let matcher = TextMatcher::new(&filter.query);
    let limit = filter.limit as usize;
    let mut found = Vec::new();
    for row in rows.iter().take(RUN_SCAN_MAX) {
        let label: String = row.try_get(1)?;
        let error: Option<String> = row.try_get(2)?;
        let abort: Option<String> = row.try_get(3)?;
        let fields = [
            (SearchField::Label, label.as_str()),
            (SearchField::Error, error.as_deref().unwrap_or_default()),
            (
                SearchField::AbortReason,
                abort.as_deref().unwrap_or_default(),
            ),
        ];
        if !matcher.covers(&fields.map(|(_, text)| text)) {
            continue;
        }
        if found.len() == limit {
            more = true;
            break;
        }
        let located = locate(&filter.query, &fields);
        let id: Uuid = row.try_get(0)?;
        let key: Option<String> = row.try_get(4)?;
        let status: String = row.try_get(5)?;
        let at: i64 = row.try_get(6)?;
        let subject = match &key {
            Some(key) => subject_of(connection, key).await?,
            None => None,
        };
        let (project_id, project_key, board, labels, title) = match subject {
            Some(subject) => (
                Some(Id::<Project>::from_uuid(subject.project_id)),
                Some(subject.project_key),
                subject.board,
                subject.labels,
                subject.title,
            ),
            None => (None, None, None, Vec::new(), label),
        };
        found.push(SearchHit {
            kind: SearchKind::Run,
            id,
            key,
            number: None,
            title,
            field: located.field,
            comment_id: None,
            snippet: located.snippet,
            project_id,
            project_key,
            board_id: board.as_ref().map(|(id, _)| Id::<Board>::from_uuid(*id)),
            board_name: board.map(|(_, name)| name),
            status: SearchStatus::from_str(&status).map_err(|_| corrupt("status"))?,
            labels,
            at: Timestamp::from_millis(at),
        });
    }
    Ok((found, more))
}

/// The runs a log search reads, newest first, from the cursor on.
pub(crate) async fn log_runs(
    connection: &mut SqliteConnection,
    filter: &SearchFilter,
    from: Option<&LogCursor>,
    limit: u32,
) -> Result<Vec<LogRun>, StoreError> {
    let rows = runs_query(
        "r.id, r.created_at, r.kind, r.subject_key, r.label",
        filter,
        from,
        limit as usize,
    )
    .build()
    .fetch_all(&mut *connection)
    .await?;
    rows.iter()
        .map(|row| {
            let kind: Option<String> = row.try_get(2)?;
            Ok(LogRun {
                id: Id::from_uuid(row.try_get::<Uuid, _>(0)?),
                created_at: Timestamp::from_millis(row.try_get(1)?),
                kind: kind
                    .map(|kind| RunKind::from_str(&kind).map_err(|_| corrupt("kind")))
                    .transpose()?,
                subject_key: row.try_get(3)?,
                label: row.try_get(4)?,
            })
        })
        .collect()
}

/// The titles of the tickets and questions the keys name.
pub(crate) async fn subject_titles(
    connection: &mut SqliteConnection,
    keys: &[String],
) -> Result<HashMap<String, String>, StoreError> {
    let list = crate::text_list(keys);
    let rows = sqlx::query!(
        r#"SELECT p.key || '-' || printf('%04d', t.number) AS "key!: String",
                  t.title AS "title!: String"
           FROM tickets t JOIN projects p ON p.id = t.project_id
           WHERE p.key || '-' || printf('%04d', t.number) IN (SELECT value FROM json_each(?1))
           UNION ALL
           SELECT p.key || '-Q' || printf('%04d', q.number), q.title
           FROM questions q JOIN projects p ON p.id = q.project_id
           WHERE p.key || '-Q' || printf('%04d', q.number) IN (SELECT value FROM json_each(?1))"#,
        list,
    )
    .fetch_all(connection)
    .await?;
    Ok(rows.into_iter().map(|row| (row.key, row.title)).collect())
}
