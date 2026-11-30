use async_trait::async_trait;
use nullradix_app::AppError;
use nullradix_app::known_values::{BoardValues, KnownValueRepository};
use nullradix_domain::{Board, Id, Project};

use crate::Store;
use crate::error::database;

#[async_trait]
impl KnownValueRepository for Store {
    async fn board_values(
        &self,
        project: Id<Project>,
        board: Id<Board>,
    ) -> Result<Option<BoardValues>, AppError> {
        let board = board.as_uuid();
        let project = project.as_uuid();
        // one read transaction keeps the board check and the lists on the same snapshot
        let mut read = self.reader.begin().await.map_err(database)?;
        let found = sqlx::query_scalar!(
            "SELECT 1 FROM boards WHERE id = ? AND project_id = ?",
            board,
            project,
        )
        .fetch_optional(&mut *read)
        .await
        .map_err(database)?;
        if found.is_none() {
            return Ok(None);
        }
        let labels = sqlx::query_scalar!(
            "SELECT DISTINCT l.label
             FROM tickets t JOIN ticket_labels l ON l.ticket_id = t.id
             WHERE t.board_id = ?
             ORDER BY l.label",
            board,
        )
        .fetch_all(&mut *read)
        .await
        .map_err(database)?;
        let assignees = sqlx::query_scalar!(
            r#"SELECT DISTINCT assignee AS "assignee!"
               FROM tickets
               WHERE board_id = ? AND assignee IS NOT NULL
               ORDER BY assignee"#,
            board,
        )
        .fetch_all(&mut *read)
        .await
        .map_err(database)?;
        let target_branches = sqlx::query_scalar!(
            r#"SELECT DISTINCT target_branch AS "target_branch!"
               FROM tickets
               WHERE board_id = ? AND target_branch IS NOT NULL
               ORDER BY target_branch"#,
            board,
        )
        .fetch_all(&mut *read)
        .await
        .map_err(database)?;
        let note_labels = sqlx::query_scalar!(
            "SELECT DISTINCT l.label
             FROM notes n JOIN note_labels l ON l.note_id = n.id
             WHERE n.board_id = ?
             ORDER BY l.label",
            board,
        )
        .fetch_all(&mut *read)
        .await
        .map_err(database)?;
        read.commit().await.map_err(database)?;
        Ok(Some(BoardValues {
            labels,
            assignees,
            target_branches,
            note_labels,
        }))
    }

    async fn question_tags(&self, project: Id<Project>) -> Result<Option<Vec<String>>, AppError> {
        let project = project.as_uuid();
        let mut read = self.reader.begin().await.map_err(database)?;
        let found = sqlx::query_scalar!("SELECT 1 FROM projects WHERE id = ?", project)
            .fetch_optional(&mut *read)
            .await
            .map_err(database)?;
        if found.is_none() {
            return Ok(None);
        }
        let tags = sqlx::query_scalar!(
            "SELECT DISTINCT t.tag
             FROM questions q JOIN question_tags t ON t.question_id = q.id
             WHERE q.project_id = ?
             ORDER BY t.tag",
            project,
        )
        .fetch_all(&mut *read)
        .await
        .map_err(database)?;
        read.commit().await.map_err(database)?;
        Ok(Some(tags))
    }

    async fn ticket_labels(&self) -> Result<Vec<String>, AppError> {
        sqlx::query_scalar!("SELECT DISTINCT label FROM ticket_labels ORDER BY label")
            .fetch_all(&self.reader)
            .await
            .map_err(database)
    }
}
