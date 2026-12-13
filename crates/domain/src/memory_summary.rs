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
        .description()
        .or_else(|| first_text_line(rest).map(str::to_owned));
    text.map_or_else(String::new, |text| tidy(&text))
}

/// Characters a description needs before a sentence end may cut it.
const DESCRIPTION_MIN: usize = 20;
/// Words whose full stop does not end a sentence.
const ABBREVIATIONS: [&str; 9] = [
    "e.g", "i.e", "etc", "vs", "cf", "approx", "no", "fig", "inc",
];

/// The description for an entry without one: front matter, else the first sentence.
#[must_use]
pub fn derived_description(body: &str) -> Option<String> {
    let (front, _) = SourceFrontMatter::split(body);
    let text = memory_summary(body);
    if front.description().is_some() {
        return Some(text).filter(|text| !text.is_empty());
    }
    let text = strip_marker(&text);
    if text.is_empty() {
        return None;
    }
    let mut end = text.len();
    for (at, letter) in text.char_indices() {
        if !matches!(letter, '.' | '!' | '?') {
            continue;
        }
        let after = at + letter.len_utf8();
        let spaced = text[after..].chars().next().is_none_or(char::is_whitespace);
        let word = text[..at]
            .rsplit(char::is_whitespace)
            .next()
            .unwrap_or_default()
            .to_lowercase();
        let abbreviation = letter == '.' && ABBREVIATIONS.contains(&word.as_str());
        if spaced && !abbreviation && text[..after].chars().count() >= DESCRIPTION_MIN {
            end = after;
            break;
        }
    }
    Some(text[..end].trim_end().to_owned())
}

