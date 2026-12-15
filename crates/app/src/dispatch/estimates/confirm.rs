//! Confirming an estimate: a person does it, or the pass when nobody has to.

use nullradix_domain::estimate::{self, MINUTES_MAX, MINUTES_MIN};
use nullradix_domain::{
    DispatcherConfig, EstimateMode, EstimateSource, EstimateState, EstimateValues, Level,
    TicketEstimate, TicketStatus, Version, label_level, level_fixed,
};

use super::{EstimateService, not_found, not_possible, not_ready};
use crate::dispatch::candidates::Candidate;
use crate::dispatch::pass::PassReport;
use crate::{AppError, FieldProblem};

/// Who confirms in the name of nobody.
const PASS_NAME: &str = "dispatcher";

/// Who confirms when a person starts the ticket by hand.
const STARTER_NAME: &str = "person";

/// What a person confirms: the version read, and what they change of the proposal.
#[derive(Debug, Clone, Copy)]
pub struct ConfirmInput {
    pub version: Version,
    pub level: Option<Level>,
    pub minutes: Option<i64>,
    pub mode: Option<EstimateMode>,
}

/// A refusal naming the field of the confirmation that breaks a rule
fn invalid(field: &str, message: &str) -> AppError {
    AppError::invalid("estimate-invalid", message).with_fields(vec![FieldProblem {
        field: field.to_owned(),
        message: message.to_owned(),
    }])
}

/// What the confirmed values take over from the current row when nobody changes them.
struct Effective {
    level: Option<Level>,
    mode: Option<EstimateMode>,
    minutes: Option<i64>,
}

impl Effective {
    fn of(values: &EstimateValues) -> Self {
        Self {
            level: values.level.or(values.proposed_level),
            mode: values.mode.or(values.proposed_mode),
            minutes: values.minutes,
        }
    }
}

impl EstimateService {
    /// A person confirms the estimate of a ticket, with the level, minutes and mode they choose.
    pub async fn confirm(
        &self,
        key: &str,
        input: ConfirmInput,
        by: &str,
    ) -> Result<TicketEstimate, AppError> {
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
        if record.status != TicketStatus::Planned {
            return Err(not_possible(format!(
                "{} is {} - only planned tickets are confirmed",
                record.key,
                record.status.as_str()
            )));
        }
        // an estimate of an older plan is stale even before the pass marks it
        let hash = estimate::plan_hash(&record.plan, &record.acceptance, record.title.as_str());
        if current.plan_hash != hash
            || !matches!(
                current.state,
                EstimateState::Proposed | EstimateState::Failed | EstimateState::Confirmed
            )
        {
            return Err(not_ready());
        }
        let config = self.parts.config.get().await?.config;
        let values = self
            .confirmed(
                &current,
                record.key.project().as_str(),
                &input,
                None,
                by,
                &config,
            )
            .await?;
        let at = self.parts.clock.now();
        let change = self
            .parts
            .repository
            .confirm(record.id, input.version, &values, at)
            .await?;
        self.parts.signal.notify(&change);
        self.parts
            .repository
            .get(record.id)
            .await?
            .ok_or_else(|| not_found(&record.key.to_string()))
    }

