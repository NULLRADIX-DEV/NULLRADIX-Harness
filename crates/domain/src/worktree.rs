use strum::{EnumIter, EnumString, IntoStaticStr};

use crate::{
    Id, Repository, Runner, TargetBranch, TextError, Ticket, TicketKey, TicketStatus, Timestamp,
    Version, areas_overlap, required_text,
};

pub const WORKTREE_BRANCH_MAX: usize = 400;
pub const WORKTREE_PATH_MAX: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WorktreeError {
    #[error("the branch {0}")]
    Branch(TextError),
    #[error("the worktree path {0}")]
    Path(TextError),
}

/// The branch a worktree has checked out, such as `ticket/ARC-0007-fix-it`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WorktreeBranch(String);

impl WorktreeBranch {
    pub fn parse(text: &str) -> Result<Self, WorktreeError> {
        required_text(text, WORKTREE_BRANCH_MAX)
            .map(|branch| Self(branch.to_owned()))
            .map_err(WorktreeError::Branch)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The folder of a worktree on its runner, with forward slashes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WorktreePath(String);

impl WorktreePath {
    pub fn parse(text: &str) -> Result<Self, WorktreeError> {
        required_text(text, WORKTREE_PATH_MAX)
            .map(|path| Self(path.to_owned()))
            .map_err(WorktreeError::Path)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Why a worktree exists; research and plan worktrees are detached and temporary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString, EnumIter)]
#[strum(serialize_all = "kebab-case")]
pub enum WorktreePurpose {
    Work,
    Research,
    Plan,
}

impl WorktreePurpose {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// Whether the folder should exist; the runner brings the actual state there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString, EnumIter)]
#[strum(serialize_all = "kebab-case")]
pub enum DesiredState {
    Present,
    Absent,
}

impl DesiredState {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// What the runner last reported about the folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString, EnumIter)]
#[strum(serialize_all = "kebab-case")]
pub enum ActualState {
    Unknown,
    Creating,
    Present,
    Removing,
    Removed,
    Failed,
}

impl ActualState {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// The setup commands of a new worktree; `none` when nothing is configured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString, EnumIter)]
#[strum(serialize_all = "kebab-case")]
pub enum SetupState {
    #[strum(serialize = "none")]
    Unset,
    Pending,
    Done,
    Failed,
}

impl SetupState {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// What a new worktree brings; the states start as nothing happened yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeDraft {
    pub repository: Id<Repository>,
    pub runner: Id<Runner>,
    pub branch: WorktreeBranch,
    pub target_branch: Option<TargetBranch>,
    pub path: WorktreePath,
    pub purpose: WorktreePurpose,
}

/// Every stored field of a worktree, for persistence adapters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeRecord {
    pub id: Id<Worktree>,
    pub repository: Id<Repository>,
    pub runner: Id<Runner>,
    pub branch: WorktreeBranch,
    pub target_branch: Option<TargetBranch>,
    pub path: WorktreePath,
    pub purpose: WorktreePurpose,
    pub desired: DesiredState,
    pub actual: ActualState,
    pub setup: SetupState,
    pub ready_to_merge: bool,
    pub last_error: Option<String>,
    /// When the runner last reported the actual state.
    pub observed_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub version: Version,
}

/// A registry entry of legacy `worktrees.json`: it stays, even after its folder is gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree(WorktreeRecord);

impl Worktree {
    #[must_use]
    pub fn new(id: Id<Self>, draft: WorktreeDraft, now: Timestamp) -> Self {
        Self(WorktreeRecord {
            id,
            repository: draft.repository,
            runner: draft.runner,
            branch: draft.branch,
            target_branch: draft.target_branch,
            path: draft.path,
            purpose: draft.purpose,
            desired: DesiredState::Present,
            actual: ActualState::Unknown,
            setup: SetupState::Unset,
            ready_to_merge: false,
            last_error: None,
            observed_at: None,
            created_at: now,
            updated_at: now,
            version: Version::INITIAL,
        })
    }

    #[must_use]
    pub const fn restore(record: WorktreeRecord) -> Self {
        Self(record)
    }

    #[must_use]
    pub const fn record(&self) -> &WorktreeRecord {
        &self.0
    }

    #[must_use]
    pub const fn id(&self) -> Id<Self> {
        self.0.id
    }

    #[must_use]
    pub const fn branch(&self) -> &WorktreeBranch {
        &self.0.branch
    }

    #[must_use]
    pub const fn path(&self) -> &WorktreePath {
        &self.0.path
    }

    /// The worktree as the runner reported it after creating the folder.
    #[must_use]
    pub fn seen_present(mut self, at: Timestamp) -> Self {
        self.0.actual = ActualState::Present;
        self.0.observed_at = Some(at);
        self
    }

    /// Legacy `removed`: its folder is gone or on its way out.
    #[must_use]
    pub fn removed(&self) -> bool {
        self.0.desired == DesiredState::Absent || self.0.actual == ActualState::Removed
    }
}

const SLUG_MAX: usize = 40;

/// Short title for branch names: lowercase, umlauts spelled out, other runs one dash.
#[must_use]
pub fn slug(title: &str) -> String {
    let slug = slug_from(title, SLUG_MAX);
    if slug.is_empty() {
        String::from("ticket")
    } else {
        slug
    }
}

/// Like `slug`, cut to `max` characters and empty when nothing usable is left.
#[must_use]
pub(crate) fn slug_from(title: &str, max: usize) -> String {
    let mut dashed = String::with_capacity(title.len());
    for letter in title.to_lowercase().chars() {
        match letter {
            '\u{e4}' => dashed.push_str("ae"),
            '\u{f6}' => dashed.push_str("oe"),
            '\u{fc}' => dashed.push_str("ue"),
            '\u{df}' => dashed.push_str("ss"),
            'a'..='z' | '0'..='9' => dashed.push(letter),
            _ if !dashed.ends_with('-') => dashed.push('-'),
            _ => {}
        }
    }
    shorten(dashed.trim_matches('-'), max)
}

/// Cuts at the last dash within the limit; no word is split.
fn shorten(slug: &str, max: usize) -> String {
    if slug.len() <= max {
        return slug.to_owned();
    }
    let cut = &slug[..max];
    let short = match cut.rfind('-') {
        Some(dash) if dash > 0 => &cut[..dash],
        _ => cut,
    };
    short.trim_end_matches('-').to_owned()
}

/// The branch of a ticket's own worktree, such as `ticket/ARC-0007-fix-login`.
#[must_use]
pub fn ticket_branch(key: &TicketKey, title: &str) -> WorktreeBranch {
    WorktreeBranch(format!("ticket/{key}-{}", slug(title)))
}

/// The ticket's worktree folder `<parent>/<name>-worktrees/<KEY>` next to the main checkout.
pub fn ticket_worktree_path(root: &str, key: &TicketKey) -> Result<WorktreePath, WorktreeError> {
    let root = root.replace('\\', "/");
    let root = root.trim_end_matches('/');
    let path = match root.rsplit_once('/') {
        Some((parent, name)) => format!("{parent}/{name}-worktrees/{key}"),
        None => format!("{root}-worktrees/{key}"),
    };
    WorktreePath::parse(&path)
}

/// A registry entry as auto-join sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinCandidate<'a> {
    pub worktree: &'a Worktree,
    pub folder_exists: bool,
    /// Targets of the tickets in its list still existing.
    pub targets: Vec<Option<TargetBranch>>,
    /// Specs of the tickets in its list still existing.
    pub specs: Vec<Option<String>>,
    /// An unfinished ticket of the list touches the same files.
    pub overlap: bool,
    /// A ticket of the list has an active team, which keeps its worktree to itself.
    pub team: bool,
}

/// What a ticket asks of the worktree it joins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JoinWish<'a> {
    pub target: Option<&'a TargetBranch>,
    pub spec: Option<&'a str>,
    /// A ticket without a spec joins nobody, as the dispatcher wants it.
    pub same_spec_only: bool,
}

/// The first entry the ticket may join: same spec, same target and no overlap.
#[must_use]
pub fn pick_join(candidates: &[JoinCandidate<'_>], wish: JoinWish<'_>) -> Option<usize> {
    if wish.same_spec_only && wish.spec.is_none() {
        return None;
    }
    candidates.iter().position(|candidate| {
        !candidate.worktree.removed()
            && !candidate.worktree.record().ready_to_merge
            && candidate.folder_exists
            && candidate
                .targets
                .iter()
                .all(|other| other.as_ref() == wish.target)
            && candidate
                .specs
                .iter()
                .all(|other| other.as_deref() == wish.spec)
            && !candidate.overlap
            && !candidate.team
    })
}

/// The first unfinished ticket of a worktree's list, other than `ticket`, touching the same paths.
#[must_use]
pub fn overlapping<'a>(ticket: &Ticket, list: &'a [Ticket]) -> Option<&'a Ticket> {
    let touches = &ticket.record().touches;
    list.iter().find(|other| {
        other.id() != ticket.id()
            && other.status().is_open()
            && areas_overlap(touches, &other.record().touches)
    })
}

/// A ticket in a worktree's list; the list never shrinks, a link only ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeTicket {
    pub ticket: Id<Ticket>,
    pub key: TicketKey,
    /// Join order; 0 owns the worktree.
    pub position: u32,
    pub joined_at: Timestamp,
    /// When the ticket's branch and worktree were cleared.
    pub released_at: Option<Timestamp>,
}

