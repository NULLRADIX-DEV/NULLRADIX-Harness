use async_trait::async_trait;
use nullradix_app::docs::progress::{
    DocTicketRow, SpecProgressRepository, SpecRead, SpecRow, SpecSnapshot,
};
use nullradix_app::{AppError, boards, projects};
use nullradix_domain::{Board, Id, Project};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::error::database;
use crate::tickets::{card_dependencies, corrupt, status, ticket_key};
use crate::{Store, StoreError, id_list, text_list};

/// The refusal when the project or the board is not there, none when both are.
async fn missing<T>(
    connection: &mut SqliteConnection,
    project: Uuid,
    board: Option<Id<Board>>,
) -> Result<Option<SpecRead<T>>, StoreError> {
    let project_found = sqlx::query_scalar!("SELECT 1 FROM projects WHERE id = ?", project)
        .fetch_optional(&mut *connection)
        .await?;
    if project_found.is_none() {
        return Ok(Some(SpecRead::NoProject));
    }
    let Some(board) = board else {
        return Ok(None);
    };
    let id = board.as_uuid();
    let board_found = sqlx::query_scalar!(
        "SELECT 1 FROM boards WHERE id = ? AND project_id = ?",
        id,
        project
    )
    .fetch_optional(connection)
    .await?;
    Ok(board_found.is_none().then_some(SpecRead::NoBoard(board)))
}

#[async_trait]
impl SpecProgressRepository for Store {
    async fn spec_rows(
        &self,
        project: Id<Project>,
        board: Option<Id<Board>>,
    ) -> Result<SpecRead<SpecRow>, AppError> {
        let project = project.as_uuid();
        // one read transaction keeps the tickets and their dependencies on the same snapshot
        let mut read = self.reader.begin().await.map_err(database)?;
        if let Some(refusal) = missing(&mut read, project, board).await? {
            return Ok(refusal);
        }
        let rows = sqlx::query!(
            r#"SELECT t.rid AS "rid!", t.id AS "id: Uuid", t.board_id AS "board_id: Uuid",
                      t.status, t.spec AS "spec!"
               FROM tickets t
               WHERE t.project_id = ? AND t.spec IS NOT NULL
               ORDER BY t.rid"#,
            project,
        )
        .fetch_all(&mut *read)
        .await
        .map_err(database)?;
        let rids: Vec<i64> = rows.iter().map(|row| row.rid).collect();
        let (mut depends_on, index) = card_dependencies(&mut read, &id_list(&rids)).await?;
        let rows = rows
            .into_iter()
            .map(|row| {
                Ok(SpecRow {
                    spec: row.spec,
                    board: Id::from_uuid(row.board_id),
                    status: status(&row.status)?,
                    depends_on: depends_on.remove(&row.id).unwrap_or_default(),
                })
            })
            .collect::<Result<Vec<_>, StoreError>>()?;
        read.commit().await.map_err(database)?;
        Ok(SpecRead::Found(SpecSnapshot { rows, index }))
    }

    async fn board_missing(
        &self,
        project: Id<Project>,
        board: Id<Board>,
    ) -> Result<Option<AppError>, AppError> {
        let mut read = self.reader.acquire().await.map_err(database)?;
        let refusal = missing::<()>(&mut read, project.as_uuid(), Some(board)).await?;
        Ok(match refusal {
            Some(SpecRead::NoProject) => Some(projects::not_found(project)),
            Some(SpecRead::NoBoard(board)) => Some(boards::not_found(board)),
            Some(SpecRead::Found(_)) | None => None,
        })
    }

    async fn doc_ticket_rows(
        &self,
        project: Id<Project>,
        board: Id<Board>,
        specs: &[String],
        limit: usize,
    ) -> Result<SpecRead<DocTicketRow>, AppError> {
        let project = project.as_uuid();
        let specs = text_list(specs);
        let limit = i64::try_from(limit).map_err(|_| corrupt("limit"))?;
        let mut read = self.reader.begin().await.map_err(database)?;
        if let Some(refusal) = missing(&mut read, project, Some(board)).await? {
            return Ok(refusal);
        }
        let rows = sqlx::query!(
            r#"SELECT t.rid AS "rid!", t.id AS "id: Uuid", p.key AS project_key, t.number,
                      t.title, t.status, t.description
               FROM tickets t
               JOIN projects p ON p.id = t.project_id
               WHERE t.project_id = ?1 AND t.spec IN (SELECT value FROM json_each(?2))
               ORDER BY t.number
               LIMIT ?3"#,
            project,
            specs,
            limit,
        )
        .fetch_all(&mut *read)
        .await
        .map_err(database)?;
        let rids: Vec<i64> = rows.iter().map(|row| row.rid).collect();
        let (mut depends_on, index) = card_dependencies(&mut read, &id_list(&rids)).await?;
        let rows = rows
            .into_iter()
            .map(|row| {
                Ok(DocTicketRow {
                    key: ticket_key(&row.project_key, row.number)?,
                    title: row.title,
                    status: status(&row.status)?,
                    description: row.description,
                    depends_on: depends_on.remove(&row.id).unwrap_or_default(),
                })
            })
            .collect::<Result<Vec<_>, StoreError>>()?;
        read.commit().await.map_err(database)?;
        Ok(SpecRead::Found(SpecSnapshot { rows, index }))
    }
}
