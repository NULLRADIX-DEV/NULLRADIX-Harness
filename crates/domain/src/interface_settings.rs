//! The interface settings of the installation: how the app looks and which view choices it keeps.

use std::collections::{BTreeMap, BTreeSet};

use strum::{EnumIter, EnumString, IntoStaticStr};

use crate::theme::FieldError;
use crate::{Board, Column, Id};

/// Most columns one board keeps folded; the board has eight.
pub const FOLDED_COLUMNS_MAX: usize = 8;

/// Most steps of the first start guide a person can skip; the guide has five.
const SETUP_SKIPPED_MAX: usize = 5;

/// Most days a done card stays before it is archived; 0 never archives.
pub const DONE_ARCHIVE_DAYS_MAX: u32 = 365;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, IntoStaticStr, EnumString, EnumIter)]
#[strum(serialize_all = "kebab-case")]
pub enum Density {
    #[default]
    Comfortable,
    Compact,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, IntoStaticStr, EnumString, EnumIter)]
#[strum(serialize_all = "kebab-case")]
pub enum FontScale {
    Small,
    #[default]
    Default,
    Large,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, IntoStaticStr, EnumString, EnumIter)]
#[strum(serialize_all = "kebab-case")]
pub enum DoneGrouping {
    #[default]
    Time,
    Spec,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, IntoStaticStr, EnumString, EnumIter)]
#[strum(serialize_all = "kebab-case")]
pub enum RailHover {
    #[default]
    Liquid,
    Icons,
}

/// A step of the first start guide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString, EnumIter)]
#[strum(serialize_all = "kebab-case")]
pub enum SetupStep {
    Account,
    Plugin,
    Board,
    Repository,
    Theme,
}

macro_rules! as_str {
    ($($kind:ty),*) => {$(
        impl $kind {
            #[must_use]
            pub fn as_str(self) -> &'static str {
                self.into()
            }
        }
    )*};
}

as_str!(Density, FontScale, DoneGrouping, RailHover, SetupStep);

/// Columns a board folds until its own choice is saved.
pub const FOLDED_BY_DEFAULT: [Column; 2] = [Column::Done, Column::NotNeeded];

/// Every interface choice, with the defaults filled in.
#[allow(
    clippy::struct_excessive_bools,
    reason = "one switch per stored setting"
)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InterfaceSettings {
    pub density: Density,
    pub font_scale: FontScale,
    pub hide_not_needed: bool,
    pub hide_in_planning: bool,
    pub done_grouping: DoneGrouping,
    pub done_archive_days: u32,
    pub rail_hover: RailHover,
    pub claude_usage: bool,
    /// The first start guide is hidden.
    pub setup_dismissed: bool,
    /// Guide steps the person skipped, each once, in the order given.
    pub setup_skipped: Vec<SetupStep>,
    /// The plugin prompt is never shown again.
    pub plugin_prompt_dismissed: bool,
    /// Boards that saved their own folded columns; the others fold [`FOLDED_BY_DEFAULT`].
    pub folded_columns: BTreeMap<Id<Board>, Vec<Column>>,
}

/// A partial update: only the fields that are set change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InterfacePatch {
    pub density: Option<Density>,
    pub font_scale: Option<FontScale>,
    pub hide_not_needed: Option<bool>,
    pub hide_in_planning: Option<bool>,
    pub done_grouping: Option<DoneGrouping>,
    /// Checked against 0 to [`DONE_ARCHIVE_DAYS_MAX`] when applied.
    pub done_archive_days: Option<i64>,
    pub rail_hover: Option<RailHover>,
    pub claude_usage: Option<bool>,
    pub setup_dismissed: Option<bool>,
    /// Step ids as sent; replaces the whole list once each is known, unique and at most five.
    pub setup_skipped: Option<Vec<String>>,
    pub plugin_prompt_dismissed: Option<bool>,
    /// The boards named here replace their folded columns; the others stay.
    pub folded_columns: Option<BTreeMap<Id<Board>, Vec<Column>>>,
}

impl InterfacePatch {
    /// Whether the patch names no field at all, so applying it changes nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.density.is_none()
            && self.font_scale.is_none()
            && self.hide_not_needed.is_none()
            && self.hide_in_planning.is_none()
            && self.done_grouping.is_none()
            && self.done_archive_days.is_none()
            && self.rail_hover.is_none()
            && self.claude_usage.is_none()
            && self.setup_dismissed.is_none()
            && self.setup_skipped.is_none()
            && self.plugin_prompt_dismissed.is_none()
            && self.folded_columns.as_ref().is_none_or(BTreeMap::is_empty)
    }
}

