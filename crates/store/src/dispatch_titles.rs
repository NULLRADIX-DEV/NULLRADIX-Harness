use std::collections::HashMap;

use async_trait::async_trait;
use nullradix_app::AppError;
use nullradix_app::dispatch::titles::SubjectTitles;
use nullradix_domain::{ProjectKey, QuestionKey, TicketKey};

use crate::error::database;
use crate::{Store, StoreError};

#[async_trait]
impl SubjectTitles for Store {
    async fn titles(
        &self,
        tickets: &[TicketKey],
        questions: &[QuestionKey],
    ) -> Result<HashMap<String, String>, AppError> {
        if tickets.is_empty() && questions.is_empty() {
            return Ok(HashMap::new());
        }
        let pairs = |keys: Vec<(&str, u32)>| {
            let list: Vec<serde_json::Value> = keys
                .into_iter()
                .map(|(project, number)| serde_json::json!({ "p": project, "n": number }))
                .collect();
            serde_json::to_string(&list)
                .map_err(|_| AppError::from(StoreError::Corrupt(String::from("invalid key list"))))
        };
        let ticket_list = pairs(
            tickets
                .iter()
                .map(|key| (key.project().as_str(), key.number()))
                .collect(),
        )?;
        let question_list = pairs(
            questions
                .iter()
                .map(|key| (key.project().as_str(), key.number()))
                .collect(),
        )?;
        // through the project key and the unique (project, number) of both tables
        let rows = sqlx::query!(
            r#"SELECT 'ticket' AS "kind!: String", p.key AS "project!: String",
                      t.number AS "number!: i64", t.title AS "title!: String"
               FROM json_each(?1) j
               JOIN projects p ON p.key = json_extract(j.value, '$.p')
               JOIN tickets t ON t.project_id = p.id AND t.number = json_extract(j.value, '$.n')
               UNION ALL
               SELECT 'question', p.key, q.number, q.title
               FROM json_each(?2) j
               JOIN projects p ON p.key = json_extract(j.value, '$.p')
               JOIN questions q ON q.project_id = p.id AND q.number = json_extract(j.value, '$.n')"#,
            ticket_list,
            question_list,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        let corrupt = || AppError::from(StoreError::Corrupt(String::from("invalid subject key")));
        rows.into_iter()
            .map(|row| {
                let project = ProjectKey::parse(&row.project).map_err(|_| corrupt())?;
                let number = u32::try_from(row.number).map_err(|_| corrupt())?;
                let key = if row.kind == "question" {
                    QuestionKey::new(project, number).to_string()
                } else {
                    TicketKey::new(project, number).to_string()
                };
                Ok((key, row.title))
            })
            .collect()
    }
}
