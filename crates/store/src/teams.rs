//! Teams of one ticket with their parts, member runs and rounds.

use std::str::FromStr;

pub use nullradix_app::teams::{
    MemberReport, MemberStarted, MergedPart, NewMember, NewTeam, PartMerged, Recorded,
    TeamCardRecord, TeamInsertError, TeamMemberRecord, TeamPartRecord, TeamRecord, TeamRoundRecord,
};
use nullradix_app::{AppError, Change, ChangeOp, Entity};
use nullradix_domain::{
    Board, Id, ProjectKey, RoundVerdict, Run, Spend, Team, TeamRole, TeamState, Ticket, TicketKey,
    Timestamp, Version,
};
use sqlx::{QueryBuilder, Row as _, Sqlite, SqliteConnection};
use uuid::Uuid;

use crate::error::{database, foreign_key_violation};
use crate::{Store, StoreError, change_feed, runs};

pub(crate) fn corrupt(what: &str) -> StoreError {
    StoreError::Corrupt(format!("invalid team {what}"))
}

pub(crate) fn parsed<T: FromStr>(text: &str, what: &str) -> Result<T, StoreError> {
    text.parse().map_err(|_| corrupt(what))
}

pub(crate) fn small(value: i64, what: &str) -> Result<u32, StoreError> {
    u32::try_from(value).map_err(|_| corrupt(what))
}

struct TeamRow {
    id: Uuid,
    ticket_id: Uuid,
    template_id: Option<Uuid>,
    template: String,
    origin: String,
    state: String,
    round: i64,
    max_rounds: i64,
    base_commit: Option<String>,
    hold_reason: Option<String>,
    budget_cents: Option<i64>,
    budget_tokens: Option<i64>,
    budget_warned_at: Option<i64>,
    created_at: i64,
    updated_at: i64,
    finished_at: Option<i64>,
    version: i64,
}

impl TeamRow {
    fn into_team(self) -> Result<TeamRecord, StoreError> {
        Ok(TeamRecord {
            id: Id::from_uuid(self.id),
            ticket: Id::from_uuid(self.ticket_id),
            template_id: self.template_id,
            template: self.template,
            origin: parsed(&self.origin, "origin")?,
            state: parsed(&self.state, "state")?,
            round: small(self.round, "round")?,
            max_rounds: small(self.max_rounds, "round limit")?,
            base_commit: self.base_commit,
            hold_reason: self.hold_reason,
            budget_cents: self.budget_cents,
            budget_tokens: self.budget_tokens,
            budget_warned_at: self.budget_warned_at.map(Timestamp::from_millis),
            created_at: Timestamp::from_millis(self.created_at),
            updated_at: Timestamp::from_millis(self.updated_at),
            finished_at: self.finished_at.map(Timestamp::from_millis),
            version: Version::from_stored(self.version),
        })
    }
}

struct PartRow {
    team_id: Uuid,
    round: i64,
    position: i64,
    title: String,
    brief: String,
    touches: String,
    state: String,
    branch: Option<String>,
    tip: Option<String>,
    attempts: i64,
    version: i64,
}

impl PartRow {
    fn into_part(self) -> Result<TeamPartRecord, StoreError> {
        Ok(TeamPartRecord {
            team: Id::from_uuid(self.team_id),
            round: small(self.round, "round")?,
            position: small(self.position, "position")?,
            title: self.title,
            brief: self.brief,
            touches: serde_json::from_str(&self.touches).map_err(|_| corrupt("touches"))?,
            state: parsed(&self.state, "part state")?,
            branch: self.branch,
            tip: self.tip,
            attempts: small(self.attempts, "attempts")?,
            version: Version::from_stored(self.version),
        })
    }
}

struct MemberRow {
    run_id: Uuid,
    team_id: Uuid,
    role: String,
    slot: i64,
    part: Option<i64>,
    round: i64,
    step: String,
    report: Option<String>,
    reported_at: Option<i64>,
    settled_at: Option<i64>,
}

impl MemberRow {
    fn into_member(self) -> Result<TeamMemberRecord, StoreError> {
        Ok(TeamMemberRecord {
            run: Id::from_uuid(self.run_id),
            team: Id::from_uuid(self.team_id),
            role: parsed(&self.role, "role")?,
            slot: small(self.slot, "slot")?,
            part: self.part.map(|part| small(part, "part")).transpose()?,
            round: small(self.round, "round")?,
            step: parsed(&self.step, "step")?,
            report: self.report,
            reported_at: self.reported_at.map(Timestamp::from_millis),
            settled_at: self.settled_at.map(Timestamp::from_millis),
        })
    }
}

struct RoundRow {
    team_id: Uuid,
    round: i64,
    tip: Option<String>,
    anchor_run_id: Option<Uuid>,
    verdict: Option<String>,
}

impl RoundRow {
    fn into_round(self) -> Result<TeamRoundRecord, StoreError> {
        Ok(TeamRoundRecord {
            team: Id::from_uuid(self.team_id),
            round: small(self.round, "round")?,
            tip: self.tip,
            anchor_run: self.anchor_run_id.map(Id::from_uuid),
            verdict: self
                .verdict
                .as_deref()
                .map(|verdict| parsed(verdict, "verdict"))
                .transpose()?,
        })
    }
}

fn teams_of(rows: Vec<TeamRow>) -> Result<Vec<TeamRecord>, AppError> {
    Ok(rows
        .into_iter()
        .map(TeamRow::into_team)
        .collect::<Result<_, _>>()?)
}

fn parts_of(rows: Vec<PartRow>) -> Result<Vec<TeamPartRecord>, AppError> {
    Ok(rows
        .into_iter()
        .map(PartRow::into_part)
        .collect::<Result<_, _>>()?)
}

/// The id of the active team of a ticket.
async fn active_id(
    connection: &mut SqliteConnection,
    ticket: Uuid,
) -> Result<Option<Uuid>, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT id AS "id: Uuid" FROM teams
           WHERE ticket_id = ? AND state NOT IN ('passed', 'stopped')"#,
        ticket,
    )
    .fetch_optional(connection)
    .await
}

/// Records that the team of `ticket` changed, keyed by the ticket the panel shows it on.
async fn touch(
    connection: &mut SqliteConnection,
    ticket: Uuid,
    op: ChangeOp,
    at: Timestamp,
) -> Result<Change, AppError> {
    Ok(change_feed::record(connection, Entity::Team, ticket, op, at).await?)
}

