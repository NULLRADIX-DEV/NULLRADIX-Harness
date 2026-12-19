//! The channel of a ticket's team: appends, and drops of old status messages when full.

use nullradix_app::teams::{
    AppendError, AppendLimits, CHANNEL_MAX, RunView, Written, append_refusal,
};
pub use nullradix_app::teams::{NewTeamMessage, TeamMessageRecord};
use nullradix_app::{AppError, ChangeOp, Entity};
use nullradix_domain::{Id, MessageAuthor, Run, TeamRole, Ticket, Timestamp};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::error::database;
use crate::teams::{parsed, small};
use crate::{Store, change_feed};

struct Row {
    id: Uuid,
    ticket_id: Uuid,
    team_id: Option<Uuid>,
    seq: i64,
    author_kind: String,
    run_id: Option<Uuid>,
    actor_id: Option<Uuid>,
    role: Option<String>,
    to_role: Option<String>,
    to_slot: Option<i64>,
    kind: String,
    body: String,
    data: Option<String>,
    created_at: i64,
}

impl Row {
    fn into_message(self) -> Result<TeamMessageRecord, AppError> {
        let role = |text: Option<String>, what: &str| {
            text.map(|text| parsed::<TeamRole>(&text, what)).transpose()
        };
        Ok(TeamMessageRecord {
            id: Id::from_uuid(self.id),
            ticket: Id::from_uuid(self.ticket_id),
            team: self.team_id.map(Id::from_uuid),
            seq: self.seq,
            author: parsed(&self.author_kind, "author")?,
            run: self.run_id.map(Id::from_uuid),
            actor: self.actor_id.map(Id::from_uuid),
            role: role(self.role, "role")?,
            to_role: role(self.to_role, "target role")?,
            to_slot: self
                .to_slot
                .map(|slot| small(slot, "target slot"))
                .transpose()?,
            kind: parsed(&self.kind, "message kind")?,
            body: self.body,
            data: self.data,
            created_at: Timestamp::from_millis(self.created_at),
        })
    }
}

/// Inserts the message under the next number of its ticket and records the change.
async fn insert(
    connection: &mut SqliteConnection,
    message: &NewTeamMessage,
) -> Result<Written, AppError> {
    let id = message.id.as_uuid();
    let ticket = message.ticket.as_uuid();
    let team = message.team.map(|team| team.as_uuid());
    let author = message.author.as_str();
    let run = message.run.map(|run| run.as_uuid());
    let actor = message.actor.map(|actor| actor.as_uuid());
    let role = message.role.map(TeamRole::as_str);
    let to_role = message.to_role.map(TeamRole::as_str);
    let to_slot = message.to_slot.map(i64::from);
    let kind = message.kind.as_str();
    let at = message.at.as_millis();
    // the caller's transaction holds the write lock, so a number is never taken twice
    let row = sqlx::query_as!(
        Row,
        r#"INSERT INTO team_messages (id, ticket_id, team_id, seq, author_kind, run_id,
                                      actor_id, role, to_role, to_slot, kind, body, data,
                                      created_at)
           VALUES (?1, ?2, ?3,
                   (SELECT COALESCE(MAX(seq), 0) + 1 FROM team_messages WHERE ticket_id = ?2),
                   ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
           RETURNING id AS "id: Uuid", ticket_id AS "ticket_id: Uuid",
                     team_id AS "team_id: Uuid", seq, author_kind,
                     run_id AS "run_id: Uuid", actor_id AS "actor_id: Uuid", role, to_role,
                     to_slot, kind, body, data, created_at"#,
        id,
        ticket,
        team,
        author,
        run,
        actor,
        role,
        to_role,
        to_slot,
        kind,
        message.body,
        message.data,
        at,
    )
    .fetch_one(&mut *connection)
    .await
    .map_err(database)?;
    // the change is keyed by the ticket: the channel is what the ticket panel watches
    let change = change_feed::record(
        connection,
        Entity::TeamMessage,
        ticket,
        ChangeOp::Insert,
        message.at,
    )
    .await?;
    Ok(Written {
        message: row.into_message()?,
        change,
    })
}

