//! Which interactive sessions wait for the person, and the words about them.

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use nullradix_domain::{SessionState, Timestamp};

use super::texts::squeeze;
use crate::notifier::{Notice, NoticeKind, NoticeSubject};

/// Sessions kept as waiting or done; the oldest one beyond is forgotten.
const PENDING_MAX: usize = 256;

/// How long a session stays counted; one never seen again, such as after a crash, goes after it.
const PENDING_MAX_AGE: Duration = Duration::from_hours(6);

/// Sessions whose last stamp is remembered; the oldest one beyond is forgotten.
const SEEN_MAX: usize = 1024;

/// Longest label of a session in the collected notice, so three of them and the rest fit a line.
pub const LABEL_MAX: usize = 20;

/// Sessions the collected notice names.
const NAMED: usize = 3;

/// Characters of a session id used when nothing else names it.
const SHORT_ID: usize = 8;

const BACK: &str = "Back to the session";

/// What a session wants from the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttentionKind {
    /// It needs an answer.
    Waiting,
    /// It is done.
    Ready,
}

impl AttentionKind {
    /// What the change from `before` to `after` tells the person, if anything.
    #[must_use]
    pub const fn of(before: Option<SessionState>, after: SessionState) -> Option<Self> {
        match after {
            SessionState::Waiting if !matches!(before, Some(SessionState::Waiting)) => {
                Some(Self::Waiting)
            }
            SessionState::Idle
                if matches!(before, Some(SessionState::Running | SessionState::Waiting)) =>
            {
                Some(Self::Ready)
            }
            _ => None,
        }
    }
}

/// A session that waits for the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingSession {
    pub id: String,
    pub kind: AttentionKind,
    pub label: String,
    /// When it began to wait or turned ready.
    pub since: Timestamp,
}

/// Remembers the sessions that wait, in the order they began to.
#[derive(Debug, Default)]
pub struct AttentionTracker {
    pending: Vec<PendingSession>,
    /// The newest stamp applied per session; an older one arriving late is stale.
    seen: HashMap<String, i64>,
    order: VecDeque<String>,
}

impl AttentionTracker {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies one change at `now`; a stale one is dropped, and so are entries past the age limit.
    pub fn observe(
        &mut self,
        id: &str,
        stamp: i64,
        now: Timestamp,
        before: Option<SessionState>,
        after: SessionState,
        label: &str,
    ) -> Option<AttentionKind> {
        self.pending
            .retain(|session| now.saturating_since(session.since) <= PENDING_MAX_AGE);
        if self.seen.get(id).is_some_and(|seen| stamp <= *seen) {
            return None;
        }
        self.remember(id, stamp);
        if matches!(after, SessionState::Running | SessionState::Ended) {
            self.pending.retain(|session| session.id != id);
            return None;
        }
        let kind = AttentionKind::of(before, after)?;
        self.add(id, kind, label, now);
        Some(kind)
    }

    /// The waiting sessions in the order they began to wait.
    #[must_use]
    pub fn pending(&self) -> &[PendingSession] {
        &self.pending
    }

    fn remember(&mut self, id: &str, stamp: i64) {
        if self.seen.insert(id.to_owned(), stamp).is_none() {
            self.order.push_back(id.to_owned());
            if self.order.len() > SEEN_MAX
                && let Some(oldest) = self.order.pop_front()
            {
                self.seen.remove(&oldest);
            }
        }
    }

    fn add(&mut self, id: &str, kind: AttentionKind, label: &str, now: Timestamp) {
        if let Some(known) = self.pending.iter_mut().find(|session| session.id == id) {
            known.kind = kind;
            label.clone_into(&mut known.label);
            known.since = now;
            return;
        }
        self.pending.push(PendingSession {
            id: id.to_owned(),
            kind,
            label: label.to_owned(),
            since: now,
        });
        if self.pending.len() > PENDING_MAX {
            self.pending.remove(0);
        }
    }
}

/// What is known about a session that the notice names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionFacts {
    pub id: String,
    pub title: Option<String>,
    pub model: Option<String>,
    pub repository: Option<String>,
    /// Key and title of the first ticket the session works on.
    pub ticket: Option<(String, String)>,
}

fn filled(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|text| !text.is_empty())
}

impl SessionFacts {
    /// The ticket key, else the session title, else the repository, else the start of the id.
    #[must_use]
    pub fn label(&self) -> String {
        let name = self
            .ticket
            .as_ref()
            .map(|(key, _)| key.as_str())
            .filter(|key| !key.trim().is_empty())
            .or_else(|| filled(self.title.as_deref()))
            .or_else(|| filled(self.repository.as_deref()));
        match name {
            Some(name) => squeeze(name, LABEL_MAX),
            None => self.id.chars().take(SHORT_ID).collect(),
        }
    }

