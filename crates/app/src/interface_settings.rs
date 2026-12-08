//! The interface settings row: read with a fallback per field, patched in one transaction.

use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;
use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::{
    Board, Column, DONE_ARCHIVE_DAYS_MAX, FieldError, Id, InterfacePatch, InterfaceSettings,
    SetupStep, Timestamp, folded_fit,
};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::{AppError, Change, ChangeSignal, Clock, FieldProblem};

/// Entity id of the row in the change feed; the feed takes only UUIDs.
pub const INTERFACE_FEED_ID: Uuid = Uuid::from_u128(0x6e75_6c6c_7261_6469_7800_6966_6163_6500);

/// What the row holds and which boards exist.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StoredInterface {
    /// The stored JSON; `None` until the first save.
    pub text: Option<String>,
    pub boards: BTreeSet<Id<Board>>,
}

/// The next stored text from the current one and the boards that exist.
pub type Edit<'a> =
    dyn Fn(Option<&str>, &BTreeSet<Id<Board>>) -> Result<String, AppError> + Send + Sync + 'a;

#[async_trait]
pub trait InterfaceSettingsRepository: Send + Sync {
    async fn read(&self) -> Result<StoredInterface, AppError>;
    /// Reads the row, writes what `edit` answers and records the change; none when it is equal.
    async fn edit(
        &self,
        edit: &Edit<'_>,
        at: Timestamp,
    ) -> Result<(StoredInterface, Option<Change>), AppError>;
}

/// The settings as they read now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceState {
    pub settings: InterfaceSettings,
    /// False while nothing was ever saved.
    pub saved: bool,
}

/// A token or an agent tried to turn the usage on; only the person in the app may.
#[must_use]
pub fn usage_needs_person() -> AppError {
    AppError::forbidden(
        "claude-usage-needs-person",
        "only the person in the app can turn the Claude usage on; tokens may only turn it off",
    )
}

fn settings_invalid(fields: Vec<FieldProblem>) -> AppError {
    AppError::invalid("settings-invalid", "the interface settings are not valid")
        .with_fields(fields)
}

/// A present `null` is refused: a field is set or left out.
#[must_use]
pub fn null_refused(fields: &[&str]) -> AppError {
    settings_invalid(
        fields
            .iter()
            .map(|field| FieldProblem {
                field: (*field).to_owned(),
                message: String::from("must not be null; leave the field out to keep it"),
            })
            .collect(),
    )
}

fn refused(errors: Vec<FieldError>) -> AppError {
    settings_invalid(
        errors
            .into_iter()
            .map(|error| FieldProblem {
                field: error.field,
                message: error.message,
            })
            .collect(),
    )
}

fn choice<T: FromStr + Default>(map: &Map<String, Value>, key: &str) -> T {
    map.get(key)
        .and_then(Value::as_str)
        .and_then(|text| text.parse().ok())
        .unwrap_or_default()
}

fn flag(map: &Map<String, Value>, key: &str) -> bool {
    map.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// One board's entry, or `None` when it is not a fitting list of columns.
fn columns_of(value: &Value) -> Option<Vec<Column>> {
    let columns = value
        .as_array()?
        .iter()
        .map(|item| item.as_str()?.parse::<Column>().ok())
        .collect::<Option<Vec<_>>>()?;
    folded_fit(&columns).then_some(columns)
}

/// The stored steps: unknown ids and repeats are dropped, the order of the first of each stays.
fn steps_of(value: Option<&Value>) -> Vec<SetupStep> {
    let mut steps: Vec<SetupStep> = Vec::new();
    for step in value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| item.as_str()?.parse::<SetupStep>().ok())
    {
        if !steps.contains(&step) {
            steps.push(step);
        }
    }
    steps
}

