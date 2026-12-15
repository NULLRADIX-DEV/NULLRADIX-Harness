use std::collections::HashMap;
use std::sync::LazyLock;

use async_trait::async_trait;
use nullradix_app::questions::OpenQuestion;
use nullradix_app::tickets::{
    CardRow, CardSnapshot, CardTexts, HistoryLine, Reach, StepProgress, TicketRead,
    TicketRepository, TicketRow, TicketScope, TicketSnapshot, TicketWrite,
};
use nullradix_app::{AppError, Change, ChangeOp, Entity, boards, projects, tickets};
use nullradix_domain::{
    Board, BoardName, BoardRecord, CardEstimate, DependencyIndex, HistoryEntry, Id, Priority,
    Project, ProjectKey, Step, TargetBranch, Ticket, TicketKey, TicketRecord, TicketStatus,
    TicketTitle, Timestamp, Tombstone, Version,
};
use sqlx::{Sqlite, SqliteConnection, SqlitePool, Transaction};
use uuid::Uuid;

use crate::boards::missed;
use crate::dependency_graph;
use crate::error::{database, missed_guard};
use crate::{Store, StoreError, change_feed, comments, id_list, questions};

pub(crate) fn corrupt(what: &str) -> StoreError {
    StoreError::Corrupt(format!("invalid {what}"))
}

pub(crate) fn ticket_key(project: &str, number: i64) -> Result<TicketKey, StoreError> {
    let project = ProjectKey::parse(project).map_err(|_| corrupt("project key"))?;
    let number = u32::try_from(number).map_err(|_| corrupt("ticket number"))?;
    Ok(TicketKey::new(project, number))
}

fn area_list(json: &str, what: &str) -> Result<Vec<String>, StoreError> {
    serde_json::from_str(json).map_err(|_| corrupt(what))
}

fn area_json(items: &[String]) -> Result<String, StoreError> {
    serde_json::to_string(items).map_err(|_| corrupt("area list"))
}

pub(crate) fn status(text: &str) -> Result<TicketStatus, StoreError> {
    text.parse().map_err(|_| corrupt("ticket status"))
}

struct Row {
    id: Uuid,
    project_key: String,
    project_id: Uuid,
    board_id: Uuid,
    number: i64,
    title: String,
    description: String,
    acceptance: String,
    plan: String,
    handbook: String,
    diagram: String,
    status: String,
    priority: String,
    assignee: Option<String>,
    needs_planning: i64,
    blocked_reason: Option<String>,
    target_branch: Option<String>,
    spec: Option<String>,
    spec_task: Option<String>,
    touches: String,
    consumes: String,
    produces: String,
    branch: Option<String>,
    worktree: Option<String>,
    planned_by: Option<String>,
    planned_at: Option<i64>,
    planning_claim_by: Option<String>,
    planning_claim_at: Option<i64>,
    created_by: Uuid,
    created_by_name: String,
    created_at: i64,
    updated_at: i64,
    version: i64,
}

/// Labels and dependency keys of the read tickets, by ticket id.
#[derive(Default)]
struct Lists {
    labels: HashMap<Uuid, Vec<String>>,
    depends_on: HashMap<Uuid, Vec<TicketKey>>,
    progress: HashMap<Uuid, StepProgress>,
    open_questions: HashMap<Uuid, Vec<OpenQuestion>>,
}

impl Row {
    fn into_ticket_row(self, lists: &mut Lists) -> Result<TicketRow, StoreError> {
        let target_branch = match self.target_branch.as_deref() {
            Some(name) => TargetBranch::parse(name).map_err(|_| corrupt("target branch"))?,
            None => None,
        };
        let record = TicketRecord {
            id: Id::from_uuid(self.id),
            key: ticket_key(&self.project_key, self.number)?,
            project: Id::from_uuid(self.project_id),
            board: Id::from_uuid(self.board_id),
            title: TicketTitle::parse(&self.title).map_err(|_| corrupt("ticket title"))?,
            description: self.description,
            acceptance: self.acceptance,
            plan: self.plan,
            handbook: self.handbook,
            diagram: self.diagram,
            status: status(&self.status)?,
            priority: Priority::parse(&self.priority).map_err(|_| corrupt("priority"))?,
            labels: lists.labels.remove(&self.id).unwrap_or_default(),
            depends_on: lists.depends_on.remove(&self.id).unwrap_or_default(),
            assignee: self.assignee,
            needs_planning: self.needs_planning != 0,
            blocked_reason: self.blocked_reason,
            target_branch,
            spec: self.spec,
            spec_task: self.spec_task,
            touches: area_list(&self.touches, "touches")?,
            consumes: area_list(&self.consumes, "consumes")?,
            produces: area_list(&self.produces, "produces")?,
            branch: self.branch,
            worktree: self.worktree,
            planned: stamp(self.planned_by, self.planned_at, "plan")?,
            planning_claim: stamp(
                self.planning_claim_by,
                self.planning_claim_at,
                "planning claim",
            )?,
            created_by: Id::from_uuid(self.created_by),
            created_at: Timestamp::from_millis(self.created_at),
            updated_at: Timestamp::from_millis(self.updated_at),
            version: Version::from_stored(self.version),
        };
        Ok(TicketRow {
            steps: lists.progress.remove(&self.id).unwrap_or_default(),
            open_questions: lists.open_questions.remove(&self.id).unwrap_or_default(),
            ticket: Ticket::restore(record),
            created_by_name: self.created_by_name,
        })
    }
}

