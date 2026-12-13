//! Memory sources: files and folders whose Markdown files become memory entries.

use std::fmt::Write;

use sha2::{Digest, Sha256};
use strum::{EnumString, IntoStaticStr, VariantArray};

use crate::memory::hidden;
use crate::memory_details::{MemoryDetails, OriginRef, memory_description, split_why_how};
use crate::memory_skills::{parse_script, parse_skill};
use crate::{
    Id, MemoryError, MemoryKind, MemoryScope, Timestamp, Version, classify_path, memory_body,
    memory_title, utf16_prefix,
};

/// Longest path of a source in characters.
pub const SOURCE_PATH_MAX: usize = 4096;
/// Most files one sync takes from a source.
pub const SOURCE_FILES_MAX: usize = 2000;
/// Largest file a sync reads in bytes; bigger ones are skipped.
pub const SOURCE_FILE_BYTES_MAX: usize = crate::MEMORY_BODY_MAX;
/// Longest error or warning kept on a source in characters.
pub const SOURCE_ERROR_MAX: usize = 2000;
/// Why an entry was archived: its file left the source.
pub const SOURCE_GONE_NOTE: &str = "The file is gone from its source.";
/// Why an active entry stays although its file is gone: the person restored it.
pub const SOURCE_KEPT_NOTE: &str = "The person kept this entry although its file is gone.";
/// Script files are read up to this size; bigger ones are skipped.
pub const SCRIPT_BYTES_MAX: usize = 64 * 1024;
/// Endings of the files a scripts source takes, in any letter case.
pub const SCRIPT_EXTENSIONS: &[&str] = &[".sh", ".ps1", ".py", ".js", ".ts", ".cmd", ".bat"];
/// Folders a skills or scripts walk never enters, in any letter case.
const SKILL_SKIP_DIRS: &[&str] = &[".git", "node_modules", "__pycache__", ".venv", "venv"];
const TITLE_UNITS: usize = 200;
const FRONT_MATTER_LINES_MAX: usize = 100;
const TITLE_FALLBACK: &str = "Untitled";

/// The title of a file that gives none.
pub(crate) fn title_fallback() -> String {
    String::from(TITLE_FALLBACK)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString, VariantArray)]
#[strum(serialize_all = "kebab-case")]
pub enum MemorySourceKind {
    /// One `CLAUDE.md` file; its entry is a rule.
    ClaudeMd,
    /// Every Markdown file below a folder; entries are docs.
    DocRepo,
    /// The `memory` folders of Claude Code; the front matter decides the kind.
    ClaudeMemory,
    /// Skill folders; each skill is a doc entry.
    Skills,
    /// Script files; each script is a doc entry.
    Scripts,
}

impl MemorySourceKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }

    pub fn parse(text: &str) -> Result<Self, SourceError> {
        text.parse()
            .map_err(|_| SourceError::InvalidKind(text.to_owned()))
    }

    /// How a walk of a folder picks files; none when the path is one file.
    #[must_use]
    pub const fn folder_rules(self) -> Option<FolderRules> {
        match self {
            Self::ClaudeMd => None,
            Self::DocRepo => Some(FolderRules {
                skip_dirs: &[".git", "node_modules"],
                skip_files: &[],
                only_in_dir: None,
                files: FilePick::Markdown,
            }),
            Self::Skills => Some(FolderRules {
                skip_dirs: SKILL_SKIP_DIRS,
                skip_files: &[],
                only_in_dir: None,
                files: FilePick::Skills,
            }),
            Self::Scripts => Some(FolderRules {
                skip_dirs: SKILL_SKIP_DIRS,
                skip_files: &[],
                only_in_dir: None,
                files: FilePick::Scripts,
            }),
            Self::ClaudeMemory => Some(FolderRules {
                skip_dirs: &[".git", "node_modules"],
                skip_files: &["MEMORY.md"],
                only_in_dir: Some("memory"),
                files: FilePick::Markdown,
            }),
        }
    }
}

/// Which files a folder walk of a source picks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilePick {
    /// Every `*.md` file.
    Markdown,
    /// The `SKILL.md` of each skill folder.
    Skills,
    /// The files with a script extension.
    Scripts,
}

/// Which files below a folder a source reads; names match in any letter case.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FolderRules {
    pub skip_dirs: &'static [&'static str],
    pub skip_files: &'static [&'static str],
    /// Only files below a folder of this name, the walked folder included.
    pub only_in_dir: Option<&'static str>,
    pub files: FilePick,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SourceError {
    #[error("the source needs a path")]
    PathEmpty,
    #[error("the path is too long ({0} characters, at most {SOURCE_PATH_MAX})")]
    PathTooLong(usize),
    #[error("the path holds a control character")]
    PathControl,
    #[error("the path must be absolute: a drive and folders, or a slash and folders")]
    PathRelative,
    #[error("network paths are refused; use a folder on this computer")]
    PathNetwork,
    #[error("device paths are refused; use a plain folder or file path")]
    PathDevice,
    #[error(
        "source kind {0} is invalid; allowed: claude-md, doc-repo, claude-memory, skills, scripts"
    )]
    InvalidKind(String),
}

