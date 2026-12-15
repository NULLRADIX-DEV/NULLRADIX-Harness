//! Estimate runs: a cheap model estimates a planned ticket; the pass settles and starts them.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use nullradix_domain::estimate::{
    self, BudgetInput, EstimateAnswer, EstimateBudget, EstimateError, EstimateFields, PromptTicket,
    SIMILAR_ROWS_MAX, SplitFields,
};
use nullradix_domain::ticket_draft::TicketDraft;
use nullradix_domain::{
    DispatcherConfig, EstimateSource, EstimateState, EstimateValues, Id, Level, NotReady, Run,
    RunKind, TicketEstimate, TicketKey, TicketRecord, TicketStatus, Timestamp, estimator_runs,
};
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

use super::answer_runs::{
    AnswerFailureKind, AnswerModel, AnswerRuns, AnswerState, ERROR_RESULT, new_marker,
};
use super::candidates::{Candidate, Candidates};
use super::control::budget_reached;
use super::estimate_store::{EstimateRepository, EstimateStart, RunningEstimate};
use super::log::DispatchLog;
use super::pass::{PassContext, PassReport, PassStep};
use crate::budgets::BudgetService;
use crate::dispatcher_config::DispatcherConfigService;
use crate::runs::RunService;
use crate::tickets::TicketService;
use crate::{AppError, ChangeSignal, Clock};

/// Start of the label of an estimate run; the ticket key follows.
const LABEL_PREFIX: &str = "estimate ";
/// Finished tickets older than this no longer inform an estimate.
const SIMILAR_DAYS: i64 = 180;
const DAY_MILLIS: i64 = 24 * 60 * 60 * 1000;
/// Prompts built again with a new marker when a ticket text holds the marker.
const MARKER_TRIES: usize = 3;
/// Why no estimate starts while the estimator agent is Codex.
const CODEX_HOLD: &str = "the estimator agent is Codex - Codex runs are not available yet";
/// Longest failure text kept.
const FAILURE_MAX: usize = 500;

mod build;
mod confirm;
mod split;

pub use build::{BudgetScan, OverBudget, over_budget_comment, over_budget_text};
pub use confirm::ConfirmInput;
pub use split::SplitInput;

fn label_of(key: &TicketKey) -> String {
    format!("{LABEL_PREFIX}{key}")
}

/// A person starts, confirms or splits an estimate; a run or session of an agent may not.
#[must_use]
pub fn needs_person() -> AppError {
    AppError::forbidden(
        "estimate-needs-person",
        "estimates stay with the person: do it in the app or in a terminal outside the run",
    )
}

fn running(key: &TicketKey) -> AppError {
    AppError::conflict(
        "estimate-running",
        format!("an estimate of {key} is running already"),
    )
}

fn not_possible(message: impl Into<String>) -> AppError {
    AppError::conflict("estimate-not-possible", message)
}

fn not_ready() -> AppError {
    AppError::conflict(
        "estimate-not-ready",
        "the estimate is running or belongs to an older plan",
    )
}

fn not_found(key: &str) -> AppError {
    AppError::not_found("estimate-not-found", format!("{key} has no estimate yet"))
}

/// The call of an estimate run: the settings of the estimator.
fn answer_model(config: &DispatcherConfig) -> AnswerModel {
    let settings = &config.estimator;
    AnswerModel {
        agent: settings.agent,
        model: settings.model.clone(),
        effort: settings.effort.clone(),
        timeout: Duration::from_secs(u64::try_from(settings.timeout_minutes).unwrap_or(0) * 60),
    }
}

/// The time limit of the profile a level builds with; the default profile when it has none.
fn level_timeout(config: &DispatcherConfig, level: Level) -> i64 {
    config
        .levels
        .get(level)
        .and_then(|name| config.profile(name))
        .or_else(|| config.profile(&config.default_profile))
        .map_or(estimate::MINUTES_MAX, |profile| profile.timeout_minutes)
}