/// Sets the parts back to the state they carry; false when one was changed meanwhile.
async fn reset_parts(
    connection: &mut SqliteConnection,
    resets: &[TeamPartRecord],
) -> Result<bool, AppError> {
    for part in resets {
        let team_id = part.team.as_uuid();
        let round = i64::from(part.round);
        let position = i64::from(part.position);
        let state = part.state.as_str();
        let attempts = i64::from(part.attempts);
        let version = part.version.value();
        let done = sqlx::query!(
            "UPDATE team_parts SET state = ?, attempts = ?, version = version + 1
             WHERE team_id = ? AND round = ? AND position = ? AND version = ?",
            state,
            attempts,
            team_id,
            round,
            position,
            version,
        )
        .execute(&mut *connection)
        .await
        .map_err(database)?;
        if done.rows_affected() == 0 {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Records a change of the team `team`; a team that is gone leaves no change.
async fn touch_team(
    connection: &mut SqliteConnection,
    team: Uuid,
    at: Timestamp,
) -> Result<Option<Change>, AppError> {
    let ticket = sqlx::query_scalar!(
        r#"SELECT ticket_id AS "ticket_id: Uuid" FROM teams WHERE id = ?"#,
        team,
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)?;
    match ticket {
        Some(ticket) => Ok(Some(touch(connection, ticket, ChangeOp::Update, at).await?)),
        None => Ok(None),
    }
}

/// Records a change of the team a member run belongs to.
async fn touch_member(
    connection: &mut SqliteConnection,
    run: Uuid,
    at: Timestamp,
) -> Result<Option<Change>, AppError> {
    let ticket = sqlx::query_scalar!(
        r#"SELECT t.ticket_id AS "ticket_id: Uuid" FROM team_members m
           JOIN teams t ON t.id = m.team_id WHERE m.run_id = ?"#,
        run,
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(database)?;
    match ticket {
        Some(ticket) => Ok(Some(touch(connection, ticket, ChangeOp::Update, at).await?)),
        None => Ok(None),
    }
}

/// Inserts the team inside a write that goes on; refused while the ticket has an active one.
async fn insert_team_in(
    tx: &mut SqliteConnection,
    new: &NewTeam,
) -> Result<TeamRecord, TeamInsertError> {
    let id = new.id.as_uuid();
    let ticket = new.ticket.as_uuid();
    let template_id = new.template_id;
    let origin = new.origin.as_str();
    let state = TeamState::Splitting.as_str();
    let max_rounds = i64::from(new.max_rounds);
    let at = new.at.as_millis();
    if let Some(existing) = active_id(tx, ticket).await.map_err(database)? {
        return Err(TeamInsertError::ActiveTeam(Id::from_uuid(existing)));
    }
    let inserted = sqlx::query_as!(
        TeamRow,
        r#"INSERT INTO teams (id, ticket_id, template_id, template, origin, state, max_rounds,
                              base_commit, budget_cents, budget_tokens, created_at, updated_at)
           VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)
           RETURNING id AS "id: Uuid", ticket_id AS "ticket_id: Uuid",
                     template_id AS "template_id: Uuid", template, origin, state, round,
                     max_rounds, base_commit AS "base_commit?", hold_reason AS "hold_reason?",
                     budget_cents AS "budget_cents?", budget_tokens AS "budget_tokens?",
                     budget_warned_at, created_at, updated_at, finished_at, version"#,
        id,
        ticket,
        template_id,
        new.template,
        origin,
        state,
        max_rounds,
        new.base_commit,
        new.budget_cents,
        new.budget_tokens,
        at,
    )
    .fetch_one(&mut *tx)
    .await;
    let row = match inserted {
        Ok(row) => row,
        Err(error) if foreign_key_violation(&error) => {
            return Err(TeamInsertError::TicketMissing);
        }
        Err(error) => return Err(database(error).into()),
    };
    Ok(row.into_team().map_err(AppError::from)?)
}

/// The team as a write that goes on sees it.
async fn read_team_in(connection: &mut SqliteConnection, id: Uuid) -> Result<TeamRecord, AppError> {
    let row = sqlx::query_as!(
        TeamRow,
        r#"SELECT id AS "id: Uuid", ticket_id AS "ticket_id: Uuid",
                  template_id AS "template_id: Uuid", template, origin, state, round,
                  max_rounds, base_commit, hold_reason, budget_cents, budget_tokens,
                  budget_warned_at, created_at, updated_at, finished_at, version
           FROM teams WHERE id = ?"#,
        id,
    )
    .fetch_one(connection)
    .await
    .map_err(database)?;
    Ok(row.into_team()?)
}

/// Writes the state, branch, tip and attempts of `part` at its version; none when stale.
async fn write_part_in(
    connection: &mut SqliteConnection,
    part: &TeamPartRecord,
) -> Result<Option<TeamPartRecord>, AppError> {
    let team = part.team.as_uuid();
    let round = i64::from(part.round);
    let position = i64::from(part.position);
    let state = part.state.as_str();
    let attempts = i64::from(part.attempts);
    let version = part.version.value();
    let row = sqlx::query_as!(
        PartRow,
        r#"UPDATE team_parts SET state = ?, branch = ?, tip = ?, attempts = ?,
                  version = version + 1
           WHERE team_id = ? AND round = ? AND position = ? AND version = ?
           RETURNING team_id AS "team_id: Uuid", round, position, title, brief, touches,
                     state, branch AS "branch?", tip AS "tip?", attempts, version"#,
        state,
        part.branch,
        part.tip,
        attempts,
        team,
        round,
        position,
        version,
    )
    .fetch_optional(connection)
    .await
    .map_err(database)?;
    Ok(row.map(PartRow::into_part).transpose()?)
}

/// Writes the mutable fields of `team` at its version; a stale or gone team refuses.
async fn write_team_in(
    connection: &mut SqliteConnection,
    team: &TeamRecord,
    at: Timestamp,
) -> Result<(), AppError> {
    let id = team.id.as_uuid();
    let state = team.state.as_str();
    let round = i64::from(team.round);
    let max_rounds = i64::from(team.max_rounds);
    let warned = team.budget_warned_at.map(Timestamp::as_millis);
    let finished = team.finished_at.map(Timestamp::as_millis);
    let at = at.as_millis();
    let version = team.version.value();
    let written = sqlx::query!(
        "UPDATE teams SET state = ?, round = ?, max_rounds = ?, base_commit = ?,
                hold_reason = ?, budget_cents = ?, budget_tokens = ?, budget_warned_at = ?,
                finished_at = ?, updated_at = ?, version = version + 1
         WHERE id = ? AND version = ?",
        state,
        round,
        max_rounds,
        team.base_commit,
        team.hold_reason,
        team.budget_cents,
        team.budget_tokens,
        warned,
        finished,
        at,
        id,
        version,
    )
    .execute(connection)
    .await
    .map_err(database)?;
    if written.rows_affected() == 0 {
        return Err(AppError::version_conflict("team", team.id));
    }
    Ok(())
}

/// A guarded write that matched no row: a stale version, or `None` when the row is gone.
fn missed<T>(
    exists: Result<Option<i64>, sqlx::Error>,
    entity: &str,
    id: impl std::fmt::Display,
) -> Result<Option<T>, AppError> {
    match exists {
        Ok(Some(_)) => Err(AppError::version_conflict(entity, id)),
        Ok(None) => Ok(None),
        Err(error) => Err(database(error)),
    }
}

impl Store {
    /// Inserts the team in its first round, refused while the ticket has another active team.
    pub async fn insert_team(
        &self,
        new: &NewTeam,
    ) -> Result<Recorded<TeamRecord>, TeamInsertError> {
        let mut tx = self.begin().await.map_err(AppError::from)?;
        let team = insert_team_in(&mut tx, new).await?;
        let change = touch(&mut tx, new.ticket.as_uuid(), ChangeOp::Insert, new.at).await?;
        tx.commit().await.map_err(database)?;
        Ok(Recorded {
            value: team,
            change: Some(change),
        })
    }

    pub async fn team(&self, id: Id<Team>) -> Result<Option<TeamRecord>, AppError> {
        let id = id.as_uuid();
        let row = sqlx::query_as!(
            TeamRow,
            r#"SELECT id AS "id: Uuid", ticket_id AS "ticket_id: Uuid",
                      template_id AS "template_id: Uuid", template, origin, state, round,
                      max_rounds, base_commit, hold_reason, budget_cents, budget_tokens,
                      budget_warned_at, created_at, updated_at, finished_at, version
               FROM teams WHERE id = ?"#,
            id,
        )
        .fetch_optional(&self.reader)
        .await
        .map_err(database)?;
        Ok(row.map(TeamRow::into_team).transpose()?)
    }

    /// The newest team of the ticket, over or not.
    pub async fn latest_team(&self, ticket: Id<Ticket>) -> Result<Option<TeamRecord>, AppError> {
        let ticket = ticket.as_uuid();
        let row = sqlx::query_as!(
            TeamRow,
            r#"SELECT id AS "id: Uuid", ticket_id AS "ticket_id: Uuid",
                      template_id AS "template_id: Uuid", template, origin, state, round,
                      max_rounds, base_commit, hold_reason, budget_cents, budget_tokens,
                      budget_warned_at, created_at, updated_at, finished_at, version
               FROM teams WHERE ticket_id = ? ORDER BY created_at DESC, rowid DESC LIMIT 1"#,
            ticket,
        )
        .fetch_optional(&self.reader)
        .await
        .map_err(database)?;
        Ok(row.map(TeamRow::into_team).transpose()?)
    }

    /// What the member runs of the team cost, over all rounds.
    pub async fn team_spend(&self, team: Id<Team>) -> Result<Spend, AppError> {
        let team = team.as_uuid();
        let row = sqlx::query!(
            r#"SELECT total(r.cost_usd) AS "cost_usd!: f64",
                      COALESCE(SUM(ifnull(r.input_tokens, 0) + ifnull(r.output_tokens, 0)
                                   + ifnull(r.cache_write_tokens, 0)), 0) AS "tokens!: i64"
               FROM team_members m JOIN runs r ON r.id = m.run_id
               WHERE m.team_id = ?"#,
            team,
        )
        .fetch_one(&self.reader)
        .await
        .map_err(database)?;
        Ok(Spend {
            cost_usd: row.cost_usd,
            tokens: row.tokens,
        })
    }

    /// The team of the ticket that is not over.
    pub async fn active_team(&self, ticket: Id<Ticket>) -> Result<Option<TeamRecord>, AppError> {
        let ticket = ticket.as_uuid();
        let row = sqlx::query_as!(
            TeamRow,
            r#"SELECT id AS "id: Uuid", ticket_id AS "ticket_id: Uuid",
                      template_id AS "template_id: Uuid", template, origin, state, round,
                      max_rounds, base_commit, hold_reason, budget_cents, budget_tokens,
                      budget_warned_at, created_at, updated_at, finished_at, version
               FROM teams WHERE ticket_id = ? AND state NOT IN ('passed', 'stopped')"#,
            ticket,
        )
        .fetch_optional(&self.reader)
        .await
        .map_err(database)?;
        Ok(row.map(TeamRow::into_team).transpose()?)
    }

    /// Every team that is not over, oldest first.
    pub async fn active_teams(&self) -> Result<Vec<TeamRecord>, AppError> {
        let rows = sqlx::query_as!(
            TeamRow,
            r#"SELECT id AS "id: Uuid", ticket_id AS "ticket_id: Uuid",
                      template_id AS "template_id: Uuid", template, origin, state, round,
                      max_rounds, base_commit, hold_reason, budget_cents, budget_tokens,
                      budget_warned_at, created_at, updated_at, finished_at, version
               FROM teams WHERE state NOT IN ('passed', 'stopped')
               ORDER BY created_at, rowid"#,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        teams_of(rows)
    }

    /// The newest team of each ticket when it passed and the ticket was left in progress.
    pub async fn passed_teams(&self) -> Result<Vec<TeamRecord>, AppError> {
        let rows = sqlx::query_as!(
            TeamRow,
            r#"SELECT x.id AS "id: Uuid", x.ticket_id AS "ticket_id: Uuid",
                      x.template_id AS "template_id: Uuid", x.template, x.origin, x.state,
                      x.round, x.max_rounds, x.base_commit, x.hold_reason, x.budget_cents,
                      x.budget_tokens, x.budget_warned_at, x.created_at, x.updated_at,
                      x.finished_at, x.version
               FROM teams x JOIN tickets t ON t.id = x.ticket_id
               WHERE x.state = 'passed' AND t.status = 'in-progress'
                 AND t.updated_at <= x.finished_at
                 AND x.id = (SELECT y.id FROM teams y WHERE y.ticket_id = x.ticket_id
                             ORDER BY y.created_at DESC, y.id DESC LIMIT 1)
               ORDER BY x.created_at, x.rowid"#,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        teams_of(rows)
    }

    /// The newest team of each ticket when it passed, its ticket is done and no merge is queued.
    pub async fn passed_teams_without_merge(&self) -> Result<Vec<TeamRecord>, AppError> {
        let rows = sqlx::query_as!(
            TeamRow,
            r#"SELECT x.id AS "id: Uuid", x.ticket_id AS "ticket_id: Uuid",
                      x.template_id AS "template_id: Uuid", x.template, x.origin, x.state,
                      x.round, x.max_rounds, x.base_commit, x.hold_reason, x.budget_cents,
                      x.budget_tokens, x.budget_warned_at, x.created_at, x.updated_at,
                      x.finished_at, x.version
               FROM teams x JOIN tickets t ON t.id = x.ticket_id
               WHERE x.state = 'passed' AND t.status = 'done'
                 AND x.id = (SELECT y.id FROM teams y WHERE y.ticket_id = x.ticket_id
                             ORDER BY y.created_at DESC, y.id DESC LIMIT 1)
                 AND EXISTS (SELECT 1 FROM worktree_tickets w WHERE w.ticket_id = t.id)
                 AND NOT EXISTS (
                       SELECT 1 FROM merge_jobs j
                       WHERE (j.since >= x.finished_at
                              OR j.phase IN ('pending', 'waiting', 'conflict_session'))
                         AND j.worktree_id IN (SELECT w.worktree_id FROM worktree_tickets w
                                               WHERE w.ticket_id = t.id))
               ORDER BY x.created_at, x.rowid"#,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        teams_of(rows)
    }

    /// Writes the mutable fields of `team` at its version; stale conflicts, a gone team is `None`.
    pub async fn update_team(
        &self,
        team: &TeamRecord,
        at: Timestamp,
    ) -> Result<Option<Recorded<TeamRecord>>, AppError> {
        let id = team.id.as_uuid();
        let state = team.state.as_str();
        let round = i64::from(team.round);
        let max_rounds = i64::from(team.max_rounds);
        let warned = team.budget_warned_at.map(Timestamp::as_millis);
        let finished = team.finished_at.map(Timestamp::as_millis);
        let at = at.as_millis();
        let version = team.version.value();
        let mut tx = self.begin().await?;
        let row = sqlx::query_as!(
            TeamRow,
            r#"UPDATE teams SET state = ?, round = ?, max_rounds = ?, base_commit = ?,
                      hold_reason = ?, budget_cents = ?, budget_tokens = ?, budget_warned_at = ?,
                      finished_at = ?, updated_at = ?, version = version + 1
               WHERE id = ? AND version = ?
               RETURNING id AS "id: Uuid", ticket_id AS "ticket_id: Uuid",
                         template_id AS "template_id: Uuid", template, origin, state, round,
                         max_rounds, base_commit AS "base_commit?", hold_reason AS "hold_reason?",
                         budget_cents AS "budget_cents?", budget_tokens AS "budget_tokens?",
                         budget_warned_at, created_at, updated_at, finished_at, version"#,
            state,
            round,
            max_rounds,
            team.base_commit,
            team.hold_reason,
            team.budget_cents,
            team.budget_tokens,
            warned,
            finished,
            at,
            id,
            version,
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(database)?;
        let Some(row) = row else {
            let exists = sqlx::query_scalar!("SELECT 1 FROM teams WHERE id = ?", id)
                .fetch_optional(&mut *tx)
                .await;
            return missed(exists, "team", team.id);
        };
        let moment = Timestamp::from_millis(at);
        let change = touch(&mut tx, row.ticket_id, ChangeOp::Update, moment).await?;
        tx.commit().await.map_err(database)?;
        Ok(Some(Recorded {
            value: row.into_team()?,
            change: Some(change),
        }))
    }

    /// Inserts the parts of a round together; an existing part counts as given. Returns new ones.
    pub async fn insert_parts(
        &self,
        parts: &[TeamPartRecord],
        at: Timestamp,
    ) -> Result<Recorded<u32>, AppError> {
        let mut tx = self.begin().await?;
        let mut added = 0_u64;
        let mut teams = Vec::new();
        for part in parts {
            let team = part.team.as_uuid();
            let round = i64::from(part.round);
            let position = i64::from(part.position);
            let touches = serde_json::to_string(&part.touches)
                .map_err(|error| StoreError::Corrupt(error.to_string()))?;
            let state = part.state.as_str();
            let attempts = i64::from(part.attempts);
            let version = part.version.value();
            let written = sqlx::query!(
                "INSERT INTO team_parts (team_id, round, position, title, brief, touches, state,
                                         branch, tip, attempts, version)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT (team_id, round, position) DO NOTHING",
                team,
                round,
                position,
                part.title,
                part.brief,
                touches,
                state,
                part.branch,
                part.tip,
                attempts,
                version,
            )
            .execute(&mut *tx)
            .await
            .map_err(database)?;
            added += written.rows_affected();
            if written.rows_affected() > 0 && !teams.contains(&team) {
                teams.push(team);
            }
        }
        let mut change = None;
        for team in teams {
            change = touch_team(&mut tx, team, at).await?;
        }
        tx.commit().await.map_err(database)?;
        Ok(Recorded {
            value: u32::try_from(added).unwrap_or(u32::MAX),
            change,
        })
    }

    /// Resets the parts, inserts new ones and writes `next` over `team` at the version of `team`.
    pub async fn give_parts(
        &self,
        team: &TeamRecord,
        resets: &[TeamPartRecord],
        parts: &[TeamPartRecord],
        next: &TeamRecord,
        at: Timestamp,
    ) -> Result<Option<Recorded<TeamRecord>>, AppError> {
        let id = team.id.as_uuid();
        let state = next.state.as_str();
        let round = i64::from(next.round);
        let max_rounds = i64::from(next.max_rounds);
        let warned = next.budget_warned_at.map(Timestamp::as_millis);
        let finished = next.finished_at.map(Timestamp::as_millis);
        let moment = at.as_millis();
        let version = team.version.value();
        let mut tx = self.begin().await?;
        let row = sqlx::query_as!(
            TeamRow,
            r#"UPDATE teams SET state = ?, round = ?, max_rounds = ?, base_commit = ?,
                      hold_reason = ?, budget_cents = ?, budget_tokens = ?, budget_warned_at = ?,
                      finished_at = ?, updated_at = ?, version = version + 1
               WHERE id = ? AND version = ?
               RETURNING id AS "id: Uuid", ticket_id AS "ticket_id: Uuid",
                         template_id AS "template_id: Uuid", template, origin, state, round,
                         max_rounds, base_commit AS "base_commit?", hold_reason AS "hold_reason?",
                         budget_cents AS "budget_cents?", budget_tokens AS "budget_tokens?",
                         budget_warned_at, created_at, updated_at, finished_at, version"#,
            state,
            round,
            max_rounds,
            next.base_commit,
            next.hold_reason,
            next.budget_cents,
            next.budget_tokens,
            warned,
            finished,
            moment,
            id,
            version,
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(database)?;
        let Some(row) = row else {
            let exists = sqlx::query_scalar!("SELECT 1 FROM teams WHERE id = ?", id)
                .fetch_optional(&mut *tx)
                .await;
            return missed(exists, "team", team.id);
        };
        if !reset_parts(&mut tx, resets).await? {
            return Ok(None);
        }
        for part in parts {
            let round = i64::from(part.round);
            let position = i64::from(part.position);
            let touches = serde_json::to_string(&part.touches)
                .map_err(|error| StoreError::Corrupt(error.to_string()))?;
            let state = part.state.as_str();
            let attempts = i64::from(part.attempts);
            let version = part.version.value();
            sqlx::query!(
                "INSERT INTO team_parts (team_id, round, position, title, brief, touches, state,
                                         branch, tip, attempts, version)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT (team_id, round, position) DO NOTHING",
                id,
                round,
                position,
                part.title,
                part.brief,
                touches,
                state,
                part.branch,
                part.tip,
                attempts,
                version,
            )
            .execute(&mut *tx)
            .await
            .map_err(database)?;
        }
        let change = touch(&mut tx, row.ticket_id, ChangeOp::Update, at).await?;
        tx.commit().await.map_err(database)?;
        Ok(Some(Recorded {
            value: row.into_team()?,
            change: Some(change),
        }))
    }

    /// The key of a ticket; none when it is gone.
    pub async fn ticket_key(&self, ticket: Id<Ticket>) -> Result<Option<TicketKey>, AppError> {
        let ticket = ticket.as_uuid();
        let row = sqlx::query!(
            r#"SELECT p.key AS "project!: String", t.number AS "number!: i64"
               FROM tickets t JOIN projects p ON p.id = t.project_id WHERE t.id = ?"#,
            ticket,
        )
        .fetch_optional(&self.reader)
        .await
        .map_err(database)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let project = ProjectKey::parse(&row.project).map_err(|_| corrupt("project"))?;
        let number = u32::try_from(row.number).map_err(|_| corrupt("ticket"))?;
        Ok(Some(TicketKey::new(project, number)))
    }

    /// The keys of the tickets whose team is not over.
    pub async fn active_ticket_keys(&self) -> Result<Vec<String>, AppError> {
        let rows = sqlx::query!(
            r#"SELECT p.key AS "project!: String", t.number AS "number!: i64"
               FROM teams x JOIN tickets t ON t.id = x.ticket_id
               JOIN projects p ON p.id = t.project_id
               WHERE x.state NOT IN ('passed', 'stopped')"#,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        rows.into_iter()
            .map(|row| {
                let project = ProjectKey::parse(&row.project).map_err(|_| corrupt("project"))?;
                let number = u32::try_from(row.number).map_err(|_| corrupt("ticket"))?;
                Ok(TicketKey::new(project, number).to_string())
            })
            .collect::<Result<_, StoreError>>()
            .map_err(AppError::from)
    }

    /// The keys of the tickets whose newest team passed.
    pub async fn passed_ticket_keys(&self) -> Result<Vec<String>, AppError> {
        let rows = sqlx::query!(
            r#"SELECT p.key AS "project!: String", t.number AS "number!: i64"
               FROM teams x JOIN tickets t ON t.id = x.ticket_id
               JOIN projects p ON p.id = t.project_id
               WHERE x.state = 'passed'
                 AND x.id = (SELECT y.id FROM teams y WHERE y.ticket_id = x.ticket_id
                             ORDER BY y.created_at DESC, y.id DESC LIMIT 1)"#,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        rows.into_iter()
            .map(|row| {
                let project = ProjectKey::parse(&row.project).map_err(|_| corrupt("project"))?;
                let number = u32::try_from(row.number).map_err(|_| corrupt("ticket"))?;
                Ok(TicketKey::new(project, number).to_string())
            })
            .collect::<Result<_, StoreError>>()
            .map_err(AppError::from)
    }

    /// The parts of a round by position.
    pub async fn parts(&self, team: Id<Team>, round: u32) -> Result<Vec<TeamPartRecord>, AppError> {
        let team = team.as_uuid();
        let round = i64::from(round);
        let rows = sqlx::query_as!(
            PartRow,
            r#"SELECT team_id AS "team_id: Uuid", round, position, title, brief, touches, state,
                      branch, tip, attempts, version
               FROM team_parts WHERE team_id = ? AND round = ? ORDER BY position"#,
            team,
            round,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        parts_of(rows)
    }

    /// Writes the state, branch, tip and attempts of `part` at its version; like `update_team`.
    pub async fn update_part(
        &self,
        part: &TeamPartRecord,
        at: Timestamp,
    ) -> Result<Option<Recorded<TeamPartRecord>>, AppError> {
        let team = part.team.as_uuid();
        let round = i64::from(part.round);
        let position = i64::from(part.position);
        let state = part.state.as_str();
        let attempts = i64::from(part.attempts);
        let version = part.version.value();
        let mut tx = self.begin().await?;
        let row = sqlx::query_as!(
            PartRow,
            r#"UPDATE team_parts SET state = ?, branch = ?, tip = ?, attempts = ?,
                      version = version + 1
               WHERE team_id = ? AND round = ? AND position = ? AND version = ?
               RETURNING team_id AS "team_id: Uuid", round, position, title, brief, touches,
                         state, branch AS "branch?", tip AS "tip?", attempts, version"#,
            state,
            part.branch,
            part.tip,
            attempts,
            team,
            round,
            position,
            version,
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(database)?;
        let Some(row) = row else {
            let exists = sqlx::query_scalar!(
                "SELECT 1 FROM team_parts WHERE team_id = ? AND round = ? AND position = ?",
                team,
                round,
                position,
            )
            .fetch_optional(&mut *tx)
            .await;
            let name = format!("{}/{}/{}", part.team, part.round, part.position);
            return missed(exists, "team part", name);
        };
        let change = touch_team(&mut tx, team, at).await?;
        tx.commit().await.map_err(database)?;
        Ok(Some(Recorded {
            value: row.into_part()?,
            change,
        }))
    }

    /// Writes a merged part with its resolver and message in one write; none when stale.
    pub async fn merge_part(
        &self,
        merged: &MergedPart<'_>,
    ) -> Result<Option<PartMerged>, AppError> {
        let part = merged.part;
        let team = part.team.as_uuid();
        let at = merged.at;
        let mut tx = self.begin().await?;
        if let Some(run) = merged.resolver {
            let run = run.as_uuid();
            let settled = at.as_millis();
            sqlx::query!(
                "UPDATE team_members SET settled_at = ? WHERE run_id = ? AND settled_at IS NULL",
                settled,
                run,
            )
            .execute(&mut *tx)
            .await
            .map_err(database)?;
        }
        let Some(written) = write_part_in(&mut tx, part).await? else {
            return Ok(None);
        };
        let change = touch_team(&mut tx, team, at).await?;
        let message = match merged.message {
            Some(message) => crate::team_messages::append_status_in(&mut tx, message).await?,
            None => None,
        };
        tx.commit().await.map_err(database)?;
        Ok(Some(PartMerged {
            part: written,
            team: change,
            message,
        }))
    }

    /// Inserts the run and its member row together; neither stays when one fails.
    pub async fn insert_member_run(
        &self,
        run: &Run,
        member: &NewMember,
    ) -> Result<MemberStarted, AppError> {
        self.insert_member_run_at(run, member, None, None)
            .await
            .map_err(AppError::from)
    }

    /// Seats a member at a team version, and inserts a new team in the same write.
    pub async fn insert_member_run_at(
        &self,
        run: &Run,
        member: &NewMember,
        expected: Option<Version>,
        new_team: Option<&NewTeam>,
    ) -> Result<MemberStarted, TeamInsertError> {
        self.insert_member_run_with(run, member, expected, new_team, None)
            .await
    }

    /// Like `insert_member_run_at`, with the state of the part the run builds in the same write.
    pub async fn insert_member_run_with(
        &self,
        run: &Run,
        member: &NewMember,
        expected: Option<Version>,
        new_team: Option<&NewTeam>,
        part_state: Option<&TeamPartRecord>,
    ) -> Result<MemberStarted, TeamInsertError> {
        let id = run.id().as_uuid();
        let team = member.team.as_uuid();
        let role = member.role.as_str();
        let slot = i64::from(member.slot);
        let part = member.part.map(i64::from);
        let round = i64::from(member.round);
        let step = member.step.as_str();
        let mut tx = self.begin().await.map_err(AppError::from)?;
        let mut inserted = None;
        if let Some(new) = new_team {
            insert_team_in(&mut tx, new).await?;
            inserted = Some(touch(&mut tx, new.ticket.as_uuid(), ChangeOp::Insert, new.at).await?);
        }
        if let Some(version) = expected {
            let version = version.value();
            let at = run.created_at().as_millis();
            let moved = sqlx::query!(
                "UPDATE teams SET version = version + 1, updated_at = ?
                 WHERE id = ? AND version = ?",
                at,
                team,
                version,
            )
            .execute(&mut *tx)
            .await
            .map_err(database)?;
            if moved.rows_affected() == 0 {
                return Err(TeamInsertError::Stale(member.team));
            }
        }
        if let Some(part) = part_state
            && write_part_in(&mut tx, part).await?.is_none()
        {
            return Err(TeamInsertError::Stale(member.team));
        }
        let started = runs::insert_run(&mut tx, run).await?;
        sqlx::query!(
            "INSERT INTO team_members (run_id, team_id, role, slot, part, round, step)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
            id,
            team,
            role,
            slot,
            part,
            round,
            step,
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        let change = match inserted {
            Some(change) => Some(change),
            None => touch_team(&mut tx, team, started.at).await?,
        };
        let seated = read_team_in(&mut tx, team).await?;
        tx.commit().await.map_err(database)?;
        Ok(MemberStarted {
            run: started,
            team: change,
            team_record: Some(seated),
        })
    }

    /// The member runs of a team in the order they started.
    pub async fn members(&self, team: Id<Team>) -> Result<Vec<TeamMemberRecord>, AppError> {
        let team = team.as_uuid();
        let rows = sqlx::query_as!(
            MemberRow,
            r#"SELECT run_id AS "run_id: Uuid", team_id AS "team_id: Uuid", role, slot, part,
                      round, step, report, reported_at, settled_at
               FROM team_members WHERE team_id = ? ORDER BY rowid"#,
            team,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        Ok(rows
            .into_iter()
            .map(MemberRow::into_member)
            .collect::<Result<_, _>>()?)
    }

    /// The conflict resolvers of stopped teams that are not settled yet.
    pub async fn open_mergers(&self) -> Result<Vec<TeamMemberRecord>, AppError> {
        let rows = sqlx::query_as!(
            MemberRow,
            r#"SELECT m.run_id AS "run_id: Uuid", m.team_id AS "team_id: Uuid", m.role, m.slot,
                      m.part, m.round, m.step, m.report, m.reported_at, m.settled_at
               FROM team_members m JOIN teams t ON t.id = m.team_id
               WHERE m.step = 'merge' AND m.settled_at IS NULL AND t.state = 'stopped'
               ORDER BY m.rowid"#,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        Ok(rows
            .into_iter()
            .map(MemberRow::into_member)
            .collect::<Result<_, _>>()?)
    }

    /// The member row of a run, if it belongs to a team.
    pub async fn member(&self, run: Id<Run>) -> Result<Option<TeamMemberRecord>, AppError> {
        let run = run.as_uuid();
        let row = sqlx::query_as!(
            MemberRow,
            r#"SELECT run_id AS "run_id: Uuid", team_id AS "team_id: Uuid", role, slot, part,
                      round, step, report, reported_at, settled_at
               FROM team_members WHERE run_id = ?"#,
            run,
        )
        .fetch_optional(&self.reader)
        .await
        .map_err(database)?;
        Ok(row.map(MemberRow::into_member).transpose()?)
    }

    /// The member rows of the runs that belong to a team, each with its team's template.
    pub async fn seats(
        &self,
        runs: &[Id<Run>],
    ) -> Result<Vec<(TeamMemberRecord, String)>, AppError> {
        if runs.is_empty() {
            return Ok(Vec::new());
        }
        let mut builder = QueryBuilder::<Sqlite>::new(
            "SELECT m.run_id, m.team_id, m.role, m.slot, m.part, m.round, m.step, m.report,
                    m.reported_at, m.settled_at, t.template
             FROM team_members m JOIN teams t ON t.id = m.team_id
             WHERE m.run_id IN (",
        );
        let mut ids = builder.separated(", ");
        for run in runs {
            ids.push_bind(run.as_uuid());
        }
        builder.push(") ORDER BY m.rowid");
        let rows = builder
            .build()
            .fetch_all(&self.reader)
            .await
            .map_err(database)?;
        let mut seats = Vec::with_capacity(rows.len());
        for row in &rows {
            let member = MemberRow {
                run_id: row.try_get(0).map_err(database)?,
                team_id: row.try_get(1).map_err(database)?,
                role: row.try_get(2).map_err(database)?,
                slot: row.try_get(3).map_err(database)?,
                part: row.try_get(4).map_err(database)?,
                round: row.try_get(5).map_err(database)?,
                step: row.try_get(6).map_err(database)?,
                report: row.try_get(7).map_err(database)?,
                reported_at: row.try_get(8).map_err(database)?,
                settled_at: row.try_get(9).map_err(database)?,
            };
            let template: String = row.try_get(10).map_err(database)?;
            seats.push((member.into_member()?, template));
        }
        Ok(seats)
    }

    /// The newest team of each ticket of the board, over or not, by ticket number.
    pub async fn board_teams(&self, board: Id<Board>) -> Result<Vec<TeamCardRecord>, AppError> {
        let board = board.as_uuid();
        let rows = sqlx::query!(
            r#"SELECT p.key AS "project!: String", t.number AS "number!: i64",
                      x.state AS "state!: String", x.round AS "round!: i64",
                      x.max_rounds AS "max_rounds!: i64", x.hold_reason,
                      (SELECT COUNT(*) FROM team_parts q
                        WHERE q.team_id = x.id AND q.round = x.round) AS "total!: i64",
                      (SELECT COUNT(*) FROM team_parts q
                        WHERE q.team_id = x.id AND q.round = x.round
                          AND q.state IN ('built', 'merged')) AS "built!: i64"
               FROM teams x JOIN tickets t ON t.id = x.ticket_id
               JOIN projects p ON p.id = t.project_id
               WHERE t.board_id = ?
                 AND x.id = (SELECT y.id FROM teams y WHERE y.ticket_id = x.ticket_id
                             ORDER BY y.created_at DESC, y.rowid DESC LIMIT 1)
               ORDER BY t.number"#,
            board,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        rows.into_iter()
            .map(|row| {
                let project = ProjectKey::parse(&row.project).map_err(|_| corrupt("project"))?;
                let number = small(row.number, "ticket")?;
                Ok(TeamCardRecord {
                    key: TicketKey::new(project, number),
                    state: parsed(&row.state, "state")?,
                    round: small(row.round, "round")?,
                    max_rounds: small(row.max_rounds, "round limit")?,
                    parts_total: small(row.total, "parts")?,
                    parts_built: small(row.built, "parts")?,
                    hold_reason: row.hold_reason,
                })
            })
            .collect::<Result<_, StoreError>>()
            .map_err(AppError::from)
    }

    /// The members of a team and round with `role` whose run is still starting or running.
    pub async fn running_members(
        &self,
        team: Id<Team>,
        round: u32,
        role: TeamRole,
    ) -> Result<Vec<TeamMemberRecord>, AppError> {
        let team = team.as_uuid();
        let round = i64::from(round);
        let role = role.as_str();
        let rows = sqlx::query_as!(
            MemberRow,
            r#"SELECT m.run_id AS "run_id: Uuid", m.team_id AS "team_id: Uuid", m.role, m.slot,
                      m.part, m.round, m.step, m.report, m.reported_at, m.settled_at
               FROM team_members m JOIN runs r ON r.id = m.run_id
               WHERE m.team_id = ? AND m.round = ? AND m.role = ?
                 AND r.status IN ('starting', 'running')
               ORDER BY m.rowid"#,
            team,
            round,
            role,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        Ok(rows
            .into_iter()
            .map(MemberRow::into_member)
            .collect::<Result<_, _>>()?)
    }

    /// Stores the report of a member that is not settled; says why nothing was stored.
    pub async fn report_member(
        &self,
        run: Id<Run>,
        report: &str,
        at: Timestamp,
    ) -> Result<Recorded<MemberReport>, AppError> {
        let run = run.as_uuid();
        let moment = at;
        let at = at.as_millis();
        let mut tx = self.begin().await?;
        let written = sqlx::query!(
            "UPDATE team_members SET report = ?, reported_at = ?
             WHERE run_id = ? AND settled_at IS NULL",
            report,
            at,
            run,
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        let mut change = None;
        let result = if written.rows_affected() > 0 {
            change = touch_member(&mut tx, run, moment).await?;
            MemberReport::Recorded
        } else {
            let exists = sqlx::query_scalar!("SELECT 1 FROM team_members WHERE run_id = ?", run)
                .fetch_optional(&mut *tx)
                .await
                .map_err(database)?;
            if exists.is_some() {
                MemberReport::Settled
            } else {
                MemberReport::NotMember
            }
        };
        tx.commit().await.map_err(database)?;
        Ok(Recorded {
            value: result,
            change,
        })
    }

    /// Settles a member run; whether it was not settled before.
    pub async fn settle_member(
        &self,
        run: Id<Run>,
        at: Timestamp,
    ) -> Result<Recorded<bool>, AppError> {
        let run = run.as_uuid();
        let moment = at;
        let at = at.as_millis();
        let mut tx = self.begin().await?;
        let written = sqlx::query!(
            "UPDATE team_members SET settled_at = ? WHERE run_id = ? AND settled_at IS NULL",
            at,
            run,
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        let mut change = None;
        if written.rows_affected() > 0 {
            change = touch_member(&mut tx, run, moment).await?;
        }
        tx.commit().await.map_err(database)?;
        Ok(Recorded {
            value: written.rows_affected() > 0,
            change,
        })
    }

    /// Settles a member run and writes its part and team, all or nothing; false when settled.
    pub async fn settle_member_with(
        &self,
        run: Id<Run>,
        at: Timestamp,
        part: Option<&TeamPartRecord>,
        team: Option<&TeamRecord>,
    ) -> Result<Recorded<bool>, AppError> {
        let id = run.as_uuid();
        let moment = at;
        let at = at.as_millis();
        let mut tx = self.begin().await?;
        let written = sqlx::query!(
            "UPDATE team_members SET settled_at = ? WHERE run_id = ? AND settled_at IS NULL",
            at,
            id,
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        if written.rows_affected() == 0 {
            tx.commit().await.map_err(database)?;
            return Ok(Recorded {
                value: false,
                change: None,
            });
        }
        if let Some(part) = part
            && write_part_in(&mut tx, part).await?.is_none()
        {
            let name = format!("{}/{}/{}", part.team, part.round, part.position);
            return Err(AppError::version_conflict("team part", name));
        }
        if let Some(next) = team {
            write_team_in(&mut tx, next, moment).await?;
        }
        let change = touch_member(&mut tx, id, moment).await?;
        tx.commit().await.map_err(database)?;
        Ok(Recorded {
            value: true,
            change,
        })
    }

    /// Opens a round; whether it was new, so a repeated step changes nothing.
    pub async fn insert_round(
        &self,
        round: &TeamRoundRecord,
        at: Timestamp,
    ) -> Result<Recorded<bool>, AppError> {
        let team = round.team.as_uuid();
        let number = i64::from(round.round);
        let anchor = round.anchor_run.map(|run| run.as_uuid());
        let verdict = round.verdict.map(RoundVerdict::as_str);
        let mut tx = self.begin().await?;
        let written = sqlx::query!(
            "INSERT INTO team_rounds (team_id, round, tip, anchor_run_id, verdict)
             VALUES (?, ?, ?, ?, ?) ON CONFLICT DO NOTHING",
            team,
            number,
            round.tip,
            anchor,
            verdict,
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        let mut change = None;
        if written.rows_affected() > 0 {
            change = touch_team(&mut tx, team, at).await?;
        }
        tx.commit().await.map_err(database)?;
        Ok(Recorded {
            value: written.rows_affected() > 0,
            change,
        })
    }

    /// Writes the tip, anchor run and verdict of a round; whether the round exists.
    pub async fn update_round(
        &self,
        round: &TeamRoundRecord,
        at: Timestamp,
    ) -> Result<Recorded<bool>, AppError> {
        let team = round.team.as_uuid();
        let number = i64::from(round.round);
        let anchor = round.anchor_run.map(|run| run.as_uuid());
        let verdict = round.verdict.map(RoundVerdict::as_str);
        let mut tx = self.begin().await?;
        let written = sqlx::query!(
            "UPDATE team_rounds SET tip = ?, anchor_run_id = ?, verdict = ?
             WHERE team_id = ? AND round = ?",
            round.tip,
            anchor,
            verdict,
            team,
            number,
        )
        .execute(&mut *tx)
        .await
        .map_err(database)?;
        let mut change = None;
        if written.rows_affected() > 0 {
            change = touch_team(&mut tx, team, at).await?;
        }
        tx.commit().await.map_err(database)?;
        Ok(Recorded {
            value: written.rows_affected() > 0,
            change,
        })
    }

    /// The rounds of a team in order.
    pub async fn rounds(&self, team: Id<Team>) -> Result<Vec<TeamRoundRecord>, AppError> {
        let team = team.as_uuid();
        let rows = sqlx::query_as!(
            RoundRow,
            r#"SELECT team_id AS "team_id: Uuid", round, tip,
                      anchor_run_id AS "anchor_run_id: Uuid", verdict
               FROM team_rounds WHERE team_id = ? ORDER BY round"#,
            team,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        Ok(rows
            .into_iter()
            .map(RoundRow::into_round)
            .collect::<Result<_, _>>()?)
    }
}

#[async_trait::async_trait]
impl nullradix_app::teams::TeamRepository for Store {
    async fn insert_team(&self, new: &NewTeam) -> Result<Recorded<TeamRecord>, TeamInsertError> {
        Store::insert_team(self, new).await
    }

    async fn update_team(
        &self,
        team: &TeamRecord,
        at: Timestamp,
    ) -> Result<Option<Recorded<TeamRecord>>, AppError> {
        Store::update_team(self, team, at).await
    }

    async fn team(&self, id: Id<Team>) -> Result<Option<TeamRecord>, AppError> {
        Store::team(self, id).await
    }

    async fn active_team(&self, ticket: Id<Ticket>) -> Result<Option<TeamRecord>, AppError> {
        Store::active_team(self, ticket).await
    }

    async fn latest_team(&self, ticket: Id<Ticket>) -> Result<Option<TeamRecord>, AppError> {
        Store::latest_team(self, ticket).await
    }

    async fn spend(&self, team: Id<Team>) -> Result<Spend, AppError> {
        Store::team_spend(self, team).await
    }

    async fn active_teams(&self) -> Result<Vec<TeamRecord>, AppError> {
        Store::active_teams(self).await
    }

    async fn passed_teams(&self) -> Result<Vec<TeamRecord>, AppError> {
        Store::passed_teams(self).await
    }

    async fn passed_teams_without_merge(&self) -> Result<Vec<TeamRecord>, AppError> {
        Store::passed_teams_without_merge(self).await
    }

    async fn ticket_key(&self, ticket: Id<Ticket>) -> Result<Option<TicketKey>, AppError> {
        Store::ticket_key(self, ticket).await
    }

    async fn active_ticket_keys(&self) -> Result<std::collections::HashSet<String>, AppError> {
        Ok(Store::active_ticket_keys(self).await?.into_iter().collect())
    }

    async fn passed_ticket_keys(&self) -> Result<std::collections::HashSet<String>, AppError> {
        Ok(Store::passed_ticket_keys(self).await?.into_iter().collect())
    }

    async fn parts(&self, team: Id<Team>, round: u32) -> Result<Vec<TeamPartRecord>, AppError> {
        Store::parts(self, team, round).await
    }

    async fn members(&self, team: Id<Team>) -> Result<Vec<TeamMemberRecord>, AppError> {
        Store::members(self, team).await
    }

    async fn open_mergers(&self) -> Result<Vec<TeamMemberRecord>, AppError> {
        Store::open_mergers(self).await
    }

    async fn member(&self, run: Id<Run>) -> Result<Option<TeamMemberRecord>, AppError> {
        Store::member(self, run).await
    }

    async fn settle_member(&self, run: Id<Run>, at: Timestamp) -> Result<Recorded<bool>, AppError> {
        Store::settle_member(self, run, at).await
    }

    async fn settle_member_with(
        &self,
        run: Id<Run>,
        at: Timestamp,
        part: Option<&TeamPartRecord>,
        team: Option<&TeamRecord>,
    ) -> Result<Recorded<bool>, AppError> {
        Store::settle_member_with(self, run, at, part, team).await
    }

    async fn update_part(
        &self,
        part: &TeamPartRecord,
        at: Timestamp,
    ) -> Result<Option<Recorded<TeamPartRecord>>, AppError> {
        Store::update_part(self, part, at).await
    }

    async fn give_parts(
        &self,
        team: &TeamRecord,
        resets: &[TeamPartRecord],
        parts: &[TeamPartRecord],
        next: &TeamRecord,
        at: Timestamp,
    ) -> Result<Option<Recorded<TeamRecord>>, AppError> {
        Store::give_parts(self, team, resets, parts, next, at).await
    }

    async fn merge_part(&self, merged: &MergedPart<'_>) -> Result<Option<PartMerged>, AppError> {
        Store::merge_part(self, merged).await
    }

    async fn insert_round(
        &self,
        round: &TeamRoundRecord,
        at: Timestamp,
    ) -> Result<Recorded<bool>, AppError> {
        Store::insert_round(self, round, at).await
    }

    async fn update_round(
        &self,
        round: &TeamRoundRecord,
        at: Timestamp,
    ) -> Result<Recorded<bool>, AppError> {
        Store::update_round(self, round, at).await
    }

    async fn rounds(&self, team: Id<Team>) -> Result<Vec<TeamRoundRecord>, AppError> {
        Store::rounds(self, team).await
    }
}