pub(crate) fn is_separator(letter: char) -> bool {
    letter == '/' || letter == '\\'
}

/// Whether the text starts like an absolute path: `/dir`, `C:\dir` or `C:/dir`.
pub(crate) fn is_absolute(text: &str) -> bool {
    let mut letters = text.chars();
    match (letters.next(), letters.next(), letters.next()) {
        (Some('/' | '\\'), _, _) => true,
        (Some(drive), Some(':'), Some(separator)) => {
            drive.is_ascii_alphabetic() && is_separator(separator)
        }
        _ => false,
    }
}

/// Whether the text starts with a drive: `C:\` or `C:/`.
fn is_drive_path(text: &str) -> bool {
    let mut letters = text.chars();
    matches!(
        (letters.next(), letters.next(), letters.next()),
        (Some(drive), Some(':'), Some(separator))
            if drive.is_ascii_alphabetic() && is_separator(separator)
    )
}

/// A drive path with an upper case drive, `\` between names and no empty names or end.
fn drive_path(text: &str) -> String {
    let drive = text[..1].to_ascii_uppercase();
    let names: Vec<&str> = text[3..]
        .split(is_separator)
        .filter(|name| !name.is_empty())
        .collect();
    format!("{drive}:\\{}", names.join("\\"))
}

/// What two paths of sources must not share: Windows paths do not tell letter cases apart.
#[must_use]
pub fn source_path_key(path: &str) -> String {
    if is_drive_path(path) {
        path.to_lowercase()
    } else {
        path.to_owned()
    }
}

/// The trimmed absolute local path in one spelling, within the length limit.
pub fn source_path(text: &str) -> Result<String, SourceError> {
    let path = text.trim();
    if path.is_empty() {
        return Err(SourceError::PathEmpty);
    }
    let length = path.chars().count();
    if length > SOURCE_PATH_MAX {
        return Err(SourceError::PathTooLong(length));
    }
    if path.chars().any(char::is_control) {
        return Err(SourceError::PathControl);
    }
    match classify_path(path) {
        crate::PathTarget::Network { .. } => return Err(SourceError::PathNetwork),
        crate::PathTarget::Device => return Err(SourceError::PathDevice),
        crate::PathTarget::Local => {}
    }
    if !is_absolute(path) {
        return Err(SourceError::PathRelative);
    }
    if is_drive_path(path) {
        return Ok(drive_path(path));
    }
    let trimmed = path.trim_end_matches(is_separator);
    // the filesystem root and a bare drive keep one separator
    if trimmed.is_empty() {
        return Ok(path[..1].to_owned());
    }
    if trimmed.len() == 2 && trimmed.ends_with(':') {
        return Ok(path[..3].to_owned());
    }
    Ok(trimmed.to_owned())
}

/// The checked fields of a stored source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemorySourceRecord {
    pub id: Id<MemorySource>,
    pub kind: MemorySourceKind,
    pub path: String,
    /// Where new entries of the source apply.
    pub scope: MemoryScope,
    pub last_synced_at: Option<Timestamp>,
    /// What the last sync could not do; none when it went through.
    pub last_error: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub version: Version,
}

/// What a person changes on a source; `None` keeps a field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemorySourceChanges {
    pub kind: Option<MemorySourceKind>,
    pub path: Option<String>,
    pub scope: Option<MemoryScope>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemorySource(MemorySourceRecord);

impl MemorySource {
    /// A source whose path [`source_path`] checked.
    #[must_use]
    pub fn new(
        id: Id<Self>,
        kind: MemorySourceKind,
        path: String,
        scope: MemoryScope,
        now: Timestamp,
    ) -> Self {
        Self(MemorySourceRecord {
            id,
            kind,
            path,
            scope,
            last_synced_at: None,
            last_error: None,
            created_at: now,
            updated_at: now,
            version: Version::INITIAL,
        })
    }

    #[must_use]
    pub fn restore(record: MemorySourceRecord) -> Self {
        Self(record)
    }

    #[must_use]
    pub const fn record(&self) -> &MemorySourceRecord {
        &self.0
    }

    #[must_use]
    pub const fn id(&self) -> Id<Self> {
        self.0.id
    }

