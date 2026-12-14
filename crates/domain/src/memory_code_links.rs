//! Links from a memory entry to a file or a symbol of a repository's code map.

use crate::memory_details::MemoryLinkKind;
use crate::{CODE_PATH_MAX, Id, MemoryError, QUALIFIED_NAME_MAX, Repository, Timestamp, utf16_len};

/// Code links one entry holds at most.
pub const CODE_LINKS_MAX: usize = 50;

/// Row id of a code link; the rows of one table share the counter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CodeLinkId(i64);

impl CodeLinkId {
    #[must_use]
    pub const fn new(value: i64) -> Self {
        Self(value)
    }

    #[must_use]
    pub const fn value(self) -> i64 {
        self.0
    }
}

/// The trimmed text of one line within `max` UTF-16 units; none when it breaks that.
fn name_within(text: &str, max: usize) -> Option<&str> {
    let text = text.trim();
    let fits = !text.is_empty() && utf16_len(text) <= max && !text.chars().any(char::is_control);
    fits.then_some(text)
}

/// What a code link points at: a file, or a symbol inside a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeLinkTarget {
    kind: MemoryLinkKind,
    path: String,
    symbol: Option<String>,
}

impl CodeLinkTarget {
    /// A file link names a path and no symbol; a symbol link names both.
    pub fn new(
        kind: MemoryLinkKind,
        path: &str,
        qualified_name: Option<&str>,
    ) -> Result<Self, MemoryError> {
        let path = name_within(path, CODE_PATH_MAX).ok_or(MemoryError::InvalidCodeLinkPath)?;
        let symbol = match (kind, qualified_name) {
            (MemoryLinkKind::File, None) => None,
            (MemoryLinkKind::Symbol, Some(name)) => Some(
                name_within(name, QUALIFIED_NAME_MAX)
                    .ok_or(MemoryError::InvalidCodeLinkSymbol)?
                    .to_owned(),
            ),
            (MemoryLinkKind::File | MemoryLinkKind::Symbol, _) => {
                return Err(MemoryError::InvalidCodeLinkSymbol);
            }
            (MemoryLinkKind::Supersedes, _) => {
                return Err(MemoryError::NotACodeLinkKind(kind.as_str().to_owned()));
            }
        };
        Ok(Self {
            kind,
            path: path.to_owned(),
            symbol,
        })
    }

    #[must_use]
    pub const fn kind(&self) -> MemoryLinkKind {
        self.kind
    }

    /// The path of the file, relative to the repository with forward slashes.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The qualified name of the symbol; none for a file.
    #[must_use]
    pub fn symbol(&self) -> Option<&str> {
        self.symbol.as_deref()
    }
}

/// A code link of an entry as it is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeLink {
    pub id: CodeLinkId,
    pub repository: Id<Repository>,
    pub target: CodeLinkTarget,
    /// The file hash, or the body hash of the symbol, when the link was made or last seen.
    pub fingerprint: String,
    /// Since when the target has been gone from the code map.
    pub missing_at: Option<Timestamp>,
    /// When an index run last found the target changed.
    pub changed_at: Option<Timestamp>,
    pub created_at: Timestamp,
}

/// What an index run makes of a link, given what the code map holds for its target now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkCheck {
    /// Nothing to store.
    Same,
    /// The target is back as it was: the link is no longer missing.
    Back,
    /// The target has this new fingerprint; the entry is to be looked at.
    Changed(String),
    /// The target is gone; the entry is to be looked at.
    Gone,
}

impl LinkCheck {
    /// Whether the entry of the link is to be looked at again.
    #[must_use]
    pub const fn marks(&self) -> bool {
        matches!(self, Self::Changed(_) | Self::Gone)
    }
}

impl CodeLink {
    /// The link against `found`, the fingerprint of its target now; none when it is gone.
    #[must_use]
    pub fn check(&self, found: Option<&str>) -> LinkCheck {
        match found {
            None if self.missing_at.is_some() => LinkCheck::Same,
            None => LinkCheck::Gone,
            Some(now) if now != self.fingerprint => LinkCheck::Changed(now.to_owned()),
            Some(_) if self.missing_at.is_some() => LinkCheck::Back,
            Some(_) => LinkCheck::Same,
        }
    }
}

