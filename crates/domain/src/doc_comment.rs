//! Comments on passages of documents: ids, limits and the changes a comment goes through.

use std::fmt::{self, Write as _};

use sha2::{Digest, Sha256};

use crate::doc::DOC_BYTES_MAX;
use crate::text::{TextError, required_text};
use crate::{Timestamp, Version};

pub const COMMENT_TEXT_MAX: usize = 4000;
pub const COMMENT_QUOTE_MAX: usize = 500;
pub const COMMENT_HEADING_MAX: usize = 200;
pub const COMMENT_NAME_MAX: usize = 100;
pub const COMMENTS_PER_DOC_MAX: usize = 500;
pub const SIDECAR_BYTES_MAX: usize = 4 * 1024 * 1024;
/// A document at the size limit made only of newlines has one line more than it has bytes.
pub const COMMENT_LINE_MAX: usize = DOC_BYTES_MAX + 1;

/// `K-` and 8 lower-case hex digits, such as `K-1a2b3c4d`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DocCommentId(u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a comment id is K- and 8 lower-case hex digits")]
pub struct DocCommentIdError;

impl DocCommentId {
    #[must_use]
    pub const fn from_bits(bits: u32) -> Self {
        Self(bits)
    }

    pub fn parse(text: &str) -> Result<Self, DocCommentIdError> {
        let digits = text.strip_prefix("K-").ok_or(DocCommentIdError)?;
        let lower_hex = digits
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
        if digits.len() != 8 || !lower_hex {
            return Err(DocCommentIdError);
        }
        u32::from_str_radix(digits, 16)
            .map(Self)
            .map_err(|_| DocCommentIdError)
    }
}

impl fmt::Display for DocCommentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "K-{:08x}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommentStatus {
    Open,
    Resolved,
}

/// Why a comment or a change to it was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DocCommentError {
    #[error("is empty")]
    TextEmpty,
    #[error("has more than {COMMENT_TEXT_MAX} characters")]
    TextTooLong,
    #[error("has control characters other than newlines and tabs")]
    TextControl,
    #[error("is empty")]
    ResolutionEmpty,
    #[error("has more than {COMMENT_TEXT_MAX} characters")]
    ResolutionTooLong,
    #[error("has control characters other than newlines and tabs")]
    ResolutionControl,
    #[error("needs an end line when it has a start line")]
    EndMissing,
    #[error("needs a start line when it has an end line")]
    StartMissing,
    #[error("starts at line 1")]
    StartBeforeFirst,
    #[error("is before the start line")]
    EndBeforeStart,
    #[error("is past the last line a document can have")]
    EndTooBig,
    #[error("the name is empty")]
    NameEmpty,
    #[error("the name has more than {COMMENT_NAME_MAX} characters")]
    NameTooLong,
}

/// The passage and the words of a new comment.
#[derive(Debug, Clone, Copy)]
pub struct NewDocComment<'a> {
    pub text: &'a str,
    /// The selected text; cut to `COMMENT_QUOTE_MAX` characters.
    pub quote: &'a str,
    /// The heading around the passage; cut to `COMMENT_HEADING_MAX` characters.
    pub heading: Option<&'a str>,
    pub start_line: Option<usize>,
    pub end_line: Option<usize>,
}

/// Everything a comment holds; stores restore a comment from it without checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocCommentRecord {
    pub id: DocCommentId,
    pub status: CommentStatus,
    pub text: String,
    pub quote: String,
    pub heading: Option<String>,
    /// From 1, the end included.
    pub lines: Option<(usize, usize)>,
    pub resolution: Option<String>,
    /// Comments written before authors were kept have none.
    pub author: Option<String>,
    pub created_at: Timestamp,
    pub resolved_at: Option<Timestamp>,
    pub resolved_by: Option<String>,
    pub version: Version,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocComment {
    record: DocCommentRecord,
}

