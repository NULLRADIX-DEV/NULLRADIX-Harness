//! The version history of memory entries: who changed what, and what a restore brings back.

use strum::{EnumString, IntoStaticStr, VariantArray};

use crate::{
    MemoryChanges, MemoryDetails, MemoryKind, MemoryRecord, MemoryScope, MemoryState, Timestamp,
    Validity,
};

/// Versions kept per entry whatever their age.
pub const HISTORY_KEEP_VERSIONS: usize = 50;
/// Days a version is kept when it is not among the newest ones.
pub const HISTORY_KEEP_DAYS: i64 = 90;
/// Versions kept per entry at most, whatever their age.
pub const HISTORY_MAX_VERSIONS: usize = 500;
/// Characters of the id of an actor; the table checks the same.
pub const HISTORY_ACTOR_MAX: usize = 200;

/// Who made a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionActor {
    Person,
    /// A run of an agent, or the sync of a source.
    Agent(String),
    /// An interactive Claude Code session.
    Session(String),
}

impl VersionActor {
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Person => "person",
            Self::Agent(_) => "agent",
            Self::Session(_) => "session",
        }
    }

    #[must_use]
    pub fn id(&self) -> Option<&str> {
        match self {
            Self::Person => None,
            Self::Agent(id) | Self::Session(id) => Some(id),
        }
    }

    /// The actor stored as kind and id; none when the pair is no actor.
    #[must_use]
    pub fn parse(kind: &str, id: Option<&str>) -> Option<Self> {
        let named = |id: Option<&str>| {
            id.filter(|id| (1..=HISTORY_ACTOR_MAX).contains(&id.chars().count()))
                .map(str::to_owned)
        };
        match (kind, id) {
            ("person", None) => Some(Self::Person),
            ("agent", id) => named(id).map(Self::Agent),
            ("session", id) => named(id).map(Self::Session),
            _ => None,
        }
    }

    /// The actor of an entry's writer text: `session:` and `claude-code:` are sessions.
    #[must_use]
    pub fn of_writer(writer: Option<&str>) -> Self {
        let text: String = writer
            .unwrap_or("unknown")
            .chars()
            .take(HISTORY_ACTOR_MAX)
            .collect();
        if text.starts_with("session:") || text.starts_with("claude-code:") {
            Self::Session(text)
        } else {
            Self::Agent(text)
        }
    }
}

/// How a change reached the entry; it tells import, sync and a restore from plain edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    Direct,
    Import,
    Sync,
    /// A restore of an older version.
    Rollback,
}

/// Who changes an entry and how; a write keeps the old state under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revision {
    pub by: VersionActor,
    pub via: Via,
    /// When the change happens, if that differs from the entry's `updated_at`.
    pub at: Option<Timestamp>,
}

impl Revision {
    #[must_use]
    pub const fn new(by: VersionActor, via: Via) -> Self {
        Self { by, via, at: None }
    }

    /// Dates the history row by `at`, for a change that keeps the entry's `updated_at`.
    #[must_use]
    pub const fn at(mut self, at: Timestamp) -> Self {
        self.at = Some(at);
        self
    }

    #[must_use]
    pub const fn person() -> Self {
        Self::new(VersionActor::Person, Via::Direct)
    }

    /// The sync of the source named `source`.
    #[must_use]
    pub fn sync(source: impl std::fmt::Display) -> Self {
        Self::new(VersionActor::Agent(format!("sync:{source}")), Via::Sync)
    }
}

/// What kind of change a version stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, IntoStaticStr, EnumString, VariantArray)]
#[strum(serialize_all = "kebab-case")]
pub enum ChangeKind {
    Edit,
    Confirm,
    Reject,
    Archive,
    Restore,
    /// A restore of an older version.
    Rollback,
    /// A sync took a changed file.
    Sync,
    /// A Markdown import overwrote the entry.
    Import,
}

impl ChangeKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }

    /// The kind of the change from `old` to `new`.
    #[must_use]
    pub fn of(old: &MemoryRecord, new: &MemoryRecord, via: Via) -> Self {
        match via {
            Via::Rollback => return Self::Rollback,
            Via::Import => return Self::Import,
            Via::Direct | Via::Sync => {}
        }
        match (old.state, new.state) {
            (MemoryState::Proposed, MemoryState::Active) => Self::Confirm,
            (_, MemoryState::Rejected) if old.state != new.state => Self::Reject,
            (_, MemoryState::Archived) if old.state != new.state => Self::Archive,
            (MemoryState::Archived, MemoryState::Active) => Self::Restore,
            _ if via == Via::Sync => Self::Sync,
            _ => Self::Edit,
        }
    }
}

/// The fields of an entry a version keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemorySnapshot {
    pub scope: MemoryScope,
    pub kind: MemoryKind,
    pub state: MemoryState,
    pub title: String,
    pub body: String,
    pub tags: Vec<String>,
    pub always: bool,
    pub validity: Validity,
    pub details: MemoryDetails,
    pub decided_at: Option<Timestamp>,
    pub decision_note: Option<String>,
}

