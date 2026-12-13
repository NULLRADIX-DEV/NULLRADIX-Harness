//! The daily pass over memory: stale and unused entries, duplicates and missing descriptions.

use nullradix_domain::{
    Id, MemoryChanges, MemoryDetails, MemoryEntry, MemoryKind, Revision, Timestamp, Version,
    VersionActor, Via, derived_description, local_day_of, memory_description,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{MemoryActor, MemoryService, field, invalid};
use crate::dispatch::local_time::{day_text, minute_with_offset};
use crate::memory_secrets::scan;
use crate::{AppError, Change};

/// Entity id of the consolidation row in the change feed; the feed takes only UUIDs.
pub const CONSOLIDATION_FEED_ID: Uuid = Uuid::from_u128(0x6e75_6c6c_7261_6469_7800_636f_6e73_6f6c);
/// The name of the setting that keeps the switch and the last report.
pub const CONSOLIDATION_KEY: &str = "memory-consolidation";
/// The actor the pass writes its history rows under.
pub const CONSOLIDATION_ACTOR: &str = "consolidation";
/// Minute of the local day from which the scheduled pass may run, so it runs in quiet hours.
pub const CONSOLIDATION_QUIET_MINUTE: u32 = 3 * 60;
/// Days an entry must exist without any use before it is a candidate.
pub const UNUSED_DAYS: i64 = 90;
/// Entries a panel list names at most; the counts are exact.
pub const UPKEEP_LIST_MAX: usize = 50;
/// Descriptions one pass writes at most; the rest follow on the next pass.
pub const DESCRIBE_MAX: usize = 200;
/// Entries without a description one pass looks at, so entries that offer no text cannot block.
pub const DESCRIBE_SCAN_MAX: usize = 1000;
/// Bytes of an entry's start the description is derived from.
pub const DESCRIBE_HEAD_MAX: usize = 4096;
const DAY_MILLIS: i64 = 24 * 60 * 60 * 1000;

/// An entry a list of the pass names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpkeepEntry {
    pub id: Id<MemoryEntry>,
    pub title: String,
    pub kind: MemoryKind,
    /// Key of the project; none for General.
    pub project_key: Option<String>,
    /// The review date of a stale entry, the creation of an unused one.
    pub at: Timestamp,
}

/// Entries of one finding: how many there are and the first few.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpkeepList {
    pub total: u64,
    pub items: Vec<UpkeepEntry>,
}

/// An entry without a description and the start of its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Undescribed {
    pub id: Id<MemoryEntry>,
    pub head: String,
}

/// What one pass found and did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsolidationReport {
    pub ran_at: Timestamp,
    /// The local day of the daemon, `YYYY-MM-DD`.
    pub day: String,
    /// A person started it, not the schedule.
    pub manual: bool,
    pub stale: u64,
    pub unused: u64,
    /// Groups of near-duplicates; none when the scan failed.
    pub duplicate_groups: Option<u64>,
    /// A limit cut the duplicate scan, so there may be more groups.
    pub duplicates_truncated: bool,
    pub descriptions_filled: u64,
}

/// The switch and the last report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsolidationState {
    pub enabled: bool,
    pub last: Option<ConsolidationReport>,
}

impl Default for ConsolidationState {
    fn default() -> Self {
        Self {
            enabled: true,
            last: None,
        }
    }
}

