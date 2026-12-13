//! Counts, in memory, how often agents use entries and which searches found nothing.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use nullradix_domain::{Id, MemoryContext, MemoryEntry, MemoryQuery, PartForm, Timestamp};
use tokio_util::sync::CancellationToken;

use super::{MemoryActor, MemoryService, ScopeFilter};
use crate::AppError;
use crate::memory_secrets::scan;

/// How often counted use is written to the store.
pub const USAGE_FLUSH_INTERVAL: Duration = Duration::from_secs(15);
/// Searches without a hit the store keeps, newest first.
pub const GAPS_MAX: u32 = 500;
/// Days a search without a hit is kept after its last time.
pub const GAP_KEEP_DAYS: i64 = 90;
/// Characters of a normalized query a gap may hold; longer ones are not kept.
pub const GAP_QUERY_MAX: usize = 500;
/// Different gaps that wait for a write at most; more are dropped until the next write.
const PENDING_GAPS_MAX: usize = 500;
const DAY_MILLIS: i64 = 24 * 60 * 60 * 1000;

/// How much an entry was used: read, found by a search, put into a prompt or a session start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsageRow {
    pub entry: Id<MemoryEntry>,
    pub count: u64,
    pub last_used_at: Timestamp,
}

/// A search that found nothing, by its normalized words and the scope it looked in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GapRow {
    pub query: String,
    /// `any`, `global`, `project:<id>`, `board:<id>` or `applies:...`.
    pub scope: String,
    pub count: u64,
    pub last_seen_at: Timestamp,
}

/// What was counted since the last write.
#[derive(Default)]
struct Pending {
    uses: HashMap<Id<MemoryEntry>, (u64, Timestamp)>,
    gaps: HashMap<(String, String), (u64, Timestamp)>,
}

impl Pending {
    fn is_empty(&self) -> bool {
        self.uses.is_empty() && self.gaps.is_empty()
    }

    fn add_use(&mut self, id: Id<MemoryEntry>, count: u64, at: Timestamp) {
        let slot = self.uses.entry(id).or_insert((0, at));
        slot.0 = slot.0.saturating_add(count);
        slot.1 = slot.1.max(at);
    }

    fn add_gap(&mut self, key: (String, String), count: u64, at: Timestamp) {
        if !self.gaps.contains_key(&key) && self.gaps.len() >= PENDING_GAPS_MAX {
            return;
        }
        let slot = self.gaps.entry(key).or_insert((0, at));
        slot.0 = slot.0.saturating_add(count);
        slot.1 = slot.1.max(at);
    }
}

/// The counts that wait for their write.
#[derive(Default)]
pub(super) struct UsageTracker {
    pending: Mutex<Pending>,
}

impl UsageTracker {
    fn pending(&self) -> std::sync::MutexGuard<'_, Pending> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Where a search looked: `any`, `global`, `project:<id>`, `board:<id>` or `applies:...`.
fn scope_name(scope: ScopeFilter) -> String {
    match scope {
        ScopeFilter::Any => String::from("any"),
        ScopeFilter::Global => String::from("global"),
        ScopeFilter::Project(project) => format!("project:{project}"),
        ScopeFilter::Board(board) => format!("board:{board}"),
        ScopeFilter::AppliesTo { project, board } => match (project, board) {
            (None, None) => String::from("applies:global"),
            (Some(project), None) => format!("applies:project:{project}"),
            (None, Some(board)) => format!("applies:board:{board}"),
            (Some(project), Some(board)) => format!("applies:project:{project}/board:{board}"),
        },
    }
}

impl MemoryService {
    /// Counts one use of each entry in memory only, so it never fails or waits on the store.
    pub(super) fn note_uses(&self, ids: impl IntoIterator<Item = Id<MemoryEntry>>) {
        let now = self.clock.now();
        let mut pending = self.usage.pending();
        for id in ids {
            pending.add_use(id, 1, now);
        }
    }

    /// Counts the entries a section shows in full; an index line is no use.
    pub(super) fn note_included(&self, context: &MemoryContext) {
        let full = context
            .parts
            .iter()
            .filter(|part| part.form == PartForm::Full);
        self.note_uses(full.map(|part| part.id));
    }

    /// Keeps a search that found nothing, unless raw text, a word or the normalized words leak.
    pub(super) fn note_gap(&self, query: &MemoryQuery, scope: ScopeFilter) {
        let mut words: Vec<&str> = query.terms().iter().map(String::as_str).collect();
        words.sort_unstable();
        let text = words.join(" ");
        let raw = query.raw();
        let typed_secret = scan(raw).is_some() || raw.split_whitespace().any(|w| scan(w).is_some());
        if text.is_empty() || text.chars().count() > GAP_QUERY_MAX || typed_secret {
            return;
        }
        if scan(&text).is_some() {
            return;
        }
        let query = text;
        let key = (query, scope_name(scope));
        let now = self.clock.now();
        self.usage.pending().add_gap(key, 1, now);
    }