/// A name with its time, stored in two columns set or empty together.
fn stamp(
    name: Option<String>,
    at: Option<i64>,
    what: &str,
) -> Result<Option<(String, Timestamp)>, StoreError> {
    match (name, at) {
        (Some(name), Some(at)) => Ok(Some((name, Timestamp::from_millis(at)))),
        (None, None) => Ok(None),
        _ => Err(corrupt(what)),
    }
}

fn split(stamp: Option<&(String, Timestamp)>) -> (Option<&str>, Option<i64>) {
    stamp.map_or((None, None), |(name, at)| {
        (Some(name.as_str()), Some(at.as_millis()))
    })
}

/// Which tickets a read covers.
#[derive(Clone, Copy)]
pub(crate) enum Selection {
    All,
    Project(Uuid),
    Board(Uuid),
    ProjectBoard { project: Uuid, board: Uuid },
    Ticket(Uuid),
}

impl From<TicketScope> for Selection {
    fn from(scope: TicketScope) -> Self {
        match (scope.project, scope.board) {
            (None, None) => Self::All,
            (Some(project), None) => Self::Project(project.as_uuid()),
            (None, Some(board)) => Self::Board(board.as_uuid()),
            (Some(project), Some(board)) => Self::ProjectBoard {
                project: project.as_uuid(),
                board: board.as_uuid(),
            },
        }
    }
}

/// Row ids of the selected tickets as a JSON list, so the reads below go by primary key.
pub(crate) async fn selected(
    connection: &mut SqliteConnection,
    at: Selection,
) -> Result<String, StoreError> {
    let rids = match at {
        Selection::All => {
            sqlx::query_scalar!(r#"SELECT rid AS "rid!" FROM tickets"#)
                .fetch_all(connection)
                .await?
        }
        Selection::Project(project) => {
            sqlx::query_scalar!(
                r#"SELECT rid AS "rid!" FROM tickets WHERE project_id = ?"#,
                project,
            )
            .fetch_all(connection)
            .await?
        }
        Selection::Board(board) => {
            sqlx::query_scalar!(
                r#"SELECT rid AS "rid!" FROM tickets WHERE board_id = ?"#,
                board,
            )
            .fetch_all(connection)
            .await?
        }
        Selection::ProjectBoard { project, board } => {
            sqlx::query_scalar!(
                r#"SELECT rid AS "rid!" FROM tickets WHERE board_id = ? AND project_id = ?"#,
                board,
                project,
            )
            .fetch_all(connection)
            .await?
        }
        Selection::Ticket(ticket) => {
            sqlx::query_scalar!(r#"SELECT rid AS "rid!" FROM tickets WHERE id = ?"#, ticket)
                .fetch_all(connection)
                .await?
        }
    };
    Ok(id_list(&rids))
}

async fn rows(connection: &mut SqliteConnection, rids: &str) -> Result<Vec<Row>, StoreError> {
    Ok(sqlx::query_as!(
        Row,
        r#"SELECT t.id AS "id: Uuid", p.key AS project_key, t.project_id AS "project_id: Uuid",
                  t.board_id AS "board_id: Uuid", t.number, t.title, t.description, t.acceptance,
                  t.plan, t.handbook, t.diagram, t.status, t.priority, t.assignee,
                  t.needs_planning, t.blocked_reason, t.target_branch, t.spec, t.spec_task,
                  t.touches, t.consumes, t.produces,
                  w.branch AS "branch?", w.path AS "worktree?", t.planned_by,
                  t.planned_at, t.planning_claim_by, t.planning_claim_at,
                  t.created_by AS "created_by: Uuid", a.name AS created_by_name, t.created_at,
                  t.updated_at, t.version
           FROM tickets t
           JOIN projects p ON p.id = t.project_id
           JOIN actors a ON a.id = t.created_by
           LEFT JOIN worktree_tickets l ON l.ticket_id = t.id AND l.released_at IS NULL
           LEFT JOIN worktrees w ON w.id = l.worktree_id
           WHERE t.rid IN (SELECT value FROM json_each(?1))"#,
        rids,
    )
    .fetch_all(connection)
    .await?)
}

async fn labels(
    connection: &mut SqliteConnection,
    rids: &str,
) -> Result<HashMap<Uuid, Vec<String>>, StoreError> {
    let rows = sqlx::query!(
        r#"SELECT l.ticket_id AS "ticket_id: Uuid", l.label
           FROM tickets t
           JOIN ticket_labels l ON l.ticket_id = t.id
           WHERE t.rid IN (SELECT value FROM json_each(?1))
           ORDER BY l.ticket_id, l.position"#,
        rids,
    )
    .fetch_all(connection)
    .await?;
    let mut labels: HashMap<Uuid, Vec<String>> = HashMap::new();
    for row in rows {
        labels.entry(row.ticket_id).or_default().push(row.label);
    }
    Ok(labels)
}

async fn dependencies(
    connection: &mut SqliteConnection,
    rids: &str,
) -> Result<HashMap<Uuid, Vec<TicketKey>>, StoreError> {
    let rows = sqlx::query!(
        r#"SELECT e.ticket_id AS "ticket_id: Uuid", dp.key AS project_key, d.number
           FROM tickets t
           JOIN ticket_dependencies e ON e.ticket_id = t.id
           JOIN tickets d ON d.id = e.depends_on_id
           JOIN projects dp ON dp.id = d.project_id
           WHERE t.rid IN (SELECT value FROM json_each(?1))
           ORDER BY e.ticket_id, e.position"#,
        rids,
    )
    .fetch_all(connection)
    .await?;
    let mut dependencies: HashMap<Uuid, Vec<TicketKey>> = HashMap::new();
    for row in rows {
        dependencies
            .entry(row.ticket_id)
            .or_default()
            .push(ticket_key(&row.project_key, row.number)?);
    }
    Ok(dependencies)
}

/// The dependency keys of the read tickets and the status of each dependency.
pub(crate) async fn card_dependencies(
    connection: &mut SqliteConnection,
    rids: &str,
) -> Result<(HashMap<Uuid, Vec<TicketKey>>, DependencyIndex), StoreError> {
    let found = dependency_graph::dependencies(connection, rids).await?;
    let mut dependencies: HashMap<Uuid, Vec<TicketKey>> = HashMap::with_capacity(found.len());
    let mut statuses: HashMap<TicketKey, TicketStatus> = HashMap::new();
    for (ticket, depends_on) in found {
        let keys = depends_on
            .into_iter()
            .map(|(key, status)| {
                statuses.insert(key.clone(), status);
                key
            })
            .collect();
        dependencies.insert(ticket, keys);
    }
    let index = DependencyIndex::new(
        statuses
            .into_iter()
            .map(|(key, status)| (key, status, Vec::new())),
    );
    Ok((dependencies, index))
}

async fn progress(
    connection: &mut SqliteConnection,
    rids: &str,
) -> Result<HashMap<Uuid, StepProgress>, StoreError> {
    let rows = sqlx::query!(
        r#"SELECT s.ticket_id AS "ticket_id: Uuid", count(*) AS "total!: i64",
                  sum(s.done) AS "done!: i64"
           FROM tickets t
           JOIN ticket_steps s ON s.ticket_id = t.id
           WHERE t.rid IN (SELECT value FROM json_each(?1))
           GROUP BY s.ticket_id"#,
        rids,
    )
    .fetch_all(connection)
    .await?;
    let count = |value: i64| u32::try_from(value).map_err(|_| corrupt("step count"));
    rows.into_iter()
        .map(|row| {
            let progress = StepProgress {
                done: count(row.done)?,
                total: count(row.total)?,
            };
            Ok((row.ticket_id, progress))
        })
        .collect()
}

async fn steps(connection: &mut SqliteConnection, ticket: Uuid) -> Result<Vec<Step>, StoreError> {
    let rows = sqlx::query!(
        r#"SELECT id AS "id: Uuid", text, done, detail FROM ticket_steps
           WHERE ticket_id = ? ORDER BY position"#,
        ticket,
    )
    .fetch_all(connection)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| Step {
            id: Id::from_uuid(row.id),
            text: row.text,
            done: row.done != 0,
            detail: row.detail,
        })
        .collect())
}

