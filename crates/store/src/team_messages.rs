//! The append-only channel of a ticket's team.

use nullradix_app::AppError;
use nullradix_domain::{
    Actor, Id, MessageAuthor, MessageKind, Run, Team, TeamMessage, TeamRole, Ticket, Timestamp,
};
use uuid::Uuid;

use crate::Store;
use crate::error::database;
use crate::teams::{parsed, small};

/// A message to append; the store gives it the next number of its ticket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTeamMessage {
    pub id: Id<TeamMessage>,
    pub ticket: Id<Ticket>,
    pub team: Option<Id<Team>>,
    pub author: MessageAuthor,
    pub run: Option<Id<Run>>,
    pub actor: Option<Id<Actor>>,
    pub role: Option<TeamRole>,
    pub to_role: Option<TeamRole>,
    pub to_slot: Option<u32>,
    pub kind: MessageKind,
    pub body: String,
    /// Structured content of the message, as JSON.
    pub data: Option<String>,
    pub at: Timestamp,
}

/// A message of the channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamMessageRecord {
    pub id: Id<TeamMessage>,
    pub ticket: Id<Ticket>,
    pub team: Option<Id<Team>>,
    /// Counts from 1 per ticket, in the order of the writes.
    pub seq: i64,
    pub author: MessageAuthor,
    pub run: Option<Id<Run>>,
    pub actor: Option<Id<Actor>>,
    pub role: Option<TeamRole>,
    pub to_role: Option<TeamRole>,
    pub to_slot: Option<u32>,
    pub kind: MessageKind,
    pub body: String,
    pub data: Option<String>,
    pub created_at: Timestamp,
}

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

impl Store {
    /// Appends the message under the next number of its ticket; writes never share a number.
    pub async fn append_team_message(
        &self,
        message: &NewTeamMessage,
    ) -> Result<TeamMessageRecord, AppError> {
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
        let mut tx = self.begin().await?;
        // the write lock is held since the begin, so the number cannot be taken twice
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
        .fetch_one(&mut *tx)
        .await
        .map_err(database)?;
        tx.commit().await.map_err(database)?;
        row.into_message()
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
}
