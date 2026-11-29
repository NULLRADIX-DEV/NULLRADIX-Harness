//! Suggestions for the dispatcher configuration: list, apply through the config save, hide.

use std::collections::HashSet;
use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::{
    Advice, FactsInput, InsufficientData, OPTIMIZER_DAYS, OPTIMIZER_MAX_RUNS, OptimizerBasis,
    OptimizerRun, PatchError, Suggestion, Timestamp, advise, apply_patch, collect_facts,
    is_suggestion_id, parse_start_note,
};
use parking_lot::Mutex;
use serde_json::Value;

use crate::auth::CommandRefusal;
use crate::dispatcher_config::{ConfigView, DispatcherConfigService};
use crate::{AppError, Change, ChangeSignal, Clock};

const DAY_MS: i64 = 86_400_000;

/// Entity id of the hidden suggestions in the change feed: it takes only UUIDs.
pub const DISMISSED_FEED_ID: uuid::Uuid =
    uuid::Uuid::from_u128(0x6e75_6c6c_7261_6469_7800_6869_6465_0000);

/// A work run with the start comment the dispatcher wrote for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkRunRow {
    /// Its note is left to the service.
    pub run: OptimizerRun,
    pub start_comment: Option<String>,
}

/// A cheap summary of the work runs in a range; a new mark means the facts may have changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunsMark {
    pub count: i64,
    pub newest: i64,
    /// Sum of the row versions; every settle of a run bumps its version.
    pub versions: i64,
}

#[async_trait]
pub trait SuggestionRepository: Send + Sync {
    /// Summary of the work runs created in the range.
    async fn runs_mark(&self, from: Timestamp, until: Timestamp) -> Result<RunsMark, AppError>;
    /// The newest work runs created in the range, at most `limit`, oldest first.
    async fn work_runs(
        &self,
        from: Timestamp,
        until: Timestamp,
        limit: u32,
    ) -> Result<Vec<WorkRunRow>, AppError>;
    /// The hidden suggestion ids, oldest first.
    async fn dismissed(&self) -> Result<Vec<String>, AppError>;
    /// Hides or shows the id in one write; none when the list stays as it was.
    async fn set_dismissed(
        &self,
        id: &str,
        hidden: bool,
        at: Timestamp,
    ) -> Result<Option<Change>, AppError>;
}

#[derive(Debug, Clone, PartialEq)]
pub struct SuggestionList {
    /// Hash of the configuration the list was worked out on; applying needs it back.
    pub config_hash: String,
    pub basis: OptimizerBasis,
    pub suggestions: Vec<Suggestion>,
    pub dismissed: Vec<Suggestion>,
    pub insufficient: Vec<InsufficientData>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Applied {
    pub config: ConfigView,
    pub list: SuggestionList,
}

/// Hiding is a setting of the person; tokens and agents get this.
#[must_use]
pub fn needs_person() -> AppError {
    AppError::forbidden(
        "suggestion-needs-person",
        "only the person in the app can hide or show suggestions",
    )
}

fn bad_id(id: &str) -> AppError {
    AppError::invalid(
        "suggestion-id-invalid",
        format!("{id} is no suggestion id, which has 16 lower-case hex characters"),
    )
}

fn not_found(id: &str) -> AppError {
    AppError::not_found(
        "suggestion-not-found",
        format!("there is no suggestion {id} any more"),
    )
}

fn config_changed() -> AppError {
    AppError::conflict(
        "suggestion-config-changed",
        "the dispatcher configuration changed since the suggestions were worked out, reload them",
    )
}

/// A stored configuration without a readable list of rules.
#[derive(Debug, thiserror::Error)]
#[error("the stored dispatcher configuration {hash} has no readable rules")]
struct CorruptVersion {
    hash: String,
}

fn rules_of(hash: &str, content: &str) -> Result<Vec<Value>, AppError> {
    let corrupt = || {
        AppError::internal(CorruptVersion {
            hash: hash.to_owned(),
        })
    };
    let mut parsed: Value = serde_json::from_str(content).map_err(|_| corrupt())?;
    match parsed.get_mut("rules").map(Value::take) {
        Some(Value::Array(items)) => Ok(items),
        _ => Err(corrupt()),
    }
}

/// Per rule of the configuration: the versions holding the same rule at its place.
fn same_rules(
    current: &str,
    versions: &[(String, String)],
) -> Result<Vec<HashSet<String>>, AppError> {
    let now = rules_of("in force", current)?;
    let then = versions
        .iter()
        .map(|(hash, content)| Ok((hash.as_str(), rules_of(hash, content)?)))
        .collect::<Result<Vec<_>, AppError>>()?;
    Ok(now
        .iter()
        .enumerate()
        .map(|(at, rule)| {
            then.iter()
                .filter(|(_, rules)| rules.get(at) == Some(rule))
                .map(|(hash, _)| (*hash).to_owned())
                .collect()
        })
        .collect())
}

/// What the advice was worked out from; the same key gives the same advice.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AdviceKey {
    config_hash: String,
    /// The window and the unused check move with the day.
    day: i64,
    runs: RunsMark,
}

