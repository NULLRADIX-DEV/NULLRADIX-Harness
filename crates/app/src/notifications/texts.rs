//! The words of a notice: a heading and two short lines, the same on every channel.

use nullradix_domain::TicketKey;

use crate::notifier::{Notice, NoticeKind, NoticeSubject};

/// Longest line, with the dots of a cut.
pub const LINE_MAX: usize = 80;

/// What is read of a text before it is cleaned, so a huge input stays cheap.
const READ_MAX: usize = 1000;

const DOTS: &str = "...";

/// A notice as the channels show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    pub title: String,
    pub line1: String,
    pub line2: String,
}

const fn heading(kind: NoticeKind) -> &'static str {
    match kind {
        NoticeKind::SessionWaiting => "Session needs your answer",
        NoticeKind::SessionsWaiting => "Sessions wait for you",
        NoticeKind::SessionReady => "Session is done",
        NoticeKind::QuestionNew => "New question from a session",
        NoticeKind::Question => "Question from an agent",
        NoticeKind::Research => "Research is in",
        NoticeKind::Review => "Ready for review",
        NoticeKind::Blocked => "Blocked",
        NoticeKind::Stuck => "Autopilot stuck",
        NoticeKind::MergeWaiting => "Merge waiting",
        NoticeKind::Merged => "Merged",
        NoticeKind::Paused => "Dispatcher paused",
        NoticeKind::BudgetWarning => "Budget at 80 %",
        NoticeKind::BudgetReached => "Budget reached",
    }
}

/// One line of at most `max` characters: whitespace and controls become single spaces.
pub(super) fn squeeze(text: &str, max: usize) -> String {
    let head: String = text.chars().take(READ_MAX).collect();
    let mut words = head
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty());
    let mut joined = String::new();
    if let Some(first) = words.next() {
        joined.push_str(first);
    }
    for word in words {
        joined.push(' ');
        joined.push_str(word);
    }
    if joined.chars().count() <= max {
        return joined;
    }
    let kept: String = joined
        .chars()
        .take(max.saturating_sub(DOTS.len()))
        .collect();
    format!("{}{DOTS}", kept.trim_end())
}

fn line(text: &str) -> String {
    squeeze(text, LINE_MAX)
}

