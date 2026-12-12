//! Optional memory fields of the v2 schema: why, how to apply, description, review, origin, links.

use std::fmt;

use strum::{EnumString, IntoStaticStr, VariantArray};

use crate::memory::{
    MEMORY_DESCRIPTION_MAX, MEMORY_HOW_TO_APPLY_MAX, MEMORY_LINK_TARGET_MAX, MEMORY_ORIGIN_REF_MAX,
    MEMORY_WHY_MAX, hidden, unreadable,
};
use crate::memory_source::SourceFrontMatter;
use crate::{MemoryError, Timestamp, utf16_len};

/// Why an optional text is refused.
enum TextFault {
    TooLong,
    Control,
}

/// Trimmed Markdown with Unix line ends of at most `max` bytes; blank is none.
fn markdown(text: Option<&str>, max: usize) -> Result<Option<String>, TextFault> {
    let Some(text) = text.map(str::trim).filter(|text| !text.is_empty()) else {
        return Ok(None);
    };
    let text = text.replace("\r\n", "\n");
    if text.len() > max {
        return Err(TextFault::TooLong);
    }
    if unreadable(&text) {
        return Err(TextFault::Control);
    }
    Ok(Some(text))
}

/// Why an entry holds: Markdown of at most [`MEMORY_WHY_MAX`] bytes; blank is none.
pub fn memory_why(text: Option<&str>) -> Result<Option<String>, MemoryError> {
    markdown(text, MEMORY_WHY_MAX).map_err(|fault| match fault {
        TextFault::TooLong => MemoryError::WhyTooLong,
        TextFault::Control => MemoryError::WhyControl,
    })
}

/// When to apply an entry: Markdown of at most [`MEMORY_HOW_TO_APPLY_MAX`] bytes; blank is none.
pub fn memory_how_to_apply(text: Option<&str>) -> Result<Option<String>, MemoryError> {
    markdown(text, MEMORY_HOW_TO_APPLY_MAX).map_err(|fault| match fault {
        TextFault::TooLong => MemoryError::HowToApplyTooLong,
        TextFault::Control => MemoryError::HowToApplyControl,
    })
}

/// The compact index line: at most [`MEMORY_DESCRIPTION_MAX`] UTF-16 units; blank is none.
pub fn memory_description(text: Option<&str>) -> Result<Option<String>, MemoryError> {
    let Some(text) = text.map(str::trim).filter(|text| !text.is_empty()) else {
        return Ok(None);
    };
    if text.contains(['\n', '\r']) {
        return Err(MemoryError::DescriptionMultiline);
    }
    if text
        .chars()
        .any(|letter| letter.is_control() || hidden(letter))
    {
        return Err(MemoryError::DescriptionControl);
    }
    let length = utf16_len(text);
    if length > MEMORY_DESCRIPTION_MAX {
        return Err(MemoryError::DescriptionTooLong(length));
    }
    Ok(Some(text.to_owned()))
}

/// What wrote an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString, VariantArray)]
#[strum(serialize_all = "kebab-case")]
pub enum OriginRefKind {
    Run,
    /// A session of the daemon.
    Session,
    /// A Claude Code session, whose transcript the id names.
    ClaudeSession,
}

impl OriginRefKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// The run, session or Claude session that wrote an entry, stored as `<kind>:<id>`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OriginRef {
    kind: OriginRefKind,
    id: String,
}

impl OriginRef {
    /// The id is visible ASCII without spaces, and the stored text has at most 200 characters.
    pub fn new(kind: OriginRefKind, id: &str) -> Result<Self, MemoryError> {
        let reference = Self {
            kind,
            id: id.to_owned(),
        };
        let fits = !id.is_empty()
            && id.chars().all(|letter| letter.is_ascii_graphic())
            && reference.to_string().len() <= MEMORY_ORIGIN_REF_MAX;
        if fits {
            Ok(reference)
        } else {
            Err(MemoryError::InvalidOriginRef(reference.to_string()))
        }
    }