#[derive(Debug, Clone)]
struct Worked {
    basis: OptimizerBasis,
    advice: Advice,
}

pub struct SuggestionService {
    repository: Arc<dyn SuggestionRepository>,
    config: Arc<DispatcherConfigService>,
    clock: Arc<dyn Clock>,
    signal: ChangeSignal,
    /// The last advice; reading the runs again only pays off once their mark moves.
    worked: Mutex<Option<(AdviceKey, Arc<Worked>)>>,
}

impl std::fmt::Debug for SuggestionService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SuggestionService").finish_non_exhaustive()
    }
}

impl SuggestionService {
    #[must_use]
    pub fn new(
        repository: Arc<dyn SuggestionRepository>,
        config: Arc<DispatcherConfigService>,
        clock: Arc<dyn Clock>,
        signal: ChangeSignal,
    ) -> Self {
        Self {
            repository,
            config,
            clock,
            signal,
            worked: Mutex::new(None),
        }
    }

    /// The suggestions for the configuration in force; reading never writes.
    pub async fn list(&self) -> Result<SuggestionList, AppError> {
        let view = self.config.get().await?;
        self.list_for(&view).await
    }

    async fn list_for(&self, view: &ConfigView) -> Result<SuggestionList, AppError> {
        let worked = self.worked(view).await?;
        let hidden: HashSet<String> = self.repository.dismissed().await?.into_iter().collect();
        let (dismissed, suggestions) = worked
            .advice
            .suggestions
            .iter()
            .cloned()
            .partition(|suggestion| hidden.contains(&suggestion.id));
        Ok(SuggestionList {
            config_hash: view.hash.clone(),
            basis: worked.basis.clone(),
            suggestions,
            dismissed,
            insufficient: worked.advice.insufficient.clone(),
        })
    }