    /// Writes what was counted; a failure keeps the counts for the next try.
    pub async fn flush_usage(&self) -> Result<(), AppError> {
        let taken = std::mem::take(&mut *self.usage.pending());
        if taken.is_empty() {
            return Ok(());
        }
        let uses: Vec<UsageRow> = taken
            .uses
            .iter()
            .map(|(entry, (count, last_used_at))| UsageRow {
                entry: *entry,
                count: *count,
                last_used_at: *last_used_at,
            })
            .collect();
        let gaps: Vec<GapRow> = taken
            .gaps
            .iter()
            .map(|((query, scope), (count, last_seen_at))| GapRow {
                query: query.clone(),
                scope: scope.clone(),
                count: *count,
                last_seen_at: *last_seen_at,
            })
            .collect();
        let uses_written = if uses.is_empty() {
            Ok(())
        } else {
            self.repository.add_usage(&uses).await
        };
        let gaps_written = if gaps.is_empty() {
            Ok(())
        } else {
            self.repository.add_gaps(&gaps, GAPS_MAX).await
        };
        let mut again = Pending::default();
        if uses_written.is_err() {
            for row in &uses {
                again.add_use(row.entry, row.count, row.last_used_at);
            }
        }
        if gaps_written.is_err() {
            for row in &gaps {
                again.add_gap(
                    (row.query.clone(), row.scope.clone()),
                    row.count,
                    row.last_seen_at,
                );
            }
        }
        if !again.is_empty() {
            let mut pending = self.usage.pending();
            for (id, (count, at)) in again.uses {
                pending.add_use(id, count, at);
            }
            for (key, (count, at)) in again.gaps {
                pending.add_gap(key, count, at);
            }
        }
        uses_written.and(gaps_written)
    }

    /// The use of every entry that was used; entries without a row were never used.
    pub async fn usage(&self, actor: &MemoryActor) -> Result<Vec<UsageRow>, AppError> {
        actor.require_person("reading the memory usage")?;
        self.flush_quietly().await;
        self.repository.usage().await
    }

    /// The searches without a hit, newest first.
    pub async fn gaps(&self, actor: &MemoryActor) -> Result<Vec<GapRow>, AppError> {
        actor.require_person("reading the searches without a hit")?;
        self.flush_quietly().await;
        self.repository.gaps(GAPS_MAX).await
    }

    /// Drops one gap; only the person does.
    pub async fn dismiss_gap(
        &self,
        actor: &MemoryActor,
        query: &str,
        scope: &str,
    ) -> Result<(), AppError> {
        actor.require_person("dismissing a search without a hit")?;
        self.flush_quietly().await;
        if self.repository.delete_gap(query, scope).await? {
            Ok(())
        } else {
            Err(AppError::not_found(
                "memory-gap-not-found",
                "there is no such search without a hit",
            ))
        }
    }

    /// Drops every gap and counts them; only the person does.
    pub async fn clear_gaps(&self, actor: &MemoryActor) -> Result<u64, AppError> {
        actor.require_person("clearing the searches without a hit")?;
        self.flush_quietly().await;
        self.repository.clear_gaps().await
    }

    /// Drops the gaps past their age or beyond the newest [`GAPS_MAX`]; counts them.
    pub async fn prune_gaps(&self) -> Result<u64, AppError> {
        let cutoff = Timestamp::from_millis(
            self.clock
                .now()
                .as_millis()
                .saturating_sub(GAP_KEEP_DAYS * DAY_MILLIS),
        );
        self.repository.prune_gaps(cutoff, GAPS_MAX).await
    }

    pub(super) async fn flush_quietly(&self) {
        if let Err(error) = self.flush_usage().await {
            tracing::warn!(%error, "cannot write the memory usage");
        }
    }

    /// Writes the counts every `period` and once more when `stop` fires.
    pub fn spawn_usage_flush(
        self: &Arc<Self>,
        stop: CancellationToken,
        period: Duration,
    ) -> tokio::task::JoinHandle<()> {
        let memory = Arc::clone(self);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(period);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    biased;
                    () = stop.cancelled() => break,
                    _ = tick.tick() => memory.flush_quietly().await,
                }
            }
            memory.flush_quietly().await;
        })
    }
}