/// Refuses a run that is settled or over, has no member row, or posted `limit` messages already.
async fn check_run(
    connection: &mut SqliteConnection,
    run: Option<Id<Run>>,
    limit: u32,
) -> Result<(), AppendError> {
    let Some(run) = run.map(|run| run.as_uuid()) else {
        return Err(AppendError::Settled);
    };
    let open = sqlx::query_scalar!(
        r#"SELECT 1 AS "one!: i64" FROM team_members m JOIN runs r ON r.id = m.run_id
         JOIN teams t ON t.id = m.team_id
         WHERE m.run_id = ? AND m.settled_at IS NULL AND r.status IN ('starting', 'running')
           AND t.state NOT IN ('passed', 'stopped')"#,
        run,
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)?;
    if open.is_none() {
        return Err(AppendError::Settled);
    }
    let posted = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "posted!: i64" FROM team_messages WHERE run_id = ?"#,
        run,
    )
    .fetch_one(&mut *connection)
    .await
    .map_err(database)?;
    if posted >= i64::from(limit) {
        return Err(AppendError::Capped);
    }
    Ok(())
}

/// Drops the oldest status messages beyond `channel`; the insert change covers the drops.
async fn make_room(
    connection: &mut SqliteConnection,
    message: &NewTeamMessage,
    channel: u32,
) -> Result<(), AppendError> {
    let ticket = message.ticket.as_uuid();
    let held = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "held!: i64" FROM team_messages WHERE ticket_id = ?"#,
        ticket,
    )
    .fetch_one(&mut *connection)
    .await
    .map_err(database)?;
    let excess = held - i64::from(channel);
    if excess <= 0 {
        return Ok(());
    }
    let keep = message.id.as_uuid();
    let dropped = sqlx::query!(
        "DELETE FROM team_messages WHERE id IN
           (SELECT id FROM team_messages WHERE ticket_id = ? AND kind = 'status' AND id != ?
            ORDER BY seq LIMIT ?)",
        ticket,
        keep,
        excess,
    )
    .execute(&mut *connection)
    .await
    .map_err(database)?;
    // the caller drops its transaction on a refusal, which takes the insert back
    if i64::try_from(dropped.rows_affected()).unwrap_or(0) < excess {
        return Err(AppendError::Full);
    }
    Ok(())
}

/// Appends a status message inside a write that goes on; a message that cannot go is skipped.
pub(crate) async fn append_status_in(
    connection: &mut SqliteConnection,
    message: &NewTeamMessage,
) -> Result<Option<Written>, AppError> {
    // a savepoint, so a full channel takes back its own drops and leaves the write alone
    let mut nested = sqlx::Connection::begin(&mut *connection)
        .await
        .map_err(database)?;
    let written = insert(&mut nested, message).await?;
    match make_room(&mut nested, message, CHANNEL_MAX).await {
        Ok(()) => {}
        Err(AppendError::Store(error)) => return Err(error),
        Err(_) => return Ok(None),
    }
    nested.commit().await.map_err(database)?;
    Ok(Some(written))
}

impl Store {
    /// Appends a message with the standard limits; system messages and tests go this way.
    pub async fn append_team_message(&self, message: &NewTeamMessage) -> Result<Written, AppError> {
        let limits = AppendLimits {
            run: None,
            channel: CHANNEL_MAX,
        };
        self.append_message(message, limits)
            .await
            .map_err(append_refusal)
    }

