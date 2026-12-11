//! Documents of a board: which paths count, their metadata, sections, hash and line writes.

use std::fmt::Write as _;

use sha2::{Digest, Sha256};
use strum::{EnumString, IntoStaticStr};

pub const DOCS_MAX: usize = 500;
pub const DOC_BYTES_MAX: usize = 2 * 1024 * 1024;
pub const DOC_TITLE_BYTES: usize = 4096;
pub const DOC_PATH_MAX: usize = 200;

const BOM: char = '\u{feff}';
const GLOSSARY: &str = "GLOSSARY.md";
const FOLDERS: [(&str, DocGroup); 4] = [
    ("docs/superpowers/specs/", DocGroup::Spec),
    ("docs/superpowers/plans/", DocGroup::Plan),
    ("docs/clarification/", DocGroup::Map),
    ("docs/adr/", DocGroup::Adr),
];

/// The kind of a document, named after the folder or file it lives in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum DocGroup {
    Spec,
    Plan,
    Map,
    Glossary,
    Adr,
}

impl DocGroup {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }

    /// Specs, plans and maps may be changed through the app; the glossary and ADRs may not.
    #[must_use]
    pub fn editable(self) -> bool {
        matches!(self, Self::Spec | Self::Plan | Self::Map)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DocPathError {
    #[error("has more than {DOC_PATH_MAX} bytes")]
    TooLong,
    #[error("must be relative, without backslash, drive or ..")]
    Unsafe,
    #[error("is not a document of the board")]
    NotADocument,
}

/// A path that names a document of a board, relative to the checkout and written with `/`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DocPath {
    path: String,
    group: DocGroup,
    name_at: usize,
}

impl DocPath {
    pub fn parse(text: &str) -> Result<Self, DocPathError> {
        if text.len() > DOC_PATH_MAX {
            return Err(DocPathError::TooLong);
        }
        let drive = matches!(text.as_bytes(), [letter, b':', ..] if letter.is_ascii_alphabetic());
        if text.contains('\\')
            || text.starts_with('/')
            || drive
            || text.split('/').any(|part| part == "..")
        {
            return Err(DocPathError::Unsafe);
        }
        if text == GLOSSARY {
            return Ok(Self::of(text, DocGroup::Glossary, 0));
        }
        for (folder, group) in FOLDERS {
            if text.strip_prefix(folder).is_some_and(doc_file_name) {
                return Ok(Self::of(text, group, folder.len()));
            }
        }
        Err(DocPathError::NotADocument)
    }

    fn of(path: &str, group: DocGroup, name_at: usize) -> Self {
        Self {
            path: path.to_owned(),
            group,
            name_at,
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.path
    }

    #[must_use]
    pub fn group(&self) -> DocGroup {
        self.group
    }

    #[must_use]
    pub fn file_name(&self) -> &str {
        self.path.get(self.name_at..).unwrap_or_default()
    }

    fn stem(&self) -> &str {
        let name = self.file_name();
        name.strip_suffix(".md").unwrap_or(name)
    }

    /// `YYYY-MM-DD` when the file name starts with a real date and a dash.
    #[must_use]
    pub fn date(&self) -> Option<&str> {
        let stem = self.stem();
        let date = stem.get(..10)?;
        let rest = stem.get(10..)?;
        (rest.len() > 1 && rest.starts_with('-') && valid_date(date)).then_some(date)
    }

    /// The file name without date prefix, `-design` suffix and `.md`.
    #[must_use]
    pub fn topic(&self) -> &str {
        let stem = self.stem();
        let rest = if self.date().is_some() {
            stem.get(11..).unwrap_or(stem)
        } else {
            stem
        };
        match rest.strip_suffix("-design") {
            Some(topic) if !topic.is_empty() => topic,
            _ => rest,
        }
    }

    /// The values of a ticket's `spec` that point at this document, without duplicates.
    #[must_use]
    pub fn spec_names(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::with_capacity(3);
        for name in [self.as_str(), self.stem(), self.topic()] {
            if !names.iter().any(|known| known == name) {
                names.push(name.to_owned());
            }
        }
        names
    }

    /// The comments file next to the document: `docs/adr/foo.md` gives `.../foo.comments.json`.
    #[must_use]
    pub fn sidecar(&self) -> String {
        let folder = self.path.get(..self.name_at).unwrap_or_default();
        format!("{folder}{}.comments.json", self.stem())
    }
}

fn doc_file_name(name: &str) -> bool {
    !windows_device(name)
        && name.strip_suffix(".md").is_some_and(|stem| {
            !stem.is_empty()
                && stem
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        })
}

/// Windows opens these names as devices, with any extension and in any case.
fn windows_device(name: &str) -> bool {
    let base = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (base.len() == 4
            && (base.starts_with("COM") || base.starts_with("LPT"))
            && base.ends_with(|digit: char| ('1'..='9').contains(&digit)))
}

fn valid_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    let number = |from: usize, to: usize| -> Option<u32> {
        let digits = bytes.get(from..to)?;
        digits.iter().all(u8::is_ascii_digit).then(|| {
            digits
                .iter()
                .fold(0, |sum, d| sum * 10 + u32::from(d - b'0'))
        })
    };
    let (Some(year), Some(month), Some(day)) = (number(0, 4), number(5, 7), number(8, 10)) else {
        return false;
    };
    if bytes.len() != 10 || bytes.get(4) != Some(&b'-') || bytes.get(7) != Some(&b'-') {
        return false;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&day)
}

