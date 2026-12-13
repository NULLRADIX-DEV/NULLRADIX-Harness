//! The old states of memory entries, kept in `memory_versions`.

use std::str::FromStr;

use nullradix_app::AppError;
use nullradix_app::memory::{StoredVersion, VersionDetail, VersionPage, VersionSummary};
use nullradix_domain::{
    ChangeKind, HISTORY_KEEP_DAYS, HISTORY_KEEP_VERSIONS, HISTORY_MAX_VERSIONS, Id, MemoryDetails,
    MemoryEntry, MemoryKind, MemoryRecord, MemorySnapshot, MemoryState, OriginRef, Revision,
    Timestamp, Validity, Version, VersionActor,
};
use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::StoreError;
use crate::error::database;
use crate::memory::{corrupt, load, scope_of};

const DAY_MILLIS: i64 = 24 * 60 * 60 * 1000;

/// The JSON a version keeps: what the change was and the entry as it was before it.
#[derive(Serialize, Deserialize)]
struct Stored {
    change: String,
    entry: Fields,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Fields {
    scope: String,
    project: Option<String>,
    board: Option<String>,
    kind: String,
    state: String,
    title: String,
    body: String,
    tags: Vec<String>,
    always: bool,
    valid_from: Option<i64>,
    valid_until: Option<i64>,
    why: Option<String>,
    how_to_apply: Option<String>,
    description: Option<String>,
    review_at: Option<i64>,
    origin_ref: Option<String>,
    decided_at: Option<i64>,
    decision_note: Option<String>,
}

fn encode(change: ChangeKind, snapshot: &MemorySnapshot) -> Result<String, StoreError> {
    let stored = Stored {
        change: change.as_str().to_owned(),
        entry: Fields {
            scope: snapshot.scope.name().to_owned(),
            project: snapshot.scope.project().map(|id| id.as_uuid().to_string()),
            board: snapshot.scope.board().map(|id| id.as_uuid().to_string()),
            kind: snapshot.kind.as_str().to_owned(),
            state: snapshot.state.as_str().to_owned(),
            title: snapshot.title.clone(),
            body: snapshot.body.clone(),
            tags: snapshot.tags.clone(),
            always: snapshot.always,
            valid_from: snapshot.validity.from.map(Timestamp::as_millis),
            valid_until: snapshot.validity.until.map(Timestamp::as_millis),
            why: snapshot.details.why.clone(),
            how_to_apply: snapshot.details.how_to_apply.clone(),
            description: snapshot.details.description.clone(),
            review_at: snapshot.details.review_at.map(Timestamp::as_millis),
            origin_ref: snapshot
                .details
                .origin_ref
                .as_ref()
                .map(ToString::to_string),
            decided_at: snapshot.decided_at.map(Timestamp::as_millis),
            decision_note: snapshot.decision_note.clone(),
        },
    };
    serde_json::to_string(&stored).map_err(|_| corrupt("version"))
}

fn uuid_of(text: Option<&str>) -> Result<Option<Uuid>, StoreError> {
    text.map(|text| Uuid::parse_str(text).map_err(|_| corrupt("version scope")))
        .transpose()
}

fn decode(text: &str) -> Result<(ChangeKind, MemorySnapshot), StoreError> {
    let stored: Stored = serde_json::from_str(text).map_err(|_| corrupt("version"))?;
    let change = ChangeKind::from_str(&stored.change).map_err(|_| corrupt("version change"))?;
    let fields = stored.entry;
    let snapshot = MemorySnapshot {
        scope: scope_of(
            &fields.scope,
            uuid_of(fields.project.as_deref())?,
            uuid_of(fields.board.as_deref())?,
        )?,
        kind: MemoryKind::parse(&fields.kind).map_err(|_| corrupt("version kind"))?,
        state: MemoryState::parse(&fields.state).map_err(|_| corrupt("version state"))?,
        title: fields.title,
        body: fields.body,
        tags: fields.tags,
        always: fields.always,
        validity: Validity {
            from: fields.valid_from.map(Timestamp::from_millis),
            until: fields.valid_until.map(Timestamp::from_millis),
        },
        details: MemoryDetails {
            why: fields.why,
            how_to_apply: fields.how_to_apply,
            description: fields.description,
            review_at: fields.review_at.map(Timestamp::from_millis),
            origin_ref: fields
                .origin_ref
                .map(|text| OriginRef::parse(&text).map_err(|_| corrupt("version origin")))
                .transpose()?,
        },
        decided_at: fields.decided_at.map(Timestamp::from_millis),
        decision_note: fields.decision_note,
    };
    Ok((change, snapshot))
}

fn actor_of(kind: &str, id: Option<&str>) -> Result<VersionActor, StoreError> {
    VersionActor::parse(kind, id).ok_or_else(|| corrupt("version actor"))
}

/// Keeps `old` as the version it had, in the transaction that changes it to `new`.
pub(crate) async fn keep(
    connection: &mut SqliteConnection,
    old: &MemoryRecord,
    new: &MemoryRecord,
    revision: &Revision,
) -> Result<(), AppError> {
    let json = encode(
        ChangeKind::of(old, new, revision.via),
        &MemorySnapshot::of(old),
    )?;
    let entry = old.id.as_uuid();
    let version = old.version.value();
    let by_kind = revision.by.kind();
    let by_id = revision.by.id();
    let when = revision.at.unwrap_or(new.updated_at);
    let at = when.as_millis();
    sqlx::query!(
        "INSERT INTO memory_versions (entry_id, version, state_json, by_kind, by_id, created_at)
         VALUES (?, ?, ?, ?, ?, ?)",
        entry,
        version,
        json,
        by_kind,
        by_id,
        at,
    )
    .execute(&mut *connection)
    .await
    .map_err(database)?;
    prune_entry(connection, entry, when).await?;
    Ok(())
}

/// Cap, keep count and age cut that decide which versions go at `now`.
fn limits(now: Timestamp) -> (i64, i64, i64) {
    (
        i64::try_from(HISTORY_MAX_VERSIONS).unwrap_or(i64::MAX),
        i64::try_from(HISTORY_KEEP_VERSIONS).unwrap_or(i64::MAX),
        now.as_millis()
            .saturating_sub(HISTORY_KEEP_DAYS * DAY_MILLIS),
    )
}

async fn prune_entry(
    connection: &mut SqliteConnection,
    entry: Uuid,
    now: Timestamp,
) -> Result<u64, AppError> {
    let (cap, keep, cutoff) = limits(now);
    let pruned = sqlx::query!(
        "DELETE FROM memory_versions
         WHERE entry_id = ?1 AND version IN (
           SELECT version FROM (
             SELECT version, created_at,
                    ROW_NUMBER() OVER (ORDER BY version DESC) AS place
             FROM memory_versions WHERE entry_id = ?1)
           WHERE place > ?2 OR (place > ?3 AND created_at < ?4))",
        entry,
        cap,
        keep,
        cutoff,
    )
    .execute(&mut *connection)
    .await
    .map_err(database)?;
    Ok(pruned.rows_affected())
}

pub(crate) async fn prune_all(
    connection: &mut SqliteConnection,
    now: Timestamp,
) -> Result<u64, AppError> {
    let (cap, keep, cutoff) = limits(now);
    let pruned = sqlx::query!(
        "DELETE FROM memory_versions
         WHERE (entry_id, version) IN (
           SELECT entry_id, version FROM (
             SELECT entry_id, version, created_at,
                    ROW_NUMBER() OVER (PARTITION BY entry_id ORDER BY version DESC) AS place
             FROM memory_versions)
           WHERE place > ?1 OR (place > ?2 AND created_at < ?3))",
        cap,
        keep,
        cutoff,
    )
    .execute(&mut *connection)
    .await
    .map_err(database)?;
    Ok(pruned.rows_affected())
}

pub(crate) async fn versions(
    connection: &mut SqliteConnection,
    id: Id<MemoryEntry>,
    before: Option<Version>,
    limit: u32,
) -> Result<VersionPage, AppError> {
    let entry = id.as_uuid();
    let before = before.map(Version::value);
    let fetch = i64::from(limit) + 1;
    let rows = sqlx::query!(
        r#"SELECT version, json_extract(state_json, '$.change') AS "change!: String",
               json_extract(state_json, '$.entry.title') AS "title!: String",
               by_kind, by_id, created_at
           FROM memory_versions
           WHERE entry_id = ?1 AND (?2 IS NULL OR version < ?2)
           ORDER BY version DESC LIMIT ?3"#,
        entry,
        before,
        fetch,
    )
    .fetch_all(&mut *connection)
    .await
    .map_err(database)?;
    let more = rows.len() > limit as usize;
    let mut items = Vec::with_capacity(rows.len());
    for row in rows.into_iter().take(limit as usize) {
        items.push(VersionSummary {
            version: Version::from_stored(row.version),
            change: ChangeKind::from_str(&row.change).map_err(|_| corrupt("version change"))?,
            by: actor_of(&row.by_kind, row.by_id.as_deref())?,
            at: Timestamp::from_millis(row.created_at),
            title: row.title,
        });
    }
    let next = items.last().filter(|_| more).map(|item| item.version);
    Ok(VersionPage { items, next })
}

pub(crate) async fn version(
    connection: &mut SqliteConnection,
    id: Id<MemoryEntry>,
    version: Version,
) -> Result<Option<VersionDetail>, AppError> {
    let entry = id.as_uuid();
    let number = version.value();
    let Some(row) = sqlx::query!(
        "SELECT state_json, by_kind, by_id, created_at FROM memory_versions
         WHERE entry_id = ? AND version = ?",
        entry,
        number,
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)?
    else {
        return Ok(None);
    };
    let (change, before) = decode(&row.state_json)?;
    let next = sqlx::query!(
        "SELECT version, state_json FROM memory_versions
         WHERE entry_id = ? AND version > ? ORDER BY version LIMIT 1",
        entry,
        number,
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)?;
    // a pruned version in between leaves the state after the change unknown
    let after = match next {
        Some(row) if row.version == number + 1 => Some(decode(&row.state_json)?.1),
        Some(_) => None,
        None => match load(connection, id).await? {
            Some(view) if view.entry.record().version.value() == number + 1 => {
                Some(MemorySnapshot::of(view.entry.record()))
            }
            Some(_) => None,
            None => return Ok(None),
        },
    };
    let summary = VersionSummary {
        version,
        change,
        by: actor_of(&row.by_kind, row.by_id.as_deref())?,
        at: Timestamp::from_millis(row.created_at),
        title: before.title.clone(),
    };
    Ok(Some(VersionDetail {
        stored: StoredVersion { summary, before },
        after,
    }))
}