/// The text of a field that is text; anything else is no field.
fn text<'a>(map: &'a Map<String, Value>, name: &str) -> Option<&'a str> {
    map.get(name).and_then(Value::as_str)
}

/// Reads the answer of the model: the JSON object in its text, typed field by field.
fn parse_answer(answer: &str) -> Result<EstimateAnswer, EstimateError> {
    let object = estimate::answer_object(answer)?;
    let value: Value = serde_json::from_str(object).map_err(|_| EstimateError::NotObject)?;
    let map = value.as_object().ok_or(EstimateError::NotObject)?;
    let split: Vec<SplitFields<'_>> = match map.get("split") {
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_object()
                    .map_or_else(SplitFields::default, |part| SplitFields {
                        title: text(part, "title"),
                        description: text(part, "description"),
                        acceptance: text(part, "acceptance"),
                    })
            })
            .collect(),
        _ => Vec::new(),
    };
    estimate::read_answer(&EstimateFields {
        minutes: map.get("minutes").and_then(Value::as_i64),
        level: text(map, "level"),
        mode: text(map, "mode"),
        reason: text(map, "reason"),
        split,
    })
}

/// The parts of a split as the JSON text the row stores; none when there is no split.
fn split_json(parts: &[TicketDraft]) -> Option<String> {
    if parts.is_empty() {
        return None;
    }
    let items: Vec<Value> = parts
        .iter()
        .map(|part| {
            json!({
                "title": part.title,
                "description": part.description,
                "acceptance": part.acceptance,
            })
        })
        .collect();
    serde_json::to_string(&items).ok()
}

fn failed(code: &str, message: &str) -> (EstimateState, EstimateValues) {
    let failure: String = format!("{code}: {message}")
        .chars()
        .take(FAILURE_MAX)
        .collect();
    (
        EstimateState::Failed,
        EstimateValues {
            failure: Some(failure),
            source: Some(EstimateSource::Fallback),
            ..EstimateValues::default()
        },
    )
}

/// Everything the estimate runs work with.
pub struct EstimateParts {
    pub answers: Arc<AnswerRuns>,
    pub repository: Arc<dyn EstimateRepository>,
    pub tickets: Arc<TicketService>,
    pub candidates: Arc<Candidates>,
    pub runs: Arc<RunService>,
    pub config: Arc<DispatcherConfigService>,
    pub budgets: Arc<BudgetService>,
    pub log: Arc<DispatchLog>,
    pub clock: Arc<dyn Clock>,
    pub signal: ChangeSignal,
}

pub struct EstimateService {
    parts: EstimateParts,
    /// The reason the last start was held, so the log names it once.
    held: Mutex<Option<String>>,
}

impl std::fmt::Debug for EstimateService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EstimateService").finish_non_exhaustive()
    }
}

impl EstimateService {
    #[must_use]
    pub fn new(parts: EstimateParts) -> Arc<Self> {
        Arc::new(Self {
            parts,
            held: Mutex::default(),
        })
    }

    /// The estimate of a ticket; never writes.
    pub async fn read(&self, key: &str) -> Result<TicketEstimate, AppError> {
        let detail = self.parts.tickets.get(key).await?;
        let record = detail.view.ticket.record();
        self.parts
            .repository
            .get(record.id)
            .await?
            .ok_or_else(|| not_found(&record.key.to_string()))
    }

    /// Starts an estimate by hand; only a reached budget holds it back, like any other run.
    pub async fn start_manual(&self, key: &str) -> Result<TicketEstimate, AppError> {
        let config = self.parts.config.get().await?.config;
        let detail = self.parts.tickets.get(key).await?;
        let record = detail.view.ticket.record();
        if !config.estimator.enabled {
            return Err(not_possible("the estimator is switched off"));
        }
        if record.status != TicketStatus::Planned {
            return Err(not_possible(format!(
                "{} is {} - only planned tickets are estimated",
                record.key,
                record.status.as_str()
            )));
        }
        if record.plan.trim().is_empty() {
            return Err(not_possible(format!("{} has no plan yet", record.key)));
        }
        let holds = self.parts.budgets.holds(self.parts.clock.now()).await?;
        if let Some(reason) = holds.refusal(record.key.project().as_str()) {
            return Err(budget_reached(reason.to_owned()));
        }
        // a finished run waiting for its settle must not block the new one
        self.settle_rows().await?;
        self.begin(record, &config).await
    }

