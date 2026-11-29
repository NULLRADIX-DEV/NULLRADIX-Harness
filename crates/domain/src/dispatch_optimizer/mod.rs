//! Suggestions for the dispatcher configuration, worked out from the runs it made.

mod advisor;
mod facts;
mod patch;
mod start_note;

use std::collections::HashMap;

use strum::IntoStaticStr;

use crate::{AbortCategory, ProfileReason, Timestamp};

pub use advisor::advise;
pub use facts::{FactsInput, OptimizerRun, collect_facts};
pub use patch::{PatchError, apply_patch};
pub use start_note::{StartNote, StartText, parse_start_note, start_comment};

/// Runs a rule needs before it judges.
pub(crate) const MIN_RUNS: i64 = 5;
/// Runs started this many days back count.
pub const OPTIMIZER_DAYS: i64 = 180;
/// Most work runs read for one evaluation; the oldest are left out beyond it.
pub const OPTIMIZER_MAX_RUNS: u32 = 20_000;
/// Most suggestions kept hidden; the oldest go first.
pub(crate) const DISMISSED_MAX: usize = 500;
/// Length of a suggestion id in hex characters.
pub(crate) const SUGGESTION_ID_LEN: usize = 16;

/// The check a suggestion comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr)]
#[strum(serialize_all = "kebab-case")]
pub enum SuggestionKind {
    TurnsTooLow,
    TimeoutTooLow,
    ProfileOvertaken,
    EscalationTargetDominates,
    RuleFails,
    ProfileOversized,
    ContextFull,
    ProfileUnused,
}

impl SuggestionKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// A profile field a suggestion may change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProfileField {
    MaxTurns,
    TimeoutMinutes,
}

impl ProfileField {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MaxTurns => "maxTurns",
            Self::TimeoutMinutes => "timeoutMinutes",
        }
    }
}

/// Where a change goes in the configuration.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PatchTarget {
    Profile {
        name: String,
        field: ProfileField,
    },
    DefaultProfile,
    /// Zero-based place of the rule.
    RuleProfile(usize),
}

