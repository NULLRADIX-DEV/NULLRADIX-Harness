//! Notices to the person: one value per thing worth telling, sent through the notification service.

use async_trait::async_trait;
use nullradix_domain::{NotificationEvent, QuestionKey, TicketKey};
use strum::IntoStaticStr;
use uuid::Uuid;

use crate::AppError;

/// What a notice is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr)]
#[strum(serialize_all = "kebab-case")]
pub enum NoticeKind {
    Merged,
    Blocked,
    Question,
    Paused,
    Review,
    /// An autopilot ticket is stuck in a dead end instead of blocked.
    Stuck,
    /// A merge waits for its folder without help from a person.
    MergeWaiting,
    /// One interactive session waits for an answer.
    SessionWaiting,
    /// Two or more sessions wait; `title` is the heading and `text` holds both lines.
    SessionsWaiting,
    /// One interactive session is done.
    SessionReady,
    /// A session or agent asked a new question.
    QuestionNew,
    /// Research arrived for a question.
    Research,
    BudgetWarning,
    BudgetReached,
}

impl NoticeKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }

    /// The setting that says whether a channel shows this kind.
    #[must_use]
    pub const fn event(self) -> NotificationEvent {
        match self {
            Self::SessionWaiting | Self::SessionsWaiting => NotificationEvent::SessionWaiting,
            Self::SessionReady => NotificationEvent::SessionReady,
            Self::Question | Self::QuestionNew => NotificationEvent::Question,
            Self::Research => NotificationEvent::Research,
            Self::Review => NotificationEvent::Review,
            Self::Blocked | Self::Stuck => NotificationEvent::Blocked,
            Self::MergeWaiting => NotificationEvent::MergeWaiting,
            Self::Merged => NotificationEvent::Merged,
            Self::Paused => NotificationEvent::Paused,
            Self::BudgetWarning | Self::BudgetReached => NotificationEvent::Budget,
        }
    }

    /// Whether the person is wanted now: an urgent notice sounds and pushes louder.
    #[must_use]
    pub const fn urgent(self) -> bool {
        match self {
            Self::SessionWaiting
            | Self::SessionsWaiting
            | Self::QuestionNew
            | Self::Question
            | Self::Review
            | Self::Blocked
            | Self::Stuck
            | Self::MergeWaiting
            | Self::BudgetReached => true,
            Self::SessionReady
            | Self::Research
            | Self::Merged
            | Self::Paused
            | Self::BudgetWarning => false,
        }
    }

    const fn is_session(self) -> bool {
        matches!(
            self,
            Self::SessionWaiting | Self::SessionsWaiting | Self::SessionReady
        )
    }

    const fn is_budget(self) -> bool {
        matches!(self, Self::BudgetWarning | Self::BudgetReached)
    }
}

/// The thing a notice is about, as the key or id the person can open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoticeSubject {
    None,
    /// Key of a ticket.
    Ticket(String),
    /// Key of a question.
    Question(String),
    /// Id of a session.
    Session(String),
    Costs,
    /// Id of one budget; leads to the costs too, but a newer notice of another budget stays.
    Budget(String),
}

/// Where a notice leads, after its subject passed the key checks.
enum Target {
    Ticket(TicketKey),
    Question(QuestionKey),
    Session(Uuid),
    Sessions,
    Costs,
    Board,
}

/// One notice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub kind: NoticeKind,
    pub subject: NoticeSubject,
    /// Of the ticket or question, or the first line for a session or budget notice.
    pub title: String,
    pub text: String,
}

impl Notice {
    /// A blocked ticket; an autopilot ticket is stuck instead.
    #[must_use]
    pub fn blocked(autopilot: bool, ticket: &str, title: &str, reason: &str) -> Self {
        let (kind, text) = if autopilot {
            (
                NoticeKind::Stuck,
                format!("Autopilot is stuck: {ticket} - {reason}"),
            )
        } else {
            (NoticeKind::Blocked, reason.to_owned())
        };
        Self {
            kind,
            subject: NoticeSubject::Ticket(ticket.to_owned()),
            title: title.to_owned(),
            text,
        }
    }

    /// A team at 80 % or 100 % of its budget; it leads to the ticket.
    #[must_use]
    pub fn team_budget(kind: NoticeKind, ticket: &str, title: &str, text: &str) -> Self {
        Self {
            kind,
            subject: NoticeSubject::Ticket(ticket.to_owned()),
            title: title.to_owned(),
            text: text.to_owned(),
        }
    }

    /// The ticket it is about, for the dispatcher's log.
    #[must_use]
    pub fn ticket_key(&self) -> Option<&str> {
        match &self.subject {
            NoticeSubject::Ticket(key) => Some(key),
            _ => None,
        }
    }