/// Reads the stored object: an invalid field reads as default, folded lists of gone boards drop.
#[must_use]
pub fn parse_stored(text: &str, boards: &BTreeSet<Id<Board>>) -> InterfaceSettings {
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(text) else {
        return InterfaceSettings::default();
    };
    let folded_columns: BTreeMap<Id<Board>, Vec<Column>> = map
        .get("foldedColumns")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| {
            let board = Id::from_uuid(Uuid::parse_str(key).ok()?);
            boards
                .contains(&board)
                .then(|| Some((board, columns_of(value)?)))
                .flatten()
        })
        .collect();
    InterfaceSettings {
        density: choice(&map, "density"),
        font_scale: choice(&map, "fontScale"),
        hide_not_needed: flag(&map, "hideNotNeeded"),
        hide_in_planning: flag(&map, "hideInPlanning"),
        done_grouping: choice(&map, "doneGrouping"),
        done_archive_days: map
            .get("doneArchiveDays")
            .and_then(Value::as_u64)
            .and_then(|days| u32::try_from(days).ok())
            .filter(|days| *days <= DONE_ARCHIVE_DAYS_MAX)
            .unwrap_or(0),
        rail_hover: choice(&map, "railHover"),
        claude_usage: flag(&map, "claudeUsage"),
        setup_dismissed: flag(&map, "setupDismissed"),
        setup_skipped: steps_of(map.get("setupSkipped")),
        plugin_prompt_dismissed: flag(&map, "pluginPromptDismissed"),
        folded_columns,
    }
}

/// The settings as the stored JSON object.
#[must_use]
pub fn stored_json(settings: &InterfaceSettings) -> String {
    let folded: Map<String, Value> = settings
        .folded_columns
        .iter()
        .map(|(board, columns)| {
            let names: Vec<&str> = columns.iter().map(|column| column.as_str()).collect();
            (board.as_uuid().to_string(), json!(names))
        })
        .collect();
    let skipped: Vec<&str> = settings
        .setup_skipped
        .iter()
        .map(|step| step.as_str())
        .collect();
    json!({
        "density": settings.density.as_str(),
        "fontScale": settings.font_scale.as_str(),
        "hideNotNeeded": settings.hide_not_needed,
        "hideInPlanning": settings.hide_in_planning,
        "doneGrouping": settings.done_grouping.as_str(),
        "doneArchiveDays": settings.done_archive_days,
        "railHover": settings.rail_hover.as_str(),
        "claudeUsage": settings.claude_usage,
        "setupDismissed": settings.setup_dismissed,
        "setupSkipped": skipped,
        "pluginPromptDismissed": settings.plugin_prompt_dismissed,
        "foldedColumns": folded,
    })
    .to_string()
}

fn state_of(stored: &StoredInterface) -> InterfaceState {
    InterfaceState {
        settings: stored
            .text
            .as_deref()
            .map_or_else(InterfaceSettings::default, |text| {
                parse_stored(text, &stored.boards)
            }),
        saved: stored.text.is_some(),
    }
}

pub struct InterfaceSettingsService {
    repository: Arc<dyn InterfaceSettingsRepository>,
    clock: Arc<dyn Clock>,
    signal: ChangeSignal,
}

impl std::fmt::Debug for InterfaceSettingsService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InterfaceSettingsService")
            .finish_non_exhaustive()
    }
}

impl InterfaceSettingsService {
    #[must_use]
    pub fn new(
        repository: Arc<dyn InterfaceSettingsRepository>,
        clock: Arc<dyn Clock>,
        signal: ChangeSignal,
    ) -> Self {
        Self {
            repository,
            clock,
            signal,
        }
    }

    pub async fn get(&self) -> Result<InterfaceState, AppError> {
        Ok(state_of(&self.repository.read().await?))
    }

    /// Whether the person turned the Claude usage on; off until then.
    pub async fn claude_usage(&self) -> Result<bool, AppError> {
        Ok(self.get().await?.settings.claude_usage)
    }

    /// Applies the patch to what is stored right now, so two writers of different fields keep both.
    pub async fn patch(&self, patch: &InterfacePatch) -> Result<InterfaceState, AppError> {
        // nothing to save must not make the settings look saved
        if patch.is_empty() {
            return self.get().await;
        }
        let edit = |text: Option<&str>, boards: &BTreeSet<Id<Board>>| {
            let current = text.map_or_else(InterfaceSettings::default, |text| {
                parse_stored(text, boards)
            });
            let next = current.apply(patch, boards).map_err(refused)?;
            Ok(stored_json(&next))
        };
        let (stored, change) = self.repository.edit(&edit, self.clock.now()).await?;
        if let Some(change) = change {
            self.signal.notify(&change);
        }
        Ok(state_of(&stored))
    }
}

#[cfg(test)]
mod tests {
    use nullradix_domain::{Density, DoneGrouping, FontScale, RailHover};

    use super::*;

    fn board(value: u128) -> Id<Board> {
        Id::from_uuid(Uuid::from_u128(value))
    }

