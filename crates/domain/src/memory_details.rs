//! Optional memory fields of the v2 schema: why, how to apply, description, review, origin, links.

use std::fmt;

use strum::{EnumString, IntoStaticStr, VariantArray};

use crate::memory::{
    MEMORY_DESCRIPTION_MAX, MEMORY_HOW_TO_APPLY_MAX, MEMORY_LINK_TARGET_MAX, MEMORY_ORIGIN_REF_MAX,
    MEMORY_WHY_MAX, hidden, unreadable,
};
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
