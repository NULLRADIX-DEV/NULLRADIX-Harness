//! Teams of one ticket with their parts, member runs and rounds.

use std::str::FromStr;

pub use nullradix_app::teams::{TeamMemberRecord, TeamPartRecord, TeamRecord, TeamRoundRecord};
use nullradix_app::{AppError, Change, ChangeOp, Entity};
use nullradix_domain::{
    Id, MemberStep, RoundVerdict, Run, Team, TeamOrigin, TeamRole, TeamState, Ticket, Timestamp,
    Version,
};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::error::{database, foreign_key_violation};
use crate::{Store, StoreError, change_feed, runs};

/// A team that starts in round 1 with its split.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTeam {
    pub id: Id<Team>,
    pub ticket: Id<Ticket>,
    pub template_id: Option<Uuid>,
    pub template: String,
    pub origin: TeamOrigin,
    pub max_rounds: u32,
    pub base_commit: Option<String>,
    pub budget_cents: Option<i64>,
    pub budget_tokens: Option<i64>,
    pub at: Timestamp,
}

/// Why a team was not inserted.
#[derive(Debug, thiserror::Error)]
pub enum TeamInsertError {
    /// The ticket has a team that is not over; at most one runs at a time.
    #[error("the ticket has an active team")]
    ActiveTeam(Id<Team>),
    #[error("the ticket does not exist")]
    TicketMissing,
    #[error(transparent)]
    Store(#[from] AppError),
}

/// A member run to record with its run row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewMember {
    pub team: Id<Team>,
    pub role: TeamRole,
    pub slot: u32,
    pub part: Option<u32>,
    pub round: u32,
    pub step: MemberStep,
}

/// What became of a report to a member row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberReport {
    Recorded,
    /// The member is settled, so its report stays as it was.
    Settled,
    /// The run belongs to no team.
    NotMember,
}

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

/// A written value with the team change the write recorded; none when it changed nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recorded<T> {
    pub value: T,
    pub change: Option<Change>,
}

/// The two changes of a started member: its run and its team.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberStarted {
    pub run: Change,
    pub team: Option<Change>,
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
        let id = new.id.as_uuid();
        let ticket = new.ticket.as_uuid();
        let template_id = new.template_id;
        let origin = new.origin.as_str();
        let state = TeamState::Splitting.as_str();
        let max_rounds = i64::from(new.max_rounds);
        let at = new.at.as_millis();
        let mut tx = self.begin().await.map_err(AppError::from)?;
        if let Some(existing) = active_id(&mut tx, ticket).await.map_err(database)? {
            return Err(TeamInsertError::ActiveTeam(Id::from_uuid(existing)));
        }
        let inserted = sqlx::query_as!(
            TeamRow,
            r#"INSERT INTO teams (id, ticket_id, template_id, template, origin, state, max_rounds,
                                  base_commit, budget_cents, budget_tokens, created_at, updated_at)
               VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)
               RETURNING id AS "id: Uuid", ticket_id AS "ticket_id: Uuid",
                         template_id AS "template_id: Uuid", template, origin, state, round,
                         max_rounds, base_commit, hold_reason, budget_cents, budget_tokens,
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
        let change = touch(&mut tx, ticket, ChangeOp::Insert, new.at).await?;
        tx.commit().await.map_err(database)?;
        Ok(Recorded {
            value: row.into_team().map_err(AppError::from)?,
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
                         max_rounds, base_commit, hold_reason, budget_cents, budget_tokens,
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
                         state, branch, tip, attempts, version"#,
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

    /// Inserts the run and its member row together; neither stays when one fails.
    pub async fn insert_member_run(
        &self,
        run: &Run,
        member: &NewMember,
    ) -> Result<MemberStarted, AppError> {
        let id = run.id().as_uuid();
        let team = member.team.as_uuid();
        let role = member.role.as_str();
        let slot = i64::from(member.slot);
        let part = member.part.map(i64::from);
        let round = i64::from(member.round);
        let step = member.step.as_str();
        let mut tx = self.begin().await?;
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
        let change = touch_team(&mut tx, team, started.at).await?;
        tx.commit().await.map_err(database)?;
        Ok(MemberStarted {
            run: started,
            team: change,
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