    /// The origin of an entry a writer such as `run:<id>` or `session:<id>` wrote; none for others.
    #[must_use]
    pub fn from_writer(writer: &str) -> Option<Self> {
        let reference = Self::parse(writer).ok()?;
        matches!(reference.kind, OriginRefKind::Run | OriginRefKind::Session).then_some(reference)
    }

    /// The origin named by the `originSessionId` of a Claude memory file; none when unusable.
    #[must_use]
    pub fn claude_session(id: &str) -> Option<Self> {
        Self::new(OriginRefKind::ClaudeSession, id.trim()).ok()
    }

    /// Reads the stored text `<kind>:<id>`.
    pub fn parse(text: &str) -> Result<Self, MemoryError> {
        let invalid = || MemoryError::InvalidOriginRef(text.to_owned());
        let (kind, id) = text.split_once(':').ok_or_else(invalid)?;
        let kind = kind.parse().map_err(|_| invalid())?;
        Self::new(kind, id).map_err(|_| invalid())
    }

    #[must_use]
    pub const fn kind(&self) -> OriginRefKind {
        self.kind
    }

    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }
}

impl fmt::Display for OriginRef {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}:{}", self.kind.as_str(), self.id)
    }
}

/// The optional fields of an entry beyond title, body and tags.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryDetails {
    pub why: Option<String>,
    pub how_to_apply: Option<String>,
    /// The line the compact index shows.
    pub description: Option<String>,
    /// When the person should look at the entry again.
    pub review_at: Option<Timestamp>,
    pub origin_ref: Option<OriginRef>,
}

impl MemoryDetails {
    /// Checks the text fields; blank ones are none.
    pub fn new(
        why: Option<&str>,
        how_to_apply: Option<&str>,
        description: Option<&str>,
        review_at: Option<Timestamp>,
        origin_ref: Option<OriginRef>,
    ) -> Result<Self, MemoryError> {
        Ok(Self {
            why: memory_why(why)?,
            how_to_apply: memory_how_to_apply(how_to_apply)?,
            description: memory_description(description)?,
            review_at,
            origin_ref,
        })
    }
}

const WHY_MARK: &str = "**Why:**";
const HOW_MARK: &str = "**How to apply:**";

/// A text without its `**Why:**` and `**How to apply:**` paragraphs, and what they said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitBody {
    pub body: String,
    pub why: Option<String>,
    pub how_to_apply: Option<String>,
}

/// Whether a line ends the paragraph a mark owns.
fn ends_section(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.is_empty()
        || trimmed.starts_with('#')
        || trimmed.starts_with("```")
        || trimmed.starts_with("~~~")
        || opens_with(line, WHY_MARK)
        || opens_with(line, HOW_MARK)
}

/// The paragraph a mark on line `at` opens, and the line after it.
fn section(lines: &[&str], at: usize, mark: &str) -> (String, usize) {
    let mut text = lines[at].trim_start()[mark.len()..].trim().to_owned();
    let mut end = at + 1;
    while end < lines.len() && !ends_section(lines[end]) {
        text.push('\n');
        text.push_str(lines[end].trim_end());
        end += 1;
    }
    (text.trim().to_owned(), end)
}

