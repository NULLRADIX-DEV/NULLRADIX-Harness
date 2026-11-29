//! Paths of the web UI the shell opens in its window.

/// The board page.
pub(crate) const BOARD: &str = "/board";
/// The board page with the new ticket dialog open.
pub(crate) const NEW_TICKET: &str = "/board?new=1";
/// Longest ticket or question key the shell passes on.
const KEY_MAX: usize = 40;
/// The scheme the installers register for the app.
const SCHEME: &str = "nullradix://";
/// Links of notices: a path of the web UI follows.
const OPEN: &str = "nullradix://open";
/// Longest path a link may carry.
const PATH_MAX: usize = 300;

/// A ticket or question key: capitals, digits and dashes only; it needs no escaping.
pub(crate) fn is_key(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= KEY_MAX
        && text
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-')
}

/// The page finding the board of a ticket and opening it there.
pub(crate) fn ticket(key: &str) -> Option<String> {
    is_key(key).then(|| format!("/open/ticket/{key}"))
}

/// The page opening a question.
pub(crate) fn question(key: &str) -> Option<String> {
    is_key(key).then(|| format!("/open/question/{key}"))
}

/// The page a `nullradix://` link leads to; unknown or unsafe links lead nowhere.
pub(crate) fn link_page(link: &str) -> Option<String> {
    if let Some(path) = link.strip_prefix(OPEN) {
        return open_path(path);
    }
    let rest = link.strip_prefix(SCHEME)?.trim_end_matches('/');
    match rest.split_once('/')? {
        ("ticket", key) => ticket(key),
        ("question", key) => question(key),
        _ => None,
    }
}

/// The path after `nullradix://open`: plain segments only, no query, fragment or dot segment.
fn open_path(path: &str) -> Option<String> {
    if path.is_empty() || path == "/" {
        return Some(String::from("/"));
    }
    let rest = path.strip_prefix('/')?.trim_end_matches('/');
    if rest.len() > PATH_MAX {
        return None;
    }
    let allowed = |c: char| c.is_ascii_alphanumeric() || "-_.~%".contains(c);
    for segment in rest.split('/') {
        if segment.is_empty() || !segment.chars().all(allowed) {
            return None;
        }
        // `..` also spelled `%2e%2e` or `.%2E`
        let decoded = segment.to_ascii_lowercase().replace("%2e", ".");
        if decoded.chars().all(|c| c == '.') {
            return None;
        }
    }
    Some(format!("/{rest}"))
}

/// The first link among the arguments of a start.
pub(crate) fn link_in_args<S: AsRef<str>>(args: &[S]) -> Option<String> {
    args.iter().find_map(|arg| link_page(arg.as_ref()))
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
    fn tickets_and_questions_open_through_the_open_page() {
        assert_eq!(ticket("ARC-1").as_deref(), Some("/open/ticket/ARC-1"));
        assert_eq!(question("ARC-Q1").as_deref(), Some("/open/question/ARC-Q1"));
        assert_eq!(ticket("ARC-1&new=1"), None);
        assert_eq!(question("x"), None);
    }

    #[test]
    fn ticket_and_question_links_open_their_page() {
        for (link, page) in [
            ("nullradix://ticket/ARC-0042", "/open/ticket/ARC-0042"),
            ("nullradix://ticket/ARC-0042/", "/open/ticket/ARC-0042"),
            ("nullradix://question/ARC-Q0007", "/open/question/ARC-Q0007"),
        ] {
            assert_eq!(link_page(link).as_deref(), Some(page), "{link}");
        }
    }

    #[test]
    fn unknown_and_unsafe_links_lead_nowhere() {
        for link in [
            "nullradix://doc/ARC-0042",
            "nullradix://ticket",
            "nullradix://ticket/",
            "nullradix://ticket/../etc/passwd",
            "nullradix://ticket/ARC-0042?x=1",
            "nullradix://ticket/arc-0042",
            "nullradix://ticket/ARC 0042",
            "nullradix://ticket/ARC-0042/more",
            "http://ticket/ARC-0042",
            "/open/ticket/ARC-0042",
        ] {
            assert_eq!(link_page(link), None, "{link}");
        }
        let long = "A".repeat(KEY_MAX + 1);
        assert_eq!(link_page(&format!("nullradix://ticket/{long}")), None);
    }

    #[test]
    fn open_links_carry_a_path_of_the_web_ui() {
        for (link, page) in [
            ("nullradix://open/board", "/board"),
            ("nullradix://open/sessions/abc-1", "/sessions/abc-1"),
            ("nullradix://open/a_b.2/c%20d~1", "/a_b.2/c%20d~1"),
            ("nullradix://open/", "/"),
            ("nullradix://open", "/"),
        ] {
            assert_eq!(link_page(link).as_deref(), Some(page), "{link}");
        }
    }

    #[test]
    fn open_links_stay_inside_the_web_ui() {
        for link in [
            "nullradix://openx/board",
            "nullradix://open/p/../../etc",
            "nullradix://open/p/./x",
            "nullradix://open/p/%2e%2e/x",
            "nullradix://open/p/.%2E/x",
            "nullradix://open//evil.example/x",
            "nullradix://open/p/x//y",
            "nullradix://open/p/x?y=1",
            "nullradix://open/p/x#top",
            "nullradix://open/p/x\\y",
            "nullradix://open/javascript:alert(1)",
            "nullradix://open/p/x y",
            "nullradix://open/p/\u{e4}",
        ] {
            assert_eq!(link_page(link), None, "{link}");
        }
        let long = format!("nullradix://open/p/{}", "a".repeat(PATH_MAX));
        assert_eq!(link_page(&long), None);
    }

    #[test]
    fn the_first_link_among_the_arguments_wins() {
        let args = [
            "nullradix-desktop",
            "--hidden",
            "nullradix://question/ARC-Q1",
            "nullradix://ticket/ARC-1",
        ];
        assert_eq!(
            link_in_args(&args).as_deref(),
            Some("/open/question/ARC-Q1")
        );
        assert_eq!(link_in_args(&["nullradix-desktop"]), None);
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