impl WorktreeTicket {
    /// Whether the ticket still shows this worktree as its branch and folder.
    #[must_use]
    pub const fn live(&self) -> bool {
        self.released_at.is_none()
    }
}

/// Prefix of a block reason the merge wrote; such a ticket counts as finished.
pub const MERGE_REASON: &str = "Merge:";

/// Whether the ticket no longer holds its worktree open for the merge.
#[must_use]
pub fn finished_for_merge(status: TicketStatus, blocked_reason: Option<&str>) -> bool {
    match status {
        TicketStatus::Done | TicketStatus::NotNeeded => true,
        TicketStatus::Blocked => blocked_reason.unwrap_or_default().starts_with(MERGE_REASON),
        _ => false,
    }
}

/// Ready when at least one ticket still carries the branch and all of them are finished.
#[must_use]
pub fn ready_to_merge<'a>(live: impl IntoIterator<Item = &'a Ticket>) -> bool {
    let mut any = false;
    for ticket in live {
        let record = ticket.record();
        if !finished_for_merge(record.status, record.blocked_reason.as_deref()) {
            return false;
        }
        any = true;
    }
    any
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id<T>(value: u128) -> Id<T> {
        Id::from_uuid(uuid::Uuid::from_u128(value))
    }

    #[test]
    fn branches_and_paths_are_trimmed_and_limited() {
        assert_eq!(
            WorktreeBranch::parse(" ticket/ARC-0001-a ")
                .unwrap()
                .as_str(),
            "ticket/ARC-0001-a"
        );
        assert_eq!(
            WorktreeBranch::parse(&"b".repeat(401)),
            Err(WorktreeError::Branch(TextError::TooLong(400)))
        );
        assert_eq!(
            WorktreePath::parse(" "),
            Err(WorktreeError::Path(TextError::Empty))
        );
        assert_eq!(
            WorktreePath::parse(&"p".repeat(501)),
            Err(WorktreeError::Path(TextError::TooLong(500)))
        );
    }

    #[test]
    fn states_keep_their_stored_names() {
        assert_eq!(SetupState::Unset.as_str(), "none");
        assert_eq!("none".parse::<SetupState>(), Ok(SetupState::Unset));
        assert_eq!(ActualState::Removing.as_str(), "removing");
        assert_eq!("absent".parse::<DesiredState>(), Ok(DesiredState::Absent));
        assert_eq!(WorktreePurpose::Research.as_str(), "research");
    }

    #[test]
    fn new_worktrees_are_wanted_and_not_yet_seen() {
        let draft = WorktreeDraft {
            repository: id(1),
            runner: id(2),
            branch: WorktreeBranch::parse("ticket/ARC-0001-a").unwrap(),
            target_branch: None,
            path: WorktreePath::parse("/work/arches-worktrees/ARC-0001").unwrap(),
            purpose: WorktreePurpose::Work,
        };
        let worktree = Worktree::new(id(3), draft, Timestamp::from_millis(4));
        let record = worktree.record();
        assert_eq!(
            (record.desired, record.actual, record.setup),
            (
                DesiredState::Present,
                ActualState::Unknown,
                SetupState::Unset
            )
        );
        assert!(!record.ready_to_merge);
        assert_eq!(record.version, Version::INITIAL);
        assert_eq!(Worktree::restore(record.clone()), worktree);
        assert!(!worktree.removed());
        let seen = worktree.seen_present(Timestamp::from_millis(9));
        assert_eq!(seen.record().actual, ActualState::Present);
        assert_eq!(seen.record().observed_at, Some(Timestamp::from_millis(9)));
    }

    #[test]
    fn slugs_follow_the_legacy_rules() {
        assert_eq!(slug("Login Formular bauen"), "login-formular-bauen");
        assert_eq!(
            slug("Gr\u{f6}\u{df}e \u{e4}ndern f\u{fc}r \u{dc}bersicht"),
            "groesse-aendern-fuer-uebersicht"
        );
        assert_eq!(slug("  --Fix: the  (API)!! "), "fix-the-api");
        assert_eq!(slug("Caf\u{e9}"), "caf");
        assert_eq!(slug("!!!"), "ticket");
        assert_eq!(slug(""), "ticket");
        let long = slug("one two three four five six seven eight nine ten");
        assert_eq!(long, "one-two-three-four-five-six-seven-eight");
        assert!(long.len() <= 40);
        assert_eq!(slug(&"a".repeat(45)), "a".repeat(40));
    }

    #[test]
    fn ticket_branches_and_folders_derive_from_key_and_root() {
        let key = TicketKey::parse("ARC-7").unwrap();
        assert_eq!(
            ticket_branch(&key, "Fix the login").as_str(),
            "ticket/ARC-0007-fix-the-login"
        );
        let path = |root: &str| ticket_worktree_path(root, &key).unwrap();
        assert_eq!(
            path("C:/work/Arches").as_str(),
            "C:/work/Arches-worktrees/ARC-0007"
        );
        assert_eq!(
            path(r"C:\work\Arches\").as_str(),
            "C:/work/Arches-worktrees/ARC-0007"
        );
        assert_eq!(path("/arches").as_str(), "/arches-worktrees/ARC-0007");
        assert!(ticket_worktree_path(&format!("/{}", "x".repeat(500)), &key).is_err());
    }

    fn worktree(change: impl FnOnce(&mut WorktreeRecord)) -> Worktree {
        let draft = WorktreeDraft {
            repository: id(1),
            runner: id(2),
            branch: WorktreeBranch::parse("ticket/ARC-0001-a").unwrap(),
            target_branch: None,
            path: WorktreePath::parse("/work/arches-worktrees/ARC-0001").unwrap(),
            purpose: WorktreePurpose::Work,
        };
        let mut record = Worktree::new(id(3), draft, Timestamp::from_millis(4))
            .record()
            .clone();
        change(&mut record);
        Worktree::restore(record)
    }

    fn candidate<'a>(worktree: &'a Worktree, target: Option<&str>) -> JoinCandidate<'a> {
        JoinCandidate {
            worktree,
            folder_exists: true,
            targets: vec![target.and_then(|name| TargetBranch::parse(name).unwrap())],
            specs: vec![None],
            overlap: false,
            team: false,
        }
    }

    fn wish<'a>(target: Option<&'a TargetBranch>, spec: Option<&'a str>) -> JoinWish<'a> {
        JoinWish {
            target,
            spec,
            same_spec_only: false,
        }
    }

    #[test]
    fn auto_join_takes_the_first_open_entry_with_the_same_target() {
        let release = TargetBranch::parse("release").unwrap();
        let open = worktree(|_| {});
        let absent = worktree(|record| record.desired = DesiredState::Absent);
        let removed = worktree(|record| record.actual = ActualState::Removed);
        let ready = worktree(|record| record.ready_to_merge = true);
        assert!(absent.removed() && removed.removed());
        let blocked = [
            candidate(&absent, None),
            candidate(&removed, None),
            candidate(&ready, None),
            JoinCandidate {
                folder_exists: false,
                ..candidate(&open, None)
            },
            JoinCandidate {
                overlap: true,
                ..candidate(&open, None)
            },
            JoinCandidate {
                team: true,
                ..candidate(&open, None)
            },
            candidate(&open, Some("release")),
        ];
        assert_eq!(pick_join(&blocked, wish(None, None)), None);
        assert_eq!(pick_join(&blocked, wish(release.as_ref(), None)), Some(6));
        let first = [
            candidate(&open, Some("release")),
            candidate(&open, None),
            candidate(&open, None),
        ];
        assert_eq!(pick_join(&first, wish(None, None)), Some(1));
        let mixed = JoinCandidate {
            targets: vec![None, release.clone()],
            ..candidate(&open, None)
        };
        assert_eq!(pick_join(&[mixed], wish(None, None)), None);
        let empty = JoinCandidate {
            targets: Vec::new(),
            specs: Vec::new(),
            ..candidate(&open, None)
        };
        assert_eq!(pick_join(&[empty], wish(release.as_ref(), None)), Some(0));
    }

    #[test]
    fn auto_join_needs_the_same_spec_in_every_ticket_of_the_entry() {
        let open = worktree(|_| {});
        let with = |specs: &[Option<&str>]| JoinCandidate {
            specs: specs.iter().map(|spec| spec.map(str::to_owned)).collect(),
            ..candidate(&open, None)
        };
        let login = Some("001-login");
        let entries = [
            with(&[Some("002-board")]),
            with(&[login, None]),
            with(&[login, login]),
        ];
        assert_eq!(pick_join(&entries, wish(None, login)), Some(2));
        assert_eq!(pick_join(&entries, wish(None, Some("003-x"))), None);
        assert_eq!(pick_join(&[with(&[None])], wish(None, None)), Some(0));
    }

    #[test]
    fn the_dispatcher_never_joins_a_ticket_without_a_spec() {
        let open = worktree(|_| {});
        let entries = [candidate(&open, None)];
        let strict = |spec| JoinWish {
            same_spec_only: true,
            ..wish(None, spec)
        };
        assert_eq!(pick_join(&entries, strict(None)), None);
        assert_eq!(pick_join(&entries, wish(None, None)), Some(0));
        let specs = [JoinCandidate {
            specs: vec![Some(String::from("001-login"))],
            ..candidate(&open, None)
        }];
        assert_eq!(pick_join(&specs, strict(Some("001-login"))), Some(0));
    }

    fn ticket(status: TicketStatus, reason: Option<&str>) -> Ticket {
        use crate::{Board, BoardName, Priority, TicketDraft, TicketTitle};
        let board = Board::new(
            id(1),
            id(2),
            BoardName::parse("Main").unwrap(),
            id(3),
            Timestamp::from_millis(5),
        );
        let draft = TicketDraft {
            title: TicketTitle::parse("Fix it").unwrap(),
            description: String::new(),
            acceptance: String::new(),
            status,
            priority: Priority::Normal,
            labels: Vec::new(),
            depends_on: Vec::new(),
            needs_planning: false,
            target_branch: None,
            spec: None,
            spec_task: None,
            touches: Vec::new(),
            consumes: Vec::new(),
            produces: Vec::new(),
        };
        let key = TicketKey::parse("ARC-1").unwrap();
        let created = Ticket::new(id(4), key, &board, draft, id(3), Timestamp::from_millis(9));
        let mut record = created.record().clone();
        record.blocked_reason = reason.map(str::to_owned);
        Ticket::restore(record)
    }

    fn touching(number: u128, status: TicketStatus, touches: &[&str]) -> Ticket {
        let mut record = ticket(status, None).record().clone();
        record.id = id(number);
        record.touches = touches.iter().map(|path| (*path).to_owned()).collect();
        Ticket::restore(record)
    }

    #[test]
    fn a_ticket_overlaps_the_unfinished_others_that_touch_the_same_paths() {
        let open = TicketStatus::InProgress;
        let mine = touching(10, open, &["src/login"]);
        let list = [
            touching(10, open, &["src/login"]),
            touching(11, open, &["docs"]),
            touching(12, TicketStatus::Done, &["src/login"]),
            touching(13, open, &["src"]),
            touching(14, open, &["src/login/form"]),
        ];
        let found = overlapping(&mine, &list).unwrap();
        assert_eq!(found.id(), id(13), "itself and finished ones do not count");
        assert!(overlapping(&mine, &list[..3]).is_none());
        let nothing = touching(15, open, &[]);
        assert!(
            overlapping(&nothing, &list).is_none(),
            "no paths, no overlap"
        );
    }

    #[test]
    fn finished_tickets_follow_the_legacy_table() {
        let table = [
            (TicketStatus::Done, None, true),
            (TicketStatus::NotNeeded, None, true),
            (TicketStatus::Blocked, Some("Merge: conflict in a.rs"), true),
            (TicketStatus::Blocked, Some("Merge:"), true),
            (TicketStatus::Blocked, Some(" Merge: padded"), false),
            (TicketStatus::Blocked, Some("merge: lower case"), false),
            (
                TicketStatus::Blocked,
                Some("Human Interaction: review"),
                false,
            ),
            (TicketStatus::Blocked, None, false),
            (TicketStatus::InProgress, None, false),
            (TicketStatus::Planned, Some("Merge: stale"), false),
            (TicketStatus::Backlog, None, false),
            (TicketStatus::InPlanning, None, false),
        ];
        for (status, reason, finished) in table {
            assert_eq!(
                finished_for_merge(status, reason),
                finished,
                "{status:?} {reason:?}"
            );
        }
    }

    #[test]
    fn a_worktree_is_ready_once_all_its_live_tickets_are_finished() {
        let done = ticket(TicketStatus::Done, None);
        let merge = ticket(TicketStatus::Blocked, Some("Merge: conflict"));
        let open = ticket(TicketStatus::InProgress, None);
        assert!(!ready_to_merge([]));
        assert!(ready_to_merge([&done]));
        assert!(ready_to_merge([&done, &merge]));
        assert!(!ready_to_merge([&done, &open]));
        assert!(!ready_to_merge([&open, &done]));
    }
}
