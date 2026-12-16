//! Storage of the estimate of a ticket; every write is guarded by a version or a state.

use async_trait::async_trait;
use nullradix_domain::estimate::PastTicket;
use nullradix_domain::{
    EstimateMode, EstimateState, EstimateValues, Id, Level, Run, Ticket, TicketEstimate, TicketKey,
    Timestamp, Version,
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

/// An estimate whose run has not been settled, with the names of its ticket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningEstimate {
    pub estimate: TicketEstimate,
    /// The ticket key such as `ARC-0007`.
    pub key: String,
    /// The project key such as `ARC`.
    pub project: String,
}

/// A planned ticket that has a finished estimate, with the texts its plan hash is made of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedEstimate {
    pub ticket: Id<Ticket>,
    /// The hash the estimate was made for.
    pub plan_hash: String,
    pub plan: String,
    pub acceptance: String,
    pub title: String,
}

/// A planned ticket, the state of its estimate and the plan hash the estimate was made for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedState {
    pub ticket: Id<Ticket>,
    pub state: EstimateState,
    pub plan_hash: String,
    /// The confirmed level, else the proposed one; kept after the estimate went stale.
    pub level: Option<Level>,
    pub minutes: Option<i64>,
    pub budget_minutes: Option<i64>,
    /// The mode of a confirmed estimate; a proposed one decides nothing.
    pub mode: Option<EstimateMode>,
}

/// A confirmed estimate of a ticket being built whose budget has not been passed yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetWatch {
    pub ticket: Id<Ticket>,
    pub key: TicketKey,
    pub confirmed_at: Timestamp,
    pub budget_minutes: i64,
}

#[async_trait]
pub trait EstimateRepository: Send + Sync {
    async fn get(&self, ticket: Id<Ticket>) -> Result<Option<TicketEstimate>, AppError>;

    /// Every estimate whose run has not been settled yet.
    async fn running(&self) -> Result<Vec<RunningEstimate>, AppError>;

    /// The state and plan hash of the estimate of every planned ticket that has one.
    async fn planned_states(&self) -> Result<Vec<PlannedState>, AppError>;

    /// Confirmed estimates with a budget and no over-budget note, of tickets in progress.
    async fn budget_watch(&self) -> Result<Vec<BudgetWatch>, AppError>;

    /// Planned tickets whose estimate is proposed, confirmed or failed, for the stale check.
    async fn finished_of_planned(&self) -> Result<Vec<PlannedEstimate>, AppError>;

    /// Fails every running estimate whose run is gone; the changes of the tickets written.
    async fn fail_runless(
        &self,
        values: &EstimateValues,
        at: Timestamp,
    ) -> Result<Vec<Change>, AppError>;

    /// Real minutes of the newest finished tickets of a project at `level`.
    async fn similar_minutes(
        &self,
        project: &str,
        level: Level,
        since: Timestamp,
        limit: i64,
    ) -> Result<Vec<i64>, AppError>;

    /// The newest tickets of a project with their level and real minutes, since `since`.
    async fn recent(
        &self,
        project: &str,
        since: Timestamp,
        limit: i64,
    ) -> Result<Vec<PastTicket>, AppError>;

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

    /// Real minutes of a confirmed estimate; `None` when not confirmed or stored already.
    async fn set_actual_minutes(
        &self,
        ticket: Id<Ticket>,
        minutes: i64,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError>;
}