    /// A malformed key or id leads to the board instead.
    fn target(&self) -> Target {
        match &self.subject {
            NoticeSubject::Ticket(key) => {
                TicketKey::parse(key).map_or(Target::Board, Target::Ticket)
            }
            NoticeSubject::Question(key) => {
                QuestionKey::parse(key).map_or(Target::Board, Target::Question)
            }
            NoticeSubject::Session(id) => {
                Uuid::parse_str(id).map_or(Target::Board, Target::Session)
            }
            NoticeSubject::Costs | NoticeSubject::Budget(_) => Target::Costs,
            NoticeSubject::None if self.kind == NoticeKind::SessionsWaiting => Target::Sessions,
            NoticeSubject::None => Target::Board,
        }
    }

    /// The link a click on the desktop toast opens.
    #[must_use]
    pub fn app_link(&self) -> String {
        match self.target() {
            Target::Ticket(key) => format!("nullradix://ticket/{key}"),
            Target::Question(key) => format!("nullradix://question/{key}"),
            Target::Session(id) => format!("nullradix://open/sessions/{}", id.hyphenated()),
            Target::Sessions => String::from("nullradix://open/sessions"),
            Target::Costs => String::from("nullradix://open/costs"),
            Target::Board => String::from("nullradix://open/board"),
        }
    }

    /// The path of the web app a click on a browser notice opens.
    #[must_use]
    pub fn web_path(&self) -> String {
        match self.target() {
            Target::Ticket(key) => format!("/open/ticket/{key}"),
            Target::Question(key) => format!("/open/question/{key}"),
            Target::Session(id) => format!("/sessions/{}", id.hyphenated()),
            Target::Sessions => String::from("/sessions"),
            Target::Costs => String::from("/costs"),
            Target::Board => String::from("/board"),
        }
    }

    /// A newer notice with the same tag replaces the older one on the screen.
    #[must_use]
    pub fn tag(&self) -> String {
        if self.kind.is_session() {
            return String::from("attention");
        }
        if let NoticeSubject::Budget(id) = &self.subject {
            return format!("budget-{id}");
        }
        if self.kind.is_budget() && !matches!(self.subject, NoticeSubject::Ticket(_)) {
            return String::from("budget");
        }
        match self.target() {
            Target::Ticket(key) => format!("t-{key}"),
            Target::Question(key) => format!("q-{key}"),
            _ => self.kind.as_str().to_owned(),
        }
    }
}

#[async_trait]
pub trait Notifier: Send + Sync {
    /// Takes the notice; a failure never stops the work causing it.
    async fn notify(&self, notice: &Notice) -> Result<(), AppError>;
}

/// A toast the system did not show; it never stops the work behind it.
#[must_use]
pub fn toast_failed(reason: &str) -> AppError {
    AppError::unavailable("toast-failed", format!("cannot show the toast: {reason}"))
}

/// Shows nothing, until a shell with a toast is attached.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoNotifier;

#[async_trait]
impl Notifier for NoNotifier {
    async fn notify(&self, _notice: &Notice) -> Result<(), AppError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(kind: NoticeKind, subject: NoticeSubject) -> Notice {
        Notice {
            kind,
            subject,
            title: String::from("Title"),
            text: String::from("text"),
        }
    }

    fn ticket(key: &str) -> NoticeSubject {
        NoticeSubject::Ticket(key.to_owned())
    }

    const SESSION: &str = "0192f4c0-7a3e-7c3a-9d2b-5e6f7a8b9c0d";

    #[test]
    fn an_autopilot_ticket_is_stuck_not_blocked() {
        let stuck = Notice::blocked(true, "ARC-1", "Title", "no access");
        assert_eq!(stuck.kind, NoticeKind::Stuck);
        assert_eq!(stuck.text, "Autopilot is stuck: ARC-1 - no access");
        assert_eq!(stuck.ticket_key(), Some("ARC-1"));
        let blocked = Notice::blocked(false, "ARC-1", "Title", "no access");
        assert_eq!(blocked.kind, NoticeKind::Blocked);
        assert_eq!(blocked.text, "no access");
        assert_eq!(NoticeKind::MergeWaiting.as_str(), "merge-waiting");
    }

    #[test]
    fn a_failed_toast_has_its_own_code() {
        let error = toast_failed("no helper");
        assert_eq!(error.code(), "toast-failed");
        assert!(error.message().contains("no helper"));
    }