    /// Starts the run for a ticket and records it as the running estimate.
    async fn begin(
        &self,
        record: &TicketRecord,
        config: &DispatcherConfig,
    ) -> Result<TicketEstimate, AppError> {
        let now = self.parts.clock.now();
        let past = self
            .parts
            .repository
            .recent(
                record.key.project().as_str(),
                since(now),
                i64::try_from(estimate::PAST_MAX).unwrap_or(i64::MAX),
            )
            .await?;
        let prompt = Self::prompt(record, &past)?;
        let hash = estimate::plan_hash(&record.plan, &record.acceptance, record.title.as_str());
        let run = self
            .parts
            .answers
            .start_with(
                &label_of(&record.key),
                prompt,
                running(&record.key),
                &answer_model(config),
            )
            .await?;
        let start = EstimateStart {
            ticket: record.id,
            run: run.id(),
            plan_hash: hash,
            at: now,
        };
        let started = match self.parts.repository.start(&start).await {
            Ok(started) => started,
            Err(error) => {
                self.parts.answers.cancel(run.id()).await.ok();
                return Err(error);
            }
        };
        let Some(change) = started else {
            // another run holds the row; this one has no place
            self.parts.answers.cancel(run.id()).await.ok();
            return Err(running(&record.key));
        };
        self.parts.signal.notify(&change);
        self.parts
            .repository
            .get(record.id)
            .await?
            .ok_or_else(|| not_found(&record.key.to_string()))
    }

    /// The prompt of a ticket; a marker found in a ticket text is replaced by a new one.
    fn prompt(record: &TicketRecord, past: &[estimate::PastTicket]) -> Result<String, AppError> {
        let key = record.key.to_string();
        let ticket = PromptTicket {
            key: &key,
            priority: record.priority,
            labels: &record.labels,
            title: record.title.as_str(),
            description: &record.description,
            acceptance: &record.acceptance,
            plan: &record.plan,
        };
        for _ in 0..MARKER_TRIES {
            match estimate::prompt(&ticket, past, &new_marker()?) {
                Err(EstimateError::MarkerInText) => {}
                other => {
                    return other.map_err(|error| {
                        AppError::invalid("estimate-prompt-invalid", error.to_string())
                    });
                }
            }
        }
        Err(not_possible(format!(
            "a text of {key} holds the marker of the prompt"
        )))
    }

    /// Writes the result of every finished estimate run once; the messages name rows that failed.
    pub async fn settle_rows(&self) -> Result<Vec<String>, AppError> {
        Ok(self.settle_all().await?.0)
    }

    /// Settles what is finished; the messages name the failures, the count the runs still going.
    async fn settle_all(&self) -> Result<(Vec<String>, usize), AppError> {
        // a row whose run is gone waits for nobody
        let (_, lost) = failed("estimate-run-failed", "the run is gone");
        let now = self.parts.clock.now();
        for change in self.parts.repository.fail_runless(&lost, now).await? {
            self.parts.signal.notify(&change);
        }
        let rows = self.parts.repository.running().await?;
        if rows.is_empty() {
            return Ok((Vec::new(), 0));
        }
        let config = self.parts.config.get().await?.config;
        let mut problems = Vec::new();
        let mut waiting = 0;
        for row in rows {
            match self.settle_row(&row, &config).await {
                Ok(true) => waiting += 1,
                Ok(false) => {}
                Err(error) => problems.push(format!("estimate {}: {}", row.key, error.message())),
            }
        }
        Ok((problems, waiting))
    }