impl Lists {
    async fn read(connection: &mut SqliteConnection, rids: &str) -> Result<Self, StoreError> {
        let depends_on = dependencies(&mut *connection, rids).await?;
        Self::read_with(connection, rids, depends_on).await
    }

    async fn read_with(
        connection: &mut SqliteConnection,
        rids: &str,
        depends_on: HashMap<Uuid, Vec<TicketKey>>,
    ) -> Result<Self, StoreError> {
        Ok(Self {
            labels: labels(&mut *connection, rids).await?,
            depends_on,
            progress: progress(&mut *connection, rids).await?,
            open_questions: questions::open_by_ticket(connection, rids).await?,
        })
    }
}

async fn ticket_rows(
    connection: &mut SqliteConnection,
    at: Selection,
) -> Result<Vec<TicketRow>, StoreError> {
    let rids = selected(&mut *connection, at).await?;
    let rows = rows(&mut *connection, &rids).await?;
    let mut lists = Lists::read(connection, &rids).await?;
    rows.into_iter()
        .map(|row| row.into_ticket_row(&mut lists))
        .collect()
}

/// The characters `str::trim` drops, so a card calls a text blank exactly where Rust does.
static WHITESPACE: LazyLock<String> = LazyLock::new(|| {
    (0..=u32::from(char::MAX))
        .filter_map(char::from_u32)
        .filter(|c| c.is_whitespace())
        .collect()
});

#[allow(
    clippy::struct_excessive_bools,
    reason = "one column per fact the card shows"
)]
struct CardColumns {
    id: Uuid,
    project_key: String,
    number: i64,
    title: String,
    status: String,
    priority: String,
    assignee: Option<String>,
    needs_planning: i64,
    blocked_reason: Option<String>,
    has_plan: bool,
    has_handbook: bool,
    has_diagram: bool,
    done_at: Option<i64>,
    spec: Option<String>,
    awaiting_merge: bool,
    estimate_state: Option<String>,
    estimate_minutes: Option<i64>,
    estimate_level: Option<String>,
    estimate_mode: Option<String>,
    estimate_budget: Option<i64>,
    estimate_actual: Option<i64>,
    estimate_over: bool,
    version: i64,
}

impl CardColumns {
    /// The estimate the card shows; none while the ticket has no row.
    fn estimate(&self) -> Result<Option<CardEstimate>, StoreError> {
        let Some(state) = &self.estimate_state else {
            return Ok(None);
        };
        let bad = |what: &str| corrupt(what);
        Ok(Some(CardEstimate {
            state: state.parse().map_err(|_| bad("estimate state"))?,
            minutes: self.estimate_minutes,
            level: self
                .estimate_level
                .as_deref()
                .map(str::parse)
                .transpose()
                .map_err(|_| bad("estimate level"))?,
            mode: self
                .estimate_mode
                .as_deref()
                .map(str::parse)
                .transpose()
                .map_err(|_| bad("estimate mode"))?,
            budget_minutes: self.estimate_budget,
            actual_minutes: self.estimate_actual,
            over_budget: self.estimate_over,
        }))
    }