    /// The source with the person's changes; unchanged fields leave it as it is.
    #[must_use]
    pub fn edited(&self, changes: MemorySourceChanges, now: Timestamp) -> Self {
        let mut record = self.0.clone();
        if let Some(kind) = changes.kind {
            record.kind = kind;
        }
        if let Some(path) = changes.path {
            record.path = path;
        }
        if let Some(scope) = changes.scope {
            record.scope = scope;
        }
        if record == self.0 {
            return self.clone();
        }
        record.updated_at = now;
        record.version = record.version.next();
        Self(record)
    }
}

/// The text kept as the last error of a source, cut to [`SOURCE_ERROR_MAX`] characters.
#[must_use]
pub fn source_error_text(text: &str) -> String {
    text.chars()
        .filter(|letter| !letter.is_control())
        .take(SOURCE_ERROR_MAX)
        .collect()
}

/// Where a file entry comes from: the source, the file below it and the hash of its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntrySource {
    pub source: Id<MemorySource>,
    /// Relative to the source, `/` between folders.
    pub path: String,
    /// SHA-256 of the file text in lowercase hex.
    pub hash: String,
}

/// SHA-256 of `text` in lowercase hex.
#[must_use]
pub fn content_hash(text: &str) -> String {
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(text.as_bytes()) {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// What one file gives an entry: kind, title and the whole text as body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceEntry {
    pub kind: MemoryKind,
    pub title: String,
    pub body: String,
    /// Goes into every run prompt of its scope; set when the entry is created only.
    pub always: bool,
    /// What the file says beside its text: why, how to apply, description and origin session.
    pub details: MemoryDetails,
    /// Tags a new entry starts with; the person edits them later and a sync keeps them.
    pub tags: Vec<String>,
}

/// The top level `key: value` lines of a file's front matter block.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceFrontMatter<'a> {
    lines: Vec<&'a str>,
}

impl<'a> SourceFrontMatter<'a> {
    /// The one reader of front matter; an unclosed or over-long block counts as plain text.
    #[must_use]
    pub fn split(text: &'a str) -> (Self, &'a str) {
        let first_end = text.find('\n').map_or(text.len(), |at| at + 1);
        if text[..first_end].trim_end() != "---" {
            return (Self::default(), text);
        }
        let mut lines = Vec::new();
        let mut used = first_end;
        for line in text[first_end..]
            .split_inclusive('\n')
            .take(FRONT_MATTER_LINES_MAX)
        {
            used += line.len();
            if matches!(line.trim_end(), "---" | "...") {
                return (Self { lines }, &text[used..]);
            }
            lines.push(line.trim_end());
        }
        (Self::default(), text)
    }

    /// The unquoted or quoted value of `key`, or a block scalar's lines as one; blank is none.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<String> {
        self.lines.iter().enumerate().find_map(|(at, line)| {
            if is_nested_or_skipped(line) {
                return None;
            }
            let (name, value) = line.split_once(':')?;
            if name.trim() != key {
                return None;
            }
            self.value_at(at, value, 0)
        })
    }

    /// The value of `key` one level below the top level key `parent`.
    #[must_use]
    pub fn get_under(&self, parent: &str, key: &str) -> Option<String> {
        let mut inside = false;
        let mut indent: Option<usize> = None;
        for (at, line) in self.lines.iter().enumerate() {
            if line.trim_start().is_empty() || line.trim_start().starts_with('#') {
                continue;
            }
            if !line.starts_with(char::is_whitespace) {
                inside = !is_nested_or_skipped(line)
                    && line.split_once(':').is_some_and(|(name, value)| {
                        name.trim() == parent && value.trim().is_empty()
                    });
                indent = None;
                continue;
            }
            if !inside {
                continue;
            }
            let width = indent_of(line);
            if *indent.get_or_insert(width) != width {
                continue;
            }
            if let Some((name, value)) = line.trim_start().split_once(':')
                && name.trim() == key
            {
                return self.value_at(at, value, width);
            }
        }
        None
    }

    /// The `description`, at the top level or under `metadata`.
    #[must_use]
    pub fn description(&self) -> Option<String> {
        self.get("description")
            .or_else(|| self.get_under("metadata", "description"))
    }

    /// The value after the colon of line `at`, or the block it opens.
    fn value_at(&self, at: usize, value: &str, indent: usize) -> Option<String> {
        if is_block_indicator(value.trim()) {
            return block_text(&self.lines[at + 1..], indent);
        }
        clean_value(value)
    }
}

