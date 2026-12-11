//! What drafts written from a document share: its numbered lines, size cap and source places.

use crate::doc::normalized;
use crate::utf16_len;

/// A document drafts are written from, in characters.
pub const DOC_DRAFT_TEXT_MAX: usize = 200_000;

const LINES_PROBLEM: &str = "the lines must start at 1 or more and not end before they start";

/// Where in a document a draft comes from; lines count from 1 and the end is included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftSource {
    pub heading: Option<String>,
    pub start_line: usize,
    pub end_line: usize,
}

/// A source read from an answer and a note when its heading was left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadSource {
    pub source: DraftSource,
    pub note: Option<String>,
}

/// A document of this many characters or fewer can be drafted from.
#[must_use]
pub fn text_fits(text: &str) -> bool {
    text.chars().count() <= DOC_DRAFT_TEXT_MAX
}

/// The document as the prompt shows it: `<n>\t<line>` per line, counting as the section tools do.
#[must_use]
pub fn numbered_lines(text: &str) -> String {
    let plain = normalized(text);
    let mut numbered = String::with_capacity(plain.len() + plain.len() / 8);
    for (index, line) in plain.split('\n').enumerate() {
        if index > 0 {
            numbered.push('\n');
        }
        numbered.push_str(&(index + 1).to_string());
        numbered.push('\t');
        numbered.push_str(line);
    }
    numbered
}

/// The place a draft names; a heading over `heading_max` UTF-16 units is left out and noted.
pub fn read_source(
    heading: Option<&str>,
    start_line: Option<u64>,
    end_line: Option<u64>,
    heading_max: usize,
) -> Result<ReadSource, String> {
    let (Some(start_line), Some(end_line)) = (start_line, end_line) else {
        return Err(String::from("the lines are not whole numbers"));
    };
    let (Ok(start_line), Ok(end_line)) = (usize::try_from(start_line), usize::try_from(end_line))
    else {
        return Err(String::from("the lines are not whole numbers"));
    };
    let heading = heading.map(str::trim).filter(|heading| !heading.is_empty());
    let too_long = heading.is_some_and(|heading| utf16_len(heading) > heading_max);
    let source = DraftSource {
        heading: heading.filter(|_| !too_long).map(str::to_owned),
        start_line,
        end_line,
    };
    if let Some(problem) = lines_problem(&source) {
        return Err(problem);
    }
    let note = too_long
        .then(|| format!("source heading left out: it has more than {heading_max} characters"));
    Ok(ReadSource { source, note })
}

fn lines_problem(source: &DraftSource) -> Option<String> {
    (source.start_line < 1 || source.end_line < source.start_line)
        .then(|| String::from(LINES_PROBLEM))
}

/// Why a source breaks its rules, if it does.
#[must_use]
pub fn source_problem(source: &DraftSource, heading_max: usize) -> Option<String> {
    if let Some(problem) = lines_problem(source) {
        return Some(problem);
    }
    source
        .heading
        .as_deref()
        .filter(|heading| utf16_len(heading) > heading_max)
        .map(|_| format!("the heading has more than {heading_max} characters"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADING_MAX: usize = 400;

    fn read(
        heading: Option<&str>,
        start: Option<u64>,
        end: Option<u64>,
    ) -> Result<ReadSource, String> {
        read_source(heading, start, end, HEADING_MAX)
    }

    #[test]
    fn document_lines_count_on_the_normalized_text_as_the_section_tools_do() {
        assert_eq!(numbered_lines("\u{feff}a\r\nb"), "1\ta\n2\tb");
        assert_eq!(numbered_lines(""), "1\t");
        assert_eq!(numbered_lines("a\n"), "1\ta\n2\t");
    }

    #[test]
    fn a_document_may_have_the_cap_in_characters_and_not_one_more() {
        assert!(text_fits(&"\u{e9}".repeat(DOC_DRAFT_TEXT_MAX)));
        assert!(!text_fits(&"\u{e9}".repeat(DOC_DRAFT_TEXT_MAX + 1)));
    }

    #[test]
    fn a_source_needs_lines_from_one_and_a_start_not_after_the_end() {
        assert_eq!(
            read(Some("  Goal "), Some(3), Some(3)),
            Ok(ReadSource {
                source: DraftSource {
                    heading: Some(String::from("Goal")),
                    start_line: 3,
                    end_line: 3,
                },
                note: None,
            })
        );
        assert_eq!(
            read(Some(" "), Some(1), Some(9)).unwrap().source.heading,
            None
        );
        assert_eq!(read(None, Some(1), Some(2)).unwrap().source.heading, None);
        for (start, end) in [(Some(0), Some(2)), (Some(4), Some(3))] {
            assert_eq!(read(None, start, end), Err(String::from(LINES_PROBLEM)));
        }
        for (start, end) in [(None, Some(2)), (Some(1), None), (None, None)] {
            assert_eq!(
                read(None, start, end),
                Err(String::from("the lines are not whole numbers"))
            );
        }
    }

    #[test]
    fn a_heading_may_have_the_limit_and_not_one_more_and_over_it_only_the_heading_goes() {
        let at_cap = "x".repeat(HEADING_MAX);
        let at = read(Some(&at_cap), Some(1), Some(1)).unwrap();
        assert_eq!(
            (at.source.heading.as_deref(), at.note),
            (Some(at_cap.as_str()), None)
        );
        let long = "x".repeat(HEADING_MAX + 1);
        let over = read(Some(&long), Some(4), Some(6)).unwrap();
        assert_eq!(
            over.source,
            DraftSource {
                heading: None,
                start_line: 4,
                end_line: 6,
            }
        );
        assert_eq!(
            over.note.as_deref(),
            Some("source heading left out: it has more than 400 characters")
        );
        // bad lines still drop the whole source, whatever the heading
        assert!(read(Some(&long), Some(6), Some(4)).is_err());
        // the limit counts UTF-16 units
        let units = "\u{1f600}".repeat(HEADING_MAX / 2);
        assert_eq!(read(Some(&units), Some(1), Some(1)).unwrap().note, None);
        assert!(
            read(Some(&format!("{units}x")), Some(1), Some(1))
                .unwrap()
                .note
                .is_some()
        );
    }

    #[test]
    fn a_confirmed_source_is_checked_with_the_same_rules() {
        let source = |heading: Option<String>, start_line, end_line| DraftSource {
            heading,
            start_line,
            end_line,
        };
        assert_eq!(source_problem(&source(None, 1, 1), HEADING_MAX), None);
        assert_eq!(
            source_problem(&source(None, 0, 1), HEADING_MAX).as_deref(),
            Some(LINES_PROBLEM)
        );
        assert_eq!(
            source_problem(&source(None, 3, 2), HEADING_MAX).as_deref(),
            Some(LINES_PROBLEM)
        );
        let at_cap = "h".repeat(HEADING_MAX);
        assert_eq!(
            source_problem(&source(Some(at_cap.clone()), 1, 1), HEADING_MAX),
            None
        );
        assert_eq!(
            source_problem(&source(Some(format!("{at_cap}h")), 1, 1), HEADING_MAX).as_deref(),
            Some("the heading has more than 400 characters")
        );
    }
}