    fn into_card(self, lists: &mut Lists) -> Result<CardRow, StoreError> {
        let estimate = self.estimate()?;
        Ok(CardRow {
            key: ticket_key(&self.project_key, self.number)?,
            title: TicketTitle::parse(&self.title).map_err(|_| corrupt("ticket title"))?,
            status: status(&self.status)?,
            priority: Priority::parse(&self.priority).map_err(|_| corrupt("priority"))?,
            labels: lists.labels.remove(&self.id).unwrap_or_default(),
            assignee: self.assignee,
            needs_planning: self.needs_planning != 0,
            blocked_reason: self.blocked_reason,
            texts: CardTexts {
                plan: self.has_plan,
                handbook: self.has_handbook,
                diagram: self.has_diagram,
            },
            depends_on: lists.depends_on.remove(&self.id).unwrap_or_default(),
            steps: lists.progress.remove(&self.id).unwrap_or_default(),
            open_questions: lists.open_questions.remove(&self.id).unwrap_or_default(),
            done_at: self.done_at.map(Timestamp::from_millis),
            spec: self.spec,
            awaiting_merge: self.awaiting_merge,
            estimate,
            version: Version::from_stored(self.version),
        })
    }
}

/// The card fields of these tickets; the long texts stay in the database as flags.
async fn card_columns(
    connection: &mut SqliteConnection,
    rids: &str,
) -> Result<Vec<CardColumns>, StoreError> {
    let whitespace = WHITESPACE.as_str();
    Ok(sqlx::query_as!(
        CardColumns,
        r#"SELECT t.id AS "id: Uuid", p.key AS project_key, t.number, t.title, t.status,
                  t.priority, t.assignee, t.needs_planning, t.blocked_reason,
                  trim(t.plan, ?2) <> '' AS "has_plan!: bool",
                  trim(t.handbook, ?2) <> '' AS "has_handbook!: bool",
                  trim(t.diagram, ?2) <> '' AS "has_diagram!: bool",
                  t.done_at, t.spec,
                  (t.status = 'done' AND EXISTS (
                     SELECT 1 FROM worktree_tickets l JOIN worktrees w ON w.id = l.worktree_id
                     WHERE l.ticket_id = t.id AND l.released_at IS NULL AND w.purpose = 'work'
                       AND w.desired_state = 'present' AND w.actual_state <> 'removed'
                  )) AS "awaiting_merge!: bool",
                  e.state AS "estimate_state?", e.minutes AS "estimate_minutes?",
                  COALESCE(e.level, e.proposed_level) AS "estimate_level?",
                  COALESCE(e.mode, e.proposed_mode) AS "estimate_mode?",
                  e.budget_minutes AS "estimate_budget?", e.actual_minutes AS "estimate_actual?",
                  (e.over_budget_at IS NOT NULL) AS "estimate_over!: bool",
                  t.version
           FROM tickets t
           JOIN projects p ON p.id = t.project_id
           LEFT JOIN ticket_estimates e ON e.ticket_id = t.id
           WHERE t.rid IN (SELECT value FROM json_each(?1))"#,
        rids,
        whitespace,
    )
    .fetch_all(connection)
    .await?)
}

/// Keys as a JSON list of `[project, number]` pairs.
fn key_list<'a>(keys: impl IntoIterator<Item = &'a TicketKey>) -> String {
    let pairs: Vec<serde_json::Value> = keys
        .into_iter()
        .map(|key| serde_json::json!([key.project().as_str(), key.number()]))
        .collect();
    serde_json::Value::from(pairs).to_string()
}

/// The index around `keys`: their dependencies, their dependents and what those depend on.
async fn dependency_index(
    connection: &mut SqliteConnection,
    keys: &str,
    reach: Reach,
) -> Result<DependencyIndex, StoreError> {
    // the chain behind the dependencies matters only to cycle checks
    let chains = matches!(reach, Reach::Chains);
    let rows = sqlx::query!(
        r#"WITH RECURSIVE
             seed(id) AS (
               SELECT t.id FROM json_each(?1) k
               JOIN projects p ON p.key = k.value ->> 0
               JOIN tickets t ON t.project_id = p.id AND t.number = k.value ->> 1),
             reach(id) AS (
               SELECT id FROM seed
               UNION SELECT e.depends_on_id FROM seed s
                     JOIN ticket_dependencies e ON e.ticket_id = s.id
               UNION SELECT e.depends_on_id FROM reach r
                     JOIN ticket_dependencies e ON e.ticket_id = r.id
                     WHERE ?2),
             dependent(id) AS (
               SELECT e.ticket_id FROM seed s
               JOIN ticket_dependencies e ON e.depends_on_id = s.id),
             near(id) AS (
               SELECT id FROM reach
               UNION SELECT id FROM dependent
               UNION SELECT e.depends_on_id FROM dependent d
                     JOIN ticket_dependencies e ON e.ticket_id = d.id)
           SELECT t.id AS "id: Uuid", p.key AS project_key, t.number, t.status,
                  dp.key AS "dependency_project?", d.number AS "dependency_number?"
           FROM near n
           JOIN tickets t ON t.id = n.id
           JOIN projects p ON p.id = t.project_id
           LEFT JOIN ticket_dependencies e ON e.ticket_id = t.id
           LEFT JOIN tickets d ON d.id = e.depends_on_id
           LEFT JOIN projects dp ON dp.id = d.project_id
           ORDER BY t.id, e.position"#,
        keys,
        chains,
    )
    .fetch_all(connection)
    .await?;
    let mut nodes: Vec<(Uuid, TicketKey, TicketStatus, Vec<TicketKey>)> = Vec::new();
    for row in rows {
        if nodes.last().is_none_or(|(id, ..)| *id != row.id) {
            let key = ticket_key(&row.project_key, row.number)?;
            nodes.push((row.id, key, status(&row.status)?, Vec::new()));
        }
        if let (Some(project), Some(number), Some((.., depends_on))) = (
            row.dependency_project,
            row.dependency_number,
            nodes.last_mut(),
        ) {
            depends_on.push(ticket_key(&project, number)?);
        }
    }
    Ok(DependencyIndex::new(nodes.into_iter().map(
        |(_, key, status, depends_on)| (key, status, depends_on),
    )))
}