/// Whether a front matter line is indented, a comment or a list item.
fn is_nested_or_skipped(line: &str) -> bool {
    line.starts_with(|letter: char| letter.is_whitespace() || letter == '#' || letter == '-')
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// Whether a value opens a block scalar: `|` or `>` with an optional chomping or indent mark.
fn is_block_indicator(value: &str) -> bool {
    let mut letters = value.chars();
    matches!(letters.next(), Some('|' | '>'))
        && letters.all(|letter| matches!(letter, '+' | '-' | '0'..='9'))
}

/// The lines below a block scalar key, indented deeper than it, as one line of text.
fn block_text(following: &[&str], indent: usize) -> Option<String> {
    let words: Vec<&str> = following
        .iter()
        .take_while(|line| line.trim().is_empty() || indent_of(line) > indent)
        .flat_map(|line| line.split_whitespace())
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// The value without surrounding quotes; none when it is blank.
fn clean_value(value: &str) -> Option<String> {
    let value = value.trim();
    let unquoted = ['"', '\''].iter().find_map(|quote| {
        value
            .strip_prefix(*quote)
            .and_then(|rest| rest.strip_suffix(*quote))
    });
    let value = unquoted.unwrap_or(value).trim();
    (!value.is_empty()).then(|| value.to_owned())
}

/// A title line made of the printable characters of `raw`, cut to the title limit.
pub(crate) fn clean_title(raw: &str) -> Option<String> {
    let kept = printable_line(raw);
    let cut = utf16_prefix(kept.trim(), TITLE_UNITS);
    memory_title(&cut).ok()
}

/// `raw` on one line without control or invisible characters; tabs become spaces.
pub(crate) fn printable_line(raw: &str) -> String {
    raw.chars()
        .filter_map(|letter| {
            if letter == '\t' {
                Some(' ')
            } else if letter.is_control() || hidden(letter) {
                None
            } else {
                Some(letter)
            }
        })
        .collect()
}

/// The text of the first heading outside code fences.
pub(crate) fn first_heading(text: &str) -> Option<&str> {
    let mut fence = false;
    for line in text.lines() {
        let line = line.trim_start_matches(' ');
        if line.starts_with("```") || line.starts_with("~~~") {
            fence = !fence;
            continue;
        }
        if fence {
            continue;
        }
        let marks = line.chars().take_while(|letter| *letter == '#').count();
        if (1..=6).contains(&marks) {
            let rest = &line[marks..];
            if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
                return Some(rest.trim().trim_end_matches('#'));
            }
        }
    }
    None
}

/// The file name below the source without its `.md` ending.
fn file_stem(relative: &str) -> &str {
    let name = relative.rsplit(is_separator).next().unwrap_or(relative);
    match name.len().checked_sub(3) {
        Some(at) if name.is_char_boundary(at) && name[at..].eq_ignore_ascii_case(".md") => {
            &name[..at]
        }
        _ => name,
    }
}

/// The front matter `name`, else the first heading, else the file stem, else a fixed word.
fn derived_title(front: &SourceFrontMatter<'_>, text: &str, relative: &str) -> String {
    front
        .get("name")
        .and_then(|name| clean_title(&name))
        .or_else(|| first_heading(text).and_then(clean_title))
        .or_else(|| clean_title(file_stem(relative)))
        .unwrap_or_else(|| String::from(TITLE_FALLBACK))
}

/// The kind a Claude memory file names as `type`, also under `metadata`; knowledge when none.
fn memory_file_kind(front: &SourceFrontMatter<'_>) -> MemoryKind {
    match front
        .get("type")
        .or_else(|| front.get_under("metadata", "type"))
        .as_deref()
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("feedback") => MemoryKind::Experience,
        Some("reference") => MemoryKind::Doc,
        _ => MemoryKind::Knowledge,
    }
}

/// The entry of one file; `relative` is its path below the source with `/` between folders.
pub fn parse_source_file(
    kind: MemorySourceKind,
    relative: &str,
    text: &str,
) -> Result<SourceEntry, MemoryError> {
    parse_source_file_in(kind, "", relative, text)
}