    /// Settles one row; `true` while its run still goes.
    async fn settle_row(
        &self,
        row: &RunningEstimate,
        config: &DispatcherConfig,
    ) -> Result<bool, AppError> {
        let Some(run_id) = row.estimate.run else {
            return Ok(false);
        };
        let run = match self.parts.runs.get(run_id).await {
            Ok(run) => run,
            Err(error) if error.code() == "run-not-found" => {
                self.write(
                    row,
                    run_id,
                    failed("estimate-run-failed", "the run is gone"),
                )
                .await?;
                return Ok(false);
            }
            Err(error) => return Err(error),
        };
        let settled = match self.parts.answers.answer(&run).await? {
            AnswerState::Running => return Ok(true),
            AnswerState::Cancelled => failed("estimate-run-cancelled", "the run was cancelled"),
            AnswerState::Failed(failure) => {
                // an error result of Claude is a failed run, not a bad answer
                let by_run =
                    failure.kind == AnswerFailureKind::Run || failure.message == ERROR_RESULT;
                let code = if by_run {
                    "estimate-run-failed"
                } else {
                    "estimate-answer-invalid"
                };
                failed(code, &failure.message)
            }
            AnswerState::Answer(answer) => match parse_answer(&answer) {
                Ok(answer) => self.proposal(&row.project, &answer, config).await?,
                Err(error) => failed("estimate-answer-invalid", &error.to_string()),
            },
        };
        self.write(row, run_id, settled).await?;
        Ok(false)
    }

    /// The budget of minutes at a level: it comes from similar finished tickets.
    async fn budget_of(
        &self,
        project: &str,
        minutes: i64,
        level: Level,
        config: &DispatcherConfig,
    ) -> Result<EstimateBudget, AppError> {
        let similar = self
            .parts
            .repository
            .similar_minutes(
                project,
                level,
                since(self.parts.clock.now()),
                i64::try_from(SIMILAR_ROWS_MAX).unwrap_or(i64::MAX),
            )
            .await?;
        Ok(estimate::budget(&BudgetInput {
            minutes,
            similar: &similar,
            buffer_percent: config.estimator.buffer_percent,
            similar_min: config.estimator.similar_min,
            timeout_minutes: level_timeout(config, level),
        }))
    }

    /// The proposal an answer makes.
    async fn proposal(
        &self,
        project: &str,
        answer: &EstimateAnswer,
        config: &DispatcherConfig,
    ) -> Result<(EstimateState, EstimateValues), AppError> {
        let budget = self
            .budget_of(project, answer.minutes, answer.level, config)
            .await?;
        Ok((
            EstimateState::Proposed,
            EstimateValues {
                minutes: Some(answer.minutes),
                proposed_level: Some(answer.level),
                proposed_mode: Some(answer.mode),
                reason: Some(answer.reason.clone()).filter(|reason| !reason.is_empty()),
                split: split_json(&answer.split),
                similar_count: Some(budget.similar_count),
                similar_minutes: budget.similar_minutes,
                budget_minutes: Some(budget.budget_minutes),
                source: Some(EstimateSource::Model),
                ..EstimateValues::default()
            },
        ))
    }

    /// Writes the result when the row still waits for this run; a second writer finds it taken.
    async fn write(
        &self,
        row: &RunningEstimate,
        run: Id<Run>,
        (state, values): (EstimateState, EstimateValues),
    ) -> Result<(), AppError> {
        let at = self.parts.clock.now();
        if let Some(change) = self
            .parts
            .repository
            .settle(row.estimate.ticket, run, state, &values, at)
            .await?
        {
            self.parts.signal.notify(&change);
        }
        Ok(())
    }