/// SHA-256 as lower-case hex over the normalized text.
#[must_use]
pub fn doc_hash(text: &str) -> String {
    Sha256::digest(normalized(text).as_bytes()).iter().fold(
        String::with_capacity(64),
        |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        },
    )
}

/// The text without a leading BOM and with LF line ends; line numbers count on it.
#[must_use]
pub fn normalized(text: &str) -> String {
    text.strip_prefix(BOM).unwrap_or(text).replace("\r\n", "\n")
}

/// Lines of the text; a trailing newline is one more, empty, last line.
#[must_use]
pub fn line_count(text: &str) -> usize {
    text.bytes().filter(|byte| *byte == b'\n').count() + 1
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocSection {
    pub heading: String,
    pub level: usize,
    pub start_line: usize,
    pub end_line: usize,
}

/// Tracks code fences: one closes on the same character with at least the same length.
#[derive(Default)]
struct Fence(Option<(char, usize)>);

impl Fence {
    /// True for a fence line and for every line inside a fence.
    fn skips(&mut self, line: &str) -> bool {
        if let Some((mark, length)) = fence_marker(line.trim()) {
            match self.0 {
                None => self.0 = Some((mark, length)),
                Some((open, size)) if open == mark && length >= size => self.0 = None,
                Some(_) => {}
            }
            return true;
        }
        self.0.is_some()
    }
}

pub(crate) fn fence_marker(line: &str) -> Option<(char, usize)> {
    let mark = line
        .chars()
        .next()
        .filter(|mark| matches!(mark, '`' | '~'))?;
    let length = line.chars().take_while(|letter| *letter == mark).count();
    (length >= 3).then_some((mark, length))
}

/// Level and trimmed text of an ATX heading line.
fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line.bytes().take_while(|byte| *byte == b'#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let rest = line.get(level..)?;
    rest.chars()
        .next()
        .filter(|letter| letter.is_whitespace())
        .map(|_| (level, rest.trim()))
}

/// Headings outside fences with their line ranges; text before the first heading is no section.
#[must_use]
pub fn sections(text: &str) -> Vec<DocSection> {
    let text = normalized(text);
    let mut found: Vec<DocSection> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut fence = Fence::default();
    let mut lines = 0;
    for (index, line) in text.split('\n').enumerate() {
        lines = index + 1;
        if fence.skips(line) {
            continue;
        }
        let Some((level, heading)) = heading(line) else {
            continue;
        };
        while let Some(&last) = open.last() {
            let Some(section) = found.get_mut(last).filter(|section| section.level >= level) else {
                break;
            };
            section.end_line = index;
            open.pop();
        }
        open.push(found.len());
        found.push(DocSection {
            heading: heading.to_owned(),
            level,
            start_line: index + 1,
            end_line: 0,
        });
    }
    for at in open {
        if let Some(section) = found.get_mut(at) {
            section.end_line = lines;
        }
    }
    found
}

/// The first level-1 heading outside a fence in the first `DOC_TITLE_BYTES`, else the file name.
#[must_use]
pub fn title(head: &str, file_name: &str) -> String {
    let mut end = head.len().min(DOC_TITLE_BYTES);
    while !head.is_char_boundary(end) {
        end -= 1;
    }
    let head = head.get(..end).unwrap_or_default();
    let mut fence = Fence::default();
    for line in head.strip_prefix(BOM).unwrap_or(head).split('\n') {
        if fence.skips(line) {
            continue;
        }
        if let Some((1, text)) = heading(line).filter(|(_, text)| !text.is_empty()) {
            return text.to_owned();
        }
    }
    file_name
        .strip_suffix(".md")
        .unwrap_or(file_name)
        .to_owned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DocRangeError {
    #[error("the first line is 1")]
    StartBeforeFirst,
    #[error("the end line is before the start line")]
    EndBeforeStart,
    #[error("the document has {0} lines")]
    PastEnd(usize),
    /// The routes answer this as 422 `doc-too-large`, not as a range problem.
    #[error("the document would be over {DOC_BYTES_MAX} bytes")]
    TooLarge,
}

/// Replaces the lines `start..=end` (from 1) with `content`; keeps BOM, line ends and last newline.
pub fn replace_lines(
    text: &str,
    start: usize,
    end: usize,
    content: &str,
) -> Result<String, DocRangeError> {
    let plain = normalized(text);
    let count = line_count(&plain);
    if start < 1 {
        return Err(DocRangeError::StartBeforeFirst);
    }
    if end < start {
        return Err(DocRangeError::EndBeforeStart);
    }
    if end > count {
        return Err(DocRangeError::PastEnd(count));
    }
    let content = normalized(content);
    if content.len() > DOC_BYTES_MAX {
        return Err(DocRangeError::TooLarge);
    }
    let mut lines: Vec<&str> = plain.split('\n').collect();
    lines.splice(start - 1..end, content.split('\n'));
    let mut result = lines.join("\n");
    let newline = plain.ends_with('\n');
    if newline && !result.ends_with('\n') {
        result.push('\n');
    }
    while !newline && result.ends_with('\n') {
        result.pop();
    }
    if text.contains("\r\n") {
        result = result.replace('\n', "\r\n");
    }
    if text.starts_with(BOM) {
        result.insert(0, BOM);
    }
    if result.len() > DOC_BYTES_MAX {
        return Err(DocRangeError::TooLarge);
    }
    Ok(result)
}

/// The lines `start..=end` (from 1) of the normalized text, joined with LF.
pub fn line_range(text: &str, start: usize, end: usize) -> Result<String, DocRangeError> {
    let plain = normalized(text);
    let count = line_count(&plain);
    if start < 1 {
        return Err(DocRangeError::StartBeforeFirst);
    }
    if end < start {
        return Err(DocRangeError::EndBeforeStart);
    }
    if end > count {
        return Err(DocRangeError::PastEnd(count));
    }
    let lines: Vec<&str> = plain
        .split('\n')
        .skip(start - 1)
        .take(end - start + 1)
        .collect();
    Ok(lines.join("\n"))
}

/// The narrowest section that holds the whole range.
#[must_use]
pub fn enclosing_section(sections: &[DocSection], start: usize, end: usize) -> Option<&DocSection> {
    sections
        .iter()
        .filter(|section| section.start_line <= start && end <= section.end_line)
        .min_by_key(|section| section.end_line.saturating_sub(section.start_line))
}

/// The place in a document a ticket came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocSource {
    pub path: String,
    pub heading: Option<String>,
    pub start_line: usize,
    pub end_line: usize,
}

const LEGACY_NO_HEADING: &str = "(ohne \u{dc}berschrift)";

/// `Source: <path> > <heading> (lines <a>-<b>)`, without the heading part when there is none.
#[must_use]
pub fn source_line(source: &DocSource) -> String {
    let range = format!("(lines {}-{})", source.start_line, source.end_line);
    match source.heading.as_deref() {
        Some(heading) => {
            let heading = heading.replace(['\r', '\n'], " ");
            format!("Source: {} > {} {range}", source.path, heading.trim())
        }
        None => format!("Source: {} {range}", source.path),
    }
}

/// Reads the last `Source:` line, or the legacy `Quelle:` line, of a description.
#[must_use]
pub fn parse_source(description: &str) -> Option<DocSource> {
    description.split('\n').rev().find_map(|line| {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("Source: ") {
            parse_place(rest, " > ", " (lines ", '-')
        } else {
            let rest = line.strip_prefix("Quelle: ")?;
            let mut source = parse_place(rest, " \u{203a} ", " (Z. ", '\u{2013}')?;
            if source.heading.as_deref() == Some(LEGACY_NO_HEADING) {
                source.heading = None;
            }
            Some(source)
        }
    })
}

fn parse_place(rest: &str, divider: &str, range_open: &str, dash: char) -> Option<DocSource> {
    let rest = rest.strip_suffix(')')?;
    let (head, range) = rest.rsplit_once(range_open)?;
    let (start, end) = range.split_once(dash)?;
    let number = |text: &str| {
        text.bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| text.parse::<usize>().ok())
            .flatten()
    };
    let (start_line, end_line) = (number(start)?, number(end)?);
    if start_line < 1 || end_line < start_line {
        return None;
    }
    let (path, heading) = match head.split_once(divider) {
        Some((path, heading)) => (path, Some(heading.trim()).filter(|text| !text.is_empty())),
        None => (head, None),
    };
    (!path.is_empty()).then(|| DocSource {
        path: path.to_owned(),
        heading: heading.map(str::to_owned),
        start_line,
        end_line,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(text: &str) -> DocPath {
        DocPath::parse(text).unwrap()
    }

    fn lines(text: &str) -> Vec<(String, usize, usize, usize)> {
        sections(text)
            .into_iter()
            .map(|s| (s.heading, s.level, s.start_line, s.end_line))
            .collect()
    }

    fn section(
        heading: &str,
        level: usize,
        start: usize,
        end: usize,
    ) -> (String, usize, usize, usize) {
        (heading.to_owned(), level, start, end)
    }

    #[test]
    fn each_allowed_folder_gives_its_group() {
        let cases = [
            ("docs/superpowers/specs/a.md", DocGroup::Spec, true),
            ("docs/superpowers/plans/a.md", DocGroup::Plan, true),
            ("docs/clarification/a.md", DocGroup::Map, true),
            ("GLOSSARY.md", DocGroup::Glossary, false),
            ("docs/adr/0001-x_y.v2.md", DocGroup::Adr, false),
        ];
        for (text, group, editable) in cases {
            let parsed = path(text);
            assert_eq!(parsed.group(), group, "{text}");
            assert_eq!(parsed.group().editable(), editable, "{text}");
            assert_eq!(parsed.as_str(), text);
        }
        assert_eq!(path("docs/adr/x.md").file_name(), "x.md");
        assert_eq!(path("GLOSSARY.md").file_name(), "GLOSSARY.md");
        assert_eq!(DocGroup::Map.as_str(), "map");
    }

    #[test]
    fn paths_outside_the_allow_list_are_refused() {
        let refused = [
            "docs/superpowers/specs/a/b.md",
            "docs/adr/../x.md",
            "..\\x.md",
            "/GLOSSARY.md",
            "C:/x.md",
            "docs/adr/x.MD",
            "docs/adr/\u{e4}.md",
            "glossary.md",
            "docs/adr/.md",
            "docs/adr/x.txt",
            "docs/adr/x.md ",
            "docs/superpowers/x.md",
            "docs/adr\\x.md",
            "README.md",
            "",
        ];
        for text in refused {
            assert!(DocPath::parse(text).is_err(), "{text:?}");
        }
    }

    #[test]
    fn unsafe_paths_are_told_apart_from_other_files() {
        for text in [
            "docs/adr/../x.md",
            "..\\x.md",
            "/GLOSSARY.md",
            "C:/x.md",
            "c:x.md",
        ] {
            assert_eq!(DocPath::parse(text), Err(DocPathError::Unsafe), "{text}");
        }
        assert_eq!(DocPath::parse("README.md"), Err(DocPathError::NotADocument));
        assert!(DocPath::parse("docs/adr/a..b.md").is_ok());
    }

    #[test]
    fn a_path_just_over_the_limit_is_too_long() {
        let folder = "docs/adr/";
        let fits = format!("{folder}{}.md", "a".repeat(DOC_PATH_MAX - folder.len() - 3));
        assert_eq!(fits.len(), DOC_PATH_MAX);
        assert!(DocPath::parse(&fits).is_ok());
        let over = format!("{folder}{}.md", "a".repeat(DOC_PATH_MAX - folder.len() - 2));
        assert_eq!(DocPath::parse(&over), Err(DocPathError::TooLong));
    }

    #[test]
    fn date_topic_and_spec_names_come_from_the_file_name() {
        let dated = path("docs/superpowers/specs/2026-01-02-login-design.md");
        assert_eq!(dated.date(), Some("2026-01-02"));
        assert_eq!(dated.topic(), "login");
        assert_eq!(
            dated.spec_names(),
            [
                "docs/superpowers/specs/2026-01-02-login-design.md",
                "2026-01-02-login-design",
                "login"
            ]
        );

        let plain = path("docs/superpowers/plans/login.md");
        assert_eq!(plain.date(), None);
        assert_eq!(plain.topic(), "login");
        assert_eq!(
            plain.spec_names(),
            ["docs/superpowers/plans/login.md", "login"]
        );

        let bad = path("docs/clarification/2026-13-40-x.md");
        assert_eq!(bad.date(), None);
        assert_eq!(bad.topic(), "2026-13-40-x");
    }

    #[test]
    fn dates_are_real_and_need_a_topic_after_them() {
        let date = |name: &str| {
            path(&format!("docs/adr/{name}.md"))
                .date()
                .map(str::to_owned)
        };
        assert_eq!(date("2024-02-29-x").as_deref(), Some("2024-02-29"));
        assert_eq!(date("2000-02-29-x").as_deref(), Some("2000-02-29"));
        assert_eq!(date("1900-02-29-x"), None);
        assert_eq!(date("2025-02-29-x"), None);
        assert_eq!(date("2026-04-31-x"), None);
        assert_eq!(date("2026-00-10-x"), None);
        assert_eq!(date("2026-01-02"), None);
        assert_eq!(date("2026-01-02-"), None);
        assert_eq!(date("2026-01-02x-y"), None);
        assert_eq!(date("2026_01_02-x"), None);
        assert_eq!(path("docs/adr/-design.md").topic(), "-design");
    }

    #[test]
    fn the_sidecar_sits_next_to_the_document() {
        assert_eq!(
            path("docs/superpowers/specs/2026-01-02-a.b-design.md").sidecar(),
            "docs/superpowers/specs/2026-01-02-a.b-design.comments.json"
        );
        assert_eq!(path("GLOSSARY.md").sidecar(), "GLOSSARY.comments.json");
    }

    #[test]
    fn the_hash_ignores_bom_and_line_ends_only() {
        let hash = doc_hash("# A\nb\n");
        assert_eq!(hash.len(), 64);
        assert!(
            hash.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
        assert_eq!(doc_hash("# A\r\nb\r\n"), hash);
        assert_eq!(doc_hash("\u{feff}# A\nb\n"), hash);
        assert_eq!(doc_hash("\u{feff}# A\r\nb\r\n"), hash);
        assert_ne!(doc_hash("# A\nc\n"), hash);
        assert_ne!(doc_hash("# A\nb"), hash);
        assert_eq!(
            doc_hash(""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn lines_count_on_the_normalized_text() {
        assert_eq!(line_count(""), 1);
        assert_eq!(line_count("a"), 1);
        assert_eq!(line_count("a\n"), 2);
        assert_eq!(line_count("a\nb\n"), 3);
        assert_eq!(normalized("\u{feff}a\r\nb\r"), "a\nb\r");
    }

    #[test]
    fn nested_sections_end_before_the_next_heading_of_their_level_or_higher() {
        let text = "# A\n## B\ntext\n### C\n## D\n# E\n";
        assert_eq!(
            lines(text),
            [
                section("A", 1, 1, 5),
                section("B", 2, 2, 4),
                section("C", 3, 4, 4),
                section("D", 2, 5, 5),
                section("E", 1, 6, 7),
            ]
        );
    }

    #[test]
    fn text_before_the_first_heading_is_no_section() {
        assert_eq!(lines("intro\n\n## B\nx"), [section("B", 2, 3, 4)]);
        assert_eq!(lines(""), []);
        assert_eq!(lines("only text\n"), []);
    }

    #[test]
    fn the_trailing_newline_is_the_last_line_of_the_last_section() {
        assert_eq!(lines("# A\nx"), [section("A", 1, 1, 2)]);
        assert_eq!(lines("# A\nx\n"), [section("A", 1, 1, 3)]);
        assert_eq!(lines("# A\r\nx\r\n"), [section("A", 1, 1, 3)]);
        assert_eq!(lines("\u{feff}# A\nx\n"), [section("A", 1, 1, 3)]);
    }

    #[test]
    fn headings_in_fences_are_no_sections() {
        let backticks = "# A\n```\n# no\n```\n## B\n";
        assert_eq!(
            lines(backticks),
            [section("A", 1, 1, 6), section("B", 2, 5, 6)]
        );
        let tildes = "# A\n~~~md\n# no\n~~~\n## B\n";
        assert_eq!(
            lines(tildes),
            [section("A", 1, 1, 6), section("B", 2, 5, 6)]
        );
    }

    #[test]
    fn a_fence_closes_on_its_own_character_and_at_least_its_length() {
        let longer = "# A\n````\n```\n# no\n````\n## B\n";
        assert_eq!(
            lines(longer),
            [section("A", 1, 1, 7), section("B", 2, 6, 7)]
        );
        let other = "# A\n~~~\n```\n# still no\n~~~\n## B\n";
        assert_eq!(lines(other), [section("A", 1, 1, 7), section("B", 2, 6, 7)]);
        let short = "# A\n``\n## B\n~~\n";
        assert_eq!(lines(short), [section("A", 1, 1, 5), section("B", 2, 3, 5)]);
        let open = "# A\n```\n# no\n";
        assert_eq!(lines(open), [section("A", 1, 1, 4)]);
    }

    #[test]
    fn only_atx_headings_of_six_levels_with_a_space_count() {
        let text = "#no\n####### seven\n####### \n#\n###### six\n#\ttab\n";
        assert_eq!(
            lines(text),
            [section("six", 6, 5, 5), section("tab", 1, 6, 7)]
        );
        assert_eq!(
            lines("##   spaced out   \n"),
            [section("spaced out", 2, 1, 2)]
        );
    }

    #[test]
    fn replacing_lines_in_the_middle_first_and_last() {
        let text = "a\nb\nc\n";
        assert_eq!(replace_lines(text, 2, 2, "X").unwrap(), "a\nX\nc\n");
        assert_eq!(replace_lines(text, 1, 1, "X\nY").unwrap(), "X\nY\nb\nc\n");
        assert_eq!(replace_lines(text, 3, 3, "X").unwrap(), "a\nb\nX\n");
        assert_eq!(replace_lines(text, 2, 3, "X\nY").unwrap(), "a\nX\nY\n");
        assert_eq!(replace_lines(text, 1, 4, "X\n").unwrap(), "X\n");
    }

    #[test]
    fn empty_content_leaves_one_empty_line() {
        assert_eq!(replace_lines("a\nb\nc\n", 2, 2, "").unwrap(), "a\n\nc\n");
        assert_eq!(replace_lines("a", 1, 1, "").unwrap(), "");
    }

    #[test]
    fn a_range_outside_the_document_is_refused() {
        let text = "a\nb\n";
        assert_eq!(
            replace_lines(text, 0, 1, "x"),
            Err(DocRangeError::StartBeforeFirst)
        );
        assert_eq!(
            replace_lines(text, 3, 2, "x"),
            Err(DocRangeError::EndBeforeStart)
        );
        assert_eq!(
            replace_lines(text, 1, 4, "x"),
            Err(DocRangeError::PastEnd(3))
        );
        assert_eq!(
            replace_lines(text, 4, 4, "x"),
            Err(DocRangeError::PastEnd(3))
        );
        assert!(replace_lines(text, 3, 3, "x").is_ok());
    }

    #[test]
    fn a_line_range_reads_the_lines_and_refuses_what_a_write_refuses() {
        let text = "\u{feff}a\r\nb\r\nc\r\n";
        assert_eq!(line_range(text, 2, 3).unwrap(), "b\nc");
        assert_eq!(line_range(text, 1, 1).unwrap(), "a");
        assert_eq!(line_range(text, 4, 4).unwrap(), "");
        assert_eq!(line_range(text, 0, 1), Err(DocRangeError::StartBeforeFirst));
        assert_eq!(line_range(text, 3, 2), Err(DocRangeError::EndBeforeStart));
        assert_eq!(line_range(text, 1, 5), Err(DocRangeError::PastEnd(4)));
    }

    #[test]
    fn crlf_and_bom_are_kept() {
        let text = "\u{feff}a\r\nb\r\nc\r\n";
        assert_eq!(
            replace_lines(text, 2, 2, "X\nY").unwrap(),
            "\u{feff}a\r\nX\r\nY\r\nc\r\n"
        );
        assert_eq!(
            replace_lines(text, 2, 2, "X\r\nY").unwrap(),
            replace_lines(text, 2, 2, "X\nY").unwrap()
        );
        assert_eq!(
            replace_lines("a\nb\n", 1, 1, "\u{feff}X").unwrap(),
            "X\nb\n"
        );
    }

    #[test]
    fn the_trailing_newline_stays_as_it_was() {
        assert_eq!(replace_lines("a\nb", 2, 2, "c").unwrap(), "a\nc");
        assert_eq!(replace_lines("a\nb", 2, 2, "c\n").unwrap(), "a\nc");
        assert_eq!(replace_lines("a\nb\n", 2, 2, "c").unwrap(), "a\nc\n");
        assert_eq!(replace_lines("a\nb\n", 2, 3, "c").unwrap(), "a\nc\n");
    }

    #[test]
    fn extra_trailing_newlines_of_the_content_do_not_add_one_to_a_file_without() {
        assert_eq!(replace_lines("a\nb", 2, 2, "c\n\n").unwrap(), "a\nc");
        assert_eq!(
            replace_lines("a\nb\n", 2, 2, "c\n\n").unwrap(),
            "a\nc\n\n\n"
        );
    }

    #[test]
    fn windows_device_names_are_no_documents() {
        for name in [
            "CON", "con", "Nul", "PRN", "AUX", "COM1", "com9", "LPT3", "CON.x", "nul.v2",
        ] {
            let text = format!("docs/adr/{name}.md");
            assert_eq!(
                DocPath::parse(&text),
                Err(DocPathError::NotADocument),
                "{text}"
            );
        }
        for name in ["COM0", "COM10", "LPT", "CONSOLE", "console-x", "X.CON"] {
            assert!(
                DocPath::parse(&format!("docs/adr/{name}.md")).is_ok(),
                "{name}"
            );
        }
    }

    #[test]
    fn a_result_over_the_limit_is_refused() {
        let fits = "x".repeat(DOC_BYTES_MAX - 1);
        assert_eq!(
            replace_lines("a\n", 1, 1, &fits).map(|text| text.len()),
            Ok(DOC_BYTES_MAX)
        );
        let over = "x".repeat(DOC_BYTES_MAX);
        assert_eq!(
            replace_lines("a\n", 1, 1, &over).map(|text| text.len()),
            Err(DocRangeError::TooLarge)
        );
        let huge = "x".repeat(DOC_BYTES_MAX + 1);
        assert_eq!(
            replace_lines("a", 1, 1, &huge).map(|text| text.len()),
            Err(DocRangeError::TooLarge)
        );
        let lines = "y\n".repeat(DOC_BYTES_MAX / 2 - 100);
        assert!(lines.len() < DOC_BYTES_MAX);
        assert_eq!(
            replace_lines("a\r\nb", 2, 2, &lines).map(|text| text.len()),
            Err(DocRangeError::TooLarge)
        );
    }

    #[test]
    fn the_enclosing_section_is_the_narrowest_one_around_the_range() {
        let found = sections("# A\n## B\nx\ny\n## C\nz\n");
        let named = |start, end| enclosing_section(&found, start, end).map(|s| s.heading.as_str());
        assert_eq!(named(3, 4), Some("B"));
        assert_eq!(named(2, 4), Some("B"));
        assert_eq!(named(3, 5), Some("A"));
        assert_eq!(named(1, 1), Some("A"));
        assert_eq!(named(6, 6), Some("C"));
        assert_eq!(named(1, 99), None);
        assert_eq!(enclosing_section(&[], 1, 1), None);
    }

    #[test]
    fn the_title_is_the_first_level_one_heading_outside_a_fence() {
        assert_eq!(title("```\n# x\n```\n## two\n# Real\n", "a.md"), "Real");
        assert_eq!(title("# First\n# Second\n", "a.md"), "First");
        assert_eq!(title("\u{feff}# With BOM\r\n", "a.md"), "With BOM");
        assert_eq!(
            title("# Wide \u{e4}\u{f6}  \n", "a.md"),
            "Wide \u{e4}\u{f6}"
        );
    }

    #[test]
    fn without_a_heading_the_title_is_the_file_name() {
        assert_eq!(
            title("## only two\ntext\n", "2026-01-02-a-design.md"),
            "2026-01-02-a-design"
        );
        assert_eq!(title("#   \n", "x.md"), "x");
        assert_eq!(title("", "GLOSSARY.md"), "GLOSSARY");
        assert_eq!(title("```\n# in fence\n", "x.md"), "x");
    }

    #[test]
    fn the_title_looks_only_at_the_first_4_kib() {
        let pad = "p".repeat(DOC_TITLE_BYTES - 1);
        assert_eq!(title(&format!("{pad}\n# Late\n"), "x.md"), "x");
        let pad = "p".repeat(DOC_TITLE_BYTES - 5);
        assert_eq!(title(&format!("{pad}\n# Ok\n"), "x.md"), "Ok");
        let cut = format!("# Top\n{}\u{e4}", "p".repeat(DOC_TITLE_BYTES - 7));
        assert!(!cut.is_char_boundary(DOC_TITLE_BYTES));
        assert_eq!(title(&cut, "x.md"), "Top");
    }

    fn source(heading: Option<&str>) -> DocSource {
        DocSource {
            path: "docs/superpowers/specs/a.md".to_owned(),
            heading: heading.map(str::to_owned),
            start_line: 3,
            end_line: 12,
        }
    }

    #[test]
    fn the_source_line_has_one_format_and_reads_back() {
        for heading in [Some("Goal > Part"), Some("Ziel \u{203a} Teil"), None] {
            let wanted = source(heading);
            let line = source_line(&wanted);
            assert_eq!(parse_source(&format!("Text\n\n{line}")), Some(wanted));
        }
        assert_eq!(
            source_line(&source(Some("Goal"))),
            "Source: docs/superpowers/specs/a.md > Goal (lines 3-12)"
        );
        assert_eq!(
            source_line(&source(None)),
            "Source: docs/superpowers/specs/a.md (lines 3-12)"
        );
        assert_eq!(
            source_line(&source(Some("A\nB"))),
            source_line(&source(Some("A B")))
        );
    }

    #[test]
    fn the_last_source_line_wins_and_none_gives_nothing() {
        let text = "Source: a.md > Old (lines 1-2)\nmore\nSource: b.md > New (lines 4-5)\nend";
        assert_eq!(parse_source(text).map(|s| s.path), Some("b.md".to_owned()));
        assert_eq!(
            parse_source("Source: b.md > New (lines 4-5)\r\n").map(|s| s.heading),
            Some(Some("New".to_owned()))
        );
        assert_eq!(parse_source("Only a description"), None);
        assert_eq!(parse_source(""), None);
    }

    #[test]
    fn a_broken_last_source_line_falls_back_to_an_earlier_good_one() {
        let text = "Source: a.md > Old (lines 1-2)\nSource: b.md > New (lines x-5)";
        assert_eq!(parse_source(text).map(|s| s.path), Some("a.md".to_owned()));
        for bad in [
            "Source: a.md > H (lines 0-2)",
            "Source: a.md > H (lines 5-2)",
            "Source: a.md > H (lines +1-2)",
            "Source: a.md > H (lines 1-2",
            "Source:  (lines 1-2)",
            "source: a.md > H (lines 1-2)",
        ] {
            assert_eq!(parse_source(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_legacy_german_form_parses() {
        let line =
            "Quelle: docs/superpowers/specs/a.md \u{203a} Ziel \u{203a} Teil (Z. 3\u{2013}12)";
        let found = parse_source(&format!("Beschreibung\n{line}")).unwrap();
        assert_eq!(found.path, "docs/superpowers/specs/a.md");
        assert_eq!(found.heading.as_deref(), Some("Ziel \u{203a} Teil"));
        assert_eq!((found.start_line, found.end_line), (3, 12));

        let none = "Quelle: a.md \u{203a} (ohne \u{dc}berschrift) (Z. 1\u{2013}1)";
        assert_eq!(parse_source(none).map(|s| s.heading), Some(None));
        assert_eq!(parse_source("Quelle: a.md \u{203a} H (Z. 1-2)"), None);
    }

    #[test]
    fn a_new_source_line_beats_an_older_legacy_one_below_it_only_by_position() {
        let text = "Quelle: a.md \u{203a} Alt (Z. 1\u{2013}2)\nSource: b.md > Neu (lines 4-5)";
        assert_eq!(parse_source(text).map(|s| s.path), Some("b.md".to_owned()));
        let reversed = "Source: b.md > Neu (lines 4-5)\nQuelle: a.md \u{203a} Alt (Z. 1\u{2013}2)";
        assert_eq!(
            parse_source(reversed).map(|s| s.path),
            Some("a.md".to_owned())
        );
    }
}
