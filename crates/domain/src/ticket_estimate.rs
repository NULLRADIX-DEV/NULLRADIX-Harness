//! The stored estimate of a ticket: where it stands and what it holds.

use strum::{Display, EnumIter, EnumString, IntoStaticStr};

use crate::{EstimateMode, Id, Level, Run, Ticket, Timestamp, Version};

/// Where an estimate stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Display, EnumIter, EnumString, IntoStaticStr)]
#[strum(serialize_all = "kebab-case")]
pub enum EstimateState {
    Running,
    Proposed,
    Confirmed,
    Failed,
    /// The plan changed after the estimate was made.
    Stale,
}

impl EstimateState {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// Who or what fixed the level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Display, EnumIter, EnumString, IntoStaticStr)]
#[strum(serialize_all = "kebab-case")]
pub enum EstimateSource {
    Model,
    Label,
    Person,
    Fallback,
}

impl EstimateSource {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// What a settle or a confirmation writes into an estimate.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EstimateValues {
    pub minutes: Option<i64>,
    pub proposed_level: Option<Level>,
    pub level: Option<Level>,
    pub proposed_mode: Option<EstimateMode>,
    pub mode: Option<EstimateMode>,
    pub reason: Option<String>,
    /// The split parts as JSON text.
    pub split: Option<String>,
    pub similar_count: Option<i64>,
    pub similar_minutes: Option<i64>,
    pub budget_minutes: Option<i64>,
    pub source: Option<EstimateSource>,
    pub failure: Option<String>,
    pub confirmed_by: Option<String>,
}

/// The estimate of one ticket for one plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketEstimate {
    pub ticket: Id<Ticket>,
    pub run: Option<Id<Run>>,
    pub plan_hash: String,
    pub state: EstimateState,
    pub values: EstimateValues,
    pub confirmed_at: Option<Timestamp>,
    pub over_budget_at: Option<Timestamp>,
    pub actual_minutes: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub version: Version,
}

/// What a board card shows of the estimate of its ticket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardEstimate {
    pub state: EstimateState,
    pub minutes: Option<i64>,
    /// The confirmed level, else the proposed one.
    pub level: Option<Level>,
    pub mode: Option<EstimateMode>,
    pub budget_minutes: Option<i64>,
    pub actual_minutes: Option<i64>,
    pub over_budget: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_and_sources_use_the_stored_words() {
        assert_eq!(EstimateState::Running.as_str(), "running");
        assert_eq!("stale".parse::<EstimateState>(), Ok(EstimateState::Stale));
        assert_eq!(EstimateSource::Fallback.as_str(), "fallback");
        assert!("guess".parse::<EstimateSource>().is_err());
    }
}