/// The state and what still needs a look right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsolidationStatus {
    pub state: ConsolidationState,
    pub stale: UpkeepList,
    pub unused: UpkeepList,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredReport {
    ran_at: i64,
    day: String,
    manual: bool,
    stale: u64,
    unused: u64,
    duplicate_groups: Option<u64>,
    duplicates_truncated: bool,
    descriptions_filled: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredState {
    enabled: bool,
    last: Option<StoredReport>,
}

impl ConsolidationState {
    /// Reads the saved text; a text that does not parse gives the default.
    #[must_use]
    pub fn from_text(text: Option<&str>) -> Self {
        let Some(stored) = text.and_then(|text| serde_json::from_str::<StoredState>(text).ok())
        else {
            return Self::default();
        };
        Self {
            enabled: stored.enabled,
            last: stored.last.map(|report| ConsolidationReport {
                ran_at: Timestamp::from_millis(report.ran_at),
                day: report.day,
                manual: report.manual,
                stale: report.stale,
                unused: report.unused,
                duplicate_groups: report.duplicate_groups,
                duplicates_truncated: report.duplicates_truncated,
                descriptions_filled: report.descriptions_filled,
            }),
        }
    }

    /// The text to save.
    #[must_use]
    pub fn to_text(&self) -> String {
        let stored = StoredState {
            enabled: self.enabled,
            last: self.last.as_ref().map(|report| StoredReport {
                ran_at: report.ran_at.as_millis(),
                day: report.day.clone(),
                manual: report.manual,
                stale: report.stale,
                unused: report.unused,
                duplicate_groups: report.duplicate_groups,
                duplicates_truncated: report.duplicates_truncated,
                descriptions_filled: report.descriptions_filled,
            }),
        };
        serde_json::to_string(&stored).unwrap_or_default()
    }
}

fn running() -> AppError {
    AppError::conflict(
        "memory-consolidation-running",
        "a consolidation is running right now",
    )
}

fn review_invalid(message: &str) -> AppError {
    field("memory-review-invalid", "reviewAt", message.to_owned())
}

impl MemoryService {
    async fn consolidation_state(&self) -> Result<ConsolidationState, AppError> {
        let text = self.repository.consolidation_state().await?;
        Ok(ConsolidationState::from_text(text.as_deref()))
    }

    async fn save_consolidation_state(&self, state: &ConsolidationState) -> Result<(), AppError> {
        let change = self
            .repository
            .set_consolidation_state(&state.to_text(), self.clock.now())
            .await?;
        if let Some(change) = change {
            self.signal.notify(&change);
        }
        Ok(())
    }

    fn unused_before(now: Timestamp) -> Timestamp {
        Timestamp::from_millis(now.as_millis().saturating_sub(UNUSED_DAYS * DAY_MILLIS))
    }

    /// The switch, the last report and the entries that wait for a person right now.
    pub async fn consolidation(
        &self,
        actor: &MemoryActor,
    ) -> Result<ConsolidationStatus, AppError> {
        actor.require_person("reading the memory consolidation")?;
        self.flush_quietly().await;
        let now = self.clock.now();
        Ok(ConsolidationStatus {
            state: self.consolidation_state().await?,
            stale: self.repository.upkeep_stale(now, UPKEEP_LIST_MAX).await?,
            unused: self
                .repository
                .upkeep_unused(Self::unused_before(now), UPKEEP_LIST_MAX)
                .await?,
        })
    }

    /// Switches the daily pass; a run started by a person works either way.
    pub async fn set_consolidation_enabled(
        &self,
        actor: &MemoryActor,
        enabled: bool,
    ) -> Result<ConsolidationState, AppError> {
        actor.require_person("switching the memory consolidation")?;
        let mut state = self.consolidation_state().await?;
        if state.enabled != enabled {
            state.enabled = enabled;
            self.save_consolidation_state(&state).await?;
        }
        Ok(state)
    }

    /// Runs the pass now; only the person does, and one pass runs at a time.
    pub async fn run_consolidation(
        &self,
        actor: &MemoryActor,
    ) -> Result<ConsolidationReport, AppError> {
        actor.require_person("running the memory consolidation")?;
        let _turn = self.consolidating.try_lock().map_err(|_| running())?;
        self.consolidate(true).await
    }

    /// The scheduled pass: once per local day, from the quiet hour on, when switched on.
    pub async fn consolidate_if_due(&self) -> Result<Option<ConsolidationReport>, AppError> {
        let state = self.consolidation_state().await?;
        if !state.enabled {
            return Ok(None);
        }
        let now = self.clock.now();
        let offset = self.local.offset_minutes(now).await;
        if minute_with_offset(now, offset) < CONSOLIDATION_QUIET_MINUTE {
            return Ok(None);
        }
        let today = day_text(local_day_of(now, offset));
        if state.last.as_ref().is_some_and(|last| last.day == today) {
            return Ok(None);
        }
        let Ok(_turn) = self.consolidating.try_lock() else {
            return Ok(None);
        };
        self.consolidate(false).await.map(Some)
    }

    async fn consolidate(&self, manual: bool) -> Result<ConsolidationReport, AppError> {
        self.flush_quietly().await;
        let now = self.clock.now();
        let offset = self.local.offset_minutes(now).await;
        let descriptions_filled = self.fill_descriptions().await?;
        let stale = self.repository.upkeep_stale(now, 0).await?.total;
        let unused = self
            .repository
            .upkeep_unused(Self::unused_before(now), 0)
            .await?
            .total;
        let (duplicate_groups, duplicates_truncated) =
            match self.duplicates(&MemoryActor::Person).await {
                Ok(report) => (Some(report.clusters.len() as u64), report.truncated),
                Err(error) => {
                    tracing::warn!(%error, "the consolidation cannot scan for duplicates");
                    (None, false)
                }
            };
        let report = ConsolidationReport {
            ran_at: now,
            day: day_text(local_day_of(now, offset)),
            manual,
            stale,
            unused,
            duplicate_groups,
            duplicates_truncated,
            descriptions_filled,
        };
        let mut saved = self.consolidation_state().await?;
        saved.last = Some(report.clone());
        self.save_consolidation_state(&saved).await?;
        Ok(report)
    }

    /// Gives entries without a description the one their text offers; never replaces one.
    async fn fill_descriptions(&self) -> Result<u64, AppError> {
        let candidates = self
            .repository
            .upkeep_undescribed(DESCRIBE_SCAN_MAX)
            .await?;
        if candidates.is_empty() {
            return Ok(0);
        }
        let revision = Revision::new(
            VersionActor::Agent(CONSOLIDATION_ACTOR.to_owned()),
            Via::Direct,
        );
        let mut write = self.repository.begin(&revision).await?;
        let now = self.clock.now();
        let mut changes: Vec<Change> = Vec::new();
        for candidate in candidates {
            if changes.len() >= DESCRIBE_MAX {
                break;
            }
            let Some(entry) = write.entry(candidate.id).await? else {
                continue;
            };
            let record = entry.record();
            if record.details.description.is_some() {
                continue;
            }
            let Some(text) = derived_description(&candidate.head) else {
                continue;
            };
            // the text came from the body, but a flagged text never becomes a description
            let Ok(Some(description)) = memory_description(Some(&text)) else {
                continue;
            };
            if scan(&description).is_some() {
                continue;
            }
            let version = record.version;
            let details = MemoryDetails {
                description: Some(description),
                ..record.details.clone()
            };
            let edit = MemoryChanges {
                details: Some(details),
                ..MemoryChanges::default()
            };
            let updated = invalid(entry.edited(edit, now))?;
            changes.push(write.update(&updated, version).await?);
        }
        write.commit().await?;
        for change in &changes {
            self.signal.notify(change);
        }
        Ok(changes.len() as u64)
    }

    /// Sets when the entry is to be looked at again, or clears the date; only the person does.
    pub async fn review(
        &self,
        actor: &MemoryActor,
        id: &str,
        review_at: Option<i64>,
        expected: Version,
    ) -> Result<super::MemoryView, AppError> {
        actor.require_person("reviewing a memory entry")?;
        let now = self.clock.now();
        let review_at = review_at.map(Timestamp::from_millis);
        if review_at.is_some_and(|at| at <= now) {
            return Err(review_invalid("the review date must lie in the future"));
        }
        self.change(actor, id, expected, move |entry, at| {
            let details = MemoryDetails {
                review_at,
                ..entry.record().details.clone()
            };
            let edit = MemoryChanges {
                details: Some(details),
                ..MemoryChanges::default()
            };
            invalid(entry.edited(edit, at))
        })
        .await
    }
}
