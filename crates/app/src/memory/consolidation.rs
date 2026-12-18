//! The daily pass over memory: stale and unused entries, duplicates and missing descriptions.

use nullradix_domain::{
    Id, MemoryChanges, MemoryDetails, MemoryEntry, MemoryKind, MemoryState, Revision, Timestamp,
    Version, VersionActor, Via, derived_description, local_day_of, memory_description,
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
/// Entries without a description one pass looks at; the next pass goes on after the last one.
pub const DESCRIBE_SCAN_MAX: usize = 1000;
/// Descriptions written in one transaction.
pub const DESCRIBE_BATCH: usize = 25;
/// Years ahead a review date may lie at most.
pub const REVIEW_YEARS_MAX: i64 = 10;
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
    /// Code a link of the stale entry points at changed since its review date.
    pub code_changed: bool,
    /// Code a link of the entry points at is gone from the code map.
    pub code_gone: bool,
}

/// Entries of one finding: how many there are and the first few.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpkeepList {
    pub total: u64,
    pub items: Vec<UpkeepEntry>,
}

/// An entry without a description, with its place in the order a pass walks them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Undescribed {
    pub id: Id<MemoryEntry>,
    pub seq: i64,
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
    /// When use counting was first seen by the consolidation; unused counts start here.
    pub tracking_since: Option<Timestamp>,
    /// The sequence of the last entry a pass looked at for a description; 0 starts over.
    pub describe_cursor: i64,
    /// The local day a scheduled pass failed, so it does not rerun every ten minutes.
    pub failed_day: Option<String>,
}