impl DocComment {
    pub fn new(
        id: DocCommentId,
        input: &NewDocComment<'_>,
        author: &str,
        now: Timestamp,
    ) -> Result<Self, DocCommentError> {
        let text = comment_text(input.text)?;
        let lines = lines(input.start_line, input.end_line)?;
        Ok(Self {
            record: DocCommentRecord {
                id,
                status: CommentStatus::Open,
                text,
                quote: clip(input.quote, COMMENT_QUOTE_MAX),
                heading: input
                    .heading
                    .map(|heading| clip(heading, COMMENT_HEADING_MAX))
                    .filter(|heading| !heading.is_empty()),
                lines,
                resolution: None,
                author: Some(name(author)?),
                created_at: now,
                resolved_at: None,
                resolved_by: None,
                version: Version::INITIAL,
            },
        })
    }

    /// Trusts what a store read back.
    #[must_use]
    pub const fn restore(record: DocCommentRecord) -> Self {
        Self { record }
    }

    #[must_use]
    pub const fn record(&self) -> &DocCommentRecord {
        &self.record
    }

    pub fn edit(&self, new_text: &str) -> Result<Self, DocCommentError> {
        let new_text = comment_text(new_text)?;
        Ok(self.next(|record| record.text = new_text))
    }

    /// Resolves the comment, or resolves it again; a new answer replaces the old, none keeps it.
    pub fn resolve(
        &self,
        resolution: Option<&str>,
        by: &str,
        at: Timestamp,
    ) -> Result<Self, DocCommentError> {
        let resolution = resolution.map(comment_resolution).transpose()?;
        let by = name(by)?;
        Ok(self.next(|record| {
            record.status = CommentStatus::Resolved;
            record.resolution = resolution.or_else(|| record.resolution.take());
            record.resolved_at = Some(at);
            record.resolved_by = Some(by);
        }))
    }

    /// Opens the comment again; the answer it had goes with the resolved state.
    #[must_use]
    pub fn reopen(&self) -> Self {
        self.next(|record| {
            record.status = CommentStatus::Open;
            record.resolution = None;
            record.resolved_at = None;
            record.resolved_by = None;
        })
    }

    fn next(&self, change: impl FnOnce(&mut DocCommentRecord)) -> Self {
        let mut record = self.record.clone();
        change(&mut record);
        record.version = self.record.version.next();
        Self { record }
    }
}

fn comment_text(text: &str) -> Result<String, DocCommentError> {
    words(
        text,
        [
            DocCommentError::TextEmpty,
            DocCommentError::TextTooLong,
            DocCommentError::TextControl,
        ],
    )
}

fn comment_resolution(text: &str) -> Result<String, DocCommentError> {
    words(
        text,
        [
            DocCommentError::ResolutionEmpty,
            DocCommentError::ResolutionTooLong,
            DocCommentError::ResolutionControl,
        ],
    )
}

/// Trimmed, 1 to `COMMENT_TEXT_MAX` characters, no control characters but line ends and tabs.
fn words(
    text: &str,
    [empty, too_long, control]: [DocCommentError; 3],
) -> Result<String, DocCommentError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(empty);
    }
    if text.chars().nth(COMMENT_TEXT_MAX).is_some() {
        return Err(too_long);
    }
    if text.chars().any(is_stray_control) {
        return Err(control);
    }
    Ok(text.to_owned())
}

fn is_stray_control(letter: char) -> bool {
    letter.is_control() && !matches!(letter, '\n' | '\r' | '\t')
}

/// Trimmed and cut to `max` characters; control characters are left out.
fn clip(text: &str, max: usize) -> String {
    let kept: String = text
        .trim()
        .chars()
        .filter(|letter| !is_stray_control(*letter))
        .take(max)
        .collect();
    kept.trim_end().to_owned()
}

fn name(text: &str) -> Result<String, DocCommentError> {
    required_text(text, COMMENT_NAME_MAX)
        .map(str::to_owned)
        .map_err(|error| match error {
            TextError::Empty => DocCommentError::NameEmpty,
            TextError::TooLong(_) => DocCommentError::NameTooLong,
        })
}