/// The heading and lines of a notice; the collected notice brings its own heading and both lines.
#[must_use]
pub fn render(notice: &Notice) -> Rendered {
    if notice.kind == NoticeKind::SessionsWaiting {
        let (first, second) = notice.text.split_once('\n').unwrap_or((&notice.text, ""));
        return Rendered {
            title: line(&notice.title),
            line1: line(first),
            line2: line(second),
        };
    }
    let first = match &notice.subject {
        NoticeSubject::Ticket(key) => {
            let key = TicketKey::parse(key).map_or_else(|_| key.clone(), |key| key.to_string());
            format!("{key} {}", notice.title)
        }
        _ => notice.title.clone(),
    };
    Rendered {
        title: heading(notice.kind).to_owned(),
        line1: line(&first),
        line2: line(&notice.text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(kind: NoticeKind, subject: NoticeSubject, title: &str, text: &str) -> Notice {
        Notice {
            kind,
            subject,
            title: title.to_owned(),
            text: text.to_owned(),
        }
    }

    fn ticket() -> NoticeSubject {
        NoticeSubject::Ticket(String::from("ARC-0042"))
    }

    const KINDS: [(NoticeKind, &str); 14] = [
        (NoticeKind::SessionWaiting, "Session needs your answer"),
        (NoticeKind::SessionsWaiting, "Sessions wait for you"),
        (NoticeKind::SessionReady, "Session is done"),
        (NoticeKind::QuestionNew, "New question from a session"),
        (NoticeKind::Question, "Question from an agent"),
        (NoticeKind::Research, "Research is in"),
        (NoticeKind::Review, "Ready for review"),
        (NoticeKind::Blocked, "Blocked"),
        (NoticeKind::Stuck, "Autopilot stuck"),
        (NoticeKind::MergeWaiting, "Merge waiting"),
        (NoticeKind::Merged, "Merged"),
        (NoticeKind::Paused, "Dispatcher paused"),
        (NoticeKind::BudgetWarning, "Budget at 80 %"),
        (NoticeKind::BudgetReached, "Budget reached"),
    ];

    #[test]
    fn every_kind_has_its_heading_from_the_table() {
        for (kind, title) in KINDS {
            let rendered = render(&notice(kind, ticket(), "Favorites", "text"));
            if kind == NoticeKind::SessionsWaiting {
                // the collected notice brings its own heading
                assert_eq!(rendered.title, "Favorites");
            } else {
                assert_eq!(rendered.title, title, "{kind:?}");
                assert!(rendered.title.is_ascii(), "{kind:?}");
            }
        }
    }

    #[test]
    fn a_ticket_notice_reads_key_and_title_then_the_text() {
        let rendered = render(&notice(
            NoticeKind::Review,
            ticket(),
            "Favorites",
            "waiting for approval - 3 files",
        ));
        assert_eq!(rendered.line1, "ARC-0042 Favorites");
        assert_eq!(rendered.line2, "waiting for approval - 3 files");
    }

    #[test]
    fn a_ticket_key_is_shown_in_its_canonical_form() {
        let rendered = render(&notice(
            NoticeKind::Blocked,
            NoticeSubject::Ticket(String::from("arc-0042")),
            "Favorites",
            "x",
        ));
        assert_eq!(rendered.line1, "ARC-0042 Favorites");
        let odd = render(&notice(
            NoticeKind::Blocked,
            NoticeSubject::Ticket(String::from("not a key")),
            "Favorites",
            "x",
        ));
        assert_eq!(odd.line1, "not a key Favorites");
    }

    #[test]
    fn other_subjects_show_the_title_as_the_first_line() {
        let rendered = render(&notice(
            NoticeKind::SessionReady,
            NoticeSubject::Session(String::from("0192f4c0-7a3e-7c3a-9d2b-5e6f7a8b9c0d")),
            "repo - Fix the build",
            "Back to the session",
        ));
        assert_eq!(rendered.line1, "repo - Fix the build");
        assert_eq!(rendered.line2, "Back to the session");
        let paused = render(&notice(
            NoticeKind::Paused,
            NoticeSubject::None,
            "",
            "limit reached",
        ));
        assert_eq!(paused.line1, "");
        assert_eq!(paused.line2, "limit reached");
    }

    #[test]
    fn a_budget_notice_reads_the_scope_then_the_spend() {
        for (kind, heading) in [
            (NoticeKind::BudgetWarning, "Budget at 80 %"),
            (NoticeKind::BudgetReached, "Budget reached"),
        ] {
            let rendered = render(&notice(
                kind,
                NoticeSubject::Costs,
                "Day budget of all runs",
                "8.00 of 10.00 USD (80 %)",
            ));
            assert_eq!(rendered.title, heading);
            assert_eq!(rendered.line1, "Day budget of all runs");
            assert_eq!(rendered.line2, "8.00 of 10.00 USD (80 %)");
        }
    }

    #[test]
    fn the_collected_notice_brings_its_heading_and_both_lines() {
        let rendered = render(&notice(
            NoticeKind::SessionsWaiting,
            NoticeSubject::None,
            "3 sessions wait for you",
            "2 need an answer, 1 is done\nARC-1 - ARC-2 - ARC-3",
        ));
        assert_eq!(rendered.title, "3 sessions wait for you");
        assert_eq!(rendered.line1, "2 need an answer, 1 is done");
        assert_eq!(rendered.line2, "ARC-1 - ARC-2 - ARC-3");
        let lone = render(&notice(
            NoticeKind::SessionsWaiting,
            NoticeSubject::None,
            "2 sessions wait for you",
            "only one line",
        ));
        assert_eq!(lone.line2, "");
    }

    #[test]
    fn a_line_is_cut_at_eighty_characters_with_dots() {
        let exact = "x".repeat(LINE_MAX);
        assert_eq!(line(&exact), exact);
        let long = "x".repeat(LINE_MAX + 1);
        let cut = line(&long);
        assert_eq!(cut.chars().count(), LINE_MAX);
        assert!(cut.ends_with("..."));
        assert_eq!(cut, format!("{}...", "x".repeat(LINE_MAX - 3)));
    }

    #[test]
    fn the_cut_counts_characters_and_keeps_user_text_as_written() {
        let umlauts = "\u{e4}".repeat(LINE_MAX + 5);
        let cut = line(&umlauts);
        assert_eq!(cut.chars().count(), LINE_MAX);
        assert!(cut.starts_with('\u{e4}'));
    }

    #[test]
    fn the_cut_does_not_leave_a_space_before_the_dots() {
        let text = format!("{} tail", "x".repeat(LINE_MAX - 4));
        assert_eq!(line(&text), format!("{}...", "x".repeat(LINE_MAX - 4)));
    }

    #[test]
    fn whitespace_and_controls_become_single_spaces() {
        assert_eq!(line("  a \n\t b\u{7}c  "), "a b c");
        assert_eq!(line(""), "");
    }

    #[test]
    fn a_huge_text_is_read_only_up_to_a_bound() {
        let huge = format!("{}end", "word ".repeat(100_000));
        let cut = line(&huge);
        assert_eq!(cut.chars().count(), LINE_MAX);
        assert!(!cut.contains("end"));
    }

    #[test]
    fn the_first_line_is_cut_after_the_key_was_joined() {
        let rendered = render(&notice(
            NoticeKind::Blocked,
            ticket(),
            &"t".repeat(200),
            "x",
        ));
        assert_eq!(rendered.line1.chars().count(), LINE_MAX);
        assert!(rendered.line1.starts_with("ARC-0042 t"));
    }
}
