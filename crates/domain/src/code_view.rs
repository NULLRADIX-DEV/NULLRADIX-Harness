//! Views over the code map: modules, outlines and the lookup of one symbol.

use crate::code_map::{checked_limit, query_text};
use crate::{CODE_PATH_MAX, CodeLanguage, CodeMapError, SymbolId, SymbolKind, TextError};

/// Modules a module's dependency list names at most, the most referred to first.
pub const MODULE_LINKS_MAX: u32 = 8;
/// Digits a line number in a `path:line` lookup has at most.
const LINE_DIGITS_MAX: usize = 9;

/// A folder of the checkout, which the map treats as a module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleCount {
    /// Relative to the root with forward slashes; `.` for the root itself.
    pub folder: String,
    /// Files directly in the folder.
    pub files: u64,
    pub symbols: u64,
}

/// How often the files of one folder refer to the files of another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleLink {
    pub from: String,
    pub to: String,
    pub edges: u64,
}

/// The links a read returned and how many exist beyond them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ModuleLinks {
    /// By referring folder, the most referred to first.
    pub links: Vec<ModuleLink>,
    /// Links of the asked folders left out beyond the limit per folder.
    pub left_out: u64,
}

/// A module with the modules it depends on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Module {
    pub folder: String,
    pub files: u64,
    pub symbols: u64,
    /// The folders it refers to, the most referred to first, at most [`MODULE_LINKS_MAX`].
    pub depends_on: Vec<ModuleDependency>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleDependency {
    pub folder: String,
    pub edges: u64,
}

/// A page of modules by folder name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModulesQuery {
    /// The last folder of the page before.
    pub after: Option<String>,
    pub limit: u32,
}

impl ModulesQuery {
    pub fn parse(after: Option<&str>, limit: Option<u32>) -> Result<Self, CodeMapError> {
        let after = match after {
            Some(folder) => Some(normalize_path(folder).map_err(|error| match error {
                CodeMapError::Path(problem) => CodeMapError::After(problem),
                CodeMapError::PathControl => CodeMapError::AfterControl,
                other => other,
            })?),
            None => None,
        };
        Ok(Self {
            after,
            limit: checked_limit(limit)?,
        })
    }
}

/// A symbol of a file as an outline shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineSymbol {
    pub id: SymbolId,
    pub parent: Option<SymbolId>,
    pub kind: SymbolKind,
    pub name: String,
    pub start_line: u32,
    pub end_line: u32,
    pub signature: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    Folder,
    File(CodeLanguage),
}

/// What lies directly in a folder: a file, or a folder with what is below it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderEntry {
    /// The name inside the folder, without a path.
    pub name: String,
    pub kind: EntryKind,
    /// Files below a folder, or 1 for a file.
    pub files: u64,
    pub symbols: u64,
}

/// A folder or file as a request writes it: forward slashes, no frame, no control characters.
pub fn normalize_path(text: &str) -> Result<String, CodeMapError> {
    // the spaces of a name are part of it, so the text is only checked, never trimmed
    if text.trim().is_empty() {
        return Err(CodeMapError::Path(TextError::Empty));
    }
    if text.encode_utf16().count() > CODE_PATH_MAX {
        return Err(CodeMapError::Path(TextError::TooLong(CODE_PATH_MAX)));
    }
    if text.chars().any(char::is_control) {
        return Err(CodeMapError::PathControl);
    }
    let slashed = text.replace('\\', "/");
    let mut path = slashed.as_str();
    while let Some(rest) = path.strip_prefix("./").or_else(|| path.strip_prefix('/')) {
        path = rest;
    }
    let path = path.trim_end_matches('/');
    Ok(if path.is_empty() { "." } else { path }.to_owned())
}

/// One symbol asked for by name, or by the place it is defined at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SymbolLookup {
    /// A name or a qualified name, written as the map holds it.
    Named(String),
    /// The symbols starting at a line of a file, as `path:line`.
    At { path: String, line: u32 },
}

