use async_trait::async_trait;
use nullradix_app::AppError;
use nullradix_app::known_values::{
    BoardValues, KeyValues, KnownValueRepository, ProjectValues, Titled,
};
use nullradix_domain::{Board, Id, Project, ProjectKey, QuestionKey, TicketKey};

use crate::error::database;
use crate::{Store, StoreError};

fn number(value: i64, what: &str) -> Result<u32, StoreError> {
    u32::try_from(value).map_err(|_| StoreError::Corrupt(format!("invalid {what} number {value}")))
}

fn project_key(key: &str) -> Result<ProjectKey, StoreError> {
    ProjectKey::parse(key).map_err(|_| StoreError::Corrupt(format!("invalid project key {key}")))
}

fn ticket(key: &ProjectKey, number_of: i64, title: String) -> Result<Titled, StoreError> {
    let key = TicketKey::new(key.clone(), number(number_of, "ticket")?).to_string();
    Ok(Titled { key, title })
}

fn question(key: &ProjectKey, number_of: i64, title: String) -> Result<Titled, StoreError> {
    let key = QuestionKey::new(key.clone(), number(number_of, "question")?).to_string();
    Ok(Titled { key, title })
}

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
        let specs = sqlx::query_scalar!(
            r#"SELECT DISTINCT spec AS "spec!"
               FROM tickets
               WHERE board_id = ? AND spec IS NOT NULL
               ORDER BY spec"#,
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
            specs,
            note_labels,
        }))
    }

    async fn project_values(
        &self,
        project: Id<Project>,
        limit: u32,
    ) -> Result<Option<ProjectValues>, AppError> {
        let project = project.as_uuid();
        let mut read = self.reader.begin().await.map_err(database)?;
        let Some(key) = sqlx::query_scalar!("SELECT key FROM projects WHERE id = ?", project)
            .fetch_optional(&mut *read)
            .await
            .map_err(database)?
        else {
            return Ok(None);
        };
        let key = project_key(&key)?;
        let question_tags = sqlx::query_scalar!(
            "SELECT DISTINCT t.tag
             FROM questions q JOIN question_tags t ON t.question_id = q.id
             WHERE q.project_id = ?
             ORDER BY t.tag",
            project,
        )
        .fetch_all(&mut *read)
        .await
        .map_err(database)?;
        let tickets = sqlx::query!(
            "SELECT number, title FROM tickets WHERE project_id = ? ORDER BY number DESC LIMIT ?",
            project,
            limit,
        )
        .fetch_all(&mut *read)
        .await
        .map_err(database)?;
        let questions = sqlx::query!(
            "SELECT number, title FROM questions WHERE project_id = ? ORDER BY number DESC LIMIT ?",
            project,
            limit,
        )
        .fetch_all(&mut *read)
        .await
        .map_err(database)?;
        read.commit().await.map_err(database)?;
        let tickets = tickets
            .into_iter()
            .map(|row| ticket(&key, row.number, row.title))
            .collect::<Result<_, StoreError>>()?;
        let questions = questions
            .into_iter()
            .map(|row| question(&key, row.number, row.title))
            .collect::<Result<_, StoreError>>()?;
        Ok(Some(ProjectValues {
            question_tags,
            tickets,
            questions,
        }))
    }

    async fn every_key(&self, limit: u32) -> Result<KeyValues, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        let tickets = sqlx::query!(
            "SELECT p.key AS project_key, t.number, t.title
             FROM tickets t JOIN projects p ON p.id = t.project_id
             ORDER BY t.rid DESC LIMIT ?",
            limit,
        )
        .fetch_all(&mut *read)
        .await
        .map_err(database)?;
        let questions = sqlx::query!(
            "SELECT p.key AS project_key, q.number, q.title
             FROM questions q JOIN projects p ON p.id = q.project_id
             ORDER BY q.rid DESC LIMIT ?",
            limit,
        )
        .fetch_all(&mut *read)
        .await
        .map_err(database)?;
        read.commit().await.map_err(database)?;
        let tickets = tickets
            .into_iter()
            .map(|row| ticket(&project_key(&row.project_key)?, row.number, row.title))
            .collect::<Result<_, StoreError>>()?;
        let questions = questions
            .into_iter()
            .map(|row| question(&project_key(&row.project_key)?, row.number, row.title))
            .collect::<Result<_, StoreError>>()?;
        Ok(KeyValues { tickets, questions })
    }

    async fn ticket_labels(&self) -> Result<Vec<String>, AppError> {
        sqlx::query_scalar!("SELECT DISTINCT label FROM ticket_labels ORDER BY label")
            .fetch_all(&self.reader)
            .await
            .map_err(database)
    }

    async fn team_template_names(&self) -> Result<Vec<String>, AppError> {
        sqlx::query_scalar!("SELECT DISTINCT name FROM team_templates ORDER BY name")
            .fetch_all(&self.reader)
            .await
            .map_err(database)
    }
}