/// Moves a wanted `**Why:**` and `**How to apply:**` paragraph out of a text; a mark twice stays.
#[must_use]
pub fn split_why_how(text: &str, want_why: bool, want_how: bool) -> SplitBody {
    let unchanged = || SplitBody {
        body: text.to_owned(),
        why: None,
        how_to_apply: None,
    };
    // a misfit paragraph (too long, control characters) or one that empties the text stays put
    let marked = (want_why && text.contains(WHY_MARK)) || (want_how && text.contains(HOW_MARK));
    if !marked {
        return unchanged();
    }
    let unix = text.replace("\r\n", "\n");
    let (_, after) = SourceFrontMatter::split(&unix);
    let head = &unix[..unix.len() - after.len()];
    let lines: Vec<&str> = after.split('\n').collect();
    let (mut why, mut how_to_apply) = (None, None);
    let mut kept: Vec<&str> = Vec::with_capacity(lines.len());
    let fenced = fenced_lines(&lines);
    // a mark that stands more than once belongs to several facts, so none moves
    let wants = |mark: &str, want: bool| {
        want && lines
            .iter()
            .zip(&fenced)
            .filter(|(line, fenced)| !**fenced && opens_with(line, mark))
            .count()
            == 1
    };
    let (want_why, want_how) = (wants(WHY_MARK, want_why), wants(HOW_MARK, want_how));
    let mut at = 0;
    while at < lines.len() {
        let line = lines[at];
        let wanted = if fenced[at] {
            None
        } else if want_why && why.is_none() && opens_with(line, WHY_MARK) {
            Some(WHY_MARK)
        } else if want_how && how_to_apply.is_none() && opens_with(line, HOW_MARK) {
            Some(HOW_MARK)
        } else {
            None
        };
        let moved = wanted.and_then(|mark| {
            let (found, end) = section(&lines, at, mark);
            let field = if mark == WHY_MARK {
                memory_why(Some(&found))
            } else {
                memory_how_to_apply(Some(&found))
            };
            field.ok().flatten().map(|value| (mark, value, end))
        });
        let Some((mark, value, end)) = moved else {
            kept.push(line);
            at += 1;
            continue;
        };
        if mark == WHY_MARK {
            why = Some(value);
        } else {
            how_to_apply = Some(value);
        }
        at = end;
        // the blank line after a moved paragraph goes too when one stands before it already
        let blank_before = kept.last().is_none_or(|last| last.trim().is_empty());
        if blank_before && lines.get(at).is_some_and(|next| next.trim().is_empty()) {
            at += 1;
        }
    }
    if why.is_none() && how_to_apply.is_none() {
        return unchanged();
    }
    let ended_with_line_end = lines.last().is_some_and(|last| last.is_empty());
    while kept.last().is_some_and(|last| last.trim().is_empty()) {
        kept.pop();
    }
    if kept.is_empty() {
        return unchanged();
    }
    let mut body = format!("{head}{}", kept.join("\n"));
    if ended_with_line_end {
        body.push('\n');
    }
    SplitBody {
        body,
        why,
        how_to_apply,
    }
}

/// Whether a line opens with a mark, indented by at most three spaces.
fn opens_with(line: &str, mark: &str) -> bool {
    let indent = line.len() - line.trim_start_matches(' ').len();
    indent <= 3 && line[indent..].starts_with(mark)
}

/// The fence a line opens: its character and length.
fn fence_open(line: &str) -> Option<(char, usize)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    let rest = &line[indent..];
    let fence = rest.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let length = rest.chars().take_while(|c| *c == fence).count();
    (indent <= 3 && length >= 3).then_some((fence, length))
}

/// Per line: whether it is a fence line or stands inside a fenced code block.
fn fenced_lines(lines: &[&str]) -> Vec<bool> {
    let mut open: Option<(char, usize)> = None;
    lines
        .iter()
        .map(|line| match (open, fence_open(line)) {
            (None, Some(fence)) => {
                open = Some(fence);
                true
            }
            // only a bare fence of the same character and at least the same length closes
            (Some((c, n)), Some((d, m)))
                if c == d && m >= n && line.trim().chars().all(|x| x == c) =>
            {
                open = None;
                true
            }
            (Some(_), _) => true,
            (None, None) => false,
        })
        .collect()
}

/// How an entry links: it replaces another entry, or points at a symbol or a file of the code map.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString, VariantArray)]
#[strum(serialize_all = "kebab-case")]
pub enum MemoryLinkKind {
    /// To another entry; the target entry is the older one.
    Supersedes,
    Symbol,
    File,
}