    /// Marks the estimates of planned tickets whose plan changed since the estimate.
    async fn mark_stale(&self) -> Result<(), AppError> {
        let now = self.parts.clock.now();
        for row in self.parts.repository.finished_of_planned().await? {
            let hash = estimate::plan_hash(&row.plan, &row.acceptance, &row.title);
            if row.plan_hash == hash {
                continue;
            }
            if let Some(change) = self
                .parts
                .repository
                .mark_stale(row.ticket, &hash, now)
                .await?
            {
                self.parts.signal.notify(&change);
            }
        }
        Ok(())
    }

    /// Starts estimates for the ready tickets without a current one, up to the limit.
    async fn start_missing(
        &self,
        context: &PassContext,
        report: &mut PassReport,
        busy: usize,
        candidates: &[Candidate],
    ) -> Result<(), AppError> {
        let config = &context.config;
        // the caller checked the switch, so only a Codex estimator is left to hold
        if !estimator_runs(config) {
            self.hold(Some(CODEX_HOLD)).await;
            return Ok(());
        }
        let mut free = config
            .estimator
            .wip
            .saturating_sub(i64::try_from(busy).unwrap_or(i64::MAX));
        if free <= 0 {
            return Ok(());
        }
        // a ticket being planned must wait: its plan still changes
        let active = self.parts.runs.active().await?;
        let planning: HashSet<&str> = active
            .iter()
            .filter_map(Run::dispatch)
            .filter(|dispatch| dispatch.kind == RunKind::Plan)
            .filter_map(|dispatch| dispatch.subject_key.as_deref())
            .collect();
        // readiness names a missing estimate last and holds back a project whose budget is reached
        for candidate in candidates
            .iter()
            .filter(|candidate| candidate.not_ready == Some(NotReady::EstimateMissing))
        {
            if free <= 0 {
                break;
            }
            let record = candidate.view.ticket.record();
            if planning.contains(record.key.to_string().as_str()) {
                continue;
            }
            match self.begin(record, config).await {
                Ok(_) => {
                    self.hold(None).await;
                    free -= 1;
                    self.parts
                        .log
                        .info("estimate started", Some(&record.key.to_string()))
                        .await;
                }
                Err(error) if error.code() == "estimate-running" => {}
                Err(error) if error.code() == "dispatch-no-account" => break,
                Err(error) if error.code() == "codex-unavailable" => {
                    self.hold(Some(error.message())).await;
                    break;
                }
                Err(error) => {
                    report
                        .errors
                        .push(format!("{}: {}", record.key, error.message()));
                }
            }
        }
        Ok(())
    }

    /// Names a held start in the log once, until it starts again.
    async fn hold(&self, reason: Option<&str>) {
        let first = {
            let mut held = self.held.lock();
            let changed = held.as_deref() != reason;
            *held = reason.map(str::to_owned);
            changed
        };
        if let (true, Some(reason)) = (first, reason) {
            self.parts
                .log
                .write(
                    super::log::LogLevel::Warn,
                    &format!("estimates are not started: {reason}"),
                    None,
                    None,
                )
                .await;
        }
    }

    /// One step of the pass: settle, mark stale, confirm what nobody has to, then start.
    pub async fn run_pass(
        &self,
        context: &PassContext,
        report: &mut PassReport,
    ) -> Result<(), AppError> {
        // finished runs are settled while the dispatcher is idle too
        let (problems, busy) = self.settle_all().await?;
        report.errors.extend(problems);
        if !context.config.estimator.enabled {
            return Ok(());
        }
        self.mark_stale().await?;
        if context.idle.is_some() {
            return Ok(());
        }
        // one scan after the stale mark, so no proposal of an old plan is taken
        let candidates = self.parts.candidates.scan(&context.config, None).await?;
        self.confirm_unattended(&candidates, &context.config, report)
            .await?;
        self.start_missing(context, report, busy, &candidates).await
    }
}

/// The oldest time a finished ticket may have and still inform an estimate.
fn since(now: Timestamp) -> Timestamp {
    Timestamp::from_millis(now.as_millis().saturating_sub(SIMILAR_DAYS * DAY_MILLIS))
}

