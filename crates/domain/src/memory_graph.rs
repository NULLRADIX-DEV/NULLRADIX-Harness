//! References between memory entries, read from their text, and the edges they make.

use std::collections::{HashMap, HashSet};

use percent_encoding::percent_decode_str;
use uuid::Uuid;

use crate::{Id, MemoryEntry, MemoryScope, MemorySource, SourceFrontMatter};

/// Most nodes one graph holds, newest change first.
pub const GRAPH_NODES_MAX: usize = 500;
/// Most entries, beyond the nodes, that links are looked up in; the oldest changes are left out.
pub const GRAPH_LOOKUP_MAX: usize = 20_000;
/// Most distinct references read from one body; the rest is left out.
pub const GRAPH_REFERENCES_PER_ENTRY_MAX: usize = 1000;
/// Most edges that leave one entry.
pub const GRAPH_EDGES_PER_ENTRY_MAX: usize = 50;
/// Most edges one graph holds.
pub const GRAPH_EDGES_MAX: usize = 2000;
/// Longest name of a wiki link or target of a Markdown link in bytes.
const TARGET_MAX: usize = 300;
/// Open brackets of one line the scanner keeps track of.
const BRACKETS_MAX: usize = 64;
const ID_LENGTH: usize = 36;

/// What a body refers to.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Reference {
    /// `[[name]]` without alias or heading, in lower case.
    Wiki(String),
    /// A relative Markdown link to a `.md` file, without fragment and query.
    Path(String),
    /// The id of an entry in the text.
    Mention(Uuid),
}

/// What the text of one entry refers to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BodyReferences {
    /// The `name` of the front matter, in lower case.
    pub name: Option<String>,
    /// Distinct references, links before mentions, in the order of the text.
    pub references: Vec<Reference>,
    /// More references than [`GRAPH_REFERENCES_PER_ENTRY_MAX`] stood in the text.
    pub cut: bool,
}

struct Collector {
    seen: HashSet<Reference>,
    found: Vec<Reference>,
    cut: bool,
}

impl Collector {
    fn add(&mut self, reference: Reference) {
        if self.seen.contains(&reference) {
            return;
        }
        if self.found.len() >= GRAPH_REFERENCES_PER_ENTRY_MAX {
            self.cut = true;
            return;
        }
        self.seen.insert(reference.clone());
        self.found.push(reference);
    }
}

/// The references of a body; links in fences and code spans do not count, ids do; one pass each.
#[must_use]
pub fn memory_references(body: &str) -> BodyReferences {
    let mut collector = Collector {
        seen: HashSet::new(),
        found: Vec::new(),
        cut: false,
    };
    scan_links(&without_code(body), &mut collector);
    scan_mentions(body.as_bytes(), &mut collector);
    let name = SourceFrontMatter::split(body)
        .0
        .get("name")
        .map(|name| name.trim().to_lowercase())
        .filter(|name| !name.is_empty());
    BodyReferences {
        name,
        references: collector.found,
        cut: collector.cut,
    }
}

/// The opening or closing line of a fence: the mark, its length and whether the rest is blank.
fn fence_line(line: &[u8]) -> Option<(u8, usize, bool)> {
    let indent = line.iter().take_while(|byte| **byte == b' ').count();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let mark = *rest.first().filter(|byte| matches!(**byte, b'`' | b'~'))?;
    let length = rest.iter().take_while(|byte| **byte == mark).count();
    if length < 3 {
        return None;
    }
    let tail = &rest[length..];
    let blank = tail.iter().all(u8::is_ascii_whitespace);
    // the info string of a backtick fence holds no backtick
    if mark == b'`' && tail.contains(&b'`') {
        return None;
    }
    Some((mark, length, blank))
}

/// Runs of backticks of one line: where they start and how long they are.
fn backtick_runs(line: &[u8]) -> Vec<(usize, usize)> {
    let mut runs = Vec::new();
    let mut at = 0;
    while at < line.len() {
        if line[at] == b'`' {
            let length = line[at..].iter().take_while(|byte| **byte == b'`').count();
            runs.push((at, length));
            at += length;
        } else {
            at += 1;
        }
    }
    runs
}

/// Blanks the code spans of a line: a run of backticks and the next run of the same length.
fn blank_spans(line: &mut [u8]) {
    let runs = backtick_runs(line);
    // the next run of the same length for every run, found once from the end
    let mut next_same = vec![None; runs.len()];
    let mut latest: HashMap<usize, usize> = HashMap::new();
    for (index, (_, length)) in runs.iter().enumerate().rev() {
        next_same[index] = latest.insert(*length, index);
    }
    let mut at = 0;
    while at < runs.len() {
        if let Some(close) = next_same[at] {
            let (from, _) = runs[at];
            let (to, length) = runs[close];
            line[from..to + length].fill(b' ');
            at = close + 1;
        } else {
            at += 1;
        }
    }
}

/// The text with fenced blocks and code spans replaced by spaces, so no link inside them is read.
fn without_code(body: &str) -> Vec<u8> {
    let mut text = body.as_bytes().to_vec();
    let mut fence: Option<(u8, usize)> = None;
    let mut start = 0;
    while start < text.len() {
        let end = text[start..]
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(text.len(), |at| start + at);
        let line = &mut text[start..end];
        let marked = fence_line(line);
        match (fence, marked) {
            (Some((mark, length)), Some((found, run, true))) if found == mark && run >= length => {
                fence = None;
                line.fill(b' ');
            }
            (Some(_), _) => line.fill(b' '),
            (None, Some((mark, length, _))) => {
                fence = Some((mark, length));
                line.fill(b' ');
            }
            (None, None) => blank_spans(line),
        }
        start = end + 1;
    }
    text
}

