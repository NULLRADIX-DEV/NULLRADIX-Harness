//! The version history of memory entries: the old state of every change, with who and when.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use nullradix_domain::{
    ChangeKind, Id, MemoryEntry, MemoryScope, MemorySnapshot, Revision, Timestamp, Version,
    VersionActor, Via,
};

use super::{MemoryActor, MemoryService, MemoryView, cursor_invalid, invalid, missing, parse_id};
use crate::AppError;
use crate::memory_secrets::{changes_fields, refuse_secrets};
use crate::memory_sources::{MemorySourceService, SyncAll};

/// Versions one page holds at most.
pub const VERSION_PAGE_MAX: u32 = 100;
pub const VERSION_PAGE_DEFAULT: u32 = 50;

impl MemoryActor {
    /// The revision a write of this actor keeps its old states under.
    #[must_use]
    pub fn revision(&self) -> Revision {
        match self {
            Self::Person => Revision::person(),
            Self::Agent { writer } => {
                Revision::new(VersionActor::of_writer(writer.as_deref()), Via::Direct)
            }
        }
    }
}

/// One row of the history: the entry as it was before a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionSummary {
    /// The version the entry had before the change.
    pub version: Version,
    /// What the change was.
    pub change: ChangeKind,
    /// Who made the change.
    pub by: VersionActor,
    /// When the change was made.
    pub at: Timestamp,
    /// The title the entry had before the change.
    pub title: String,
}

/// A version with the state it keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredVersion {
    pub summary: VersionSummary,
    pub before: MemorySnapshot,
}

/// A version with the state before and after its change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionDetail {
    pub stored: StoredVersion,
    /// The state the change produced; unknown when the next version is gone.
    pub after: Option<MemorySnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionPage {
    /// Newest change first.
    pub items: Vec<VersionSummary>,
    /// The version to pass as `before` for the next page; none on the last page.
    pub next: Option<Version>,
}

fn version_missing(id: Id<MemoryEntry>, version: Version) -> AppError {
    AppError::not_found(
        "memory-version-not-found",
        format!(
            "memory entry {id} has no version {}; versions older than 90 days or beyond the \
             newest 50 are dropped",
            version.value()
        ),
    )
}

impl MemoryService {
    /// A page of the history, newest change first; only the person reads it.
    pub async fn versions(
        &self,
        actor: &MemoryActor,
        id: &str,
        before: Option<&str>,
        limit: Option<u32>,
    ) -> Result<VersionPage, AppError> {
        actor.require_person("reading the history of a memory entry")?;
        let before = before
            .map(|text| {
                text.parse::<i64>()
                    .ok()
                    .and_then(|value| Version::parse(value).ok())
                    .ok_or_else(cursor_invalid)
            })
            .transpose()?;
        let id = parse_id(id)?;
        self.stored(id).await?;
        let limit = limit
            .unwrap_or(VERSION_PAGE_DEFAULT)
            .clamp(1, VERSION_PAGE_MAX);
        self.repository.versions(id, before, limit).await
    }

    /// One version with the state before and after its change; only the person reads it.
    pub async fn version(
        &self,
        actor: &MemoryActor,
        id: &str,
        version: Version,
    ) -> Result<VersionDetail, AppError> {
        actor.require_person("reading the history of a memory entry")?;
        let id = parse_id(id)?;
        self.stored(id).await?;
        self.repository
            .version(id, version)
            .await?
            .ok_or_else(|| version_missing(id, version))
    }

    /// Brings the content of an old version back as a new change; the state stays as it is.
    pub async fn restore_version(
        &self,
        actor: &MemoryActor,
        id: &str,
        version: Version,
        expected: Version,
    ) -> Result<MemoryView, AppError> {
        actor.require_person("restoring a version of a memory entry")?;
        let id = parse_id(id)?;
        self.stored(id).await?;
        let detail = self
            .repository
            .version(id, version)
            .await?
            .ok_or_else(|| version_missing(id, version))?;
        let content = detail.stored.before;
        self.scope_exists(id, content.scope).await?;
        // an old version may hold what the scan refuses now, and it would reach more readers
        refuse_secrets(changes_fields(&content.content())).await?;
        let mut write = self
            .repository
            .begin(&Revision::new(VersionActor::Person, Via::Rollback))
            .await?;
        let current = write.entry(id).await?.ok_or_else(|| missing(id))?;
        if current.record().version != expected {
            return Err(AppError::version_conflict("memory entry", id));
        }
        let restored = invalid(current.edited(content.content(), self.clock.now()))?;
        if restored != current {
            let change = write.update(&restored, expected).await?;
            write.commit().await?;
            self.signal.notify(&change);
        }
        self.stored(id).await
    }

    /// The project and board of an old scope must still exist.
    async fn scope_exists(&self, id: Id<MemoryEntry>, scope: MemoryScope) -> Result<(), AppError> {
        let gone = || {
            AppError::conflict(
                "memory-version-scope-gone",
                format!("the project or board of that version of {id} no longer exists"),
            )
        };
        match scope {
            MemoryScope::Global => Ok(()),
            MemoryScope::Project(project) => self
                .projects
                .get(project)
                .await?
                .map(|_| ())
                .ok_or_else(gone),
            MemoryScope::Board { project, board } => {
                let found = self.boards.get(board).await?;
                match found {
                    Some(summary) if summary.board.project() == project => Ok(()),
                    _ => Err(gone()),
                }
            }
        }
    }

    /// Drops the versions of every entry that the keep rules no longer hold; counts them.
    pub async fn prune_history(&self) -> Result<u64, AppError> {
        self.repository.prune_history(self.clock.now()).await
    }
}

/// The periodic pass: syncs every source, drops what the keep rules no longer hold, consolidates.
pub struct SyncAndPrune {
    sources: Arc<MemorySourceService>,
    memory: Arc<MemoryService>,
    /// The pass at daemon start syncs and prunes only; the consolidation waits for the next.
    started: AtomicBool,
}

impl SyncAndPrune {
    #[must_use]
    pub fn new(sources: Arc<MemorySourceService>, memory: Arc<MemoryService>) -> Self {
        Self {
            sources,
            memory,
            started: AtomicBool::new(false),
        }
    }
}

#[async_trait]
impl SyncAll for SyncAndPrune {
    async fn sync_all(&self) {
        self.sources.sync_all().await;
        if let Err(error) = self.memory.prune_history().await {
            tracing::warn!(%error, "cannot prune the memory history");
        }
        if let Err(error) = self.memory.prune_gaps().await {
            tracing::warn!(%error, "cannot prune the searches without a hit");
        }
        // the first pass is at start, when a person or a test may be at work on the entries
        if self.started.swap(true, Ordering::SeqCst)
            && let Err(error) = self.memory.consolidate_if_due().await
        {
            tracing::warn!(%error, "cannot consolidate the memory");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actors_become_the_revision_their_writes_are_kept_under() {
        assert_eq!(MemoryActor::Person.revision(), Revision::person());
        let session = MemoryActor::Agent {
            writer: Some(String::from("claude-code:ARC")),
        };
        assert_eq!(
            session.revision().by,
            VersionActor::Session(String::from("claude-code:ARC"))
        );
        let run = MemoryActor::Agent {
            writer: Some(String::from("run:3")),
        };
        assert_eq!(
            run.revision().by,
            VersionActor::Agent(String::from("run:3"))
        );
    }
}