/// The id of the ticket with this key.
pub(crate) async fn ticket_id(
    connection: &mut SqliteConnection,
    key: &TicketKey,
) -> Result<Option<Uuid>, StoreError> {
    let project = key.project().as_str();
    let number = i64::from(key.number());
    Ok(sqlx::query_scalar!(
        r#"SELECT t.id AS "id: Uuid" FROM tickets t JOIN projects p ON p.id = t.project_id
           WHERE p.key = ? AND t.number = ?"#,
        project,
        number,
    )
    .fetch_optional(connection)
    .await?)
}

async fn history(
    connection: &mut SqliteConnection,
    ticket: Uuid,
) -> Result<Vec<HistoryLine>, StoreError> {
    let rows = sqlx::query!(
        r#"SELECT h.at, h.actor_id AS "actor_id: Uuid", a.name AS actor_name, h.field,
                  h.from_value, h.to_value, h.note
           FROM activity h JOIN actors a ON a.id = h.actor_id
           WHERE h.ticket_id = ?
           ORDER BY h.at, h.id"#,
        ticket,
    )
    .fetch_all(connection)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| HistoryLine {
            at: Timestamp::from_millis(row.at),
            actor: Id::from_uuid(row.actor_id),
            actor_name: row.actor_name,
            field: row.field,
            from: row.from_value,
            to: row.to_value,
            note: row.note,
        })
        .collect())
}

#[async_trait]
impl TicketRepository for Store {
    async fn begin(&self) -> Result<Box<dyn TicketWrite>, AppError> {
        Ok(Box::new(Write(self.begin().await?)))
    }

    async fn list(&self, scope: TicketScope) -> Result<TicketSnapshot, AppError> {
        // one read transaction keeps rows, lists and the index on the same snapshot
        let mut read = self.reader.begin().await.map_err(database)?;
        let rows = ticket_rows(&mut read, Selection::from(scope)).await?;
        if rows.is_empty() {
            missing_scope(&mut read, scope).await?;
        }
        let keys = key_list(rows.iter().map(|row| row.ticket.key()));
        let index = dependency_index(&mut read, &keys, Reach::Direct).await?;
        read.commit().await.map_err(database)?;
        Ok(TicketSnapshot { rows, index })
    }

    async fn get(&self, key: &TicketKey) -> Result<Option<TicketRead>, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let Some(id) = ticket_id(&mut read, key).await? else {
            return Ok(None);
        };
        let Some(row) = ticket_rows(&mut read, Selection::Ticket(id)).await?.pop() else {
            return Ok(None);
        };
        let index = dependency_index(&mut read, &key_list([key]), Reach::Direct).await?;
        let history = history(&mut read, id).await?;
        let steps = steps(&mut read, id).await?;
        let comments = comments::ticket_comments(&mut read, id, false).await?;
        read.commit().await.map_err(database)?;
        Ok(Some(TicketRead {
            row,
            index,
            history,
            steps,
            comments,
        }))
    }

    async fn cards(&self, scope: TicketScope) -> Result<CardSnapshot, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let rids = selected(&mut read, Selection::from(scope)).await?;
        let columns = card_columns(&mut read, &rids).await?;
        if columns.is_empty() {
            missing_scope(&mut read, scope).await?;
        }
        let (depends_on, index) = card_dependencies(&mut read, &rids).await?;
        let mut lists = Lists::read_with(&mut read, &rids, depends_on).await?;
        let cards = columns
            .into_iter()
            .map(|card| card.into_card(&mut lists))
            .collect::<Result<Vec<_>, StoreError>>()?;
        read.commit().await.map_err(database)?;
        Ok(CardSnapshot { cards, index })
    }
}

/// Fails when the scope names a missing project or board.
async fn missing_scope(
    connection: &mut SqliteConnection,
    scope: TicketScope,
) -> Result<(), AppError> {
    if let Some(project) = scope.project {
        let uuid = project.as_uuid();
        let found = sqlx::query_scalar!("SELECT 1 FROM projects WHERE id = ?", uuid)
            .fetch_optional(&mut *connection)
            .await
            .map_err(database)?;
        if found.is_none() {
            return Err(projects::not_found(project));
        }
    }
    if let Some(board) = scope.board {
        let uuid = board.as_uuid();
        let found = sqlx::query_scalar!("SELECT 1 FROM boards WHERE id = ?", uuid)
            .fetch_optional(connection)
            .await
            .map_err(database)?;
        if found.is_none() {
            return Err(boards::not_found(board));
        }
    }
    Ok(())
}