/// Where the `]]` of a wiki link that starts at `from` stands, on the same line.
fn wiki_end(text: &[u8], from: usize) -> Option<usize> {
    let window = &text[from..text.len().min(from + TARGET_MAX + 2)];
    for (at, byte) in window.iter().enumerate() {
        match byte {
            b'\n' => return None,
            b']' if window.get(at + 1) == Some(&b']') => return Some(from + at),
            _ => {}
        }
    }
    None
}

/// The lower case name of a wiki link text: before an alias or a heading.
fn wiki_name(inner: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(inner).ok()?;
    let name = text.split(['|', '#']).next()?.trim();
    (!name.is_empty()).then(|| name.replace('\\', "/").to_lowercase())
}

/// The target of a Markdown link whose text ended before `from`, and where the link ends.
fn link_target(text: &[u8], from: usize) -> Option<(&[u8], usize)> {
    let window = &text[from..text.len().min(from + TARGET_MAX + 2)];
    let start = window
        .iter()
        .take_while(|byte| matches!(**byte, b' ' | b'\t'))
        .count();
    let rest = &window[start..];
    let (target, after) = if rest.first() == Some(&b'<') {
        let close = rest.iter().position(|byte| *byte == b'>')?;
        (&rest[1..close], start + close + 1)
    } else {
        let end = rest
            .iter()
            .position(|byte| byte.is_ascii_whitespace() || *byte == b')')
            .unwrap_or(rest.len());
        (&rest[..end], start + end)
    };
    // an optional title may follow; the link ends at the closing bracket of its line
    let tail = &window[after..];
    let close = tail
        .iter()
        .position(|byte| matches!(byte, b')' | b'\n'))
        .filter(|at| tail[*at] == b')')?;
    Some((target, from + after + close + 1))
}

/// The relative `.md` path a Markdown link target names; none for other targets.
fn path_target(target: &[u8]) -> Option<String> {
    let decoded = percent_decode_str(std::str::from_utf8(target).ok()?)
        .decode_utf8()
        .ok()?;
    let plain = decoded.split(['#', '?']).next()?.trim().replace('\\', "/");
    let bytes = plain.as_bytes();
    let markdown = bytes.len() > 3 && bytes[bytes.len() - 3..].eq_ignore_ascii_case(b".md");
    // a scheme or a drive has a colon, an absolute path a leading slash
    (markdown && !plain.contains(':') && !plain.starts_with('/')).then_some(plain)
}

fn scan_links(text: &[u8], found: &mut Collector) {
    // the brackets open on this line; true for the bracket of an image
    let mut open: Vec<bool> = Vec::new();
    let mut at = 0;
    while at < text.len() {
        match text[at] {
            b'\n' => {
                open.clear();
                at += 1;
            }
            b'[' => {
                if text.get(at + 1) == Some(&b'[')
                    && let Some(end) = wiki_end(text, at + 2)
                {
                    if let Some(name) = wiki_name(&text[at + 2..end]) {
                        found.add(Reference::Wiki(name));
                    }
                    at = end + 2;
                    continue;
                }
                if open.len() < BRACKETS_MAX {
                    open.push(at > 0 && text[at - 1] == b'!');
                }
                at += 1;
            }
            b']' => {
                let image = open.pop();
                if image == Some(false)
                    && text.get(at + 1) == Some(&b'(')
                    && let Some((target, end)) = link_target(text, at + 2)
                {
                    if let Some(path) = path_target(target) {
                        found.add(Reference::Path(path));
                    }
                    at = end;
                    continue;
                }
                at += 1;
            }
            _ => at += 1,
        }
    }
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'-'
}

/// Whether a hyphenated id stands at `at`, not part of a longer word.
fn id_at(text: &[u8], at: usize) -> Option<Uuid> {
    let candidate = text.get(at..at + ID_LENGTH)?;
    let shaped = candidate.iter().enumerate().all(|(place, byte)| {
        if matches!(place, 8 | 13 | 18 | 23) {
            *byte == b'-'
        } else {
            byte.is_ascii_hexdigit()
        }
    });
    let alone = (at == 0 || !is_word(text[at - 1]))
        && text.get(at + ID_LENGTH).is_none_or(|byte| !is_word(*byte));
    if shaped && alone {
        Uuid::try_parse_ascii(candidate).ok()
    } else {
        None
    }
}

fn scan_mentions(text: &[u8], found: &mut Collector) {
    let mut at = 0;
    while at + ID_LENGTH <= text.len() {
        if let Some(id) = id_at(text, at) {
            found.add(Reference::Mention(id));
            at += ID_LENGTH;
        } else {
            at += 1;
        }
    }
}

/// The file an entry comes from, as far as the graph needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphSource {
    pub source: Id<MemorySource>,
    /// Relative to the source, `/` between folders.
    pub path: String,
}