    /// Appends in one transaction; a full channel drops its oldest status messages or refuses.
    pub async fn append_message(
        &self,
        message: &NewTeamMessage,
        limits: AppendLimits,
    ) -> Result<Written, AppendError> {
        let mut tx = self.begin().await.map_err(AppError::from)?;
        // a system message may still tell that the team is over
        if let Some(team) = message.team.map(|team| team.as_uuid())
            && message.author != MessageAuthor::System
        {
            let active = sqlx::query_scalar!(
                r#"SELECT id AS "id: Uuid" FROM teams
                   WHERE id = ? AND state NOT IN ('passed', 'stopped')"#,
                team,
            )
            .fetch_optional(&mut *tx)
            .await
            .map_err(database)?;
            if active.is_none() {
                return Err(AppendError::Over);
            }
        }
        if let Some(limit) = limits.run {
            check_run(&mut tx, message.run, limit).await?;
        }
        // inserted first, so the number of a dropped message is never taken again
        let written = insert(&mut tx, message).await?;
        make_room(&mut tx, message, limits.channel).await?;
        tx.commit().await.map_err(database)?;
        Ok(written)
    }

    /// The newest `limit` messages with a number below `before_seq`, oldest first.
    pub async fn team_messages_before(
        &self,
        ticket: Id<Ticket>,
        before_seq: i64,
        limit: u32,
    ) -> Result<Vec<TeamMessageRecord>, AppError> {
        let ticket = ticket.as_uuid();
        let limit = i64::from(limit);
        let rows = sqlx::query_as!(
            Row,
            r#"SELECT id AS "id: Uuid", ticket_id AS "ticket_id: Uuid",
                      team_id AS "team_id: Uuid", seq, author_kind,
                      run_id AS "run_id: Uuid", actor_id AS "actor_id: Uuid", role, to_role,
                      to_slot, kind, body, data, created_at
               FROM team_messages WHERE ticket_id = ? AND seq < ? ORDER BY seq DESC LIMIT ?"#,
            ticket,
            before_seq,
            limit,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        let mut found = rows
            .into_iter()
            .map(Row::into_message)
            .collect::<Result<Vec<_>, _>>()?;
        found.reverse();
        Ok(found)
    }

    /// Messages of the ticket after `after_seq` in order, at most `limit`.
    pub async fn team_messages(
        &self,
        ticket: Id<Ticket>,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<TeamMessageRecord>, AppError> {
        let ticket = ticket.as_uuid();
        let limit = i64::from(limit);
        let rows = sqlx::query_as!(
            Row,
            r#"SELECT id AS "id: Uuid", ticket_id AS "ticket_id: Uuid",
                      team_id AS "team_id: Uuid", seq, author_kind,
                      run_id AS "run_id: Uuid", actor_id AS "actor_id: Uuid", role, to_role,
                      to_slot, kind, body, data, created_at
               FROM team_messages WHERE ticket_id = ? AND seq > ? ORDER BY seq LIMIT ?"#,
            ticket,
            after_seq,
            limit,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        rows.into_iter().map(Row::into_message).collect()
    }

    /// What a run wrote or was sent in its lifetime after `after_seq`, at most `limit`.
    pub async fn team_run_messages(
        &self,
        view: &RunView,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<TeamMessageRecord>, AppError> {
        let ticket = view.ticket.as_uuid();
        let team = view.team.as_uuid();
        let run = view.run.as_uuid();
        let role = view.role.as_str();
        let slot = i64::from(view.slot);
        let from = view.from.as_millis();
        let until = view.until.as_millis();
        let limit = i64::from(limit);
        let rows = sqlx::query_as!(
            Row,
            r#"SELECT id AS "id: Uuid", ticket_id AS "ticket_id: Uuid",
                      team_id AS "team_id: Uuid", seq, author_kind,
                      run_id AS "run_id: Uuid", actor_id AS "actor_id: Uuid", role, to_role,
                      to_slot, kind, body, data, created_at
               FROM team_messages
               WHERE ticket_id = ?1 AND seq > ?2 AND created_at >= ?3 AND created_at <= ?4
                 AND team_id = ?9
                 AND (run_id = ?5 OR to_role IS NULL
                      OR (to_role = ?6 AND (to_slot IS NULL OR to_slot = ?7)))
               ORDER BY seq LIMIT ?8"#,
            ticket,
            after_seq,
            from,
            until,
            run,
            role,
            slot,
            limit,
            team,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        rows.into_iter().map(Row::into_message).collect()
    }
}