    /// The advice for the configuration, worked out again only when the runs or the day moved.
    async fn worked(&self, view: &ConfigView) -> Result<Arc<Worked>, AppError> {
        let now = self.clock.now();
        let day = now.as_millis().div_euclid(DAY_MS);
        // the last OPTIMIZER_DAYS UTC days, today among them
        let today = Timestamp::from_millis(day.saturating_mul(DAY_MS));
        let since = Timestamp::from_millis((day + 1 - OPTIMIZER_DAYS).saturating_mul(DAY_MS));
        let until = Timestamp::from_millis((day + 1).saturating_mul(DAY_MS));
        let key = AdviceKey {
            config_hash: view.hash.clone(),
            day,
            runs: self.repository.runs_mark(since, until).await?,
        };
        if let Some((known, worked)) = self.worked.lock().as_ref()
            && *known == key
        {
            return Ok(worked.clone());
        }
        let runs: Vec<OptimizerRun> = self
            .repository
            .work_runs(since, until, OPTIMIZER_MAX_RUNS)
            .await?
            .into_iter()
            .map(|row| {
                let mut run = row.run;
                run.note = row
                    .start_comment
                    .as_deref()
                    .and_then(|body| parse_start_note(body, &run.profile));
                run
            })
            .collect();
        let versions: Vec<(String, String)> = self
            .config
            .versions()
            .await?
            .into_iter()
            .map(|version| (version.hash, version.content))
            .collect();
        let fingerprint = view.config.fingerprint();
        let same_rule = same_rules(&fingerprint.content, &versions)?;
        let facts = collect_facts(&FactsInput {
            runs: &runs,
            config: &view.config,
            same_rule: &same_rule,
            since,
        });
        let worked = Arc::new(Worked {
            advice: advise(&facts, &view.config, today),
            basis: facts.basis,
        });
        *self.worked.lock() = Some((key, worked.clone()));
        Ok(worked)
    }

    /// Saves the change of a suggestion like a configuration save with the same refusal.
    pub async fn apply(
        &self,
        id: &str,
        config_hash: &str,
        commands: Option<CommandRefusal>,
    ) -> Result<Applied, AppError> {
        if !is_suggestion_id(id) {
            return Err(bad_id(id));
        }
        let view = self.config.get().await?;
        if view.hash != config_hash {
            return Err(config_changed());
        }
        let list = self.list_for(&view).await?;
        let suggestion = list
            .suggestions
            .iter()
            .chain(&list.dismissed)
            .find(|suggestion| suggestion.id == id)
            .ok_or_else(|| not_found(id))?;
        let patch = suggestion.patch.as_ref().ok_or_else(|| {
            AppError::invalid(
                "suggestion-is-hint",
                "the suggestion is a hint and changes nothing",
            )
        })?;
        let draft = apply_patch(&view.config, patch).map_err(|error| match error {
            PatchError::Changed(_) | PatchError::Missing(_) | PatchError::WrongValue(_) => {
                config_changed()
            }
        })?;
        let config = self.config.update(draft, view.version, commands).await?;
        let list = self.list_for(&config).await?;
        Ok(Applied { config, list })
    }

    /// Hides a suggestion, or shows it again.
    pub async fn dismiss(&self, id: &str, hidden: bool) -> Result<SuggestionList, AppError> {
        if !is_suggestion_id(id) {
            return Err(bad_id(id));
        }
        if let Some(change) = self
            .repository
            .set_dismissed(id, hidden, self.clock.now())
            .await?
        {
            self.signal.notify(&change);
        }
        self.list().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_match_by_place_and_content_whatever_the_key_order() {
        let current =
            r#"{"rules":[{"profile":"small","when":{"labels":["a"]}},{"profile":"large"}]}"#;
        let versions = vec![
            (
                String::from("h1"),
                String::from(r#"{"rules":[{"when":{"labels":["a"]},"profile":"small"}]}"#),
            ),
            (
                String::from("h2"),
                String::from(r#"{"rules":[{"profile":"large"},{"profile":"small"}]}"#),
            ),
        ];
        let same = same_rules(current, &versions).unwrap();
        assert_eq!(same.len(), 2);
        assert_eq!(same[0], HashSet::from([String::from("h1")]));
        assert_eq!(same[1].len(), 0);
    }

    #[test]
    fn a_stored_version_without_readable_rules_is_corrupt() {
        let current = r#"{"rules":[]}"#;
        for content in ["not json", r#"{"profiles":[]}"#, r#"{"rules":{}}"#] {
            let versions = vec![(String::from("h9"), content.to_owned())];
            let error = same_rules(current, &versions).unwrap_err();
            assert_eq!(error.kind(), crate::ErrorKind::Internal, "{content}");
            assert!(format!("{error:?}").contains("h9"), "{error:?}");
        }
    }
}
