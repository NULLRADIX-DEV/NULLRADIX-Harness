//! Titles of the tickets and questions the running workers are on, read in one go.

use std::collections::HashMap;

use async_trait::async_trait;
use nullradix_domain::{QuestionKey, TicketKey};

use crate::AppError;

/// Reads the titles of tickets and questions by their keys, without their history or comments.
#[async_trait]
pub trait SubjectTitles: Send + Sync {
    /// The titles found, by the key as it is written (`ARC-0001`, `ARC-Q0001`); keys of
    /// tickets or questions that are gone are missing.
    async fn titles(
        &self,
        tickets: &[TicketKey],
        questions: &[QuestionKey],
    ) -> Result<HashMap<String, String>, AppError>;
}