pub(crate) struct Write(pub(crate) Transaction<'static, Sqlite>);

#[async_trait]
impl TicketWrite for Write {
    async fn board(&mut self, id: Id<Board>) -> Result<Option<(Board, ProjectKey)>, AppError> {
        let uuid = id.as_uuid();
        let Some(row) = sqlx::query!(
            r#"SELECT b.id AS "id: Uuid", b.project_id AS "project_id: Uuid", b.name,
                      b.owner_id AS "owner_id: Uuid", b.dispatch_enabled,
                      b.repository_id AS "repository_id?: Uuid", b.created_at,
                      b.updated_at, b.version, p.key AS project_key
               FROM boards b JOIN projects p ON p.id = b.project_id
               WHERE b.id = ?"#,
            uuid,
        )
        .fetch_optional(&mut *self.0)
        .await
        .map_err(database)?
        else {
            return Ok(None);
        };
        let board = Board::restore(BoardRecord {
            id: Id::from_uuid(row.id),
            project: Id::from_uuid(row.project_id),
            name: BoardName::parse(&row.name).map_err(|_| corrupt("board name"))?,
            owner: Id::from_uuid(row.owner_id),
            dispatch_enabled: row.dispatch_enabled != 0,
            repository: row.repository_id.map(Id::from_uuid),
            created_at: Timestamp::from_millis(row.created_at),
            updated_at: Timestamp::from_millis(row.updated_at),
            version: Version::from_stored(row.version),
        });
        let key = ProjectKey::parse(&row.project_key).map_err(|_| corrupt("project key"))?;
        Ok(Some((board, key)))
    }

    async fn open_title(
        &mut self,
        board: Id<Board>,
        folded: &str,
    ) -> Result<Option<TicketKey>, AppError> {
        let uuid = board.as_uuid();
        let first = sqlx::query!(
            "SELECT p.key AS project_key, t.number
               FROM tickets t JOIN projects p ON p.id = t.project_id
               WHERE t.board_id = ? AND t.title_folded = ?
                 AND t.status NOT IN ('done', 'not-needed')
               ORDER BY t.number LIMIT 1",
            uuid,
            folded,
        )
        .fetch_optional(&mut *self.0)
        .await
        .map_err(database)?;
        Ok(first
            .map(|row| ticket_key(&row.project_key, row.number))
            .transpose()?)
    }

    async fn dependency_index(
        &mut self,
        around: &[TicketKey],
        reach: Reach,
    ) -> Result<DependencyIndex, AppError> {
        Ok(dependency_index(&mut self.0, &key_list(around), reach).await?)
    }

    async fn autopilot_keep_label(&mut self) -> Result<Option<String>, AppError> {
        sqlx::query_scalar!("SELECT autopilot_except_label FROM dispatcher_settings WHERE id = 1")
            .fetch_one(&mut *self.0)
            .await
            .map_err(database)
    }

    async fn bundles_by_spec(&mut self) -> Result<bool, AppError> {
        sqlx::query_scalar!(
            r#"SELECT join_worktrees = 'same-spec' AS "bundled!: bool"
               FROM dispatcher_settings WHERE id = 1"#
        )
        .fetch_one(&mut *self.0)
        .await
        .map_err(database)
    }

    async fn take_number(&mut self, project: Id<Project>) -> Result<u32, AppError> {
        let uuid = project.as_uuid();
        let number = sqlx::query_scalar!(
            r#"UPDATE projects SET next_ticket_number = next_ticket_number + 1 WHERE id = ?
               RETURNING next_ticket_number - 1 AS "number!: i64""#,
            uuid,
        )
        .fetch_optional(&mut *self.0)
        .await
        .map_err(database)?
        .ok_or_else(|| projects::not_found(project))?;
        Ok(u32::try_from(number).map_err(|_| corrupt("ticket counter"))?)
    }

    async fn insert(
        &mut self,
        ticket: &Ticket,
        history: &[HistoryEntry],
    ) -> Result<Change, AppError> {
        let record = ticket.record();
        insert_ticket(&mut self.0, record).await?;
        insert_lists(&mut self.0, record).await?;
        insert_history(&mut self.0, history).await?;
        let change = change_feed::record(
            &mut self.0,
            Entity::Ticket,
            record.id.as_uuid(),
            ChangeOp::Insert,
            record.created_at,
        )
        .await?;
        Ok(change)
    }

    async fn ticket(&mut self, key: &TicketKey) -> Result<Option<Ticket>, AppError> {
        let Some(id) = ticket_id(&mut self.0, key).await? else {
            return Ok(None);
        };
        Ok(one(&mut self.0, id).await?)
    }

    async fn board_tickets(&mut self, board: Id<Board>) -> Result<Vec<Ticket>, AppError> {
        let mut tickets: Vec<Ticket> = ticket_rows(&mut self.0, Selection::Board(board.as_uuid()))
            .await?
            .into_iter()
            .map(|row| row.ticket)
            .collect();
        tickets.sort_by_key(|ticket| ticket.key().number());
        Ok(tickets)
    }

    async fn dependents(&mut self, ticket: Id<Ticket>) -> Result<Vec<Ticket>, AppError> {
        let uuid = ticket.as_uuid();
        let ids = sqlx::query_scalar!(
            r#"SELECT e.ticket_id AS "ticket_id: Uuid" FROM ticket_dependencies e
               JOIN tickets t ON t.id = e.ticket_id
               JOIN projects p ON p.id = t.project_id
               WHERE e.depends_on_id = ?
               ORDER BY p.key, t.number"#,
            uuid,
        )
        .fetch_all(&mut *self.0)
        .await
        .map_err(database)?;
        let mut dependents = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(ticket) = one(&mut self.0, id).await? {
                dependents.push(ticket);
            }
        }
        Ok(dependents)
    }

    async fn update(
        &mut self,
        ticket: &Ticket,
        expected: Version,
        history: &[HistoryEntry],
    ) -> Result<Change, AppError> {
        let record = ticket.record();
        update_ticket(&mut self.0, record, expected).await?;
        let id = record.id.as_uuid();
        sqlx::query!("DELETE FROM ticket_labels WHERE ticket_id = ?", id)
            .execute(&mut *self.0)
            .await
            .map_err(database)?;
        sqlx::query!("DELETE FROM ticket_dependencies WHERE ticket_id = ?", id)
            .execute(&mut *self.0)
            .await
            .map_err(database)?;
        insert_lists(&mut self.0, record).await?;
        insert_history(&mut self.0, history).await?;
        Ok(change_feed::record(
            &mut self.0,
            Entity::Ticket,
            id,
            ChangeOp::Update,
            record.updated_at,
        )
        .await?)
    }

    async fn delete(&mut self, ticket: &Ticket, tombstone: &Tombstone) -> Result<Change, AppError> {
        let id = ticket.id().as_uuid();
        let deleted = sqlx::query!("DELETE FROM tickets WHERE id = ?", id)
            .execute(&mut *self.0)
            .await
            .map_err(database)?;
        if deleted.rows_affected() == 0 {
            return Err(tickets::not_found(ticket.key()));
        }
        let tombstone_id = tombstone.id.as_uuid();
        let project = tombstone.project.as_uuid();
        let key = tombstone.key.to_string();
        let status = tombstone.from_status.as_str();
        let actor = tombstone.actor.as_uuid();
        let at = tombstone.at.as_millis();
        sqlx::query!(
            "INSERT INTO deleted_items (id, entity, entity_id, project_id, human_key, title,
                                        from_status, actor_id, at)
             VALUES (?, 'ticket', ?, ?, ?, ?, ?, ?, ?)",
            tombstone_id,
            id,
            project,
            key,
            tombstone.title,
            status,
            actor,
            at,
        )
        .execute(&mut *self.0)
        .await
        .map_err(database)?;
        Ok(change_feed::record(
            &mut self.0,
            Entity::Ticket,
            id,
            ChangeOp::Delete,
            tombstone.at,
        )
        .await?)
    }

    async fn delete_board(
        &mut self,
        board: Id<Board>,
        expected: Version,
        at: Timestamp,
    ) -> Result<Change, AppError> {
        let uuid = board.as_uuid();
        let version = expected.value();
        let deleted = sqlx::query!(
            "DELETE FROM boards WHERE id = ? AND version = ?",
            uuid,
            version,
        )
        .execute(&mut *self.0)
        .await
        .map_err(database)?;
        if deleted.rows_affected() == 0 {
            return Err(missed(&mut self.0, board).await);
        }
        Ok(change_feed::record(&mut self.0, Entity::Board, uuid, ChangeOp::Delete, at).await?)
    }

    async fn steps(&mut self, ticket: Id<Ticket>) -> Result<Vec<Step>, AppError> {
        Ok(steps(&mut self.0, ticket.as_uuid()).await?)
    }

    async fn replace_steps(&mut self, ticket: Id<Ticket>, steps: &[Step]) -> Result<(), AppError> {
        let id = ticket.as_uuid();
        sqlx::query!("DELETE FROM ticket_steps WHERE ticket_id = ?", id)
            .execute(&mut *self.0)
            .await
            .map_err(database)?;
        for (position, step) in (0_i64..).zip(steps) {
            let done = i64::from(step.done);
            let step_id = step.id.as_uuid();
            sqlx::query!(
                "INSERT INTO ticket_steps (id, ticket_id, position, text, done, detail)
                 VALUES (?, ?, ?, ?, ?, ?)",
                step_id,
                id,
                position,
                step.text,
                done,
                step.detail,
            )
            .execute(&mut *self.0)
            .await
            .map_err(database)?;
        }
        Ok(())
    }

    async fn commit(self: Box<Self>) -> Result<(), AppError> {
        self.0.commit().await.map_err(database)
    }
}