/// The pass step settling and starting estimate runs.
#[derive(Debug)]
pub struct StartEstimates(pub Arc<EstimateService>);

#[async_trait]
impl PassStep for StartEstimates {
    async fn run(&self, context: &PassContext, report: &mut PassReport) -> Result<(), AppError> {
        self.0.run_pass(context, report).await
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use nullradix_domain::EstimateMode;

    fn parsed(value: &Value) -> Result<EstimateAnswer, EstimateError> {
        parse_answer(&value.to_string())
    }

    #[test]
    fn an_answer_in_prose_and_fences_is_read() {
        let body =
            json!({"minutes": 25, "level": "medium", "mode": "team", "reason": "Two files."});
        let wrapped = format!("Sure:\n```json\n{body}\n```");
        let answer = parse_answer(&wrapped).unwrap();
        assert_eq!(
            (answer.minutes, answer.level, answer.mode),
            (25, Level::Medium, EstimateMode::Team)
        );
        assert_eq!(answer.reason, "Two files.");
        assert_eq!(answer.split, Vec::new());
    }

    #[test]
    fn minutes_must_be_a_whole_number() {
        let at = |minutes: Value| {
            parsed(&json!({"minutes": minutes, "level": "light", "mode": "single"}))
        };
        assert_eq!(at(json!(30)).unwrap().minutes, 30);
        assert_eq!(at(json!(9000)).unwrap().minutes, estimate::MINUTES_MAX);
        for wrong in [json!(2.5), json!("30"), json!(null)] {
            assert!(at(wrong).is_err());
        }
    }

    #[test]
    fn a_split_keeps_valid_parts_and_one_part_is_no_split() {
        let part = |title: &str| json!({"title": title, "description": "d", "acceptance": "- a"});
        let two = json!({"minutes": 90, "level": "strong", "mode": "single",
            "split": [part("Backend"), json!("junk"), part("Frontend")]});
        let answer = parsed(&two).unwrap();
        assert_eq!(answer.split.len(), 2);
        let stored = split_json(&answer.split).unwrap();
        assert!(stored.contains("Backend") && stored.contains("Frontend"));
        let one = json!({"minutes": 90, "level": "strong", "mode": "single",
            "split": [part("Backend")]});
        let answer = parsed(&one).unwrap();
        assert_eq!(answer.split, Vec::new());
        assert_eq!(split_json(&answer.split), None);
    }

    #[test]
    fn a_missing_object_or_field_fails_the_estimate() {
        assert_eq!(parse_answer("no json"), Err(EstimateError::NotObject));
        assert!(parsed(&json!({"minutes": 5, "level": "light"})).is_err());
        let (state, values) = failed("estimate-answer-invalid", "the mode is missing");
        assert_eq!(state, EstimateState::Failed);
        assert_eq!(values.source, Some(EstimateSource::Fallback));
        assert_eq!(
            values.failure.as_deref(),
            Some("estimate-answer-invalid: the mode is missing")
        );
    }

    #[test]
    fn the_budget_reads_the_profile_of_the_level() {
        let mut config = DispatcherConfig::default();
        config.levels = nullradix_domain::LevelProfiles::for_profiles(
            config.profiles.iter().map(|profile| profile.name.as_str()),
        );
        let small = config
            .profile("small")
            .map(|profile| profile.timeout_minutes);
        assert_eq!(Some(level_timeout(&config, Level::Light)), small);
        config.levels.set(Level::Light, None);
        let default = config
            .profile(&config.default_profile)
            .map(|profile| profile.timeout_minutes);
        assert_eq!(Some(level_timeout(&config, Level::Light)), default);
    }

    #[test]
    fn the_run_of_an_estimate_is_labelled_with_the_ticket() {
        let key = TicketKey::parse("ARC-7").unwrap();
        assert_eq!(label_of(&key), "estimate ARC-0007");
    }
}