impl PatchTarget {
    /// The path as clients see it, such as `profiles.small.maxTurns`.
    #[must_use]
    pub fn path(&self) -> String {
        match self {
            Self::Profile { name, field } => format!("profiles.{name}.{}", field.as_str()),
            Self::DefaultProfile => String::from("defaultProfile"),
            Self::RuleProfile(index) => format!("rules.{index}.profile"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PatchValue {
    Number(i64),
    Text(String),
}

impl PatchValue {
    /// The value as JSON, for the fingerprint.
    fn json(&self) -> String {
        match self {
            Self::Number(value) => value.to_string(),
            Self::Text(value) => format!("\"{value}\""),
        }
    }
}

/// One change; `from` is the value the suggestion was worked out on.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PatchOp {
    pub target: PatchTarget,
    pub from: PatchValue,
    pub to: PatchValue,
}

/// What a suggestion rests on: the runs looked at, the hits and their share.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Evidence {
    pub runs: i64,
    pub hits: i64,
    pub rate: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    /// Short hash of the fingerprint; dismissals keep it.
    pub id: String,
    /// Check, target and values; a hidden hint comes back once its profile changes.
    pub fingerprint: String,
    pub kind: SuggestionKind,
    pub title: String,
    pub reason: String,
    pub profile: Option<String>,
    /// One-based place of the rule.
    pub rule: Option<usize>,
    /// None for a hint.
    pub patch: Option<Vec<PatchOp>>,
    /// Hits times rate; heavier ones come first.
    pub weight: f64,
    pub evidence: Option<Evidence>,
}

/// Where the starts of a profile came from, the most frequent first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartSource {
    pub reason: Option<ProfileReason>,
    pub rule: Option<usize>,
    pub count: i64,
}

/// Numbers of a profile over the runs with its current limits.
#[derive(Debug, Clone, PartialEq)]
pub struct ProfileFacts {
    pub profile: String,
    pub max_turns: i64,
    pub timeout_minutes: i64,
    pub runs: i64,
    /// First attempts on the base profile.
    pub starts: i64,
    /// Starts whose ticket was escalated away from this profile later.
    pub escalated_starts: i64,
    /// Runs reaching this profile by escalation.
    pub via_escalation: i64,
    /// The base profile those escalations came from most often.
    pub top_origin: Option<String>,
    pub aborts: HashMap<AbortCategory, i64>,
    /// Starts ending done or in review.
    pub first_try_success: i64,
    pub turns_p90: Option<i64>,
    pub start_sources: Vec<StartSource>,
    /// Newest run with the profile, whatever its limits.
    pub last_run_at: Option<Timestamp>,
}

impl ProfileFacts {
    fn aborted(&self, category: AbortCategory) -> i64 {
        self.aborts.get(&category).copied().unwrap_or(0)
    }
}

/// Numbers of a rule over the starts it caused in its current form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleFacts {
    /// One-based.
    pub index: usize,
    pub profile: String,
    pub runs: i64,
    /// Escalated or failed for good.
    pub failed: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptimizerBasis {
    /// Work runs looked at.
    pub runs: i64,
    /// Projects those runs belong to.
    pub projects: i64,
    pub since: Timestamp,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OptimizerFacts {
    pub basis: OptimizerBasis,
    pub profiles: Vec<ProfileFacts>,
    pub rules: Vec<RuleFacts>,
}

/// A profile in use with too few runs for a judgement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsufficientData {
    pub profile: String,
    pub runs: i64,
    pub needed: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Advice {
    pub suggestions: Vec<Suggestion>,
    pub insufficient: Vec<InsufficientData>,
}

/// Whether the text can be a suggestion id: lower-case hex of the right length.
#[must_use]
pub fn is_suggestion_id(text: &str) -> bool {
    text.len() == SUGGESTION_ID_LEN
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Hides or shows an id, newest last, at most [`DISMISSED_MAX`]; a known id keeps its place.
#[must_use]
pub fn dismissed_with(mut dismissed: Vec<String>, id: &str, hidden: bool) -> Vec<String> {
    if hidden {
        if !dismissed.iter().any(|known| known == id) {
            dismissed.push(id.to_owned());
        }
        let over = dismissed.len().saturating_sub(DISMISSED_MAX);
        dismissed.drain(..over);
    } else {
        dismissed.retain(|known| known != id);
    }
    dismissed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_sixteen_lower_hex_characters() {
        assert!(is_suggestion_id("abcdef0123456789"));
        for bad in [
            "ABCDEF0123456789",
            "abc",
            "",
            "abcdef012345678g",
            "abcdef01234567890",
        ] {
            assert!(!is_suggestion_id(bad), "{bad}");
        }
    }

    #[test]
    fn dismissals_keep_their_place_and_drop_the_oldest_beyond_the_cap() {
        let list = dismissed_with(vec!["a".into(), "b".into()], "a", true);
        assert_eq!(list, ["a", "b"]);
        let list = dismissed_with(list, "c", true);
        assert_eq!(list, ["a", "b", "c"]);
        let list = dismissed_with(list, "b", false);
        assert_eq!(list, ["a", "c"]);
        let full: Vec<String> = (0..DISMISSED_MAX).map(|n| n.to_string()).collect();
        let list = dismissed_with(full, "new", true);
        assert_eq!(list.len(), DISMISSED_MAX);
        assert_eq!(list.first().map(String::as_str), Some("1"));
        assert_eq!(list.last().map(String::as_str), Some("new"));
    }

    #[test]
    fn paths_name_the_field() {
        let target = PatchTarget::Profile {
            name: "small".into(),
            field: ProfileField::MaxTurns,
        };
        assert_eq!(target.path(), "profiles.small.maxTurns");
        assert_eq!(PatchTarget::DefaultProfile.path(), "defaultProfile");
        assert_eq!(PatchTarget::RuleProfile(2).path(), "rules.2.profile");
        assert_eq!(SuggestionKind::RuleFails.as_str(), "rule-fails");
    }
}