impl SymbolLookup {
    pub fn parse(text: &str) -> Result<Self, CodeMapError> {
        let text = query_text(text)?;
        if let Some((path, tail)) = text.rsplit_once(':')
            && !path.is_empty()
            && !path.ends_with(':')
            && !tail.is_empty()
            && tail.len() <= LINE_DIGITS_MAX
            && tail.bytes().all(|byte| byte.is_ascii_digit())
            && let Ok(line) = tail.parse::<u32>()
            && line > 0
        {
            return Ok(Self::At {
                path: normalize_path(path)?,
                line,
            });
        }
        Ok(Self::Named(text.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CODE_LIMIT_DEFAULT, CODE_LIMIT_MAX, TextError};

    #[test]
    fn paths_are_written_with_forward_slashes_and_no_frame() {
        assert_eq!(normalize_path("src\\a\\b.rs").unwrap(), "src/a/b.rs");
        assert_eq!(normalize_path("./src/a/").unwrap(), "src/a");
        // spaces inside a name and around it are the name
        assert_eq!(normalize_path("my dir/ a.rs ").unwrap(), "my dir/ a.rs ");
        assert_eq!(normalize_path(" lead").unwrap(), " lead");
        assert_eq!(normalize_path(".//src").unwrap(), "src");
        assert_eq!(normalize_path(".").unwrap(), ".");
        assert_eq!(normalize_path("./").unwrap(), ".");
        assert_eq!(normalize_path("/").unwrap(), ".");
        assert_eq!(
            normalize_path("  "),
            Err(CodeMapError::Path(TextError::Empty))
        );
        assert_eq!(
            normalize_path(&"p".repeat(1001)),
            Err(CodeMapError::Path(TextError::TooLong(1000)))
        );
        assert!(normalize_path(&"p".repeat(1000)).is_ok());
        for text in ["abc\0def", "src/a\tb.rs", "src\n", "\u{7f}"] {
            assert_eq!(
                normalize_path(text),
                Err(CodeMapError::PathControl),
                "{text:?}"
            );
        }
    }

    #[test]
    fn a_symbol_is_named_or_placed_by_path_and_line() {
        let named = |text: &str| SymbolLookup::Named(text.to_owned());
        assert_eq!(SymbolLookup::parse(" Card ").unwrap(), named("Card"));
        assert_eq!(
            SymbolLookup::parse("app::card::Card").unwrap(),
            named("app::card::Card")
        );
        assert_eq!(
            SymbolLookup::parse("src\\card.rs:42").unwrap(),
            SymbolLookup::At {
                path: "src/card.rs".to_owned(),
                line: 42
            }
        );
        // a trailing colon, a line of zero or no digits is a name
        for text in [
            "src/card.rs:",
            "src/card.rs:0",
            "src/card.rs:x",
            "::42",
            ":7",
        ] {
            assert_eq!(SymbolLookup::parse(text).unwrap(), named(text), "{text}");
        }
        // a line too wide for a number stays a name
        let wide = format!("a.rs:{}", "9".repeat(10));
        assert_eq!(SymbolLookup::parse(&wide).unwrap(), named(&wide));
        assert_eq!(
            SymbolLookup::parse(" "),
            Err(CodeMapError::Query(TextError::Empty))
        );
        assert_eq!(
            SymbolLookup::parse(&"q".repeat(201)),
            Err(CodeMapError::Query(TextError::TooLong(200)))
        );
    }

    #[test]
    fn a_lookup_with_a_control_character_is_refused() {
        for text in ["abc\0def", "a\0", "a\tb", "a\nb", "src/a\0.rs:5"] {
            assert_eq!(
                SymbolLookup::parse(text),
                Err(CodeMapError::QueryControl),
                "{text:?}"
            );
        }
        assert_eq!(
            SymbolLookup::parse(" Card\n").unwrap(),
            SymbolLookup::Named("Card".to_owned())
        );
    }

    #[test]
    fn a_page_of_modules_is_bounded() {
        let query = ModulesQuery::parse(None, None).unwrap();
        assert_eq!((query.after, query.limit), (None, CODE_LIMIT_DEFAULT));
        let query = ModulesQuery::parse(Some("src\\a/"), Some(CODE_LIMIT_MAX)).unwrap();
        assert_eq!(query.after.as_deref(), Some("src/a"));
        assert_eq!(ModulesQuery::parse(None, Some(0)), Err(CodeMapError::Limit));
        assert_eq!(
            ModulesQuery::parse(None, Some(CODE_LIMIT_MAX + 1)),
            Err(CodeMapError::Limit)
        );
        assert_eq!(
            ModulesQuery::parse(Some(&"p".repeat(1001)), None),
            Err(CodeMapError::After(TextError::TooLong(1000)))
        );
        assert_eq!(
            ModulesQuery::parse(Some(" "), None),
            Err(CodeMapError::After(TextError::Empty))
        );
        assert_eq!(
            ModulesQuery::parse(Some("a\0"), None),
            Err(CodeMapError::AfterControl)
        );
    }
}
