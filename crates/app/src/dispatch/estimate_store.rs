//! Storage of the estimate of a ticket; every write is guarded by a version or a state.

use async_trait::async_trait;
use nullradix_domain::{
    EstimateState, EstimateValues, Id, Run, Ticket, TicketEstimate, Timestamp, Version,
};

use crate::{AppError, Change};

/// A new estimate run for a ticket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EstimateStart {
    pub ticket: Id<Ticket>,
    pub run: Id<Run>,
    pub plan_hash: String,
    pub at: Timestamp,
}

#[async_trait]
pub trait EstimateRepository: Send + Sync {
    async fn get(&self, ticket: Id<Ticket>) -> Result<Option<TicketEstimate>, AppError>;

    /// Makes the ticket's estimate a running one; `None` when one already runs.
    async fn start(&self, start: &EstimateStart) -> Result<Option<Change>, AppError>;

    /// Writes the result of `run` once; `None` when the row no longer waits for that run.
    async fn settle(
        &self,
        ticket: Id<Ticket>,
        run: Id<Run>,
        state: EstimateState,
        values: &EstimateValues,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError>;

    /// A person or the pass confirms the estimate; `expected` is the version it was read at.
    async fn confirm(
        &self,
        ticket: Id<Ticket>,
        expected: Version,
        values: &EstimateValues,
        at: Timestamp,
    ) -> Result<Change, AppError>;

    /// Marks an estimate of another plan stale; `None` when nothing changes.
    async fn mark_stale(
        &self,
        ticket: Id<Ticket>,
        plan_hash: &str,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError>;

    /// Notes once that the build passed its budget; `None` when it was noted before.
    async fn mark_over_budget(
        &self,
        ticket: Id<Ticket>,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError>;

    /// Stores the real minutes of a confirmed estimate; `None` when it is not confirmed.
    async fn set_actual_minutes(
        &self,
        ticket: Id<Ticket>,
        minutes: i64,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError>;
}
