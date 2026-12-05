use std::collections::HashMap;

use async_trait::async_trait;
use nullradix_app::AppError;
use nullradix_app::dependency_graph::{DependencyGraphRepository, GraphSource};
use nullradix_domain::{GraphScope, GraphTicket, Id, Project, TicketKey, TicketStatus};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::error::database;
use crate::tickets::{corrupt, status, ticket_key};
use crate::{Store, StoreError, id_list};

/// Row ids of the scope's own tickets; `None` when its board or ticket is not in the project.
async fn seed(
    connection: &mut SqliteConnection,
    project: Uuid,
    scope: &GraphScope,
) -> Result<Option<Vec<i64>>, StoreError> {
    match scope {
        GraphScope::Board(board) => {
            let board = board.as_uuid();
            let found = sqlx::query_scalar!(
                "SELECT 1 FROM boards WHERE id = ? AND project_id = ?",
                board,
                project,
            )
            .fetch_optional(&mut *connection)
            .await?;
            if found.is_none() {
                return Ok(None);
            }
            Ok(Some(
                sqlx::query_scalar!(
                    r#"SELECT rid AS "rid!" FROM tickets WHERE board_id = ?"#,
                    board,
                )
                .fetch_all(connection)
                .await?,
            ))
        }
        GraphScope::Spec { spec, .. } => Ok(Some(
            sqlx::query_scalar!(
                r#"SELECT rid AS "rid!" FROM tickets WHERE project_id = ? AND spec = ?"#,
                project,
                spec,
            )
            .fetch_all(connection)
            .await?,
        )),
        GraphScope::Ticket(key) => {
            let key_project = key.project().as_str();
            let number = i64::from(key.number());
            let Some(id) = sqlx::query_scalar!(
                r#"SELECT t.id AS "id: Uuid" FROM tickets t JOIN projects p ON p.id = t.project_id
                   WHERE p.key = ? AND t.number = ? AND t.project_id = ?"#,
                key_project,
                number,
                project,
            )
            .fetch_optional(&mut *connection)
            .await?
            else {
                return Ok(None);
            };
            Ok(Some(
                sqlx::query_scalar!(
                    r#"WITH RECURSIVE
                         up(id) AS (
                           SELECT ?1
                           UNION SELECT e.depends_on_id FROM up u
                                 JOIN ticket_dependencies e ON e.ticket_id = u.id),
                         down(id) AS (
                           SELECT ?1
                           UNION SELECT e.ticket_id FROM down d
                                 JOIN ticket_dependencies e ON e.depends_on_id = d.id)
                       SELECT t.rid AS "rid!" FROM tickets t
                       WHERE t.id IN (SELECT id FROM up UNION SELECT id FROM down)"#,
                    id,
                )
                .fetch_all(connection)
                .await?,
            ))
        }
    }
}

/// The seed tickets plus every ticket one edge away, as a JSON list of row ids.
async fn near(connection: &mut SqliteConnection, seed: &str) -> Result<String, StoreError> {
    let rids = sqlx::query_scalar!(
        r#"WITH seed(id) AS (SELECT id FROM tickets WHERE rid IN (SELECT value FROM json_each(?1)))
           SELECT t.rid AS "rid!" FROM tickets t
           WHERE t.id IN (
             SELECT id FROM seed
             UNION SELECT e.depends_on_id FROM seed s
                   JOIN ticket_dependencies e ON e.ticket_id = s.id
             UNION SELECT e.ticket_id FROM seed s
                   JOIN ticket_dependencies e ON e.depends_on_id = s.id)"#,
        seed,
    )
    .fetch_all(connection)
    .await?;
    Ok(id_list(&rids))
}

/// Dependencies of the given tickets in order, each with its status.
pub(crate) async fn dependencies(
    connection: &mut SqliteConnection,
    rids: &str,
) -> Result<HashMap<Uuid, Vec<(TicketKey, TicketStatus)>>, StoreError> {
    let rows = sqlx::query!(
        r#"SELECT e.ticket_id AS "ticket_id: Uuid", dp.key AS project_key, d.number, d.status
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
    let mut found: HashMap<Uuid, Vec<(TicketKey, TicketStatus)>> = HashMap::new();
    for row in rows {
        found.entry(row.ticket_id).or_default().push((
            ticket_key(&row.project_key, row.number)?,
            status(&row.status)?,
        ));
    }
    Ok(found)
}

async fn tickets(
    connection: &mut SqliteConnection,
    rids: &str,
) -> Result<Vec<GraphTicket>, StoreError> {
    let rows = sqlx::query!(
        r#"SELECT t.id AS "id: Uuid", p.key AS project_key, t.number, t.title, t.status,
                  t.project_id AS "project_id: Uuid", t.board_id AS "board_id: Uuid",
                  b.name AS board_name, t.spec,
                  (SELECT count(*) FROM ticket_steps s WHERE s.ticket_id = t.id)
                    AS "steps_total!: i64",
                  (SELECT coalesce(sum(s.done), 0) FROM ticket_steps s WHERE s.ticket_id = t.id)
                    AS "steps_done!: i64"
           FROM tickets t
           JOIN projects p ON p.id = t.project_id
           JOIN boards b ON b.id = t.board_id
           WHERE t.rid IN (SELECT value FROM json_each(?1))"#,
        rids,
    )
    .fetch_all(&mut *connection)
    .await?;
    let mut depends_on = dependencies(connection, rids).await?;
    let count = |value: i64| u32::try_from(value).map_err(|_| corrupt("step count"));
    rows.into_iter()
        .map(|row| {
            Ok(GraphTicket {
                key: ticket_key(&row.project_key, row.number)?,
                title: row.title,
                status: status(&row.status)?,
                project: Id::from_uuid(row.project_id),
                board: Id::from_uuid(row.board_id),
                board_name: row.board_name,
                spec: row.spec,
                steps_done: count(row.steps_done)?,
                steps_total: count(row.steps_total)?,
                depends_on: depends_on.remove(&row.id).unwrap_or_default(),
            })
        })
        .collect()
}

#[async_trait]
impl DependencyGraphRepository for Store {
    async fn graph_tickets(
        &self,
        project: Id<Project>,
        scope: &GraphScope,
    ) -> Result<GraphSource, AppError> {
        let project = project.as_uuid();
        // one read transaction keeps the tickets and their edges on the same snapshot
        let mut read = self.reader.begin().await.map_err(database)?;
        let exists = sqlx::query_scalar!("SELECT 1 FROM projects WHERE id = ?", project)
            .fetch_optional(&mut *read)
            .await
            .map_err(database)?;
        if exists.is_none() {
            return Ok(GraphSource::NoProject);
        }
        let Some(seed) = seed(&mut read, project, scope).await? else {
            return Ok(GraphSource::NoScope);
        };
        // the reach of a ticket is closed; only boards and specs show neighbours outside
        let rids = if matches!(scope, GraphScope::Ticket(_)) {
            id_list(&seed)
        } else {
            near(&mut read, &id_list(&seed)).await?
        };
        let tickets = tickets(&mut read, &rids).await?;
        read.commit().await.map_err(database)?;
        Ok(GraphSource::Tickets(tickets))
    }
}