async fn one(connection: &mut SqliteConnection, id: Uuid) -> Result<Option<Ticket>, StoreError> {
    Ok(ticket_rows(connection, Selection::Ticket(id))
        .await?
        .pop()
        .map(|row| row.ticket))
}

pub(crate) async fn backfill_folded_titles(writer: &SqlitePool) -> Result<(), StoreError> {
    // an up-to-date database is only read, so opening it takes no write lock
    let pending = sqlx::query_scalar!(
        r#"SELECT rid AS "rid!" FROM tickets WHERE title_folded IS NULL LIMIT 1"#,
    )
    .fetch_optional(writer)
    .await?;
    if pending.is_none() {
        return Ok(());
    }
    let mut tx = writer.begin_with("BEGIN IMMEDIATE").await?;
    loop {
        let rows = sqlx::query!(
            r#"SELECT rid AS "rid!", title FROM tickets
               WHERE title_folded IS NULL LIMIT 256"#,
        )
        .fetch_all(&mut *tx)
        .await?;
        if rows.is_empty() {
            break;
        }
        for row in rows {
            // a title that no longer parses still opens; its reads report it as before
            let folded = TicketTitle::fold(&row.title);
            sqlx::query!(
                "UPDATE tickets SET title_folded = ? WHERE rid = ?",
                folded,
                row.rid,
            )
            .execute(&mut *tx)
            .await?;
        }
    }
    Ok(tx.commit().await?)
}