impl Default for ConsolidationState {
    fn default() -> Self {
        Self {
            enabled: true,
            last: None,
            tracking_since: None,
            describe_cursor: 0,
            failed_day: None,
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
    #[serde(default)]
    tracking_since: Option<i64>,
    #[serde(default)]
    describe_cursor: i64,
    #[serde(default)]
    failed_day: Option<String>,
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
            tracking_since: stored.tracking_since.map(Timestamp::from_millis),
            describe_cursor: stored.describe_cursor,
            failed_day: stored.failed_day,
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
            tracking_since: self.tracking_since.map(Timestamp::as_millis),
            describe_cursor: self.describe_cursor,
            failed_day: self.failed_day.clone(),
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
        let mut state = ConsolidationState::from_text(text.as_deref());
        // the first look starts the count: older installs have no record of when use was counted
        if state.tracking_since.is_none() {
            state.tracking_since = Some(self.clock.now());
            self.save_consolidation_state(&state).await?;
        }
        Ok(state)
    }

    /// Entries nobody used for 90 days; none until use has been counted for that long.
    async fn unused_entries(
        &self,
        state: &ConsolidationState,
        now: Timestamp,
        limit: usize,
    ) -> Result<UpkeepList, AppError> {
        let before = Self::unused_before(now);
        match state.tracking_since {
            Some(since) if since < before => self.repository.upkeep_unused(before, limit).await,
            _ => Ok(UpkeepList::default()),
        }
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
        let state = self.consolidation_state().await?;
        let unused = self.unused_entries(&state, now, UPKEEP_LIST_MAX).await?;
        Ok(ConsolidationStatus {
            stale: self.repository.upkeep_stale(now, UPKEEP_LIST_MAX).await?,
            unused,
            state,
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
        // a clock that went back must not run a day twice
        let done = |day: &str| day >= today.as_str();
        if state.last.as_ref().is_some_and(|last| done(&last.day))
            || state.failed_day.as_deref().is_some_and(done)
        {
            return Ok(None);
        }
        let Ok(_turn) = self.consolidating.try_lock() else {
            return Ok(None);
        };
        match self.consolidate(false).await {
            Ok(report) => Ok(Some(report)),
            Err(error) => {
                // one failure per day: the next try is tomorrow or a person's "Run now"
                let mut failed = self.consolidation_state().await?;
                failed.failed_day = Some(today);
                self.save_consolidation_state(&failed).await?;
                Err(error)
            }
        }
    }

    async fn consolidate(&self, manual: bool) -> Result<ConsolidationReport, AppError> {
        self.flush_quietly().await;
        let now = self.clock.now();
        let offset = self.local.offset_minutes(now).await;
        let before = self.consolidation_state().await?;
        let (descriptions_filled, cursor) = self.fill_descriptions(before.describe_cursor).await?;
        let stale = self.repository.upkeep_stale(now, 0).await?.total;
        let unused = self.unused_entries(&before, now, 0).await?.total;
        let (duplicate_groups, duplicates_truncated) =
            match self.duplicates(&MemoryActor::Person, false).await {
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
        saved.describe_cursor = cursor;
        saved.failed_day = None;
        self.save_consolidation_state(&saved).await?;
        Ok(report)
    }

    /// Fills missing descriptions after `cursor`; returns the count and where the walk stopped.
    async fn fill_descriptions(&self, cursor: i64) -> Result<(u64, i64), AppError> {
        let candidates = self
            .repository
            .upkeep_undescribed(cursor, DESCRIBE_SCAN_MAX)
            .await?;
        let Some(last) = candidates.last().map(|candidate| candidate.seq) else {
            return Ok((0, 0));
        };
        let mut filled = 0;
        let mut reached = cursor;
        for batch in candidates.chunks(DESCRIBE_BATCH) {
            let room = (DESCRIBE_MAX as u64).saturating_sub(filled);
            if room == 0 {
                break;
            }
            let (count, seen) = self
                .describe_batch(batch, usize::try_from(room).unwrap_or(usize::MAX))
                .await?;
            filled += count;
            reached = seen.unwrap_or(reached);
        }
        // the whole walk was done when the batches ran out of candidates
        let next = if reached == last && candidates.len() < DESCRIBE_SCAN_MAX {
            0
        } else {
            reached
        };
        Ok((filled, next))
    }

    /// Returns the fills and the sequence of the last candidate looked at; the cap may cut a batch.
    async fn describe_batch(
        &self,
        batch: &[Undescribed],
        room: usize,
    ) -> Result<(u64, Option<i64>), AppError> {
        let now = self.clock.now();
        // the history row is dated now, though the fill keeps the entry's `updated_at`
        let revision = Revision::new(
            VersionActor::Agent(CONSOLIDATION_ACTOR.to_owned()),
            Via::Direct,
        )
        .at(now);
        let mut write = self.repository.begin(&revision).await?;
        let mut changes: Vec<Change> = Vec::new();
        let mut seen = None;
        for candidate in batch {
            if changes.len() >= room {
                break;
            }
            seen = Some(candidate.seq);
            let Some(entry) = write.entry(candidate.id).await? else {
                continue;
            };
            let record = entry.record();
            if record.details.description.is_some() || record.state != MemoryState::Active {
                continue;
            }
            // the entry as read in this transaction, not as it was when the walk listed it
            let Some(text) = derived_description(&record.body) else {
                continue;
            };
            // the text came from the body, but a flagged text never becomes a description
            let Ok(Some(description)) = memory_description(Some(&text)) else {
                continue;
            };
            if scan(&description).is_some() {
                continue;
            }
            let (version, kept) = (record.version, record.updated_at);
            let details = MemoryDetails {
                description: Some(description),
                ..record.details.clone()
            };
            let edit = MemoryChanges {
                details: Some(details),
                ..MemoryChanges::default()
            };
            let updated = invalid(entry.edited(edit, kept))?;
            changes.push(write.update(&updated, version).await?);
        }
        write.commit().await?;
        for change in &changes {
            self.signal.notify(change);
        }
        Ok((changes.len() as u64, seen))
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
        let farthest = now
            .as_millis()
            .saturating_add(REVIEW_YEARS_MAX * 366 * DAY_MILLIS);
        if review_at.is_some_and(|at| at.as_millis() > farthest) {
            return Err(review_invalid(
                "the review date lies more than 10 years ahead",
            ));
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