/// The columns a board may keep folded: known, each once, at most [`FOLDED_COLUMNS_MAX`].
#[must_use]
pub fn folded_fit(columns: &[Column]) -> bool {
    columns.len() <= FOLDED_COLUMNS_MAX
        && columns
            .iter()
            .enumerate()
            .all(|(at, column)| !columns[..at].contains(column))
}

/// The steps for the ids sent: each id known, each step once, at most [`SETUP_SKIPPED_MAX`].
pub(crate) fn parse_setup_skipped(ids: &[String]) -> Result<Vec<SetupStep>, FieldError> {
    let refuse = |message: String| FieldError::new("setupSkipped", message);
    if ids.len() > SETUP_SKIPPED_MAX {
        return Err(refuse(format!(
            "skip at most {SETUP_SKIPPED_MAX} steps, each once"
        )));
    }
    let mut steps: Vec<SetupStep> = Vec::with_capacity(ids.len());
    for id in ids {
        let step = id
            .parse::<SetupStep>()
            .map_err(|_| refuse(format!("`{}` is not a step of the guide", clip_id(id))))?;
        if steps.contains(&step) {
            return Err(refuse(format!("`{}` is listed twice", step.as_str())));
        }
        steps.push(step);
    }
    Ok(steps)
}

/// An id shortened for a message, so a huge value does not fill the answer.
fn clip_id(id: &str) -> String {
    id.chars().take(32).collect()
}

impl InterfaceSettings {
    /// The columns this board shows folded.
    #[must_use]
    pub fn folded(&self, board: Id<Board>) -> Vec<Column> {
        self.folded_columns
            .get(&board)
            .cloned()
            .unwrap_or_else(|| FOLDED_BY_DEFAULT.to_vec())
    }

    /// Forgets the folded columns of boards that no longer exist.
    #[must_use]
    pub fn on_boards(mut self, boards: &BTreeSet<Id<Board>>) -> Self {
        self.folded_columns
            .retain(|board, _| boards.contains(board));
        self
    }