/// A code link before it is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCodeLink {
    pub repository: Id<Repository>,
    pub target: CodeLinkTarget,
    pub fingerprint: String,
    pub created_at: Timestamp,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(fingerprint: &str, missing_at: Option<i64>) -> CodeLink {
        CodeLink {
            id: CodeLinkId::new(1),
            repository: Id::from_uuid(uuid::Uuid::from_u128(2)),
            target: CodeLinkTarget::new(MemoryLinkKind::File, "a.rs", None).unwrap(),
            fingerprint: fingerprint.to_owned(),
            missing_at: missing_at.map(Timestamp::from_millis),
            changed_at: None,
            created_at: Timestamp::from_millis(1),
        }
    }

    #[test]
    fn a_link_is_checked_against_its_target_now() {
        let seen = link("a", None);
        assert_eq!(seen.check(Some("a")), LinkCheck::Same);
        assert_eq!(seen.check(Some("b")), LinkCheck::Changed(String::from("b")));
        assert_eq!(seen.check(None), LinkCheck::Gone);
        let missing = link("a", Some(5));
        // still gone marks nothing again; back as it was clears; back changed marks
        assert_eq!(missing.check(None), LinkCheck::Same);
        assert_eq!(missing.check(Some("a")), LinkCheck::Back);
        assert_eq!(
            missing.check(Some("c")),
            LinkCheck::Changed(String::from("c"))
        );
        assert!(LinkCheck::Gone.marks() && LinkCheck::Changed(String::new()).marks());
        assert!(!LinkCheck::Back.marks() && !LinkCheck::Same.marks());
    }

    #[test]
    fn a_file_link_names_a_path_and_a_symbol_link_adds_the_symbol() {
        let file = CodeLinkTarget::new(MemoryLinkKind::File, " src/lib.rs ", None).unwrap();
        assert_eq!(file.kind(), MemoryLinkKind::File);
        assert_eq!(file.path(), "src/lib.rs");
        assert_eq!(file.symbol(), None);
        let symbol =
            CodeLinkTarget::new(MemoryLinkKind::Symbol, "src/lib.rs", Some(" a::b ")).unwrap();
        assert_eq!(symbol.symbol(), Some("a::b"));
    }

    #[test]
    fn a_target_without_what_its_kind_needs_is_refused() {
        let refused = |kind, path, symbol| CodeLinkTarget::new(kind, path, symbol).unwrap_err();
        assert_eq!(
            refused(MemoryLinkKind::Symbol, "a.rs", None),
            MemoryError::InvalidCodeLinkSymbol
        );
        assert_eq!(
            refused(MemoryLinkKind::File, "a.rs", Some("a")),
            MemoryError::InvalidCodeLinkSymbol
        );
        assert_eq!(
            refused(MemoryLinkKind::Symbol, "a.rs", Some(" ")),
            MemoryError::InvalidCodeLinkSymbol
        );
        assert_eq!(
            refused(MemoryLinkKind::Supersedes, "a.rs", None),
            MemoryError::NotACodeLinkKind(String::from("supersedes"))
        );
    }

    #[test]
    fn paths_and_names_stop_at_the_bounds_of_the_code_map() {
        let at = |kind, path: &str, symbol: Option<&str>| CodeLinkTarget::new(kind, path, symbol);
        assert!(at(MemoryLinkKind::File, &"p".repeat(1000), None).is_ok());
        assert_eq!(
            at(MemoryLinkKind::File, &"p".repeat(1001), None),
            Err(MemoryError::InvalidCodeLinkPath)
        );
        assert!(at(MemoryLinkKind::Symbol, "a.rs", Some(&"s".repeat(1000))).is_ok());
        assert_eq!(
            at(MemoryLinkKind::Symbol, "a.rs", Some(&"s".repeat(1001))),
            Err(MemoryError::InvalidCodeLinkSymbol)
        );
        // counted in UTF-16 units, as the code map counts
        assert_eq!(
            at(MemoryLinkKind::File, &"\u{1f600}".repeat(501), None),
            Err(MemoryError::InvalidCodeLinkPath)
        );
    }

    #[test]
    fn empty_paths_and_control_characters_are_refused() {
        for path in ["", "  ", "a\nb.rs", "a\0.rs", "a\tb.rs"] {
            assert_eq!(
                CodeLinkTarget::new(MemoryLinkKind::File, path, None),
                Err(MemoryError::InvalidCodeLinkPath),
                "{path:?}"
            );
        }
        for name in ["a\nb", "a\0"] {
            assert_eq!(
                CodeLinkTarget::new(MemoryLinkKind::Symbol, "a.rs", Some(name)),
                Err(MemoryError::InvalidCodeLinkSymbol),
                "{name:?}"
            );
        }
    }
}
