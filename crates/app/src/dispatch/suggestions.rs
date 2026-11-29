//! Suggestions for the dispatcher configuration: list, apply through the config save, hide.

use std::collections::HashSet;
use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::{
    FactsInput, InsufficientData, OPTIMIZER_DAYS, OPTIMIZER_MAX_RUNS, OptimizerBasis, OptimizerRun,
    PatchError, Suggestion, Timestamp, advise, apply_patch, collect_facts, dismissed_with,
    is_suggestion_id, parse_start_note,
};
use serde_json::Value;

use crate::auth::CommandRefusal;
use crate::dispatcher_config::{ConfigView, DispatcherConfigService};
use crate::{AppError, Clock};

const DAY_MS: i64 = 86_400_000;
/// Times a dismissal is tried again when another one wrote in between.
const DISMISS_TRIES: usize = 3;

/// A work run with the start comment the dispatcher wrote for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkRunRow {
    /// Its note is left to the service.
    pub run: OptimizerRun,
    pub start_comment: Option<String>,
}

/// The hidden suggestion ids and the version they were read at; none before the first write.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StoredDismissals {
    pub ids: Vec<String>,
    pub version: Option<i64>,
}

#[async_trait]
pub trait SuggestionRepository: Send + Sync {
    /// The newest work runs created in the range, at most `limit`, oldest first.
    async fn work_runs(
        &self,
        from: Timestamp,
        until: Timestamp,
        limit: u32,
    ) -> Result<Vec<WorkRunRow>, AppError>;
    async fn dismissed(&self) -> Result<StoredDismissals, AppError>;
    /// Writes the ids when they are still at `expected`; false when another write came first.
    async fn save_dismissed(
        &self,
        ids: &[String],
        expected: Option<i64>,
        at: Timestamp,
    ) -> Result<bool, AppError>;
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

/// Per rule of the configuration: the versions holding the same rule at its place.
fn same_rules(current: &str, versions: &[(String, String)]) -> Vec<HashSet<String>> {
    let rules = |content: &str| -> Vec<Value> {
        serde_json::from_str::<Value>(content)
            .ok()
            .and_then(|mut parsed| parsed.get_mut("rules").map(Value::take))
            .and_then(|rules| match rules {
                Value::Array(items) => Some(items),
                _ => None,
            })
            .unwrap_or_default()
    };
    let now = rules(current);
    let then: Vec<(&str, Vec<Value>)> = versions
        .iter()
        .map(|(hash, content)| (hash.as_str(), rules(content)))
        .collect();
    now.iter()
        .enumerate()
        .map(|(at, rule)| {
            then.iter()
                .filter(|(_, rules)| rules.get(at) == Some(rule))
                .map(|(hash, _)| (*hash).to_owned())
                .collect()
        })
        .collect()
}

pub struct SuggestionService {
    repository: Arc<dyn SuggestionRepository>,
    config: Arc<DispatcherConfigService>,
    clock: Arc<dyn Clock>,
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
    ) -> Self {
        Self {
            repository,
            config,
            clock,
        }
    }

    /// The suggestions for the configuration in force; reading never writes.
    pub async fn list(&self) -> Result<SuggestionList, AppError> {
        let view = self.config.get().await?;
        self.list_for(&view).await
    }

    async fn list_for(&self, view: &ConfigView) -> Result<SuggestionList, AppError> {
        let now = self.clock.now();
        let since = Timestamp::from_millis(now.as_millis().saturating_sub(OPTIMIZER_DAYS * DAY_MS));
        let until = Timestamp::from_millis(now.as_millis().saturating_add(60_000));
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
        let same_rule = same_rules(&fingerprint.content, &versions);
        let facts = collect_facts(&FactsInput {
            runs: &runs,
            config: &view.config,
            same_rule: &same_rule,
            since,
        });
        let advice = advise(&facts, &view.config, now);
        let hidden: HashSet<String> = self.repository.dismissed().await?.ids.into_iter().collect();
        let (dismissed, suggestions) = advice
            .suggestions
            .into_iter()
            .partition(|suggestion| hidden.contains(&suggestion.id));
        Ok(SuggestionList {
            config_hash: view.hash.clone(),
            basis: facts.basis,
            suggestions,
            dismissed,
            insufficient: advice.insufficient,
        })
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
        for _ in 0..DISMISS_TRIES {
            let stored = self.repository.dismissed().await?;
            let ids = dismissed_with(stored.ids.clone(), id, hidden);
            if ids == stored.ids
                || self
                    .repository
                    .save_dismissed(&ids, stored.version, self.clock.now())
                    .await?
            {
                return self.list().await;
            }
        }
        Err(AppError::conflict(
            "version-conflict",
            "the hidden suggestions kept changing, try again",
        ))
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
            (String::from("h3"), String::from("not json")),
        ];
        let same = same_rules(current, &versions);
        assert_eq!(same.len(), 2);
        assert_eq!(same[0], HashSet::from([String::from("h1")]));
        assert!(same[1].is_empty());
    }
}