    /// A person starting by hand confirms the proposal of the ticket as it is; none, no change.
    pub async fn confirm_by_start(&self, key: &str) -> Result<(), AppError> {
        let detail = self.parts.tickets.get(key).await?;
        let record = detail.view.ticket.record();
        let Some(current) = self.parts.repository.get(record.id).await? else {
            return Ok(());
        };
        let hash = estimate::plan_hash(&record.plan, &record.acceptance, record.title.as_str());
        if current.state != EstimateState::Proposed || current.plan_hash != hash {
            return Ok(());
        }
        // the level label wins over the proposal, as it does for the build and the pass
        let keep = ConfirmInput {
            version: current.version,
            level: label_level(&record.labels),
            minutes: None,
            mode: None,
        };
        let source = level_fixed(&record.labels).then_some(EstimateSource::Label);
        let config = self.parts.config.get().await?.config;
        let values = self
            .confirmed(
                &current,
                record.key.project().as_str(),
                &keep,
                source,
                STARTER_NAME,
                &config,
            )
            .await?;
        let at = self.parts.clock.now();
        // the build already runs, so the ticket is no longer planned
        match self
            .parts
            .repository
            .confirm(record.id, current.version, &values, at)
            .await
        {
            Ok(change) => {
                self.parts.signal.notify(&change);
                Ok(())
            }
            Err(error) if matches!(error.code(), "version-conflict" | "estimate-not-ready") => {
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    /// The values of a confirmation: the current row with what the input changes.
    pub(super) async fn confirmed(
        &self,
        current: &TicketEstimate,
        project: &str,
        change: &ConfirmInput,
        source: Option<EstimateSource>,
        by: &str,
        config: &DispatcherConfig,
    ) -> Result<EstimateValues, AppError> {
        let kept = Effective::of(&current.values);
        let level = change
            .level
            .or(kept.level)
            .ok_or_else(|| invalid("level", "give the level of the estimate"))?;
        let mode = change
            .mode
            .or(kept.mode)
            .ok_or_else(|| invalid("mode", "give the mode of the estimate"))?;
        let minutes = change
            .minutes
            .or(kept.minutes)
            .ok_or_else(|| invalid("minutes", "give the minutes of the estimate"))?;
        if !(MINUTES_MIN..=MINUTES_MAX).contains(&minutes) {
            return Err(invalid(
                "minutes",
                &format!("minutes are {MINUTES_MIN} to {MINUTES_MAX}, not {minutes}"),
            ));
        }
        let moved = kept.level != Some(level) || kept.minutes != Some(minutes);
        let changed = moved || kept.mode != Some(mode);
        let previous = &current.values;
        let (similar_count, similar_minutes, budget_minutes) =
            if let (false, Some(budget)) = (moved, previous.budget_minutes) {
                (previous.similar_count, previous.similar_minutes, budget)
            } else {
                let budget = self.budget_of(project, minutes, level, config).await?;
                (
                    Some(budget.similar_count),
                    budget.similar_minutes,
                    budget.budget_minutes,
                )
            };
        let source = match (source, changed) {
            (Some(source), _) => source,
            (None, true) => EstimateSource::Person,
            (None, false) => previous.source.unwrap_or(EstimateSource::Model),
        };
        Ok(EstimateValues {
            minutes: Some(minutes),
            level: Some(level),
            mode: Some(mode),
            similar_count,
            similar_minutes,
            budget_minutes: Some(budget_minutes),
            source: Some(source),
            confirmed_by: Some(by.to_owned()),
            ..previous.clone()
        })
    }

    /// Confirms the proposals nobody has to confirm, for tickets that are ready otherwise.
    pub(super) async fn confirm_unattended(
        &self,
        candidates: &[Candidate],
        config: &DispatcherConfig,
        report: &mut PassReport,
    ) -> Result<(), AppError> {
        for candidate in candidates {
            if candidate.estimate != Some(EstimateState::Proposed) || candidate.not_ready.is_some()
            {
                continue;
            }
            let record = candidate.view.ticket.record();
            let Some(current) = self.parts.repository.get(record.id).await? else {
                continue;
            };
            // a proposal of an older plan is never taken
            let hash = estimate::plan_hash(&record.plan, &record.acceptance, record.title.as_str());
            if current.state != EstimateState::Proposed || current.plan_hash != hash {
                continue;
            }
            let pick = ConfirmInput {
                version: current.version,
                level: label_level(&record.labels),
                minutes: None,
                mode: None,
            };
            let source = level_fixed(&record.labels).then_some(EstimateSource::Label);
            let values = self
                .confirmed(
                    &current,
                    record.key.project().as_str(),
                    &pick,
                    source,
                    PASS_NAME,
                    config,
                )
                .await;
            let at = self.parts.clock.now();
            let result = match values {
                Ok(values) => {
                    self.parts
                        .repository
                        .confirm(record.id, current.version, &values, at)
                        .await
                }
                Err(error) => Err(error),
            };
            // a person changed the row meanwhile; the next pass looks again
            let raced = |error: &AppError| {
                matches!(error.code(), "version-conflict" | "estimate-not-ready")
            };
            match result {
                Ok(change) => self.parts.signal.notify(&change),
                Err(error) if raced(&error) => {}
                Err(error) => {
                    let line = format!("estimate {}: {}", record.key, error.message());
                    report.errors.push(line);
                }
            }
        }
        Ok(())
    }
}