/// [`parse_source_file`] for a file below the folder `root`, which skills and scripts name.
pub fn parse_source_file_in(
    kind: MemorySourceKind,
    root: &str,
    relative: &str,
    text: &str,
) -> Result<SourceEntry, MemoryError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    match kind {
        MemorySourceKind::Skills => return parse_skill(root, relative, text),
        MemorySourceKind::Scripts => return parse_script(root, relative, text),
        _ => {}
    }
    let (front, after) = SourceFrontMatter::split(text);
    let entry_kind = match kind {
        MemorySourceKind::ClaudeMd => MemoryKind::Rule,
        MemorySourceKind::ClaudeMemory => memory_file_kind(&front),
        _ => MemoryKind::Doc,
    };
    // a memory file holds one fact; the other files hold many, so a Why there is not the file's
    let one_fact = kind == MemorySourceKind::ClaudeMemory;
    let split = split_why_how(text, one_fact, one_fact);
    let details = MemoryDetails {
        why: split.why,
        how_to_apply: split.how_to_apply,
        description: front
            .description()
            .and_then(|text| memory_description(Some(&text)).ok().flatten()),
        review_at: None,
        origin_ref: front
            .get("originSessionId")
            .or_else(|| front.get_under("metadata", "originSessionId"))
            .and_then(|id| OriginRef::claude_session(&id)),
    };
    Ok(SourceEntry {
        kind: entry_kind,
        title: derived_title(&front, after, relative),
        body: memory_body(&split.body)?,
        always: kind == MemorySourceKind::ClaudeMd,
        details,
        tags: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    fn id<T>(n: u128) -> Id<T> {
        Id::from_uuid(Uuid::from_u128(n))
    }

    fn parse(kind: MemorySourceKind, relative: &str, text: &str) -> SourceEntry {
        parse_source_file(kind, relative, text).unwrap()
    }

    #[test]
    fn paths_are_absolute_local_and_bounded() {
        for good in [
            "/home/anna/CLAUDE.md",
            "C:\\work\\docs",
            "c:/work/docs",
            "  /srv/docs  ",
        ] {
            assert!(source_path(good).is_ok(), "{good}");
        }
        assert_eq!(source_path(" "), Err(SourceError::PathEmpty));
        for relative in ["docs", "./docs", "~/docs", "C:docs", "C:", "..\\docs"] {
            assert_eq!(
                source_path(relative),
                Err(SourceError::PathRelative),
                "{relative}"
            );
        }
        assert_eq!(source_path("/a/b\u{0}c"), Err(SourceError::PathControl));
        assert_eq!(source_path("/a/b\nc"), Err(SourceError::PathControl));
        let long = format!("/{}", "a".repeat(SOURCE_PATH_MAX));
        assert_eq!(
            source_path(&long),
            Err(SourceError::PathTooLong(SOURCE_PATH_MAX + 1))
        );
        assert!(source_path(&long[..SOURCE_PATH_MAX]).is_ok());
    }

    #[test]
    fn network_and_device_paths_are_refused() {
        for network in [
            "\\\\server\\share\\docs",
            "//server/share/docs",
            "\\\\?\\UNC\\server\\share\\docs",
            "\\\\?\\unc\\server\\share",
        ] {
            assert_eq!(
                source_path(network),
                Err(SourceError::PathNetwork),
                "{network}"
            );
        }
        for device in ["\\\\?\\C:\\docs", "\\\\.\\COM1"] {
            assert_eq!(
                source_path(device),
                Err(SourceError::PathDevice),
                "{device}"
            );
        }
    }

    #[test]
    fn trailing_separators_are_dropped_but_a_root_stays() {
        assert_eq!(source_path("/srv/docs/").unwrap(), "/srv/docs");
        assert_eq!(source_path("C:\\docs\\\\").unwrap(), "C:\\docs");
        assert_eq!(source_path("/").unwrap(), "/");
        assert_eq!(source_path("C:\\").unwrap(), "C:\\");
    }

    #[test]
    fn a_windows_path_has_one_spelling_and_one_key_for_letter_case() {
        for same in [
            "C:\\Docs",
            "c:\\Docs",
            "C:/Docs/",
            "c:/Docs//",
            "C:\\\\Docs\\",
        ] {
            assert_eq!(source_path(same).unwrap(), "C:\\Docs", "{same}");
        }
        assert_eq!(source_path("d:/a//b/c/").unwrap(), "D:\\a\\b\\c");
        assert_eq!(source_path("c:/").unwrap(), "C:\\");
        assert_eq!(
            source_path_key(&source_path("C:\\Docs").unwrap()),
            source_path_key(&source_path("c:\\docs").unwrap())
        );
        assert_ne!(source_path_key("/srv/Docs"), source_path_key("/srv/docs"));
    }

    #[test]
    fn kinds_read_and_write_their_wire_names() {
        for kind in MemorySourceKind::VARIANTS {
            assert_eq!(MemorySourceKind::parse(kind.as_str()), Ok(*kind));
        }
        assert_eq!(MemorySourceKind::ClaudeMd.as_str(), "claude-md");
        assert_eq!(MemorySourceKind::DocRepo.as_str(), "doc-repo");
        assert_eq!(MemorySourceKind::ClaudeMemory.as_str(), "claude-memory");
        assert_eq!(MemorySourceKind::Skills.as_str(), "skills");
        assert_eq!(MemorySourceKind::Scripts.as_str(), "scripts");
        assert_eq!(
            MemorySourceKind::parse("skills"),
            Ok(MemorySourceKind::Skills)
        );
        assert_eq!(
            MemorySourceKind::parse("zip"),
            Err(SourceError::InvalidKind(String::from("zip")))
        );
    }

    #[test]
    fn folder_rules_skip_the_git_folder_node_modules_and_memory_indexes() {
        assert_eq!(MemorySourceKind::ClaudeMd.folder_rules(), None);
        let docs = MemorySourceKind::DocRepo.folder_rules().unwrap();
        assert_eq!(docs.skip_dirs, [".git", "node_modules"]);
        assert_eq!(docs.only_in_dir, None);
        let memory = MemorySourceKind::ClaudeMemory.folder_rules().unwrap();
        assert_eq!(memory.skip_files, ["MEMORY.md"]);
        assert_eq!(memory.only_in_dir, Some("memory"));
    }

    #[test]
    fn a_source_edit_bumps_the_version_only_when_something_changes() {
        let now = Timestamp::from_millis(5);
        let source = MemorySource::new(
            id(1),
            MemorySourceKind::DocRepo,
            String::from("/docs"),
            MemoryScope::Global,
            now,
        );
        let same = source.edited(MemorySourceChanges::default(), Timestamp::from_millis(9));
        assert_eq!(same, source);
        let moved = source.edited(
            MemorySourceChanges {
                path: Some(String::from("/other")),
                ..MemorySourceChanges::default()
            },
            Timestamp::from_millis(9),
        );
        assert_eq!(moved.record().path, "/other");
        assert_eq!(moved.record().version, Version::INITIAL.next());
        assert_eq!(moved.record().updated_at, Timestamp::from_millis(9));
    }

    #[test]
    fn error_text_loses_line_breaks_and_stops_at_the_limit() {
        assert_eq!(source_error_text("a\nb\tc"), "abc");
        assert_eq!(
            source_error_text(&"x".repeat(SOURCE_ERROR_MAX + 5))
                .chars()
                .count(),
            SOURCE_ERROR_MAX
        );
    }

    #[test]
    fn the_hash_is_sha256_in_lowercase_hex() {
        assert_eq!(
            content_hash("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn title_comes_from_front_matter_name_then_first_heading_then_file_stem() {
        let named = "---\nname: \"From front matter\"\ntype: user\n---\n# Heading\nText\n";
        assert_eq!(
            parse(MemorySourceKind::DocRepo, "a/b.md", named).title,
            "From front matter"
        );
        let headed = "Intro line\n\n## Second level\n# Later\n";
        assert_eq!(
            parse(MemorySourceKind::DocRepo, "a/b.md", headed).title,
            "Second level"
        );
        let plain = "Just text.\n";
        assert_eq!(
            parse(MemorySourceKind::DocRepo, "a/Guide.MD", plain).title,
            "Guide"
        );
        assert_eq!(
            parse(MemorySourceKind::ClaudeMd, "CLAUDE.md", plain).title,
            "CLAUDE"
        );
    }

    #[test]
    fn a_heading_inside_a_code_fence_is_no_title() {
        let text = "```sh\n# a comment\n```\n\n# Real title\n";
        assert_eq!(
            parse(MemorySourceKind::DocRepo, "x.md", text).title,
            "Real title"
        );
        let hashtag = "#nospace is no heading\n#\n";
        assert_eq!(parse(MemorySourceKind::DocRepo, "x.md", hashtag).title, "x");
    }

    #[test]
    fn heading_closers_and_front_matter_quotes_are_trimmed() {
        assert_eq!(
            parse(MemorySourceKind::DocRepo, "x.md", "## Closed ##\n").title,
            "Closed"
        );
        assert_eq!(
            parse(
                MemorySourceKind::DocRepo,
                "x.md",
                "---\nname: 'Single'\n---\nbody\n"
            )
            .title,
            "Single"
        );
    }

    #[test]
    fn a_title_loses_forbidden_characters_and_stops_at_200_units() {
        let title = |text: &str| derived_title(&SourceFrontMatter::default(), text, "x.md");
        assert_eq!(
            title("# Tab\there\u{200b}zero\u{202e}rtl\n"),
            "Tab herezerortl"
        );
        let long = format!("# {}\n", "w".repeat(500));
        assert_eq!(title(&long).len(), 200);
        let wide = format!("# {}\n", "\u{1f600}".repeat(150));
        let cut = title(&wide);
        assert_eq!(cut.chars().count(), 100);
        assert!(memory_title(&cut).is_ok());
    }

    #[test]
    fn a_title_of_nothing_printable_falls_back_to_the_stem_and_then_a_word() {
        let hidden = "# \u{200b}\u{200b}\n";
        assert_eq!(
            derived_title(&SourceFrontMatter::default(), hidden, "notes.md"),
            "notes"
        );
        assert_eq!(
            derived_title(&SourceFrontMatter::default(), hidden, "\u{200b}.md"),
            "Untitled"
        );
    }

    #[test]
    fn front_matter_stays_in_the_body_and_an_open_block_counts_as_text() {
        let text = "---\nname: A\n---\nBody\n";
        assert_eq!(parse(MemorySourceKind::DocRepo, "x.md", text).body, text);
        let open = "---\nname: Not closed\n# Heading\n";
        assert_eq!(
            parse(MemorySourceKind::DocRepo, "x.md", open).title,
            "Heading"
        );
    }

    #[test]
    fn a_front_matter_block_longer_than_the_limit_is_text() {
        let lines = "k: v\n".repeat(FRONT_MATTER_LINES_MAX + 1);
        let text = format!("---\nname: Hidden\n{lines}---\n# Shown\n");
        assert_eq!(
            parse(MemorySourceKind::DocRepo, "x.md", &text).title,
            "Shown"
        );
    }

    #[test]
    fn claude_md_files_are_rules_and_doc_repo_files_are_docs() {
        assert_eq!(
            parse(MemorySourceKind::ClaudeMd, "CLAUDE.md", "# Rules\n").kind,
            MemoryKind::Rule
        );
        assert_eq!(
            parse(MemorySourceKind::DocRepo, "a.md", "text\n").kind,
            MemoryKind::Doc
        );
    }

    #[test]
    fn only_claude_md_entries_start_as_always() {
        assert!(parse(MemorySourceKind::ClaudeMd, "CLAUDE.md", "# Rules\n").always);
        assert!(!parse(MemorySourceKind::DocRepo, "a.md", "text\n").always);
        assert!(!parse(MemorySourceKind::ClaudeMemory, "a.md", "text\n").always);
    }

    #[test]
    fn a_memory_file_gives_why_how_description_and_origin_to_the_details() {
        let text = "---\nname: Heredocs\ndescription: Use files for escapes\ntype: feedback\n\
                    originSessionId: 7f3e-aa\n---\nWrite escapes with Edit.\n\n**Why:** shells \
                    unescape them.\n\n**How to apply:** for any backslash edit.\n";
        let entry = parse(MemorySourceKind::ClaudeMemory, "heredocs.md", text);
        assert_eq!(entry.kind, MemoryKind::Experience);
        assert_eq!(entry.details.why.as_deref(), Some("shells unescape them."));
        assert_eq!(
            entry.details.how_to_apply.as_deref(),
            Some("for any backslash edit.")
        );
        assert_eq!(
            entry.details.description.as_deref(),
            Some("Use files for escapes")
        );
        assert_eq!(
            entry.details.origin_ref.as_ref().map(ToString::to_string),
            Some(String::from("claude-session:7f3e-aa"))
        );
        // the front matter stays in the body, the Why and How paragraphs leave it
        assert_eq!(
            entry.body,
            "---\nname: Heredocs\ndescription: Use files for escapes\ntype: feedback\n\
             originSessionId: 7f3e-aa\n---\nWrite escapes with Edit.\n"
        );
    }

    #[test]
    fn only_a_memory_file_gives_up_its_why_and_a_file_with_two_stays_whole() {
        let rules = "# Rules\n\nUse WAL.\n\n**Why:** speed.\n\nUse CI.\n";
        for kind in [MemorySourceKind::ClaudeMd, MemorySourceKind::DocRepo] {
            let entry = parse(kind, "CLAUDE.md", rules);
            assert_eq!(entry.body, rules);
            assert_eq!(entry.details.why, None);
        }
        let two = "Fact.\n\n**Why:** one.\n\nMore.\n\n**Why:** two.\n";
        let entry = parse(MemorySourceKind::ClaudeMemory, "m.md", two);
        assert_eq!((entry.body.as_str(), &entry.details.why), (two, &None));
    }

    #[test]
    fn a_file_without_those_lines_has_empty_details_and_an_unchanged_body() {
        let text = "# Title\n\nJust text.\n";
        let entry = parse(MemorySourceKind::DocRepo, "a.md", text);
        assert_eq!(entry.details, MemoryDetails::default());
        assert_eq!(entry.body, text);
        let bad = "---\ndescription: one\ntwo\noriginSessionId: a b\n---\nBody\n";
        let entry = parse(MemorySourceKind::DocRepo, "b.md", bad);
        assert_eq!(entry.details.origin_ref, None);
        let long = format!("---\ndescription: {}\n---\nBody\n", "d".repeat(301));
        let entry = parse(MemorySourceKind::DocRepo, "c.md", &long);
        assert_eq!(entry.details.description, None);
    }

    #[test]
    fn front_matter_is_read_in_one_place_with_quotes_and_nesting_ignored() {
        let text =
            "---\nname: A\ndescription: \"Quoted: text\"\nnested:\n  name: no\n- item\n---\nrest";
        let (front, rest) = SourceFrontMatter::split(text);
        assert_eq!(rest, "rest");
        assert_eq!(front.get("name").as_deref(), Some("A"));
        assert_eq!(front.get("description").as_deref(), Some("Quoted: text"));
        assert_eq!(front.get("item"), None);
        assert_eq!(front.get("missing"), None);
    }

    #[test]
    fn a_block_scalar_value_is_its_indented_lines_as_one_line() {
        let text = "---\nname: |\n  Two\n\n   words\ndescription: >-\n  Folded\ntype: x\nempty: |\nlast: y\n---\n";
        let (front, _) = SourceFrontMatter::split(text);
        assert_eq!(front.get("name").as_deref(), Some("Two words"));
        assert_eq!(front.get("description").as_deref(), Some("Folded"));
        assert_eq!(front.get("type").as_deref(), Some("x"));
        assert_eq!(front.get("empty"), None);
        assert_eq!(front.get("last").as_deref(), Some("y"));
    }

    #[test]
    fn memory_files_map_their_type_to_a_kind() {
        let kind = |front: &str| {
            parse(
                MemorySourceKind::ClaudeMemory,
                "m.md",
                &format!("---\n{front}\n---\nbody\n"),
            )
            .kind
        };
        assert_eq!(kind("type: user"), MemoryKind::Knowledge);
        assert_eq!(kind("type: project"), MemoryKind::Knowledge);
        assert_eq!(kind("type: feedback"), MemoryKind::Experience);
        assert_eq!(kind("type: Reference"), MemoryKind::Doc);
        assert_eq!(kind("type: something"), MemoryKind::Knowledge);
        assert_eq!(kind("name: only"), MemoryKind::Knowledge);
        assert_eq!(
            parse(MemorySourceKind::ClaudeMemory, "m.md", "no front matter\n").kind,
            MemoryKind::Knowledge
        );
    }

    #[test]
    fn memory_files_read_the_type_nested_under_metadata() {
        let kind = |front: &str| {
            parse(
                MemorySourceKind::ClaudeMemory,
                "m.md",
                &format!("---\n{front}\n---\nbody\n"),
            )
            .kind
        };
        let nested = "name: n\nmetadata:\n  type: feedback";
        assert_eq!(kind(nested), MemoryKind::Experience);
        let quoted = "metadata:\n  note: x\n  type: \"Reference\"\nother: y";
        assert_eq!(kind(quoted), MemoryKind::Doc);
        let commented = "metadata:\n# c\n\n  type: feedback\nname: n";
        assert_eq!(kind(commented), MemoryKind::Experience);
        let indented_comment = "metadata:\n      # deep comment\n  type: feedback";
        assert_eq!(kind(indented_comment), MemoryKind::Experience);
        assert_eq!(
            kind("type: user\nmetadata:\n  type: feedback"),
            MemoryKind::Knowledge
        );
        assert_eq!(kind("other:\n  type: feedback"), MemoryKind::Knowledge);
        assert_eq!(
            kind("metadata:\n  deeper:\n    type: feedback"),
            MemoryKind::Knowledge
        );
        assert_eq!(kind("metadata: x\n  type: feedback"), MemoryKind::Knowledge);
        let (front, _) = SourceFrontMatter::split("---\nmetadata:\n  type: a\n---\nx");
        assert_eq!(front.get("type"), None);
        assert_eq!(front.get_under("metadata", "type").as_deref(), Some("a"));
    }

    #[test]
    fn bodies_follow_the_entry_body_rules() {
        let crlf = parse(MemorySourceKind::DocRepo, "x.md", "# T\r\nline\r\n");
        assert_eq!(crlf.body, "# T\nline\n");
        let bom = parse(MemorySourceKind::DocRepo, "x.md", "\u{feff}# T\n");
        assert_eq!(bom.body, "# T\n");
        assert_eq!(bom.title, "T");
        assert_eq!(
            parse_source_file(MemorySourceKind::DocRepo, "x.md", " \n\n"),
            Err(MemoryError::BodyEmpty)
        );
        assert_eq!(
            parse_source_file(MemorySourceKind::DocRepo, "x.md", "a\u{7}b"),
            Err(MemoryError::BodyControl)
        );
        let big = "x".repeat(SOURCE_FILE_BYTES_MAX + 1);
        assert_eq!(
            parse_source_file(MemorySourceKind::DocRepo, "x.md", &big),
            Err(MemoryError::BodyTooLong)
        );
        let exact = "x".repeat(SOURCE_FILE_BYTES_MAX);
        assert!(parse_source_file(MemorySourceKind::DocRepo, "x.md", &exact).is_ok());
    }
}
