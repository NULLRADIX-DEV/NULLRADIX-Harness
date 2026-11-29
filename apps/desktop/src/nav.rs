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

/// Switches the page to `path` the way its router follows a back button.
pub(crate) fn script(path: &str) -> String {
    let quoted = serde_json::to_string(path).unwrap_or_else(|_| String::from("\"/\""));
    format!(
        "(function(p){{if(location.pathname+location.search===p)return;\
         history.pushState({{}},'',p);\
         window.dispatchEvent(new PopStateEvent('popstate'));}})({quoted});"
    )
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
        let built = script("/board?ticket=ARC-1");
        assert!(built.ends_with("(\"/board?ticket=ARC-1\");"), "{built}");
        assert!(built.contains("history.pushState"));
        assert!(built.contains("new PopStateEvent('popstate')"));
        let hostile = script("/\");alert(1);//");
        assert_eq!(script_arg(&hostile), "\"/\\\");alert(1);//\"");
    }

    fn script_arg(script: &str) -> &str {
        let start = script.rfind("})(").unwrap() + 3;
        &script[start..script.len() - 2]
    }
}
