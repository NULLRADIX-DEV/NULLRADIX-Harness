//! Paths of the web UI the shell opens in its window.

/// The board page.
pub(crate) const BOARD: &str = "/board";
/// The board page with the new ticket dialog open.
pub(crate) const NEW_TICKET: &str = "/board?new=1";
/// Longest ticket or question key the shell passes on.
const KEY_MAX: usize = 40;

/// A ticket or question key: capitals, digits and dashes only; it needs no escaping.
pub(crate) fn is_key(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= KEY_MAX
        && text
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-')
}

/// The open ticket on the board.
pub(crate) fn ticket(key: &str) -> Option<String> {
    is_key(key).then(|| format!("{BOARD}?ticket={key}"))
}

/// The open question on the questions page.
pub(crate) fn question(key: &str) -> Option<String> {
    is_key(key).then(|| format!("/questions?question={key}"))
}

/// The event the page listens for; its router navigates and asks its guards first.
pub(crate) const OPEN_EVENT: &str = "nullradix:open";

/// Asks the page to switch to `path`.
pub(crate) fn script(path: &str) -> serde_json::Result<String> {
    let quoted = serde_json::to_string(path)?;
    Ok(format!(
        "window.dispatchEvent(new CustomEvent('{OPEN_EVENT}',{{detail:{quoted}}}));"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_short_capitals_digits_and_dashes() {
        for key in ["ARC-0042", "ARC-Q0007", "A1"] {
            assert!(is_key(key), "{key}");
        }
        for key in [
            "",
            "arc-1",
            "ARC 1",
            "ARC-1&x=2",
            "ARC/1",
            "ARC-1#y",
            &"A".repeat(KEY_MAX + 1),
        ] {
            assert!(!is_key(key), "{key}");
        }
        assert!(is_key(&"A".repeat(KEY_MAX)));
    }

    #[test]
    fn tickets_open_on_the_board_and_questions_on_their_page() {
        assert_eq!(ticket("ARC-1").as_deref(), Some("/board?ticket=ARC-1"));
        assert_eq!(
            question("ARC-Q1").as_deref(),
            Some("/questions?question=ARC-Q1")
        );
        assert_eq!(ticket("ARC-1&new=1"), None);
        assert_eq!(question("x"), None);
    }

    #[test]
    fn the_script_carries_the_path_as_a_string_literal() {
        let built = script("/board?ticket=ARC-1").unwrap();
        assert_eq!(
            built,
            "window.dispatchEvent(new CustomEvent('nullradix:open',{detail:\"/board?ticket=ARC-1\"}));"
        );
        let hostile = script("/\");alert(1);//").unwrap();
        assert!(
            hostile.contains("{detail:\"/\\\");alert(1);//\"}"),
            "{hostile}"
        );
    }

    #[test]
    fn the_page_listens_for_the_same_event_name() {
        let listener = include_str!("../../../web/src/app/shellNavigation.ts");
        assert!(listener.contains(&format!("'{OPEN_EVENT}'")));
    }
}
