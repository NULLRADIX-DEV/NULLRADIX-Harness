//! Splitting a ticket by its estimate: the parts become tickets, the original is not needed.

use nullradix_domain::estimate::{SPLIT_MAX, SPLIT_MIN};
use nullradix_domain::ticket_draft::TicketDraft;
use nullradix_domain::{Actor, EstimateState, TicketKey, TicketStatus, TicketTitle, Version};

use super::{EstimateService, not_found, not_possible, not_ready};
use crate::AppError;
use crate::dispatch::drafts::{Batch, checked, write_drafts};
use crate::tickets::{self, TicketView};

/// The parts a person makes of a ticket, and the version of the estimate they read.
#[derive(Debug, Clone)]
pub struct SplitInput {
    pub version: Version,
    pub drafts: Vec<TicketDraft>,
}

impl EstimateService {
    /// Creates the parts as tickets and sets the original aside, all in one write.
    pub async fn split(
        &self,
        key: &str,
        input: SplitInput,
        actor: &Actor,
    ) -> Result<Vec<TicketView>, AppError> {
        let detail = self.parts.tickets.get(key).await?;
        let record = detail.view.ticket.record();
        let current = self
            .parts
            .repository
            .get(record.id)
            .await?
            .ok_or_else(|| not_found(&record.key.to_string()))?;
        if current.version != input.version {
            return Err(AppError::version_conflict("estimate", record.key.clone()));
        }
        if matches!(current.state, EstimateState::Running | EstimateState::Stale) {
            return Err(not_ready());
        }
        if record.status != TicketStatus::Planned {
            return Err(not_possible(format!(
                "{} is {} - only planned tickets are split",
                record.key,
                record.status.as_str()
            )));
        }
        let count = input.drafts.len();
        if !(SPLIT_MIN..=SPLIT_MAX).contains(&count) {
            return Err(AppError::invalid(
                "estimate-invalid",
                format!("a split has {SPLIT_MIN} to {SPLIT_MAX} parts, not {count}"),
            ));
        }
        let order = checked(&input.drafts)?;
        let own = record.title.folded();
        if let Some(at) = input
            .drafts
            .iter()
            .position(|draft| TicketTitle::fold(draft.title.trim()) == own)
        {
            return Err(AppError::conflict(
                "ticket-duplicate",
                format!(
                    "part {} has the title of {}; give it another one",
                    at + 1,
                    record.key
                ),
            ));
        }
        let ticket_service = &self.parts.tickets;
        let mut write = ticket_service.repository().begin().await?;
        let Some((board, project_key)) = write.board(record.board).await? else {
            return Err(tickets::not_found(&record.key));
        };
        let depends_on: Vec<String> = record.depends_on.iter().map(ToString::to_string).collect();
        let batch = Batch {
            board: &board,
            project_key: &project_key,
            actor,
            labels: &record.labels,
            depends_on: &depends_on,
            priority: Some(record.priority.as_str()),
        };
        let written = write_drafts(
            ticket_service,
            write.as_mut(),
            &batch,
            &input.drafts,
            &order,
            None,
        )
        .await?;
        let part_keys: Vec<TicketKey> = written
            .tickets
            .iter()
            .map(|part| part.ticket.key().clone())
            .collect();
        let keys: Vec<String> = part_keys.iter().map(ToString::to_string).collect();
        let comment = format!("Split into {}.", keys.join(", "));
        let original = tickets::load(write.as_mut(), &record.key, Some(record.version)).await?;
        let moved = ticket_service
            .repoint_dependents(write.as_mut(), &original, &part_keys, actor)
            .await?;
        let change = ticket_service
            .retire(
                write.as_mut(),
                &record.key,
                record.version,
                actor,
                ("split", &comment),
            )
            .await?;
        write.commit().await?;
        for dependent in &moved {
            self.parts.signal.notify(dependent);
        }
        self.parts.signal.notify(&change);
        Ok(written.tickets)
    }
}