async fn update_ticket(
    connection: &mut SqliteConnection,
    record: &TicketRecord,
    expected: Version,
) -> Result<(), AppError> {
    let id = record.id.as_uuid();
    let board = record.board.as_uuid();
    let title = record.title.as_str();
    let title_folded = record.title.folded();
    let status = record.status.as_str();
    let priority = record.priority.as_str();
    let needs_planning = i64::from(record.needs_planning);
    let target_branch = record.target_branch.as_ref().map(TargetBranch::as_str);
    let touches = area_json(&record.touches)?;
    let consumes = area_json(&record.consumes)?;
    let produces = area_json(&record.produces)?;
    let (planned_by, planned_at) = split(record.planned.as_ref());
    let (claim_by, claim_at) = split(record.planning_claim.as_ref());
    let updated_at = record.updated_at.as_millis();
    let version = record.version.value();
    let expected = expected.value();
    let updated = sqlx::query!(
        "UPDATE tickets SET board_id = ?, title = ?, title_folded = ?, description = ?,
                            acceptance = ?, plan = ?,
                            handbook = ?, diagram = ?, status = ?, priority = ?,
                            assignee = ?, needs_planning = ?, blocked_reason = ?,
                            target_branch = ?, spec = ?, spec_task = ?, touches = ?,
                            consumes = ?, produces = ?, planned_by = ?, planned_at = ?,
                            planning_claim_by = ?, planning_claim_at = ?, updated_at = ?,
                            version = ?
         WHERE id = ? AND version = ?",
        board,
        title,
        title_folded,
        record.description,
        record.acceptance,
        record.plan,
        record.handbook,
        record.diagram,
        status,
        priority,
        record.assignee,
        needs_planning,
        record.blocked_reason,
        target_branch,
        record.spec,
        record.spec_task,
        touches,
        consumes,
        produces,
        planned_by,
        planned_at,
        claim_by,
        claim_at,
        updated_at,
        version,
        id,
        expected,
    )
    .execute(&mut *connection)
    .await
    .map_err(database)?;
    if updated.rows_affected() == 0 {
        let exists = sqlx::query_scalar!("SELECT 1 FROM tickets WHERE id = ?", id)
            .fetch_optional(connection)
            .await;
        return Err(missed_guard(
            exists,
            AppError::version_conflict("ticket", &record.key),
            tickets::not_found(&record.key),
        ));
    }
    Ok(())
}

async fn insert_ticket(
    connection: &mut SqliteConnection,
    record: &TicketRecord,
) -> Result<(), AppError> {
    let id = record.id.as_uuid();
    let project = record.project.as_uuid();
    let board = record.board.as_uuid();
    let number = i64::from(record.key.number());
    let title = record.title.as_str();
    let title_folded = record.title.folded();
    let status = record.status.as_str();
    let priority = record.priority.as_str();
    let needs_planning = i64::from(record.needs_planning);
    let target_branch = record.target_branch.as_ref().map(TargetBranch::as_str);
    let touches = area_json(&record.touches)?;
    let consumes = area_json(&record.consumes)?;
    let produces = area_json(&record.produces)?;
    let created_by = record.created_by.as_uuid();
    let created_at = record.created_at.as_millis();
    let updated_at = record.updated_at.as_millis();
    let version = record.version.value();
    let inserted = sqlx::query!(
        "INSERT INTO tickets (id, project_id, board_id, number, title, title_folded,
                              description, acceptance,
                              plan, handbook, diagram, status, priority, assignee,
                              needs_planning, blocked_reason, target_branch, spec, spec_task,
                              touches, consumes, produces, created_by, created_at,
                              updated_at, version)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        id,
        project,
        board,
        number,
        title,
        title_folded,
        record.description,
        record.acceptance,
        record.plan,
        record.handbook,
        record.diagram,
        status,
        priority,
        record.assignee,
        needs_planning,
        record.blocked_reason,
        target_branch,
        record.spec,
        record.spec_task,
        touches,
        consumes,
        produces,
        created_by,
        created_at,
        updated_at,
        version,
    )
    .execute(connection)
    .await;
    inserted.map(|_| ()).map_err(database)
}

async fn insert_lists(
    connection: &mut SqliteConnection,
    record: &TicketRecord,
) -> Result<(), AppError> {
    let id = record.id.as_uuid();
    for (position, label) in (0_i64..).zip(&record.labels) {
        sqlx::query!(
            "INSERT INTO ticket_labels (ticket_id, label, position) VALUES (?, ?, ?)",
            id,
            label,
            position,
        )
        .execute(&mut *connection)
        .await
        .map_err(database)?;
    }
    for (position, dependency) in (0_i64..).zip(&record.depends_on) {
        let project = dependency.project().as_str();
        let number = i64::from(dependency.number());
        let added = sqlx::query!(
            "INSERT INTO ticket_dependencies (ticket_id, depends_on_id, position)
             SELECT ?, t.id, ? FROM tickets t JOIN projects p ON p.id = t.project_id
             WHERE p.key = ? AND t.number = ?",
            id,
            position,
            project,
            number,
        )
        .execute(&mut *connection)
        .await
        .map_err(database)?;
        if added.rows_affected() == 0 {
            return Err(StoreError::Corrupt(format!("dependency {dependency} vanished")).into());
        }
    }
    Ok(())
}

pub(crate) async fn insert_history(
    connection: &mut SqliteConnection,
    history: &[HistoryEntry],
) -> Result<(), AppError> {
    for entry in history {
        let id = entry.id.as_uuid();
        let ticket = entry.ticket.as_uuid();
        let actor = entry.actor.as_uuid();
        let at = entry.at.as_millis();
        sqlx::query!(
            "INSERT INTO activity (id, ticket_id, actor_id, at, field, from_value, to_value, note)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            id,
            ticket,
            actor,
            at,
            entry.field,
            entry.from,
            entry.to,
            entry.note,
        )
        .execute(&mut *connection)
        .await
        .map_err(database)?;
    }
    Ok(())
}
