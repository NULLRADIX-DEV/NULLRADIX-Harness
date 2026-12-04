//! The one-line summary of a memory entry, taken from the start of its text.

use crate::SourceFrontMatter;

/// Longest summary in characters.
pub const MEMORY_SUMMARY_MAX: usize = 200;

/// The front matter description, else the first plain text line of the start of an entry.
#[must_use]
pub fn memory_summary(head: &str) -> String {
    let (front, rest) = SourceFrontMatter::split(head);
    let opens_block = head
        .lines()
        .next()
        .is_some_and(|line| line.trim_end() == "---");
    if opens_block && rest.len() == head.len() {
        return String::new();
    }
    let text = front
        .get("description")
        .or_else(|| front.get_under("metadata", "description"))
        .or_else(|| first_text_line(rest).map(str::to_owned));
    text.map_or_else(String::new, |text| tidy(&text))
}

/// The first line that is no blank, heading, fence or heading underline.
fn first_text_line(text: &str) -> Option<&str> {
    let mut fence = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with("```") || line.starts_with("~~~") {
            fence = !fence;
        } else if !fence && !line.is_empty() && !line.starts_with('#') && !is_underline(line) {
            return Some(line);
        }
    }
    None
}

fn is_underline(line: &str) -> bool {
    line.chars().all(|letter| letter == '=') || line.chars().all(|letter| letter == '-')
}

/// Whitespace collapsed to single spaces and the text cut to the limit.
fn tidy(text: &str) -> String {
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = joined.chars().take(MEMORY_SUMMARY_MAX).collect();
    cut.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_front_matter_description() {
        assert_eq!(
            memory_summary(
                "---\nname: x\ndescription: \"Why it breaks\"\ntype: feedback\n---\nBody\n"
            ),
            "Why it breaks"
        );
    }

    #[test]
    fn takes_a_nested_metadata_description() {
        assert_eq!(
            memory_summary("---\nname: x\nmetadata:\n  description: Nested\n---\nBody\n"),
            "Nested"
        );
    }

    #[test]
    fn falls_back_to_the_first_text_line_after_heading() {
        assert_eq!(
            memory_summary("# Title\n\nFirst real line.\nSecond.\n"),
            "First real line."
        );
    }

    #[test]
    fn falls_back_to_the_body_when_the_front_matter_has_no_description() {
        assert_eq!(
            memory_summary("---\nname: x\n---\n# T\nBody line\n"),
            "Body line"
        );
    }

    #[test]
    fn an_unclosed_front_matter_gives_nothing() {
        assert_eq!(memory_summary("---\nname: x\ndescription: cut"), "");
    }

    #[test]
    fn is_cut_to_the_limit_on_a_char_boundary() {
        let long = format!("{}\n", "\u{e4}".repeat(300));
        assert_eq!(memory_summary(&long).chars().count(), MEMORY_SUMMARY_MAX);
    }

    #[test]
    fn skips_fences_and_blank_lines() {
        assert_eq!(memory_summary("\n\n```\ncode\n```\nText\n"), "Text");
    }

    #[test]
    fn skips_heading_underlines() {
        assert_eq!(memory_summary("# T\n=====\n-----\nText\n"), "Text");
    }

    #[test]
    fn collapses_inner_whitespace() {
        assert_eq!(memory_summary("a \t  b\n"), "a b");
    }

    #[test]
    fn an_empty_text_gives_nothing() {
        assert_eq!(memory_summary(""), "");
    }
}