/// The line without a list, quote or numbering marker.
fn strip_marker(text: &str) -> String {
    let mut rest = text.trim_start();
    loop {
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        let numbered = digits > 0
            && rest[digits..]
                .strip_prefix(['.', ')'])
                .is_some_and(|tail| tail.starts_with(' '));
        let next = if numbered {
            Some(rest[digits + 1..].trim_start())
        } else {
            ["- ", "* ", "+ ", "> "]
                .iter()
                .find_map(|mark| rest.strip_prefix(mark))
                .map(str::trim_start)
        };
        match next {
            Some(next) => rest = next,
            None => return rest.to_owned(),
        }
    }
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

/// Plain text with whitespace collapsed to single spaces, cut to the limit.
fn tidy(text: &str) -> String {
    let plain = plain_text(text);
    let joined = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = joined.chars().take(MEMORY_SUMMARY_MAX).collect();
    cut.trim_end().to_owned()
}

/// The text of inline Markdown: link text and code stay, their marks and the emphasis go.
fn plain_text(text: &str) -> String {
    let linked = link_texts(text);
    let pieces: Vec<&str> = linked.split('`').collect();
    let last = pieces.len() - 1;
    // letters between a pair of backticks are code and never emphasis marks
    let letters: Vec<(char, bool)> = pieces
        .iter()
        .enumerate()
        .flat_map(|(at, piece)| {
            let code = at % 2 == 1 && at < last;
            piece.chars().map(move |letter| (letter, code))
        })
        .collect();
    let mut dropped = vec![false; letters.len()];
    for run in paired_runs(&letters) {
        dropped[run.at..run.at + run.len].fill(true);
    }
    letters
        .iter()
        .zip(&dropped)
        .filter(|(_, dropped)| !**dropped)
        .map(|((letter, _), _)| letter)
        .collect()
}

/// `[text](url)` and `![text](url)` as `text`; other brackets stay.
fn link_texts(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let link = after.find("](").and_then(|close| {
            let url = &after[close + 2..];
            let end = url.find(')')?;
            let label = &after[..close];
            (!label.contains('[')).then_some((label, &url[end + 1..]))
        });
        out.push_str(&rest[..open]);
        if let Some((label, tail)) = link {
            if out.ends_with('!') {
                out.pop();
            }
            out.push_str(label);
            rest = tail;
        } else {
            out.push('[');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// A run of `*` or `_` and whether it can open or close emphasis.
struct Run {
    at: usize,
    len: usize,
    mark: char,
    opens: bool,
    closes: bool,
}

fn runs(letters: &[(char, bool)]) -> Vec<Run> {
    let mut runs = Vec::new();
    let mut at = 0;
    while at < letters.len() {
        let (mark, code) = letters[at];
        if code || !matches!(mark, '*' | '_') {
            at += 1;
            continue;
        }
        let len = letters[at..]
            .iter()
            .take_while(|letter| **letter == (mark, false))
            .count();
        let before = at.checked_sub(1).map(|index| letters[index].0);
        let after = letters.get(at + len).map(|letter| letter.0);
        let left = after.is_some_and(|letter| !letter.is_whitespace());
        let right = before.is_some_and(|letter| !letter.is_whitespace());
        // inside a word only `*` marks emphasis, as in Markdown
        let (opens, closes) = if mark == '_' {
            (
                left && !before.is_some_and(char::is_alphanumeric),
                right && !after.is_some_and(char::is_alphanumeric),
            )
        } else {
            (left, right)
        };
        runs.push(Run {
            at,
            len,
            mark,
            opens,
            closes,
        });
        at += len;
    }
    runs
}

/// The runs that open emphasis and are closed by a run of the same mark and length.
fn paired_runs(letters: &[(char, bool)]) -> Vec<Run> {
    let mut open: Vec<Run> = Vec::new();
    let mut paired = Vec::new();
    for run in runs(letters) {
        let partner = run
            .closes
            .then(|| {
                open.iter()
                    .rposition(|other| other.mark == run.mark && other.len == run.len)
            })
            .flatten();
        if let Some(index) = partner {
            paired.push(open.remove(index));
            paired.push(run);
        } else if run.opens {
            open.push(run);
        }
    }
    paired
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

    #[test]
    fn strips_strong_marks() {
        assert_eq!(
            memory_summary("A **bold** and __strong__ word\n"),
            "A bold and strong word"
        );
    }

    #[test]
    fn strips_emphasis_around_words() {
        assert_eq!(
            memory_summary("An *italic* and _slanted_ word\n"),
            "An italic and slanted word"
        );
        assert_eq!(memory_summary("***both*** here\n"), "both here");
        assert_eq!(memory_summary("in*word*emphasis\n"), "inwordemphasis");
    }

    #[test]
    fn keeps_marks_that_emphasize_nothing() {
        assert_eq!(
            memory_summary("snake_case_name and 2 * 3 * 4\n"),
            "snake_case_name and 2 * 3 * 4"
        );
        assert_eq!(memory_summary("* item\n"), "* item");
        assert_eq!(memory_summary("_private and *args\n"), "_private and *args");
    }

    #[test]
    fn strips_backticks_and_keeps_the_code() {
        assert_eq!(
            memory_summary("Run `cargo test` now\n"),
            "Run cargo test now"
        );
        assert_eq!(
            memory_summary("Use `*args` and `_x_`\n"),
            "Use *args and _x_"
        );
        assert_eq!(memory_summary("one ` lone tick\n"), "one lone tick");
    }

    #[test]
    fn a_link_gives_its_text() {
        assert_eq!(
            memory_summary("See [the docs](https://x.dev/a_b) and [more](b)\n"),
            "See the docs and more"
        );
        assert_eq!(
            memory_summary("![badge](https://x/b.svg) text\n"),
            "badge text"
        );
        assert_eq!(
            memory_summary("a [not a link] and [x] here\n"),
            "a [not a link] and [x] here"
        );
    }

    #[test]
    fn strips_marks_of_a_front_matter_description() {
        assert_eq!(
            memory_summary("---\ndescription: \"**Why** it `breaks`\"\n---\nBody\n"),
            "Why it breaks"
        );
    }

    #[test]
    fn a_block_scalar_description_gives_its_lines() {
        assert_eq!(
            memory_summary(
                "---\nname: x\ndescription: |\n  First line\n  second **line**\ntype: y\n---\nBody\n"
            ),
            "First line second line"
        );
        assert_eq!(
            memory_summary("---\ndescription: >-\n  Folded\n  text\n---\nBody\n"),
            "Folded text"
        );
        assert_eq!(
            memory_summary(
                "---\nmetadata:\n  description: |-\n    Nested\n    block\n  other: x\n---\nBody\n"
            ),
            "Nested block"
        );
    }

    #[test]
    fn a_block_scalar_without_lines_counts_as_no_description() {
        for indicator in ["|", "|-", ">", ">-", "|+", ">2"] {
            assert_eq!(
                memory_summary(&format!(
                    "---\ndescription: {indicator}\ntype: y\n---\nBody line\n"
                )),
                "Body line",
                "{indicator}"
            );
        }
    }

    #[test]
    fn a_derived_description_is_the_front_matter_or_the_first_sentence() {
        assert_eq!(
            derived_description("---\ndescription: Front line\n---\nOther. Text\n").as_deref(),
            Some("Front line")
        );
        assert_eq!(
            derived_description("# Title\n\nUse WAL for stores. It is faster. More\n").as_deref(),
            Some("Use WAL for stores. It is faster.")
        );
        assert_eq!(
            derived_description("Version 1.2 stays pinned\n").as_deref(),
            Some("Version 1.2 stays pinned")
        );
        assert_eq!(derived_description("# Only a heading\n"), None);
        let long = "word ".repeat(100);
        let derived = derived_description(&long).unwrap();
        assert!(derived.chars().count() <= MEMORY_SUMMARY_MAX);
    }
}