impl MemoryLinkKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }

    pub fn parse(text: &str) -> Result<Self, MemoryError> {
        text.parse()
            .map_err(|_| MemoryError::InvalidLinkKind(text.to_owned()))
    }

    /// Whether the link ends in the code map instead of in another entry.
    #[must_use]
    pub const fn is_code(self) -> bool {
        !matches!(self, Self::Supersedes)
    }
}

/// The trimmed name of a symbol or path of a file: one line of at most 4096 characters.
pub fn memory_link_target(text: &str) -> Result<String, MemoryError> {
    let target = text.trim();
    let fits = !target.is_empty()
        && utf16_len(target) <= MEMORY_LINK_TARGET_MAX
        && !target.chars().any(char::is_control);
    if fits {
        Ok(target.to_owned())
    } else {
        Err(MemoryError::InvalidLinkTarget)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn why_and_how_to_apply_stop_at_four_kib() {
        let exact = "x".repeat(4096);
        assert_eq!(memory_why(Some(&exact)).unwrap().as_deref(), Some(&*exact));
        let above = "x".repeat(4097);
        assert_eq!(memory_why(Some(&above)), Err(MemoryError::WhyTooLong));
        let exact = "y".repeat(4096);
        assert!(memory_how_to_apply(Some(&exact)).unwrap().is_some());
        let above = "y".repeat(4097);
        assert_eq!(
            memory_how_to_apply(Some(&above)),
            Err(MemoryError::HowToApplyTooLong)
        );
    }

    #[test]
    fn the_limits_count_bytes_not_characters() {
        // 2049 two-byte letters are 4098 bytes
        let wide = "\u{e9}".repeat(2049);
        assert_eq!(memory_why(Some(&wide)), Err(MemoryError::WhyTooLong));
        let fits = "\u{e9}".repeat(2048);
        assert!(memory_why(Some(&fits)).is_ok());
    }

    #[test]
    fn why_and_how_to_apply_are_trimmed_markdown_and_blank_is_none() {
        assert_eq!(memory_why(None), Ok(None));
        assert_eq!(memory_why(Some(" \n\t ")), Ok(None));
        assert_eq!(
            memory_why(Some("  Because\r\n- a\r\n- b \n"))
                .unwrap()
                .as_deref(),
            Some("Because\n- a\n- b")
        );
        assert_eq!(memory_why(Some("a\u{7}b")), Err(MemoryError::WhyControl));
        assert_eq!(
            memory_how_to_apply(Some("a\u{202e}b")),
            Err(MemoryError::HowToApplyControl)
        );
        assert!(memory_how_to_apply(Some("a\tb\nc")).is_ok());
    }

    #[test]
    fn a_description_is_one_clean_line_of_at_most_300_units() {
        assert_eq!(
            memory_description(Some("  Use WAL  ")).unwrap().as_deref(),
            Some("Use WAL")
        );
        assert_eq!(memory_description(Some("")), Ok(None));
        assert_eq!(
            memory_description(Some("a\nb")),
            Err(MemoryError::DescriptionMultiline)
        );
        assert_eq!(
            memory_description(Some("a\u{7}b")),
            Err(MemoryError::DescriptionControl)
        );
        assert_eq!(
            memory_description(Some("safe\u{202e}txt")),
            Err(MemoryError::DescriptionControl)
        );
        assert!(memory_description(Some(&"d".repeat(300))).is_ok());
        assert_eq!(
            memory_description(Some(&"d".repeat(301))),
            Err(MemoryError::DescriptionTooLong(301))
        );
        // an emoji is two UTF-16 units
        let emoji = "\u{1f600}".repeat(151);
        assert!(matches!(
            memory_description(Some(&emoji)),
            Err(MemoryError::DescriptionTooLong(_))
        ));
    }

    #[test]
    fn origin_references_round_trip_through_their_text() {
        for (text, kind) in [
            ("run:019a-1", OriginRefKind::Run),
            ("session:abc", OriginRefKind::Session),
            ("claude-session:7f3e:x", OriginRefKind::ClaudeSession),
        ] {
            let parsed = OriginRef::parse(text).unwrap();
            assert_eq!(parsed.kind(), kind);
            assert_eq!(parsed.to_string(), text);
        }
        assert_eq!(OriginRef::parse("run:abc").unwrap().id(), "abc");
    }

    #[test]
    fn origin_references_refuse_unknown_kinds_blank_ids_and_oversize_text() {
        for bad in [
            "",
            "run",
            "run:",
            "robot:1",
            "run:a b",
            "run:a\nb",
            "run:\u{e9}",
            "Run:1",
        ] {
            assert_eq!(
                OriginRef::parse(bad),
                Err(MemoryError::InvalidOriginRef(bad.to_owned())),
                "{bad:?}"
            );
        }
        let longest = "x".repeat(200 - "run:".len());
        assert!(OriginRef::new(OriginRefKind::Run, &longest).is_ok());
        let above = "x".repeat(200 - "run:".len() + 1);
        assert!(OriginRef::new(OriginRefKind::Run, &above).is_err());
    }

    #[test]
    fn details_check_their_texts_together() {
        let details = MemoryDetails::new(
            Some(" why "),
            Some(""),
            Some("one line"),
            Some(Timestamp::from_millis(5)),
            Some(OriginRef::parse("session:s1").unwrap()),
        )
        .unwrap();
        assert_eq!(details.why.as_deref(), Some("why"));
        assert_eq!(details.how_to_apply, None);
        assert_eq!(details.description.as_deref(), Some("one line"));
        assert_eq!(details.review_at, Some(Timestamp::from_millis(5)));
        assert_eq!(MemoryDetails::default().why, None);
        assert_eq!(
            MemoryDetails::new(None, None, Some("a\nb"), None, None),
            Err(MemoryError::DescriptionMultiline)
        );
    }

    #[test]
    fn a_writer_names_an_origin_only_for_runs_and_sessions() {
        assert_eq!(
            OriginRef::from_writer("run:019a-1").map(|origin| origin.to_string()),
            Some(String::from("run:019a-1"))
        );
        assert_eq!(
            OriginRef::from_writer("session:s1").map(|origin| origin.kind()),
            Some(OriginRefKind::Session)
        );
        for other in [
            "claude-code:ARC",
            "claude-code:none",
            "claude-session:x",
            "x",
            "",
        ] {
            assert_eq!(OriginRef::from_writer(other), None, "{other:?}");
        }
        assert_eq!(
            OriginRef::claude_session(" 7f3e-1 ").map(|origin| origin.to_string()),
            Some(String::from("claude-session:7f3e-1"))
        );
        assert_eq!(OriginRef::claude_session("two words"), None);
    }

    #[test]
    fn why_and_how_lines_move_out_of_the_text() {
        let text = "Use WAL.\n\n**Why:** readers block writers\notherwise.\n\n**How to apply:** \
                    on every new database.\n\nMore notes.\n";
        let split = split_why_how(text, true, true);
        assert_eq!(split.body, "Use WAL.\n\nMore notes.\n");
        assert_eq!(
            split.why.as_deref(),
            Some("readers block writers\notherwise.")
        );
        assert_eq!(
            split.how_to_apply.as_deref(),
            Some("on every new database.")
        );
    }

    #[test]
    fn a_text_without_marks_or_wishes_comes_back_unchanged() {
        let text = "Plain\r\ntext **Why** not\r\n";
        let split = split_why_how(text, true, true);
        assert_eq!((split.body.as_str(), &split.why), (text, &None));
        let marked = "Rule\n**Why:** because\n";
        assert_eq!(split_why_how(marked, false, false).body, marked);
        let only_how = split_why_how("Rule\n**Why:** a\n**How to apply:** b\n", false, true);
        assert_eq!(only_how.body, "Rule\n**Why:** a\n");
        assert_eq!(only_how.how_to_apply.as_deref(), Some("b"));
        assert_eq!(only_how.why, None);
    }

    #[test]
    fn front_matter_and_code_fences_stay_and_a_mark_standing_twice_does_not_move() {
        let text = "---\nname: n\n---\nRule\n```\n**Why:** in code\n```\n**Why:** only\n";
        let split = split_why_how(text, true, false);
        assert_eq!(split.why.as_deref(), Some("only"));
        assert_eq!(
            split.body,
            "---\nname: n\n---\nRule\n```\n**Why:** in code\n```\n"
        );
        let twice = "Rule\n\n**Why:** a\n\nNext\n\n**Why:** b\n";
        let split = split_why_how(twice, true, true);
        assert_eq!((split.body.as_str(), &split.why), (twice, &None));
    }

    #[test]
    fn a_fence_closes_only_on_a_bare_fence_of_its_character_and_length() {
        let text =
            "Rule\n````\n```\n**Why:** inside\n~~~~\n**Why:** still inside\n````\n**Why:** out\n";
        let split = split_why_how(text, true, false);
        assert_eq!(split.why.as_deref(), Some("out"));
        assert!(split.body.contains("**Why:** inside"));
        assert!(split.body.contains("**Why:** still inside"));
        let short_close = "Rule\n```\n**Why:** a\n`` x\n**Why:** b\n```\n";
        assert_eq!(split_why_how(short_close, true, false).why, None);
    }

    #[test]
    fn an_indented_mark_moves_up_to_three_spaces_and_not_more() {
        let three = split_why_how("Rule\n\n   **Why:** a\n", true, false);
        assert_eq!(three.why.as_deref(), Some("a"));
        let four = "Rule\n\n    **Why:** code block\n";
        assert_eq!(split_why_how(four, true, false).body, four);
    }

    #[test]
    fn a_paragraph_that_does_not_fit_or_would_empty_the_text_stays() {
        let long = format!("Rule\n\n**Why:** {}\n", "x".repeat(5000));
        let split = split_why_how(&long, true, true);
        assert_eq!((split.body.as_str(), &split.why), (long.as_str(), &None));
        let alone = "**Why:** only this\n";
        assert_eq!(split_why_how(alone, true, true).body, alone);
        let empty = "Rule\n\n**Why:**\n\nafter\n";
        assert_eq!(split_why_how(empty, true, true).why, None);
    }

    #[test]
    fn crlf_text_is_split_like_unix_text() {
        let split = split_why_how("Rule\r\n\r\n**Why:** a\r\n", true, true);
        assert_eq!(split.body, "Rule\n");
        assert_eq!(split.why.as_deref(), Some("a"));
    }

    #[test]
    fn link_kinds_name_the_two_ends() {
        for kind in MemoryLinkKind::VARIANTS {
            assert_eq!(MemoryLinkKind::parse(kind.as_str()), Ok(*kind));
        }
        assert_eq!(MemoryLinkKind::Supersedes.as_str(), "supersedes");
        assert!(!MemoryLinkKind::Supersedes.is_code());
        assert!(MemoryLinkKind::Symbol.is_code());
        assert!(MemoryLinkKind::File.is_code());
        assert_eq!(
            MemoryLinkKind::parse("mentions"),
            Err(MemoryError::InvalidLinkKind("mentions".to_owned()))
        );
    }

    #[test]
    fn a_link_target_is_a_trimmed_clean_name_within_the_limit() {
        assert_eq!(memory_link_target("  src/lib.rs ").unwrap(), "src/lib.rs");
        assert_eq!(memory_link_target(" "), Err(MemoryError::InvalidLinkTarget));
        assert_eq!(
            memory_link_target("a\nb"),
            Err(MemoryError::InvalidLinkTarget)
        );
        assert!(memory_link_target(&"p".repeat(4096)).is_ok());
        assert_eq!(
            memory_link_target(&"p".repeat(4097)),
            Err(MemoryError::InvalidLinkTarget)
        );
    }
}
