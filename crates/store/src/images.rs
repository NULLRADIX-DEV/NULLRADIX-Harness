use async_trait::async_trait;
use nullradix_app::AppError;
use nullradix_app::images::ImageTexts;

use crate::Store;
use crate::error::database;

#[async_trait]
impl ImageTexts for Store {
    // every free text a person or an agent writes; image names end in one of these
    async fn image_texts(&self) -> Result<Vec<String>, AppError> {
        sqlx::query_scalar!(
            r#"WITH texts (text) AS (
                SELECT description FROM tickets
                UNION ALL SELECT acceptance FROM tickets
                UNION ALL SELECT plan FROM tickets
                UNION ALL SELECT handbook FROM tickets
                UNION ALL SELECT diagram FROM tickets
                UNION ALL SELECT detail FROM ticket_steps WHERE detail IS NOT NULL
                UNION ALL SELECT body FROM comments
                UNION ALL SELECT body FROM notes
                UNION ALL SELECT description FROM questions
                UNION ALL SELECT decision_text FROM questions WHERE decision_text IS NOT NULL
                UNION ALL SELECT decision_reason FROM questions WHERE decision_reason IS NOT NULL
                UNION ALL SELECT context FROM question_research
                UNION ALL SELECT text FROM question_options
            )
            SELECT text AS "text!: String" FROM texts
            WHERE text LIKE '%.png%' OR text LIKE '%.jpg%' OR text LIKE '%.webp%'"#
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)
    }
}