/// One node of a graph with what its text refers to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphEntry {
    pub id: Id<MemoryEntry>,
    pub scope: MemoryScope,
    pub title: String,
    pub source: Option<GraphSource>,
    pub references: BodyReferences,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MemoryEdgeKind {
    /// A wiki link or a Markdown link.
    Link,
    /// The id of the other entry in the text.
    Mention,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryEdge {
    pub from: Id<MemoryEntry>,
    pub to: Id<MemoryEntry>,
    pub kind: MemoryEdgeKind,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryEdges {
    /// At most one edge per pair, a link before a mention, in the order of the entries.
    pub edges: Vec<MemoryEdge>,
    /// Links with no target among the entries the reader may see.
    pub unresolved: u64,
    /// References or edges were left out by a cap.
    pub truncated: bool,
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// A file name without its `.md`, in lower case.
fn stem(name: &str) -> String {
    let bytes = name.as_bytes();
    let cut = if bytes.len() >= 3 && bytes[bytes.len() - 3..].eq_ignore_ascii_case(b".md") {
        name.len() - 3
    } else {
        name.len()
    };
    name[..cut].to_lowercase()
}

/// The path with `.` and `..` resolved, none when it climbs out of the source.
fn normalized(folder: &str, relative: &str) -> Option<String> {
    let mut parts: Vec<&str> = folder.split('/').filter(|part| !part.is_empty()).collect();
    for part in relative.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

/// Where the entries stand, by what a reference can name them; values index into the entries.
struct Index {
    ids: HashMap<Uuid, usize>,
    /// Entries of a source by file stem and front matter name, in lower case.
    names: HashMap<(Id<MemorySource>, String), Vec<usize>>,
    titles: HashMap<String, Vec<usize>>,
    paths: HashMap<(Id<MemorySource>, String), usize>,
    folded_paths: HashMap<(Id<MemorySource>, String), usize>,
}

impl Index {
    fn of(entries: &[&GraphEntry]) -> Self {
        let mut index = Self {
            ids: HashMap::new(),
            names: HashMap::new(),
            titles: HashMap::new(),
            paths: HashMap::new(),
            folded_paths: HashMap::new(),
        };
        for (at, entry) in entries.iter().enumerate() {
            index.ids.entry(entry.id.as_uuid()).or_insert(at);
            index
                .titles
                .entry(entry.title.to_lowercase())
                .or_default()
                .push(at);
            let Some(source) = &entry.source else {
                continue;
            };
            let mut keys = vec![stem(file_name(&source.path))];
            if let Some(name) = &entry.references.name {
                let name = stem(name);
                if !keys.contains(&name) {
                    keys.push(name);
                }
            }
            for key in keys {
                index
                    .names
                    .entry((source.source, key))
                    .or_default()
                    .push(at);
            }
            index
                .paths
                .entry((source.source, source.path.clone()))
                .or_insert(at);
            index
                .folded_paths
                .entry((source.source, source.path.to_lowercase()))
                .or_insert(at);
        }
        index
    }
}

/// The first candidate that `prefer` likes, else the first.
fn pick(candidates: &[usize], prefer: impl Fn(usize) -> bool) -> Option<usize> {
    candidates
        .iter()
        .copied()
        .find(|candidate| prefer(*candidate))
        .or_else(|| candidates.first().copied())
}

/// The file of a source at a path below its root, with or without the `.md`.
fn find_path(index: &Index, source: Id<MemorySource>, path: &str) -> Option<usize> {
    [path.to_owned(), format!("{path}.md")]
        .into_iter()
        .find_map(|path| {
            index
                .paths
                .get(&(source, path.clone()))
                .or_else(|| index.folded_paths.get(&(source, path.to_lowercase())))
                .copied()
        })
}

/// A file of the source whose path ends with `path`, with or without the `.md`.
fn find_suffix(
    entries: &[&GraphEntry],
    index: &Index,
    source: Id<MemorySource>,
    path: &str,
    from: &str,
) -> Option<usize> {
    let wanted = stem(path);
    let candidates = index.names.get(&(source, stem(file_name(path))))?;
    let shared = |other: &str| {
        folder(from)
            .split('/')
            .zip(folder(other).split('/'))
            .take_while(|(a, b)| a == b)
            .count()
    };
    // the nearest folder, then the shortest path, then the path order
    candidates
        .iter()
        .copied()
        .filter_map(|candidate| {
            let other = &entries[candidate].source.as_ref()?.path;
            let have = stem(other);
            (have == wanted || have.ends_with(&format!("/{wanted}"))).then(|| {
                (
                    std::cmp::Reverse(shared(other)),
                    other.len(),
                    other,
                    candidate,
                )
            })
        })
        .min()
        .map(|(_, _, _, candidate)| candidate)
}

/// How near a title is to the entry that links it: none when it lies in another project.
fn title_rank(from: MemoryScope, other: MemoryScope) -> Option<u8> {
    if from == other {
        Some(0)
    } else if from.project().is_some() && from.project() == other.project() {
        Some(1)
    } else if from.project().is_none() || other.project().is_none() {
        Some(2)
    } else {
        None
    }
}

/// The entry a wiki link names: a file of the same source by path, stem or name, else a title.
fn resolve_wiki(entries: &[&GraphEntry], index: &Index, from: usize, name: &str) -> Option<usize> {
    let entry = &entries[from];
    if let Some(source) = &entry.source {
        let own_folder = |candidate: usize| {
            entries[candidate]
                .source
                .as_ref()
                .is_some_and(|other| folder(&other.path) == folder(&source.path))
        };
        let last = name.rsplit('/').next().unwrap_or_default();
        let found = if name.contains('/') && matches!(last, "" | "." | "..") {
            // a folder is no file
            None
        } else if name.starts_with("./") || name.starts_with("../") {
            // a dotted name is a path from the folder of the file that links
            normalized(folder(&source.path), name)
                .and_then(|path| find_path(index, source.source, &path))
        } else if name.contains('/') {
            // a qualified name is a path from the root, a front matter name, or the end of a path
            normalized("", name)
                .and_then(|path| find_path(index, source.source, &path))
                .or_else(|| {
                    let named = index.names.get(&(source.source, stem(name)))?;
                    pick(named, own_folder)
                })
                .or_else(|| {
                    let path = normalized("", name)?;
                    find_suffix(entries, index, source.source, &path, &source.path)
                })
        } else {
            index
                .names
                .get(&(source.source, stem(name)))
                .and_then(|candidates| pick(candidates, own_folder))
        };
        if found.is_some() {
            return found;
        }
    }
    let ranked: Vec<(u8, usize)> = index
        .titles
        .get(name)?
        .iter()
        .filter_map(|candidate| {
            Some((
                title_rank(entry.scope, entries[*candidate].scope)?,
                *candidate,
            ))
        })
        .collect();
    let best = ranked.iter().map(|(rank, _)| *rank).min()?;
    let nearest: Vec<usize> = ranked
        .iter()
        .filter(|(rank, _)| *rank == best)
        .map(|(_, candidate)| *candidate)
        .collect();
    let first = *nearest.first()?;
    // a general entry has no reason to prefer one project over another: no link at all
    let project = entries[first].scope.project();
    let split = nearest
        .iter()
        .any(|candidate| entries[*candidate].scope.project() != project);
    if best > 1 && entry.scope.project().is_none() && split {
        return None;
    }
    Some(first)
}

/// The entry a relative link names: a file of the same source below the file that links.
fn resolve_path(
    entries: &[&GraphEntry],
    index: &Index,
    from: usize,
    relative: &str,
) -> Option<usize> {
    let source = entries[from].source.as_ref()?;
    let path = normalized(folder(&source.path), relative)?;
    index
        .paths
        .get(&(source.source, path.clone()))
        .or_else(|| {
            index
                .folded_paths
                .get(&(source.source, path.to_lowercase()))
        })
        .copied()
}

/// The edges between `entries`; a link to one of `others`, the rest the reader sees, makes none.
#[must_use]
pub fn memory_edges(entries: &[GraphEntry], others: &[GraphEntry]) -> MemoryEdges {
    let known: Vec<&GraphEntry> = entries.iter().chain(others).collect();
    let index = Index::of(&known);
    let mut result = MemoryEdges::default();
    for (at, entry) in entries.iter().enumerate() {
        result.truncated |= entry.references.cut;
        let mut taken: HashSet<usize> = HashSet::new();
        let mut own = 0;
        for reference in &entry.references.references {
            let (target, kind) = match reference {
                Reference::Wiki(name) => {
                    (resolve_wiki(&known, &index, at, name), MemoryEdgeKind::Link)
                }
                Reference::Path(path) => {
                    (resolve_path(&known, &index, at, path), MemoryEdgeKind::Link)
                }
                Reference::Mention(id) => (index.ids.get(id).copied(), MemoryEdgeKind::Mention),
            };
            let Some(target) = target else {
                if kind == MemoryEdgeKind::Link {
                    result.unresolved += 1;
                }
                continue;
            };
            // the target is real but not drawn: no edge and no broken link
            if target >= entries.len() || target == at || !taken.insert(target) {
                continue;
            }
            if own >= GRAPH_EDGES_PER_ENTRY_MAX || result.edges.len() >= GRAPH_EDGES_MAX {
                result.truncated = true;
                continue;
            }
            own += 1;
            result.edges.push(MemoryEdge {
                from: entry.id,
                to: known[target].id,
                kind,
            });
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wiki(name: &str) -> Reference {
        Reference::Wiki(name.to_owned())
    }

    fn path(name: &str) -> Reference {
        Reference::Path(name.to_owned())
    }

    fn found(body: &str) -> Vec<Reference> {
        memory_references(body).references
    }

    const ID: &str = "0190a1b2-c3d4-7e5f-8a6b-7c8d9e0f1a2b";

    fn mention() -> Reference {
        Reference::Mention(Uuid::parse_str(ID).unwrap())
    }

    #[test]
    fn wiki_links_give_their_name_without_alias_or_heading() {
        assert_eq!(found("See [[Alpha]]."), [wiki("alpha")]);
        assert_eq!(found("[[ Beta | the label ]]"), [wiki("beta")]);
        assert_eq!(found("[[Gamma#Part two]]"), [wiki("gamma")]);
        assert_eq!(found("[[a]] and [[a]] and [[b]]"), [wiki("a"), wiki("b")]);
        assert_eq!(found("[[..\\Ref\\Next]]"), [wiki("../ref/next")]);
    }

    #[test]
    fn broken_wiki_links_give_nothing() {
        assert_eq!(found("[[]] [[ ]] [[#only]] [[|only]]"), []);
        assert_eq!(found("[[unclosed\nstill]]"), []);
        assert_eq!(found("[[unclosed"), []);
        let long = format!("[[{}]]", "a".repeat(TARGET_MAX + 1));
        assert_eq!(found(&long), []);
    }

    #[test]
    fn a_wiki_name_of_the_longest_size_still_counts() {
        let name = "a".repeat(TARGET_MAX);
        assert_eq!(found(&format!("[[{name}]]")), [wiki(&name)]);
    }

    #[test]
    fn markdown_links_to_md_files_give_a_relative_path() {
        assert_eq!(found("[a](notes/a.md)"), [path("notes/a.md")]);
        assert_eq!(found("[a](./a.MD#top)"), [path("./a.MD")]);
        assert_eq!(found("[a](a.md?x=1)"), [path("a.md")]);
        assert_eq!(found("[a](my%20note.md)"), [path("my note.md")]);
        assert_eq!(found("[a](<my note.md>)"), [path("my note.md")]);
        assert_eq!(found("[a](a.md \"the title\")"), [path("a.md")]);
        assert_eq!(found("[a](..\\up\\a.md)"), [path("../up/a.md")]);
        assert_eq!(found("[a [b]](c.md)"), [path("c.md")]);
    }

    #[test]
    fn other_markdown_targets_are_no_references() {
        for text in [
            "[a](https://x.dev/a.md)",
            "[a](mailto:a@b.md)",
            "[a](C:/docs/a.md)",
            "[a](/abs/a.md)",
            "[a](a.txt)",
            "[a](#top)",
            "[a](.md)",
            "![img](a.md)",
            "a](a.md)",
            "[a] (a.md)",
            "[a](a.md",
            "[a](a.md\nb)",
        ] {
            assert_eq!(found(text), [], "{text}");
        }
        let long = format!("[a]({}.md)", "d/".repeat(TARGET_MAX));
        assert_eq!(found(&long), []);
    }

    #[test]
    fn links_in_code_do_not_count() {
        assert_eq!(found("`[[a]]` and `[b](b.md)`"), []);
        assert_eq!(found("``[[a]] ` [[a]]`` [[b]]"), [wiki("b")]);
        assert_eq!(found("```\n[[a]]\n[b](b.md)\n```\n[[c]]"), [wiki("c")]);
        assert_eq!(found("~~~rust\n[[a]]\n~~~\n[[c]]"), [wiki("c")]);
        assert_eq!(found("  ```\n[[a]]\n  ```\n[[c]]"), [wiki("c")]);
        assert_eq!(found("````\n```\n[[a]]\n````\n[[c]]"), [wiki("c")]);
        assert_eq!(found("```\n[[a]]\n~~~\n[[b]]"), []);
    }

    #[test]
    fn what_is_no_fence_or_closed_span_does_not_hide_links() {
        assert_eq!(found("`one [[a]]"), [wiki("a")]);
        assert_eq!(found("`one` `two [[a]]"), [wiki("a")]);
        assert_eq!(found("``a` [[b]]"), [wiki("b")]);
        assert_eq!(found("```not a fence``` [[a]]"), [wiki("a")]);
        assert_eq!(found("    ```\n[[a]]"), [wiki("a")]);
        assert_eq!(found("``\n[[a]]"), [wiki("a")]);
    }

    #[test]
    fn ids_count_everywhere_even_in_code() {
        assert_eq!(found(&format!("see {ID}")), [mention()]);
        assert_eq!(found(&format!("see `{ID}`")), [mention()]);
        assert_eq!(found(&format!("```\n{ID}\n```")), [mention()]);
        assert_eq!(found(&ID.to_uppercase()), [mention()]);
        assert_eq!(found(&format!("({ID}), {ID}.")), [mention()]);
    }

    #[test]
    fn an_id_inside_a_longer_word_is_none() {
        assert_eq!(found(&format!("x{ID}")), []);
        assert_eq!(found(&format!("{ID}0")), []);
        assert_eq!(found(&format!("{ID}-1")), []);
        assert_eq!(found(&format!("1-{ID}")), []);
        assert_eq!(found("0190a1b2-c3d4-7e5f-8a6b-7c8d9e0f1a2"), []);
        assert_eq!(found("0190a1b2-c3d4-7e5f-8a6b-7c8d9e0f1a2g"), []);
    }

    #[test]
    fn links_come_before_mentions() {
        assert_eq!(
            found(&format!("{ID} [[a]]")),
            [wiki("a"), mention()],
            "a link first, then the mention"
        );
    }

    #[test]
    fn the_front_matter_name_is_read() {
        assert_eq!(
            memory_references("---\nname: Heredoc Quoting\n---\nText").name,
            Some(String::from("heredoc quoting"))
        );
        assert_eq!(memory_references("name: x\n").name, None);
        assert_eq!(memory_references("---\nname:\n---\n").name, None);
    }

    fn many(count: usize) -> String {
        (0..count)
            .map(|n| format!("[[n{n}]]"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn references_stop_just_above_the_cap() {
        let at = memory_references(&many(GRAPH_REFERENCES_PER_ENTRY_MAX));
        assert_eq!(at.references.len(), GRAPH_REFERENCES_PER_ENTRY_MAX);
        assert!(!at.cut);
        let over = memory_references(&many(GRAPH_REFERENCES_PER_ENTRY_MAX + 1));
        assert_eq!(over.references.len(), GRAPH_REFERENCES_PER_ENTRY_MAX);
        assert!(over.cut);
        assert_eq!(over.references[0], wiki("n0"));
        let again = memory_references(&format!("{} [[n0]]", many(GRAPH_REFERENCES_PER_ENTRY_MAX)));
        assert!(!again.cut, "a reference that is already there is no more");
    }

    #[test]
    fn hostile_text_is_read_in_one_pass() {
        // a pass that looks ahead again from every mark would not end for these
        let size = 256 * 1024;
        let mut texts = vec![
            "[[".repeat(size / 2),
            "[".repeat(size),
            "]".repeat(size),
            "[a](".repeat(size / 4),
            "`".repeat(size),
            "a0190a1b2-c3d4-7e5f-8a6b-7c8d9e0f1a2".repeat(size / 40),
            "-".repeat(size),
            format!("```\n{}", "x\n".repeat(size / 2)),
        ];
        let mut runs = String::new();
        let mut length = 1;
        while runs.len() < size {
            runs.push_str(&"`".repeat(length));
            runs.push(' ');
            length += 1;
        }
        texts.push(runs);
        for text in &texts {
            let _ = memory_references(text);
        }
    }

    fn id(n: u128) -> Id<MemoryEntry> {
        Id::from_uuid(Uuid::from_u128(n))
    }

    fn entry(n: u128, title: &str, file: Option<(u128, &str)>, body: &str) -> GraphEntry {
        GraphEntry {
            id: id(n),
            scope: MemoryScope::Global,
            title: title.to_owned(),
            source: file.map(|(source, path)| GraphSource {
                source: Id::from_uuid(Uuid::from_u128(source)),
                path: path.to_owned(),
            }),
            references: memory_references(body),
        }
    }

    fn links(entries: &[GraphEntry]) -> Vec<(u128, u128, MemoryEdgeKind)> {
        links_among(entries, &[])
    }

    fn links_among(
        entries: &[GraphEntry],
        others: &[GraphEntry],
    ) -> Vec<(u128, u128, MemoryEdgeKind)> {
        memory_edges(entries, others)
            .edges
            .iter()
            .map(|edge| {
                (
                    edge.from.as_uuid().as_u128(),
                    edge.to.as_uuid().as_u128(),
                    edge.kind,
                )
            })
            .collect()
    }

    use MemoryEdgeKind::{Link, Mention};

    #[test]
    fn a_wiki_link_finds_a_file_of_its_source_by_stem_or_name() {
        let entries = [
            entry(1, "One", Some((9, "one.md")), "[[two]] [[Other Name]]"),
            entry(2, "Two", Some((9, "notes/Two.md")), ""),
            entry(
                3,
                "Three",
                Some((9, "three.md")),
                "---\nname: other name\n---\n",
            ),
        ];
        assert_eq!(links(&entries), [(1, 2, Link), (1, 3, Link)]);
    }

    #[test]
    fn a_stem_of_another_source_is_no_target_but_a_title_is() {
        let entries = [
            entry(1, "One", Some((9, "one.md")), "[[two]] [[the third]]"),
            entry(2, "Second", Some((8, "two.md")), ""),
            entry(3, "The Third", None, ""),
        ];
        let edges = memory_edges(&entries, &[]);
        // the title is no stem, so `two` of another source stays unresolved
        assert_eq!(
            edges.edges,
            [MemoryEdge {
                from: id(1),
                to: id(3),
                kind: Link
            }]
        );
        assert_eq!(edges.unresolved, 1);
    }

    #[test]
    fn an_entry_without_a_file_links_by_title_only() {
        let entries = [
            entry(1, "One", None, "[[two]] [[Three]]"),
            entry(2, "Second", Some((9, "two.md")), ""),
            entry(3, "three", None, ""),
        ];
        let edges = memory_edges(&entries, &[]);
        assert_eq!(links(&entries), [(1, 3, Link)]);
        assert_eq!(edges.unresolved, 1);
    }

    #[test]
    fn a_stem_wins_over_a_title_and_the_same_folder_wins_among_stems() {
        let entries = [
            entry(1, "One", Some((9, "b/one.md")), "[[note]]"),
            entry(2, "Note", None, ""),
            entry(3, "Other", Some((9, "a/note.md")), ""),
            entry(4, "Near", Some((9, "b/note.md")), ""),
        ];
        assert_eq!(links(&entries), [(1, 4, Link)]);
    }

    #[test]
    fn a_qualified_wiki_link_names_a_path_not_a_stem_of_its_own_folder() {
        let entries = [
            entry(1, "One", Some((9, "b/one.md")), "[[a/note]] [[a/Note.md]]"),
            entry(2, "Far", Some((9, "a/note.md")), ""),
            entry(3, "Near", Some((9, "b/note.md")), ""),
        ];
        assert_eq!(links(&entries), [(1, 2, Link)]);
        let missing = [
            entry(1, "One", Some((9, "b/one.md")), "[[c/note]]"),
            entry(3, "Near", Some((9, "b/note.md")), ""),
        ];
        let edges = memory_edges(&missing, &[]);
        assert_eq!(edges.edges, [], "no bare stem stands in for a path");
        assert_eq!(edges.unresolved, 1);
    }

    #[test]
    fn relative_wiki_links_start_at_the_folder_of_the_file_that_links() {
        let entries = [
            entry(
                1,
                "One",
                Some((9, "guide/start.md")),
                "[[../ref/next]] [[./setup]] [[../nowhere]] [[./sub/deep]] [[..\\ref\\Next]]",
            ),
            entry(2, "Setup", Some((9, "guide/setup.md")), ""),
            entry(3, "Next", Some((9, "ref/next.md")), ""),
            entry(4, "Decoy", Some((9, "x/nowhere.md")), ""),
            entry(5, "Decoy setup", Some((9, "ref/setup.md")), ""),
            entry(6, "Deep", Some((9, "guide/sub/deep.md")), ""),
            entry(7, "Decoy deep", Some((9, "deep.md")), ""),
        ];
        let edges = memory_edges(&entries, &[]);
        assert_eq!(
            links(&entries),
            [(1, 3, Link), (1, 2, Link), (1, 6, Link)],
            "a backslash is a slash"
        );
        assert_eq!(
            edges.unresolved, 1,
            "a dotted name never falls back to a stem"
        );
    }

    #[test]
    fn a_dotted_name_that_climbs_out_or_names_a_folder_is_unresolved() {
        let entries = [
            entry(
                1,
                "One",
                Some((9, "guide/start.md")),
                "[[../../x]] [[./]] [[../]] [[sub/.]] [[sub/..]]",
            ),
            entry(2, "X", Some((9, "x.md")), ""),
            entry(3, "Sub", Some((9, "guide/sub.md")), ""),
        ];
        let edges = memory_edges(&entries, &[]);
        assert_eq!(edges.edges, []);
        assert_eq!(edges.unresolved, 5);
    }

    #[test]
    fn an_exact_front_matter_name_wins_over_the_end_of_a_path() {
        let named = "---
name: api/auth
---
";
        let entries = [
            entry(1, "One", Some((9, "top.md")), "[[api/auth]]"),
            entry(2, "Suffix", Some((9, "docs/api/auth.md")), ""),
            entry(3, "Named", Some((9, "x/two.md")), named),
        ];
        assert_eq!(links(&entries), [(1, 3, Link)]);
    }

    #[test]
    fn equal_ends_of_paths_go_to_the_nearest_then_the_shortest_then_the_path_order() {
        let entries = [
            entry(1, "One", Some((9, "docs/b/one.md")), "[[guide/setup]]"),
            entry(2, "Far", Some((9, "docs/a/guide/setup.md")), ""),
            entry(3, "Near", Some((9, "docs/b/x/guide/setup.md")), ""),
            entry(4, "Nearer", Some((9, "docs/b/guide/setup.md")), ""),
        ];
        assert_eq!(links(&entries), [(1, 4, Link)]);
        let apart = [
            entry(1, "One", Some((9, "top.md")), "[[guide/setup]]"),
            entry(2, "Long", Some((9, "zzz/yyy/guide/setup.md")), ""),
            entry(3, "Later", Some((9, "b/guide/setup.md")), ""),
            entry(4, "First", Some((9, "a/guide/setup.md")), ""),
        ];
        assert_eq!(links(&apart), [(1, 4, Link)], "shortest, then path order");
    }

    #[test]
    fn a_partial_path_matches_the_end_of_a_path_and_prefers_the_nearest() {
        let entries = [
            entry(
                1,
                "One",
                Some((9, "docs/b/one.md")),
                "[[guide/setup]] [[guide/other.md]] [[ide/setup]]",
            ),
            entry(2, "Far", Some((9, "docs/a/guide/setup.md")), ""),
            entry(3, "Near", Some((9, "docs/b/guide/setup.md")), ""),
            entry(4, "Other", Some((9, "docs/a/guide/other.md")), ""),
            entry(5, "Root", Some((9, "top.md")), "[[docs/b/guide/setup]]"),
        ];
        let edges = memory_edges(&entries, &[]);
        assert_eq!(
            links(&entries),
            [(1, 3, Link), (1, 4, Link), (5, 3, Link)],
            "the end of a path counts whole folder names, nearest first"
        );
        assert_eq!(edges.unresolved, 1, "`ide/setup` is no end of a path");
    }

    #[test]
    fn a_general_entry_links_no_title_that_several_projects_share() {
        let scope = |n: u128| MemoryScope::Project(Id::from_uuid(Uuid::from_u128(n)));
        let titled = |n: u128, at: MemoryScope| {
            let mut each = entry(n, "Deploy", None, "");
            each.scope = at;
            each
        };
        let one = entry(1, "One", None, "[[deploy]]");
        let two_projects = [one.clone(), titled(2, scope(71)), titled(3, scope(72))];
        let edges = memory_edges(&two_projects, &[]);
        assert_eq!(edges.edges, []);
        assert_eq!(edges.unresolved, 1);
        let one_project = [one.clone(), titled(2, scope(71)), titled(3, scope(71))];
        assert_eq!(links(&one_project), [(1, 2, Link)]);
        let with_general = [
            one,
            titled(2, scope(71)),
            titled(3, scope(72)),
            titled(4, MemoryScope::Global),
        ];
        assert_eq!(links(&with_general), [(1, 4, Link)]);
    }

    #[test]
    fn a_front_matter_name_with_a_slash_or_an_extension_is_matched() {
        let entries = [
            entry(
                1,
                "One",
                Some((9, "one.md")),
                "[[api/auth]] [[setup.md]] [[Setup]]",
            ),
            entry(
                2,
                "Two",
                Some((9, "x/two.md")),
                "---
name: API/Auth
---
",
            ),
            entry(
                3,
                "Three",
                Some((9, "y/three.md")),
                "---
name: setup.md
---
",
            ),
        ];
        assert_eq!(links(&entries), [(1, 2, Link), (1, 3, Link)]);
    }

    #[test]
    fn a_link_to_an_entry_outside_the_graph_is_no_edge_and_no_title_match() {
        let drawn = [
            entry(
                1,
                "One",
                Some((9, "docs/one.md")),
                "[[two]] [a](three.md) [[four]]",
            ),
            entry(2, "Two", None, ""),
        ];
        let others = [
            entry(3, "Archived", Some((9, "docs/two.md")), ""),
            entry(4, "Other", Some((9, "docs/three.md")), ""),
        ];
        let edges = memory_edges(&drawn, &others);
        assert_eq!(
            edges.edges,
            [],
            "the archived file is the target, not the title"
        );
        assert_eq!(edges.unresolved, 1, "only [[four]] has no target at all");
        assert_eq!(links_among(&drawn, &others), []);
        let alone = memory_edges(&drawn, &[]);
        assert_eq!(
            alone.edges.len(),
            1,
            "without the others the title would match"
        );
    }

    #[test]
    fn an_id_of_an_entry_outside_the_graph_makes_no_edge() {
        let body = Uuid::from_u128(2).to_string();
        let drawn = [entry(1, "One", None, &body)];
        let others = [entry(2, "Two", None, "")];
        assert_eq!(links_among(&drawn, &others), []);
    }

    #[test]
    fn a_title_never_links_into_another_project() {
        let scope = |n: u128| MemoryScope::Project(Id::from_uuid(Uuid::from_u128(n)));
        let mut one = entry(1, "One", None, "[[deploy]] [[shared]]");
        one.scope = scope(70);
        let mut elsewhere = entry(2, "Deploy", None, "");
        elsewhere.scope = scope(71);
        let mut global = entry(3, "Shared", None, "");
        global.scope = MemoryScope::Global;
        let mut board = entry(4, "Shared", None, "");
        board.scope = MemoryScope::Board {
            project: Id::from_uuid(Uuid::from_u128(70)),
            board: Id::from_uuid(Uuid::from_u128(5)),
        };
        let entries = [one, elsewhere, global, board];
        let edges = memory_edges(&entries, &[]);
        assert_eq!(edges.unresolved, 1, "deploy of project 71 is out of reach");
        assert_eq!(links(&entries), [(1, 4, Link)], "own project before global");
    }

    #[test]
    fn a_title_in_the_same_scope_wins() {
        let project = MemoryScope::Project(Id::from_uuid(Uuid::from_u128(77)));
        let mut one = entry(1, "One", None, "[[shared]]");
        one.scope = project;
        let mut near = entry(3, "Shared", None, "");
        near.scope = project;
        let entries = [one, entry(2, "Shared", None, ""), near];
        assert_eq!(links(&entries), [(1, 3, Link)]);
    }

    #[test]
    fn a_path_link_resolves_below_the_file_that_links() {
        let entries = [
            entry(
                1,
                "One",
                Some((9, "docs/guide/one.md")),
                "[a](two.md) [b](../three.md#x) [c](./sub/four.md) [d](../../../out.md) [e](nope.md)",
            ),
            entry(2, "Two", Some((9, "docs/guide/two.md")), ""),
            entry(3, "Three", Some((9, "docs/three.md")), ""),
            entry(4, "Four", Some((9, "docs/guide/sub/four.md")), ""),
        ];
        let edges = memory_edges(&entries, &[]);
        assert_eq!(links(&entries), [(1, 2, Link), (1, 3, Link), (1, 4, Link)]);
        assert_eq!(edges.unresolved, 2);
    }

    #[test]
    fn a_path_link_matches_letters_of_another_case_and_never_another_source() {
        let entries = [
            entry(1, "One", Some((9, "one.md")), "[a](Two.MD) [b](three.md)"),
            entry(2, "Two", Some((9, "two.md")), ""),
            entry(3, "Three", Some((8, "three.md")), ""),
        ];
        assert_eq!(links(&entries), [(1, 2, Link)]);
        let exact = [
            entry(1, "One", Some((9, "one.md")), "[a](Two.md)"),
            entry(2, "Lower", Some((9, "two.md")), ""),
            entry(3, "Exact", Some((9, "Two.md")), ""),
        ];
        assert_eq!(links(&exact), [(1, 3, Link)]);
    }

    #[test]
    fn a_path_link_of_an_entry_without_a_file_is_unresolved() {
        let entries = [
            entry(1, "One", None, "[a](two.md)"),
            entry(2, "Two", Some((9, "two.md")), ""),
        ];
        let edges = memory_edges(&entries, &[]);
        assert_eq!(edges.edges, []);
        assert_eq!(edges.unresolved, 1);
    }

    #[test]
    fn ids_make_mentions_and_unknown_ids_are_ignored() {
        let other = Uuid::from_u128(2);
        let body = format!("{other} {ID} {}", Uuid::from_u128(1));
        let entries = [entry(1, "One", None, &body), entry(2, "Two", None, "")];
        let edges = memory_edges(&entries, &[]);
        assert_eq!(links(&entries), [(1, 2, Mention)]);
        assert_eq!(edges.unresolved, 0, "an id that names no entry is no link");
    }

    #[test]
    fn self_links_and_duplicates_are_dropped_and_a_link_beats_a_mention() {
        let two = Uuid::from_u128(2);
        let body = format!("{two} [[Two]] [[two]] [[One]] {}", Uuid::from_u128(1));
        let entries = [
            entry(1, "One", None, &body),
            entry(2, "Two", None, "[[one]]"),
        ];
        let edges = memory_edges(&entries, &[]);
        assert_eq!(links(&entries), [(1, 2, Link), (2, 1, Link)]);
        assert_eq!(edges.unresolved, 0);
        assert!(!edges.truncated);
    }

    #[test]
    fn unresolved_links_are_counted_once_per_distinct_link() {
        let entries = [entry(1, "One", None, "[[a]] [[a]] [[b]] [c](c.md)")];
        assert_eq!(memory_edges(&entries, &[]).unresolved, 3);
    }

    fn crowd(nodes: u128, linking: u128, per_entry: u128) -> Vec<GraphEntry> {
        (1..=nodes)
            .map(|n| {
                let body = if n <= linking {
                    (1..=nodes)
                        .filter(|other| *other != n)
                        .take(usize::try_from(per_entry).unwrap())
                        .map(|other| Uuid::from_u128(other).to_string())
                        .collect::<Vec<_>>()
                        .join(" ")
                } else {
                    String::new()
                };
                entry(n, &format!("T{n}"), None, &body)
            })
            .collect()
    }

    #[test]
    fn an_entry_keeps_at_most_the_edges_of_its_cap() {
        let per = u128::try_from(GRAPH_EDGES_PER_ENTRY_MAX).unwrap();
        let at = memory_edges(&crowd(per + 1, 1, per), &[]);
        assert_eq!(at.edges.len(), GRAPH_EDGES_PER_ENTRY_MAX);
        assert!(!at.truncated);
        let over = memory_edges(&crowd(per + 2, 1, per + 1), &[]);
        assert_eq!(over.edges.len(), GRAPH_EDGES_PER_ENTRY_MAX);
        assert!(over.truncated);
        assert_eq!(over.edges[0].to, id(2), "the first references stay");
    }

    #[test]
    fn a_graph_keeps_at_most_the_edges_of_its_cap() {
        let per = u128::try_from(GRAPH_EDGES_PER_ENTRY_MAX).unwrap();
        let entries_at_cap = u128::try_from(GRAPH_EDGES_MAX).unwrap() / per;
        let at = memory_edges(&crowd(per + 1, entries_at_cap, per), &[]);
        assert_eq!(at.edges.len(), GRAPH_EDGES_MAX);
        assert!(!at.truncated);
        let over = memory_edges(&crowd(per + 1, entries_at_cap + 1, per), &[]);
        assert_eq!(over.edges.len(), GRAPH_EDGES_MAX);
        assert!(over.truncated);
    }

    #[test]
    fn references_cut_from_a_body_mark_the_graph_truncated() {
        let entries = [entry(
            1,
            "One",
            None,
            &many(GRAPH_REFERENCES_PER_ENTRY_MAX + 1),
        )];
        let edges = memory_edges(&entries, &[]);
        assert!(edges.truncated);
        assert_eq!(edges.unresolved, 1000);
    }
}