    #[test]
    fn every_kind_maps_to_its_event_and_urgency() {
        use NoticeKind as K;
        use NotificationEvent as E;
        let table = [
            (K::SessionWaiting, E::SessionWaiting, true),
            (K::SessionsWaiting, E::SessionWaiting, true),
            (K::SessionReady, E::SessionReady, false),
            (K::QuestionNew, E::Question, true),
            (K::Question, E::Question, true),
            (K::Research, E::Research, false),
            (K::Review, E::Review, true),
            (K::Blocked, E::Blocked, true),
            (K::Stuck, E::Blocked, true),
            (K::MergeWaiting, E::MergeWaiting, true),
            (K::Merged, E::Merged, false),
            (K::Paused, E::Paused, false),
            (K::BudgetWarning, E::Budget, false),
            (K::BudgetReached, E::Budget, true),
        ];
        for (kind, event, urgent) in table {
            assert_eq!(kind.event(), event, "{kind:?}");
            assert_eq!(kind.urgent(), urgent, "{kind:?}");
        }
        let names: Vec<_> = table.iter().map(|row| row.0.as_str()).collect();
        assert_eq!(
            names,
            [
                "session-waiting",
                "sessions-waiting",
                "session-ready",
                "question-new",
                "question",
                "research",
                "review",
                "blocked",
                "stuck",
                "merge-waiting",
                "merged",
                "paused",
                "budget-warning",
                "budget-reached",
            ]
        );
    }

    #[test]
    fn each_subject_has_its_link_web_path_and_tag() {
        let cases = [
            (
                notice(NoticeKind::Merged, ticket("ARC-0042")),
                "nullradix://ticket/ARC-0042",
                "/open/ticket/ARC-0042",
                "t-ARC-0042",
            ),
            (
                notice(
                    NoticeKind::QuestionNew,
                    NoticeSubject::Question(String::from("ARC-Q0007")),
                ),
                "nullradix://question/ARC-Q0007",
                "/open/question/ARC-Q0007",
                "q-ARC-Q0007",
            ),
            (
                notice(
                    NoticeKind::SessionWaiting,
                    NoticeSubject::Session(SESSION.to_owned()),
                ),
                "nullradix://open/sessions/0192f4c0-7a3e-7c3a-9d2b-5e6f7a8b9c0d",
                "/sessions/0192f4c0-7a3e-7c3a-9d2b-5e6f7a8b9c0d",
                "attention",
            ),
            (
                notice(NoticeKind::SessionsWaiting, NoticeSubject::None),
                "nullradix://open/sessions",
                "/sessions",
                "attention",
            ),
            (
                notice(NoticeKind::BudgetReached, NoticeSubject::Costs),
                "nullradix://open/costs",
                "/costs",
                "budget",
            ),
            (
                notice(
                    NoticeKind::BudgetWarning,
                    NoticeSubject::Budget(String::from("b1")),
                ),
                "nullradix://open/costs",
                "/costs",
                "budget-b1",
            ),
            (
                Notice::team_budget(NoticeKind::BudgetReached, "ARC-0001", "Title", "reached"),
                "nullradix://ticket/ARC-0001",
                "/open/ticket/ARC-0001",
                "t-ARC-0001",
            ),
            (
                notice(NoticeKind::Paused, NoticeSubject::None),
                "nullradix://open/board",
                "/board",
                "paused",
            ),
        ];
        for (notice, link, path, tag) in cases {
            assert_eq!(notice.app_link(), link, "{notice:?}");
            assert_eq!(notice.web_path(), path, "{notice:?}");
            assert_eq!(notice.tag(), tag, "{notice:?}");
        }
    }

    #[test]
    fn a_key_in_any_case_leads_to_its_canonical_form() {
        let lower = notice(NoticeKind::Review, ticket("arc-42"));
        assert_eq!(lower.app_link(), "nullradix://ticket/ARC-0042");
        let question = notice(
            NoticeKind::Research,
            NoticeSubject::Question(String::from("arc-q7")),
        );
        assert_eq!(question.web_path(), "/open/question/ARC-Q0007");
    }

    #[test]
    fn a_malformed_subject_leads_to_the_board() {
        let bad = [
            ticket("not a key/../x"),
            ticket(""),
            NoticeSubject::Question(String::from("ARC-42")),
            NoticeSubject::Session(String::from("../../etc")),
            NoticeSubject::Session(String::new()),
        ];
        for subject in bad {
            let notice = notice(NoticeKind::Blocked, subject);
            assert_eq!(notice.app_link(), "nullradix://open/board", "{notice:?}");
            assert_eq!(notice.web_path(), "/board", "{notice:?}");
            assert_eq!(notice.tag(), "blocked", "{notice:?}");
        }
    }

    #[test]
    fn a_session_id_is_written_in_its_canonical_form() {
        let braced = notice(
            NoticeKind::SessionReady,
            NoticeSubject::Session(format!("{{{}}}", SESSION.to_uppercase())),
        );
        assert_eq!(
            braced.web_path(),
            "/sessions/0192f4c0-7a3e-7c3a-9d2b-5e6f7a8b9c0d"
        );
    }
}