impl MemorySnapshot {
    #[must_use]
    pub fn of(record: &MemoryRecord) -> Self {
        Self {
            scope: record.scope,
            kind: record.kind,
            state: record.state,
            title: record.title.clone(),
            body: record.body.clone(),
            tags: record.tags.clone(),
            always: record.always,
            validity: record.validity,
            details: record.details.clone(),
            decided_at: record.decided_at,
            decision_note: record.decision_note.clone(),
        }
    }

    /// What a restore sets: the content, never the state or the decision.
    #[must_use]
    pub fn content(&self) -> MemoryChanges {
        MemoryChanges {
            scope: Some(self.scope),
            kind: Some(self.kind),
            title: Some(self.title.clone()),
            body: Some(self.body.clone()),
            tags: Some(self.tags.clone()),
            always: Some(self.always),
            validity: Some(self.validity),
            details: Some(self.details.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;
    use crate::{Id, MemoryDraft, MemoryEntry};

    fn entry() -> MemoryEntry {
        let draft = MemoryDraft::new(
            MemoryScope::Global,
            MemoryKind::Rule,
            "Use WAL",
            "Always WAL.",
            &["store"],
            false,
            Validity::default(),
        )
        .unwrap();
        MemoryEntry::by_person(
            Id::from_uuid(Uuid::from_u128(1)),
            draft,
            Timestamp::from_millis(1),
        )
    }

    fn kind(old: &MemoryEntry, new: &MemoryEntry, via: Via) -> ChangeKind {
        ChangeKind::of(old.record(), new.record(), via)
    }

    #[test]
    fn a_change_is_named_by_the_state_it_moves_to() {
        let now = Timestamp::from_millis(2);
        let active = entry();
        let archived = active.archived(now).unwrap();
        assert_eq!(kind(&active, &archived, Via::Direct), ChangeKind::Archive);
        let back = archived.restored(now).unwrap();
        assert_eq!(kind(&archived, &back, Via::Direct), ChangeKind::Restore);
        let mut record = active.record().clone();
        record.state = MemoryState::Proposed;
        let proposal = MemoryEntry::restore(record);
        let confirmed = proposal.confirmed(None, now).unwrap();
        assert_eq!(
            kind(&proposal, &confirmed, Via::Direct),
            ChangeKind::Confirm
        );
        let rejected = proposal.rejected(None, now).unwrap();
        assert_eq!(kind(&proposal, &rejected, Via::Direct), ChangeKind::Reject);
        let edited = active
            .edited(
                MemoryChanges {
                    title: Some(String::from("Use WAL mode")),
                    ..MemoryChanges::default()
                },
                now,
            )
            .unwrap();
        assert_eq!(kind(&active, &edited, Via::Direct), ChangeKind::Edit);
    }

    #[test]
    fn import_rollback_and_sync_name_the_way_in() {
        let now = Timestamp::from_millis(2);
        let active = entry();
        let archived = active.archived(now).unwrap();
        assert_eq!(kind(&active, &archived, Via::Import), ChangeKind::Import);
        assert_eq!(
            kind(&active, &archived, Via::Rollback),
            ChangeKind::Rollback
        );
        assert_eq!(kind(&active, &active, Via::Sync), ChangeKind::Sync);
        assert_eq!(kind(&active, &archived, Via::Sync), ChangeKind::Archive);
    }

    #[test]
    fn a_snapshot_content_leaves_state_and_decision_out() {
        let snapshot = MemorySnapshot::of(entry().record());
        let changes = snapshot.content();
        assert_eq!(changes.title.as_deref(), Some("Use WAL"));
        assert_eq!(changes.scope, Some(MemoryScope::Global));
        assert!(changes.validity.is_some() && changes.details.is_some());
    }

    #[test]
    fn actors_read_back_as_stored() {
        for actor in [
            VersionActor::Person,
            VersionActor::Agent(String::from("run:1")),
            VersionActor::Session(String::from("claude-code:ARC")),
        ] {
            assert_eq!(VersionActor::parse(actor.kind(), actor.id()), Some(actor));
        }
        assert_eq!(VersionActor::parse("person", Some("x")), None);
        assert_eq!(VersionActor::parse("agent", None), None);
        assert_eq!(VersionActor::parse("robot", Some("x")), None);
        assert_eq!(
            VersionActor::of_writer(Some("claude-code:none")),
            VersionActor::Session(String::from("claude-code:none"))
        );
        assert_eq!(
            VersionActor::of_writer(Some("run:7")),
            VersionActor::Agent(String::from("run:7"))
        );
        assert_eq!(
            VersionActor::of_writer(None),
            VersionActor::Agent(String::from("unknown"))
        );
    }
}