    /// The settings after the patch, or every refused field.
    pub fn apply(
        &self,
        patch: &InterfacePatch,
        boards: &BTreeSet<Id<Board>>,
    ) -> Result<Self, Vec<FieldError>> {
        let mut next = self.clone().on_boards(boards);
        let mut errors = Vec::new();
        if let Some(density) = patch.density {
            next.density = density;
        }
        if let Some(scale) = patch.font_scale {
            next.font_scale = scale;
        }
        if let Some(hide) = patch.hide_not_needed {
            next.hide_not_needed = hide;
        }
        if let Some(hide) = patch.hide_in_planning {
            next.hide_in_planning = hide;
        }
        if let Some(grouping) = patch.done_grouping {
            next.done_grouping = grouping;
        }
        if let Some(days) = patch.done_archive_days {
            match u32::try_from(days) {
                Ok(days) if days <= DONE_ARCHIVE_DAYS_MAX => next.done_archive_days = days,
                _ => errors.push(FieldError::new(
                    "doneArchiveDays",
                    format!("must be between 0 and {DONE_ARCHIVE_DAYS_MAX}"),
                )),
            }
        }
        if let Some(hover) = patch.rail_hover {
            next.rail_hover = hover;
        }
        if let Some(usage) = patch.claude_usage {
            next.claude_usage = usage;
        }
        if let Some(dismissed) = patch.setup_dismissed {
            next.setup_dismissed = dismissed;
        }
        if let Some(ids) = &patch.setup_skipped {
            match parse_setup_skipped(ids) {
                Ok(steps) => next.setup_skipped = steps,
                Err(error) => errors.push(error),
            }
        }
        if let Some(dismissed) = patch.plugin_prompt_dismissed {
            next.plugin_prompt_dismissed = dismissed;
        }
        for (board, columns) in patch.folded_columns.iter().flatten() {
            if !boards.contains(board) {
                errors.push(FieldError::new(
                    "foldedColumns",
                    format!("board {} does not exist", board.as_uuid()),
                ));
            } else if !folded_fit(columns) {
                errors.push(FieldError::new(
                    "foldedColumns",
                    format!(
                        "a board folds each column once and at most {FOLDED_COLUMNS_MAX} columns"
                    ),
                ));
            } else {
                next.folded_columns.insert(*board, columns.clone());
            }
        }
        if errors.is_empty() {
            Ok(next)
        } else {
            Err(errors)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(value: u128) -> Id<Board> {
        Id::from_uuid(uuid::Uuid::from_u128(value))
    }

    fn known(boards: &[Id<Board>]) -> BTreeSet<Id<Board>> {
        boards.iter().copied().collect()
    }

    #[test]
    fn defaults_match_the_design() {
        let settings = InterfaceSettings::default();
        assert_eq!(settings.density, Density::Comfortable);
        assert_eq!(settings.font_scale, FontScale::Default);
        assert_eq!(settings.done_grouping, DoneGrouping::Time);
        assert_eq!(settings.rail_hover, RailHover::Liquid);
        assert_eq!(settings.done_archive_days, 0);
        assert!(!settings.claude_usage && !settings.hide_in_planning && !settings.hide_not_needed);
        assert!(!settings.setup_dismissed && !settings.plugin_prompt_dismissed);
        assert_eq!(settings.setup_skipped, []);
        assert_eq!(
            settings.folded(board(1)),
            vec![Column::Done, Column::NotNeeded]
        );
    }

    #[test]
    fn a_patch_without_a_field_is_empty() {
        assert!(InterfacePatch::default().is_empty());
        let no_boards = InterfacePatch {
            folded_columns: Some(BTreeMap::new()),
            ..InterfacePatch::default()
        };
        assert!(no_boards.is_empty());
        let one = InterfacePatch {
            claude_usage: Some(false),
            ..InterfacePatch::default()
        };
        assert!(!one.is_empty());
        let folded = InterfacePatch {
            folded_columns: Some(BTreeMap::from([(board(1), Vec::new())])),
            ..InterfacePatch::default()
        };
        assert!(!folded.is_empty());
    }

    #[test]
    fn a_patch_changes_only_the_fields_it_names() {
        let boards = known(&[board(1)]);
        let patch = InterfacePatch {
            density: Some(Density::Compact),
            done_archive_days: Some(30),
            ..InterfacePatch::default()
        };
        let next = InterfaceSettings::default().apply(&patch, &boards).unwrap();
        assert_eq!(next.density, Density::Compact);
        assert_eq!(next.done_archive_days, 30);
        assert_eq!(next.font_scale, FontScale::Default);
    }

    #[test]
    fn archive_days_stay_between_zero_and_a_year() {
        let boards = known(&[]);
        let days = |days| InterfacePatch {
            done_archive_days: Some(days),
            ..InterfacePatch::default()
        };
        for good in [0, 1, 365] {
            assert!(
                InterfaceSettings::default()
                    .apply(&days(good), &boards)
                    .is_ok()
            );
        }
        for bad in [-1, 366, i64::MAX, i64::MIN] {
            let errors = InterfaceSettings::default()
                .apply(&days(bad), &boards)
                .unwrap_err();
            assert_eq!(errors[0].field, "doneArchiveDays");
        }
    }

    #[test]
    fn folded_columns_are_known_unique_and_at_most_eight_per_board() {
        let boards = known(&[board(1), board(2)]);
        let fold = |board, columns: &[Column]| InterfacePatch {
            folded_columns: Some(BTreeMap::from([(board, columns.to_vec())])),
            ..InterfacePatch::default()
        };
        let apply = |patch: InterfacePatch| InterfaceSettings::default().apply(&patch, &boards);
        let saved = apply(fold(board(1), &[Column::Blocked])).unwrap();
        assert_eq!(saved.folded(board(1)), vec![Column::Blocked]);
        // an empty list folds nothing, which is not the default
        let none = apply(fold(board(1), &[])).unwrap();
        assert_eq!(none.folded(board(1)).len(), 0);
        assert_eq!(none.folded(board(2)).len(), 2);
        assert!(apply(fold(board(1), &[Column::Done, Column::Done])).is_err());
        assert!(apply(fold(board(3), &[Column::Done])).is_err());
        let all: Vec<Column> = <Column as strum::IntoEnumIterator>::iter().collect();
        assert!(apply(fold(board(1), &all)).is_ok());
        assert!(!folded_fit(&[all.clone(), vec![Column::Done]].concat()));
    }

    #[test]
    fn a_patch_keeps_the_folds_of_other_boards_and_drops_deleted_ones() {
        let both = known(&[board(1), board(2)]);
        let mut settings = InterfaceSettings::default();
        settings
            .folded_columns
            .insert(board(1), vec![Column::Blocked]);
        settings
            .folded_columns
            .insert(board(9), vec![Column::Blocked]);
        let patch = InterfacePatch {
            folded_columns: Some(BTreeMap::from([(board(2), vec![Column::Done])])),
            ..InterfacePatch::default()
        };
        let next = settings.apply(&patch, &both).unwrap();
        assert_eq!(next.folded_columns.len(), 2);
        assert_eq!(next.folded(board(1)), vec![Column::Blocked]);
        assert_eq!(next.folded(board(2)), vec![Column::Done]);
    }

    #[test]
    fn every_refused_field_is_reported() {
        let patch = InterfacePatch {
            done_archive_days: Some(400),
            folded_columns: Some(BTreeMap::from([(board(7), vec![])])),
            ..InterfacePatch::default()
        };
        let errors = InterfaceSettings::default()
            .apply(&patch, &known(&[]))
            .unwrap_err();
        let fields: Vec<&str> = errors.iter().map(|error| error.field.as_str()).collect();
        assert_eq!(fields, ["doneArchiveDays", "foldedColumns"]);
    }

    fn ids(steps: &[&str]) -> Vec<String> {
        steps.iter().map(|step| (*step).to_owned()).collect()
    }

    fn skip(steps: &[&str]) -> Result<InterfaceSettings, Vec<FieldError>> {
        let patch = InterfacePatch {
            setup_skipped: Some(ids(steps)),
            ..InterfacePatch::default()
        };
        InterfaceSettings::default().apply(&patch, &known(&[]))
    }

    #[test]
    fn a_skipped_list_is_stored_in_the_given_order() {
        let patch = InterfacePatch {
            setup_skipped: Some(ids(&["theme", "account", "board"])),
            setup_dismissed: Some(true),
            plugin_prompt_dismissed: Some(true),
            ..InterfacePatch::default()
        };
        let next = InterfaceSettings::default()
            .apply(&patch, &known(&[]))
            .unwrap();
        assert_eq!(
            next.setup_skipped,
            [SetupStep::Theme, SetupStep::Account, SetupStep::Board]
        );
        assert!(next.setup_dismissed && next.plugin_prompt_dismissed);
        let cleared = InterfacePatch {
            setup_skipped: Some(Vec::new()),
            ..InterfacePatch::default()
        };
        assert!(!cleared.is_empty());
        let none = next.apply(&cleared, &known(&[])).unwrap();
        assert_eq!(none.setup_skipped, []);
        assert!(none.setup_dismissed, "the other fields stay");
    }

    #[test]
    fn a_step_id_is_one_of_the_five_guide_steps() {
        let all: Vec<&str> = <SetupStep as strum::IntoEnumIterator>::iter()
            .map(SetupStep::as_str)
            .collect();
        assert_eq!(all, ["account", "plugin", "board", "repository", "theme"]);
        assert_eq!(skip(&all).unwrap().setup_skipped.len(), 5);
    }

    #[test]
    fn an_unknown_step_id_is_refused_as_a_setup_skipped_problem() {
        for bad in ["sideways", "Account", "", "theme "] {
            let errors = skip(&["plugin", bad]).unwrap_err();
            assert_eq!(errors[0].field, "setupSkipped", "{bad:?}");
            assert!(errors[0].message.contains("not a step"), "{bad:?}");
        }
        let long = "x".repeat(10_000);
        let errors = skip(&[long.as_str()]).unwrap_err();
        assert!(errors[0].message.len() < 100, "a huge id is clipped");
    }

    #[test]
    fn a_repeated_step_is_refused() {
        let errors = skip(&["plugin", "theme", "plugin"]).unwrap_err();
        assert_eq!(errors[0].field, "setupSkipped");
        assert!(errors[0].message.contains("twice"));
    }

    #[test]
    fn more_than_five_entries_are_refused_before_anything_else_is_read() {
        let errors = skip(&["a", "b", "c", "d", "e", "f"]).unwrap_err();
        assert_eq!(errors[0].field, "setupSkipped");
        assert!(errors[0].message.contains("at most 5"));
        let huge = vec!["plugin"; 100_000];
        assert!(skip(&huge).unwrap_err()[0].message.contains("at most 5"));
    }
}