fn lines(
    start: Option<usize>,
    end: Option<usize>,
) -> Result<Option<(usize, usize)>, DocCommentError> {
    let (start, end) = match (start, end) {
        (None, None) => return Ok(None),
        (Some(_), None) => return Err(DocCommentError::EndMissing),
        (None, Some(_)) => return Err(DocCommentError::StartMissing),
        (Some(start), Some(end)) => (start, end),
    };
    if start < 1 {
        return Err(DocCommentError::StartBeforeFirst);
    }
    if end < start {
        return Err(DocCommentError::EndBeforeStart);
    }
    if end > COMMENT_LINE_MAX {
        return Err(DocCommentError::EndTooBig);
    }
    Ok(Some((start, end)))
}

/// SHA-256 as lower-case hex over the text as it is, what a writer of a sidecar compares.
#[must_use]
pub fn sidecar_hash(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Timestamp = Timestamp::from_millis(1_000);

    fn input(text: &str) -> NewDocComment<'_> {
        NewDocComment {
            text,
            quote: "quoted",
            heading: Some("Heading"),
            start_line: Some(2),
            end_line: Some(4),
        }
    }

    fn comment() -> DocComment {
        DocComment::new(DocCommentId::from_bits(7), &input("words"), "anna", NOW).unwrap()
    }

    #[test]
    fn an_id_is_k_and_eight_lower_case_hex_digits() {
        let id = DocCommentId::from_bits(0x1a2b_3c4d);
        assert_eq!(id.to_string(), "K-1a2b3c4d");
        assert_eq!(DocCommentId::parse("K-1a2b3c4d"), Ok(id));
        assert_eq!(DocCommentId::from_bits(5).to_string(), "K-00000005");
        for bad in [
            "",
            "K-",
            "K-1A2B3C4D",
            "k-1a2b3c4d",
            "K-1a2b3c4",
            "K-1a2b3c4d5",
            "1a2b3c4d",
            "K-1a2b3c4g",
            "K- 1a2b3c4",
            "K-+1a2b3c4",
        ] {
            assert_eq!(DocCommentId::parse(bad), Err(DocCommentIdError), "{bad:?}");
        }
    }

    #[test]
    fn a_new_comment_is_open_at_version_one_with_its_author() {
        let record = comment().record().clone();
        assert_eq!(record.status, CommentStatus::Open);
        assert_eq!(record.version, Version::INITIAL);
        assert_eq!(record.author.as_deref(), Some("anna"));
        assert_eq!(record.created_at, NOW);
        assert_eq!(record.lines, Some((2, 4)));
        assert_eq!(record.heading.as_deref(), Some("Heading"));
        assert_eq!(
            (record.resolution, record.resolved_at, record.resolved_by),
            (None, None, None)
        );
    }

    #[test]
    fn the_text_is_trimmed_and_has_one_to_the_limit_of_characters() {
        let new =
            |words: &str| DocComment::new(DocCommentId::from_bits(1), &input(words), "a", NOW);
        let longest = "\u{e4}".repeat(COMMENT_TEXT_MAX);
        assert_eq!(new(&longest).unwrap().record().text, longest);
        assert_eq!(
            new(&format!("{longest}x")).unwrap_err(),
            DocCommentError::TextTooLong
        );
        assert_eq!(new("  x \n").unwrap().record().text, "x");
        assert_eq!(new(" \n\t ").unwrap_err(), DocCommentError::TextEmpty);
        assert_eq!(new("").unwrap_err(), DocCommentError::TextEmpty);
        // spaces around the text are not counted
        let padded = format!(" {longest} ");
        assert!(new(&padded).is_ok());
    }

    #[test]
    fn control_characters_are_refused_except_line_ends_and_tabs() {
        let new =
            |words: &str| DocComment::new(DocCommentId::from_bits(1), &input(words), "a", NOW);
        assert!(new("a\nb\r\nc\td").is_ok());
        for bad in ["a\u{0}b", "a\u{1b}[31mb", "a\u{7f}", "a\u{85}b"] {
            assert_eq!(
                new(bad).unwrap_err(),
                DocCommentError::TextControl,
                "{bad:?}"
            );
        }
    }

    #[test]
    fn the_quote_and_heading_are_cut_and_cleaned_not_refused() {
        let long = "q".repeat(COMMENT_QUOTE_MAX + 40);
        let heading = "h".repeat(COMMENT_HEADING_MAX + 40);
        let comment = DocComment::new(
            DocCommentId::from_bits(1),
            &NewDocComment {
                quote: &format!("  {long}"),
                heading: Some(&heading),
                ..input("x")
            },
            "a",
            NOW,
        )
        .unwrap();
        assert_eq!(comment.record().quote.chars().count(), COMMENT_QUOTE_MAX);
        assert_eq!(
            comment
                .record()
                .heading
                .as_deref()
                .map(|h| h.chars().count()),
            Some(COMMENT_HEADING_MAX)
        );
        let exact = "q".repeat(COMMENT_QUOTE_MAX);
        let kept = DocComment::new(
            DocCommentId::from_bits(1),
            &NewDocComment {
                quote: &exact,
                ..input("x")
            },
            "a",
            NOW,
        )
        .unwrap();
        assert_eq!(kept.record().quote, exact);
        let cleaned = DocComment::new(
            DocCommentId::from_bits(1),
            &NewDocComment {
                quote: "a\u{1b}[31m b\n",
                heading: Some("  "),
                ..input("x")
            },
            "a",
            NOW,
        )
        .unwrap();
        assert_eq!(cleaned.record().quote, "a[31m b");
        assert_eq!(cleaned.record().heading, None);
    }

    #[test]
    fn lines_need_both_ends_from_one_and_in_order() {
        let new = |start, end| {
            DocComment::new(
                DocCommentId::from_bits(1),
                &NewDocComment {
                    start_line: start,
                    end_line: end,
                    ..input("x")
                },
                "a",
                NOW,
            )
            .map(|comment| comment.record().lines)
        };
        assert_eq!(new(None, None), Ok(None));
        assert_eq!(new(Some(1), Some(1)), Ok(Some((1, 1))));
        assert_eq!(new(Some(3), Some(9)), Ok(Some((3, 9))));
        assert_eq!(
            new(Some(0), Some(1)),
            Err(DocCommentError::StartBeforeFirst)
        );
        assert_eq!(new(Some(3), Some(2)), Err(DocCommentError::EndBeforeStart));
        assert_eq!(new(Some(3), None), Err(DocCommentError::EndMissing));
        assert_eq!(new(None, Some(3)), Err(DocCommentError::StartMissing));
        assert_eq!(
            new(Some(1), Some(COMMENT_LINE_MAX)),
            Ok(Some((1, COMMENT_LINE_MAX)))
        );
        assert_eq!(
            new(Some(1), Some(COMMENT_LINE_MAX + 1)),
            Err(DocCommentError::EndTooBig)
        );
    }

    #[test]
    fn the_author_is_a_name_of_one_to_a_hundred_characters() {
        let new =
            |author: &str| DocComment::new(DocCommentId::from_bits(1), &input("x"), author, NOW);
        assert!(new(&"n".repeat(COMMENT_NAME_MAX)).is_ok());
        assert_eq!(
            new(&"n".repeat(COMMENT_NAME_MAX + 1)).unwrap_err(),
            DocCommentError::NameTooLong
        );
        assert_eq!(new(" ").unwrap_err(), DocCommentError::NameEmpty);
    }

    #[test]
    fn every_change_raises_the_version_and_touches_only_its_fields() {
        let open = comment();
        let edited = open.edit("  changed ").unwrap();
        assert_eq!(edited.record().text, "changed");
        assert_eq!(edited.record().version, Version::from_stored(2));
        assert_eq!(edited.record().status, CommentStatus::Open);
        assert_eq!(edited.record().quote, open.record().quote);

        let at = Timestamp::from_millis(9_000);
        let resolved = edited.resolve(Some("done"), "claude", at).unwrap();
        let record = resolved.record();
        assert_eq!(record.status, CommentStatus::Resolved);
        assert_eq!(record.resolution.as_deref(), Some("done"));
        assert_eq!(record.resolved_at, Some(at));
        assert_eq!(record.resolved_by.as_deref(), Some("claude"));
        assert_eq!(record.version, Version::from_stored(3));
        assert_eq!(record.text, "changed");

        let reopened = resolved.reopen();
        let record = reopened.record();
        assert_eq!(record.status, CommentStatus::Open);
        assert_eq!(
            (&record.resolution, record.resolved_at, &record.resolved_by),
            (&None, None, &None)
        );
        assert_eq!(record.version, Version::from_stored(4));
        assert_eq!(record.created_at, NOW);
        assert_eq!(record.author.as_deref(), Some("anna"));
    }

    #[test]
    fn resolving_again_replaces_the_answer_and_no_answer_is_allowed() {
        let first = comment()
            .resolve(Some("one"), "claude", Timestamp::from_millis(2))
            .unwrap();
        let second = first
            .resolve(Some("two"), "anna", Timestamp::from_millis(3))
            .unwrap();
        assert_eq!(second.record().resolution.as_deref(), Some("two"));
        assert_eq!(second.record().resolved_by.as_deref(), Some("anna"));
        assert_eq!(second.record().version, Version::from_stored(3));
        let bare = comment().resolve(None, "claude", NOW).unwrap();
        assert_eq!(bare.record().status, CommentStatus::Resolved);
        assert_eq!(bare.record().resolution, None);
    }

    #[test]
    fn resolving_again_without_an_answer_keeps_the_earlier_answer() {
        let first = comment()
            .resolve(Some("one"), "claude", Timestamp::from_millis(2))
            .unwrap();
        let again = first
            .resolve(None, "anna", Timestamp::from_millis(3))
            .unwrap();
        assert_eq!(again.record().resolution.as_deref(), Some("one"));
        assert_eq!(again.record().resolved_by.as_deref(), Some("anna"));
        assert_eq!(again.record().resolved_at, Some(Timestamp::from_millis(3)));
        assert_eq!(again.record().version, Version::from_stored(3));
        // a reopened comment has no answer left to keep
        let reopened = again.reopen();
        let bare = reopened
            .resolve(None, "anna", Timestamp::from_millis(4))
            .unwrap();
        assert_eq!(bare.record().resolution, None);
    }

    #[test]
    fn a_resolution_has_one_to_the_limit_of_characters_and_no_stray_controls() {
        let resolve = |answer: &str| comment().resolve(Some(answer), "claude", NOW);
        assert!(resolve(&"r".repeat(COMMENT_TEXT_MAX)).is_ok());
        assert_eq!(
            resolve(&"r".repeat(COMMENT_TEXT_MAX + 1)).unwrap_err(),
            DocCommentError::ResolutionTooLong
        );
        assert_eq!(resolve(" ").unwrap_err(), DocCommentError::ResolutionEmpty);
        assert_eq!(
            resolve("a\u{1b}b").unwrap_err(),
            DocCommentError::ResolutionControl
        );
        assert_eq!(
            comment().resolve(Some("x"), " ", NOW).unwrap_err(),
            DocCommentError::NameEmpty
        );
    }

    #[test]
    fn a_refused_change_leaves_the_comment_as_it_was() {
        let open = comment();
        assert!(open.edit("").is_err());
        assert_eq!(open, comment());
    }

    #[test]
    fn a_restored_comment_keeps_what_the_store_read_even_over_the_limits() {
        let mut record = comment().record().clone();
        record.text = "t".repeat(COMMENT_TEXT_MAX + 5);
        record.author = None;
        assert_eq!(DocComment::restore(record.clone()).record(), &record);
    }

    #[test]
    fn the_sidecar_hash_is_sha256_hex_of_the_text_as_it_is() {
        assert_eq!(
            sidecar_hash(""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_ne!(sidecar_hash("a\r\n"), sidecar_hash("a\n"));
        assert_ne!(sidecar_hash("\u{feff}a"), sidecar_hash("a"));
    }
}