    /// `repository - KEY title`, the repository alone, else the label.
    fn first_line(&self) -> String {
        let ticket = self
            .ticket
            .as_ref()
            .map(|(key, title)| format!("{key} {title}"));
        let parts: Vec<&str> = [filled(self.repository.as_deref()), ticket.as_deref()]
            .into_iter()
            .flatten()
            .collect();
        if parts.is_empty() {
            self.label()
        } else {
            parts.join(" - ")
        }
    }

    /// `session title - model`, else a way back.
    fn second_line(&self) -> String {
        let parts: Vec<&str> = [filled(self.title.as_deref()), filled(self.model.as_deref())]
            .into_iter()
            .flatten()
            .collect();
        if parts.is_empty() {
            BACK.to_owned()
        } else {
            parts.join(" - ")
        }
    }

    /// The notice for this one session.
    #[must_use]
    pub fn notice(&self, kind: AttentionKind) -> Notice {
        Notice {
            kind: match kind {
                AttentionKind::Waiting => NoticeKind::SessionWaiting,
                AttentionKind::Ready => NoticeKind::SessionReady,
            },
            subject: NoticeSubject::Session(self.id.clone()),
            title: self.first_line(),
            text: self.second_line(),
        }
    }
}

/// The notice for two or more sessions: the heading, then both lines in the text.
#[must_use]
pub fn collected(pending: &[PendingSession]) -> Notice {
    let waiting = pending
        .iter()
        .filter(|session| session.kind == AttentionKind::Waiting)
        .count();
    let ready = pending.len() - waiting;
    let mut parts = Vec::new();
    if waiting > 0 {
        let verb = if waiting == 1 { "needs" } else { "need" };
        parts.push(format!("{waiting} {verb} an answer"));
    }
    if ready > 0 {
        let verb = if ready == 1 { "is" } else { "are" };
        parts.push(format!("{ready} {verb} done"));
    }
    let labels: Vec<&str> = pending
        .iter()
        .take(NAMED)
        .map(|session| session.label.as_str())
        .collect();
    let rest = pending.len() - labels.len();
    let mut names = labels.join(" - ");
    if rest > 0 {
        names = format!("{names} + {rest} more");
    }
    Notice {
        kind: NoticeKind::SessionsWaiting,
        subject: NoticeSubject::None,
        title: format!("{} sessions wait for you", pending.len()),
        text: format!("{}\n{names}", parts.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SessionState::{Ended, Idle, Running, Waiting};

    fn observed(
        tracker: &mut AttentionTracker,
        id: &str,
        stamp: i64,
        before: Option<SessionState>,
        after: SessionState,
    ) -> Option<AttentionKind> {
        tracker.observe(id, stamp, Timestamp::from_millis(0), before, after, id)
    }

    #[test]
    fn the_table_of_changes_tells_waiting_and_done_only() {
        use AttentionKind::{Ready, Waiting as Needs};
        let table = [
            (None, Waiting, Some(Needs)),
            (Some(Idle), Waiting, Some(Needs)),
            (Some(Running), Waiting, Some(Needs)),
            (Some(Ended), Waiting, Some(Needs)),
            (Some(Waiting), Waiting, None),
            (Some(Running), Idle, Some(Ready)),
            (Some(Waiting), Idle, Some(Ready)),
            (Some(Idle), Idle, None),
            (None, Idle, None),
            (Some(Ended), Idle, None),
            (Some(Idle), Running, None),
            (None, Running, None),
            (Some(Running), Ended, None),
            (Some(Waiting), Ended, None),
        ];
        for (before, after, kind) in table {
            assert_eq!(
                AttentionKind::of(before, after),
                kind,
                "{before:?} {after:?}"
            );
        }
    }

    #[test]
    fn waiting_and_done_sessions_are_kept_in_the_order_they_began() {
        let mut tracker = AttentionTracker::new();
        assert_eq!(
            observed(&mut tracker, "a", 1, Some(Running), Waiting),
            Some(AttentionKind::Waiting)
        );
        assert_eq!(
            observed(&mut tracker, "b", 2, Some(Running), Idle),
            Some(AttentionKind::Ready)
        );
        // the same state again adds nothing and moves nothing
        assert_eq!(observed(&mut tracker, "a", 3, Some(Waiting), Waiting), None);
        assert_eq!(observed(&mut tracker, "b", 4, Some(Idle), Idle), None);
        let ids: Vec<&str> = tracker.pending().iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["a", "b"]);
        // a waiting session that finishes keeps its place and turns ready
        observed(&mut tracker, "a", 5, Some(Waiting), Idle);
        assert_eq!(tracker.pending()[0].kind, AttentionKind::Ready);
        assert_eq!(tracker.pending()[0].id, "a");
    }

    #[test]
    fn running_or_ended_sessions_leave_the_list() {
        let mut tracker = AttentionTracker::new();
        observed(&mut tracker, "a", 1, Some(Running), Waiting);
        observed(&mut tracker, "b", 2, Some(Running), Waiting);
        observed(&mut tracker, "c", 3, Some(Running), Idle);
        assert_eq!(observed(&mut tracker, "a", 4, Some(Waiting), Running), None);
        assert_eq!(observed(&mut tracker, "c", 5, Some(Idle), Ended), None);
        let ids: Vec<&str> = tracker.pending().iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["b"]);
    }

    fn at(hours: i64) -> Timestamp {
        Timestamp::from_millis(hours * 3_600_000)
    }

    fn ids(tracker: &AttentionTracker) -> Vec<&str> {
        tracker.pending().iter().map(|s| s.id.as_str()).collect()
    }

    #[test]
    fn a_session_counted_for_too_long_leaves_with_the_next_change() {
        let mut tracker = AttentionTracker::new();
        tracker.observe("a", 1, at(0), Some(Running), Waiting, "a");
        tracker.observe("b", 2, at(5), Some(Running), Idle, "b");
        // exactly at the limit it stays
        tracker.observe("c", 3, at(6), Some(Running), Waiting, "c");
        assert_eq!(ids(&tracker), ["a", "b", "c"]);
        // past the limit it goes, and the others stay
        let kind = tracker.observe("d", 4, at(7), Some(Running), Waiting, "d");
        assert_eq!(kind, Some(AttentionKind::Waiting));
        assert_eq!(ids(&tracker), ["b", "c", "d"]);
        // a session that waits again starts its time over
        tracker.observe("b", 5, at(8), Some(Idle), Waiting, "b");
        tracker.observe("e", 6, at(13), Some(Running), Waiting, "e");
        assert_eq!(ids(&tracker), ["b", "d", "e"]);
        // a change that is dropped as stale still clears what is old
        tracker.observe("e", 6, at(40), Some(Running), Waiting, "e");
        assert_eq!(tracker.pending(), []);
    }

    #[test]
    fn a_change_older_than_one_applied_is_dropped() {
        let mut tracker = AttentionTracker::new();
        // the session was answered (stamp 9) before the waiting change (stamp 8) arrived
        assert_eq!(observed(&mut tracker, "a", 9, Some(Waiting), Running), None);
        assert_eq!(observed(&mut tracker, "a", 8, Some(Running), Waiting), None);
        assert_eq!(tracker.pending(), []);
        // the same stamp twice is the same change
        assert_eq!(
            observed(&mut tracker, "a", 10, Some(Running), Waiting),
            Some(AttentionKind::Waiting)
        );
        assert_eq!(
            observed(&mut tracker, "a", 10, Some(Running), Waiting),
            None
        );
        assert_eq!(tracker.pending().len(), 1);
    }

    #[test]
    fn stamps_of_one_session_do_not_hold_back_another() {
        let mut tracker = AttentionTracker::new();
        observed(&mut tracker, "a", 50, Some(Running), Idle);
        assert_eq!(
            observed(&mut tracker, "b", 7, Some(Running), Waiting),
            Some(AttentionKind::Waiting)
        );
    }

    #[test]
    fn the_lists_are_bounded() {
        let mut tracker = AttentionTracker::new();
        for number in 0..i64::try_from(PENDING_MAX + 5).unwrap() {
            observed(
                &mut tracker,
                &format!("s{number}"),
                number,
                Some(Running),
                Idle,
            );
        }
        assert_eq!(tracker.pending().len(), PENDING_MAX);
        assert_eq!(tracker.pending()[0].id, "s5");
        for number in 0..i64::try_from(SEEN_MAX + 5).unwrap() {
            observed(
                &mut tracker,
                &format!("t{number}"),
                number,
                Some(Running),
                Running,
            );
        }
        assert_eq!(tracker.seen.len(), SEEN_MAX);
        assert_eq!(tracker.order.len(), SEEN_MAX);
        assert!(!tracker.seen.contains_key("s0"));
    }

    fn pending(kind: AttentionKind, label: &str) -> PendingSession {
        PendingSession {
            id: label.to_owned(),
            kind,
            label: label.to_owned(),
            since: Timestamp::from_millis(0),
        }
    }

    #[test]
    fn the_collected_notice_counts_waiting_and_done_with_their_verbs() {
        use AttentionKind::{Ready, Waiting as Needs};
        let one_and_two = collected(&[
            pending(Needs, "ARC-1"),
            pending(Ready, "ARC-2"),
            pending(Ready, "ARC-3"),
        ]);
        assert_eq!(one_and_two.kind, NoticeKind::SessionsWaiting);
        assert_eq!(one_and_two.subject, NoticeSubject::None);
        assert_eq!(one_and_two.title, "3 sessions wait for you");
        assert_eq!(
            one_and_two.text,
            "1 needs an answer, 2 are done\nARC-1 - ARC-2 - ARC-3"
        );
        let two_and_one = collected(&[
            pending(Needs, "a"),
            pending(Needs, "b"),
            pending(Ready, "c"),
        ]);
        assert_eq!(two_and_one.text, "2 need an answer, 1 is done\na - b - c");
        let only_done = collected(&[pending(Ready, "a"), pending(Ready, "b")]);
        assert_eq!(only_done.text, "2 are done\na - b");
    }

    #[test]
    fn the_collected_notice_names_three_sessions_and_counts_the_rest() {
        use AttentionKind::{Ready, Waiting as Needs};
        let notice = collected(&[
            pending(Needs, "a"),
            pending(Ready, "b"),
            pending(Ready, "c"),
            pending(Ready, "d"),
            pending(Ready, "e"),
        ]);
        assert_eq!(notice.title, "5 sessions wait for you");
        assert_eq!(
            notice.text,
            "1 needs an answer, 4 are done\na - b - c + 2 more"
        );
        let four = collected(&[
            pending(Needs, "a"),
            pending(Needs, "b"),
            pending(Needs, "c"),
            pending(Needs, "d"),
        ]);
        assert!(four.text.ends_with("a - b - c + 1 more"), "{}", four.text);
    }

    fn facts() -> SessionFacts {
        SessionFacts {
            id: String::from("0192f4c0-7a3e-7c3a-9d2b-5e6f7a8b9c0d"),
            title: Some(String::from("Fix the login")),
            model: Some(String::from("opus")),
            repository: Some(String::from("harness")),
            ticket: Some((String::from("ARC-0042"), String::from("Favorites"))),
        }
    }

    #[test]
    fn a_session_is_named_by_ticket_then_title_then_repository_then_id() {
        let mut facts = facts();
        assert_eq!(facts.label(), "ARC-0042");
        facts.ticket = None;
        assert_eq!(facts.label(), "Fix the login");
        facts.title = None;
        assert_eq!(facts.label(), "harness");
        facts.repository = None;
        assert_eq!(facts.label(), "0192f4c0");
        facts.title = Some(String::from("   "));
        assert_eq!(facts.label(), "0192f4c0");
    }

    #[test]
    fn a_long_or_broken_label_stays_one_short_line() {
        let facts = SessionFacts {
            id: String::from("s"),
            title: Some(format!("first\nsecond {}", "x".repeat(100))),
            ..SessionFacts::default()
        };
        let label = facts.label();
        assert_eq!(label.chars().count(), LABEL_MAX);
        assert!(!label.contains('\n'));
        assert!(label.ends_with("..."));
    }

    #[test]
    fn the_notice_of_one_session_reads_repository_ticket_title_and_model() {
        let notice = facts().notice(AttentionKind::Waiting);
        assert_eq!(notice.kind, NoticeKind::SessionWaiting);
        assert_eq!(
            notice.subject,
            NoticeSubject::Session(String::from("0192f4c0-7a3e-7c3a-9d2b-5e6f7a8b9c0d"))
        );
        assert_eq!(notice.title, "harness - ARC-0042 Favorites");
        assert_eq!(notice.text, "Fix the login - opus");
        assert_eq!(
            facts().notice(AttentionKind::Ready).kind,
            NoticeKind::SessionReady
        );
    }

    #[test]
    fn the_notice_of_one_session_falls_back_to_what_is_known() {
        let mut facts = facts();
        facts.ticket = None;
        assert_eq!(facts.notice(AttentionKind::Ready).title, "harness");
        facts.title = None;
        assert_eq!(facts.notice(AttentionKind::Ready).text, "opus");
        facts.model = None;
        assert_eq!(
            facts.notice(AttentionKind::Ready).text,
            "Back to the session"
        );
        facts.repository = None;
        assert_eq!(facts.notice(AttentionKind::Ready).title, "0192f4c0");
        facts.repository = Some(String::from("harness"));
        facts.ticket = Some((String::from("ARC-1"), String::from("T")));
        assert_eq!(
            facts.notice(AttentionKind::Ready).title,
            "harness - ARC-1 T"
        );
    }
}