    fn known(boards: &[Id<Board>]) -> BTreeSet<Id<Board>> {
        boards.iter().copied().collect()
    }

    #[test]
    fn a_stored_object_reads_back_as_written() {
        let mut settings = InterfaceSettings {
            density: Density::Compact,
            font_scale: FontScale::Large,
            hide_not_needed: true,
            hide_in_planning: true,
            done_grouping: DoneGrouping::Spec,
            done_archive_days: 14,
            rail_hover: RailHover::Icons,
            claude_usage: true,
            setup_dismissed: true,
            setup_skipped: vec![SetupStep::Theme, SetupStep::Account],
            plugin_prompt_dismissed: true,
            ..InterfaceSettings::default()
        };
        settings
            .folded_columns
            .insert(board(1), vec![Column::Blocked, Column::Done]);
        let text = stored_json(&settings);
        assert_eq!(parse_stored(&text, &known(&[board(1)])), settings);
    }

    #[test]
    fn a_field_that_is_not_valid_reads_as_its_default() {
        let text = r#"{
            "density": "huge", "fontScale": 3, "hideNotNeeded": "yes", "hideInPlanning": true,
            "doneGrouping": "spec", "doneArchiveDays": 4000, "railHover": null,
            "claudeUsage": 1, "extra": "kept out"
        }"#;
        let read = parse_stored(text, &known(&[]));
        assert_eq!(read.density, Density::Comfortable);
        assert_eq!(read.font_scale, FontScale::Default);
        assert!(!read.hide_not_needed);
        assert!(
            read.hide_in_planning,
            "a valid field next to bad ones stays"
        );
        assert_eq!(read.done_grouping, DoneGrouping::Spec);
        assert_eq!(read.done_archive_days, 0);
        assert_eq!(read.rail_hover, RailHover::Liquid);
        assert!(!read.claude_usage);
        for junk in ["", "[]", "null", "7", "{"] {
            assert_eq!(
                parse_stored(junk, &known(&[])),
                InterfaceSettings::default(),
                "{junk}"
            );
        }
        for days in ["-1", "1.5", "366", "\"7\""] {
            let text = format!(r#"{{"doneArchiveDays": {days}}}"#);
            assert_eq!(
                parse_stored(&text, &known(&[])).done_archive_days,
                0,
                "{days}"
            );
        }
    }

    #[test]
    fn folded_entries_of_missing_boards_and_bad_lists_are_dropped() {
        let id = |value| board(value).as_uuid();
        let text = json!({ "foldedColumns": {
            id(1).to_string(): ["done"],
            id(2).to_string(): ["done"],
            id(3).to_string(): ["done", "done"],
            id(4).to_string(): ["sideways"],
            id(5).to_string(): "done",
            "not-a-board": ["done"],
        }})
        .to_string();
        let read = parse_stored(&text, &known(&[board(1), board(3), board(4), board(5)]));
        assert_eq!(
            read.folded_columns.keys().copied().collect::<Vec<_>>(),
            [board(1)]
        );
        assert_eq!(read.folded(board(3)), vec![Column::Done, Column::NotNeeded]);
    }

    #[test]
    fn stored_steps_drop_unknown_ids_and_repeats_and_keep_the_other_fields() {
        let text = json!({
            "density": "compact", "setupDismissed": true, "pluginPromptDismissed": true,
            "setupSkipped": ["theme", "sideways", "theme", 3, "account", "Account", "theme"],
        })
        .to_string();
        let read = parse_stored(&text, &known(&[]));
        assert_eq!(read.setup_skipped, [SetupStep::Theme, SetupStep::Account]);
        assert_eq!(read.density, Density::Compact);
        assert!(read.setup_dismissed && read.plugin_prompt_dismissed);
        for junk in [json!("theme"), json!({"a": 1}), json!(null), json!(5)] {
            let text = json!({ "setupSkipped": junk, "setupDismissed": true }).to_string();
            let read = parse_stored(&text, &known(&[]));
            assert!(read.setup_skipped.is_empty(), "{junk}");
            assert!(read.setup_dismissed, "{junk}");
        }
        for junk in [json!("yes"), json!(1), json!(null)] {
            let text = json!({ "setupDismissed": junk, "pluginPromptDismissed": junk }).to_string();
            let read = parse_stored(&text, &known(&[]));
            assert!(
                !read.setup_dismissed && !read.plugin_prompt_dismissed,
                "{junk}"
            );
        }
    }
}
