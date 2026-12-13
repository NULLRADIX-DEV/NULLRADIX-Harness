//! Memory discovery: sources found on their own and the `@path` imports of `CLAUDE.md` files.

use std::collections::{BTreeMap, BTreeSet};

use strum::{EnumString, IntoStaticStr};

use crate::memory_source::{is_absolute, is_separator, source_path, source_path_key};

/// Hops an `@path` import is followed from a `CLAUDE.md` file, as Claude Code does.
pub const IMPORT_DEPTH_MAX: usize = 5;
/// Imports taken from one file.
pub const IMPORTS_PER_FILE_MAX: usize = 64;
/// Longest `@path` token in characters.
pub const IMPORT_TOKEN_MAX: usize = 1024;
/// Discovered sources of General or of one project.
pub const DISCOVERED_PER_AREA_MAX: usize = 200;
/// Folder levels below a repository searched for `CLAUDE.md` files.
pub const FIND_DEPTH_MAX: usize = 8;
/// `CLAUDE.md` files taken from one repository.
pub const FIND_FILES_MAX: usize = 100;
/// Directory entries looked at in one repository.
pub const FIND_ENTRIES_MAX: usize = 50_000;
/// Folders a search for `CLAUDE.md` files never enters; names match in any letter case.
pub const FIND_SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    "vendor",
    ".venv",
    "venv",
    "__pycache__",
    ".next",
    ".gradle",
    "obj",
    ".worktrees",
];
/// Folders a search for `CLAUDE.md` files never enters, by their path below the repository.
pub const FIND_SKIP_PATHS: &[&str] = &[".claude/worktrees"];

/// Where a discovered source comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum DiscoveryOrigin {
    /// The `CLAUDE.md` of the Claude Code folder, for General.
    UserClaudeMd,
    /// A `CLAUDE.md` inside a repository of the project.
    RepositoryClaudeMd,
    /// A file an `@path` import of another file names.
    Import,
    /// The `memory` folder Claude Code keeps for the project folder.
    ClaudeMemory,
    /// The `.remember` folder of a repository.
    Remember,
    /// The `skills` folder of the Claude Code folder or of a repository.
    Skills,
}

impl DiscoveryOrigin {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        text.parse().ok()
    }
}

/// What the person and the last discovery decided about one discovered source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredSource {
    pub origin: DiscoveryOrigin,
    /// The file whose `@path` import named this one.
    pub from: Option<String>,
    /// The person switched the source off; only the person changes it.
    pub off: bool,
    /// The last discovery found it; false once its file or folder is gone.
    pub found: bool,
    /// The areas the source counts for: a project key each, an empty text for General.
    pub areas: BTreeSet<String>,
    /// Projects whose files lead to it from outside their folders, until the person approves.
    pub pending: BTreeSet<String>,
    /// Projects the person approved an outside import for; it stays approved.
    pub approved: BTreeSet<String>,
}

impl DiscoveredSource {
    /// Whether the source's files count: found, not switched off, and some area counts it.
    #[must_use]
    pub fn active(&self) -> bool {
        self.found && !self.off && !self.areas.is_empty()
    }
}

/// What a discovery found about one source.
#[derive(Debug, Clone)]
pub struct DiscoveryFinding<'a> {
    pub path: &'a str,
    pub origin: DiscoveryOrigin,
    pub from: Option<&'a str>,
    /// Areas that want it from inside their own folders.
    pub inside: BTreeSet<String>,
    /// Projects that want it from outside their folders.
    pub outside: BTreeSet<String>,
}

/// The areas a source counts for and the projects waiting for approval, by what is approved.
#[must_use]
pub fn judge_areas(
    approved: &BTreeSet<String>,
    inside: &BTreeSet<String>,
    outside: &BTreeSet<String>,
) -> (BTreeSet<String>, BTreeSet<String>) {
    let areas = inside
        .iter()
        .chain(outside.iter().filter(|area| approved.contains(*area)))
        .cloned()
        .collect();
    let pending = outside.difference(approved).cloned().collect();
    (areas, pending)
}

/// The key of a path in one spelling, whichever separators it comes with.
#[must_use]
pub fn path_key(path: &str) -> String {
    source_path(path).map_or_else(|_| source_path_key(path), |path| source_path_key(&path))
}

/// The discovered sources by the key of their path ([`path_key`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiscoveryState {
    sources: BTreeMap<String, DiscoveredSource>,
}

impl DiscoveryState {
    #[must_use]
    pub fn from_sources(sources: BTreeMap<String, DiscoveredSource>) -> Self {
        Self { sources }
    }

    #[must_use]
    pub const fn sources(&self) -> &BTreeMap<String, DiscoveredSource> {
        &self.sources
    }

    #[must_use]
    pub fn get(&self, path: &str) -> Option<&DiscoveredSource> {
        self.sources.get(&path_key(path))
    }

    /// Whether the files of `path` count; a path discovery never found counts.
    #[must_use]
    pub fn active(&self, path: &str) -> bool {
        self.get(path).is_none_or(DiscoveredSource::active)
    }

    /// A source was found; a new one that no area wants from inside starts off.
    pub fn found(&mut self, finding: DiscoveryFinding<'_>) {
        let DiscoveryFinding {
            path,
            origin,
            from,
            inside,
            outside,
        } = finding;
        let key = path_key(path);
        let approved = self
            .sources
            .get(&key)
            .map_or_else(BTreeSet::new, |known| known.approved.clone());
        let (areas, pending) = judge_areas(&approved, &inside, &outside);
        // a new source that no area wants from inside waits for the person
        let entry = self.sources.entry(key).or_insert_with(|| DiscoveredSource {
            origin,
            from: None,
            off: areas.is_empty(),
            found: true,
            areas: BTreeSet::new(),
            pending: BTreeSet::new(),
            approved: BTreeSet::new(),
        });
        entry.origin = origin;
        entry.from = from.map(str::to_owned);
        entry.found = true;
        entry.areas = areas;
        entry.pending = pending;
    }

    /// A discovery that saw everything of the area did not find `path`; false when unknown.
    pub fn missing(&mut self, path: &str) -> bool {
        match self.sources.get_mut(&path_key(path)) {
            Some(entry) => {
                entry.found = false;
                true
            }
            None => false,
        }
    }

    /// Drops `path`; the switch the person set goes with it.
    pub fn forget(&mut self, path: &str) -> bool {
        self.sources.remove(&path_key(path)).is_some()
    }

    /// The person's switch, approving the `approve` projects (all if none) on; false if unknown.
    pub fn switch(&mut self, path: &str, on: bool, approve: Option<&BTreeSet<String>>) -> bool {
        match self.sources.get_mut(&path_key(path)) {
            Some(entry) => {
                entry.off = !on;
                if on {
                    let shown = |area: &String| approve.is_none_or(|only| only.contains(area));
                    let (taken, left) = std::mem::take(&mut entry.pending)
                        .into_iter()
                        .partition(shown);
                    entry.pending = left;
                    entry.approved.extend::<BTreeSet<String>>(taken);
                }
                true
            }
            None => false,
        }
    }
}

/// Claude Code's folder name for a project; a long path it may hash is not checked here.
#[must_use]
pub fn claude_folder_name(path: &str) -> String {
    let mut name = String::with_capacity(path.len());
    for letter in path.chars() {
        if letter.is_ascii_alphanumeric() {
            name.push(letter);
        } else {
            // a character beyond the first plane counts twice, as in the UTF-16 text Claude reads
            (0..letter.len_utf16()).for_each(|_| name.push('-'));
        }
    }
    name
}

/// The line without what stands between backticks.
fn outside_code_spans(line: &str) -> String {
    line.split('`').step_by(2).collect::<Vec<_>>().join(" ")
}

/// The `@path` imports of a file ending in `.md`, in order, without duplicates and bounded.
#[must_use]
pub fn import_targets(text: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut fence = false;
    for line in text.lines() {
        let start = line.trim_start();
        if start.starts_with("```") || start.starts_with("~~~") {
            fence = !fence;
            continue;
        }
        if fence {
            continue;
        }
        for token in outside_code_spans(line).split_whitespace() {
            let Some(path) = import_token(token) else {
                continue;
            };
            if !found.iter().any(|known| known == path) {
                found.push(path.to_owned());
            }
            if found.len() >= IMPORTS_PER_FILE_MAX {
                return found;
            }
        }
    }
    found
}

fn ends_in_markdown(path: &str) -> bool {
    path.len()
        .checked_sub(3)
        .and_then(|at| path.get(at..))
        .is_some_and(|end| end.eq_ignore_ascii_case(".md"))
}

/// The path of a token that starts with `@` and names a Markdown file.
fn import_token(token: &str) -> Option<&str> {
    let path = token.strip_prefix('@')?;
    let path = path.trim_end_matches([',', ';', ':', '!', '?', ')', ']', '}', '"', '\'']);
    // a sentence dot after the file name
    let path = path
        .strip_suffix('.')
        .filter(|rest| ends_in_markdown(rest))
        .unwrap_or(path);
    let own_home = !path.starts_with('~') || path.starts_with("~/");
    let fits = path.len() > 3 && path.chars().count() <= IMPORT_TOKEN_MAX;
    (ends_in_markdown(path) && fits && own_home && !path.chars().any(char::is_control))
        .then_some(path)
}

/// The absolute path an import names, below the folder of its importer or `~/` for `home`.
#[must_use]
pub fn resolve_import(base_dir: &str, target: &str, home: Option<&str>) -> Option<String> {
    let joined = if let Some(rest) = target.strip_prefix("~/") {
        format!("{}/{rest}", home?)
    } else if is_absolute(target) {
        target.to_owned()
    } else {
        format!("{base_dir}/{target}")
    };
    if joined.starts_with("//") || joined.starts_with("\\\\") {
        return None;
    }
    source_path(&lexical(&joined)?).ok()
}

/// The path without `.` and `..` names; none when `..` leaves the root.
fn lexical(path: &str) -> Option<String> {
    let (root, rest) = match path.as_bytes() {
        [drive, b':', separator, ..]
            if drive.is_ascii_alphabetic() && is_separator(*separator as char) =>
        {
            (&path[..2], &path[3..])
        }
        _ => ("", path),
    };
    let mut names: Vec<&str> = Vec::new();
    for name in rest.split(is_separator) {
        match name {
            "" | "." => {}
            ".." => {
                names.pop()?;
            }
            other => names.push(other),
        }
    }
    Some(format!("{root}/{}", names.join("/")))
}

/// The folder part of `path`; `/` for a file directly below the root.
#[must_use]
pub fn parent_folder(path: &str) -> String {
    match path.rfind(is_separator) {
        Some(0) => String::from("/"),
        Some(at) if path[..at].ends_with(':') => path[..=at].to_owned(),
        Some(at) => path[..at].to_owned(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_folder_names_replace_every_other_character_with_a_dash() {
        assert_eq!(
            claude_folder_name("C:\\Users\\ann\\repos\\My App"),
            "C--Users-ann-repos-My-App"
        );
        assert_eq!(
            claude_folder_name("/home/ann/.cfg/x_y"),
            "-home-ann--cfg-x-y"
        );
        assert_eq!(claude_folder_name("/a/\u{e4}"), "-a--");
        assert_eq!(claude_folder_name("/a/\u{1f600}"), "-a---");
    }

    #[test]
    fn imports_are_markdown_tokens_after_a_space_or_the_line_start() {
        let text =
            "See @docs/a.md and @./b.MD.\n@~/c.md, then @d.md)\nmail me@x.md or @todo or @e.txt\n";
        assert_eq!(
            import_targets(text),
            ["docs/a.md", "./b.MD", "~/c.md", "d.md"]
        );
    }

    #[test]
    fn imports_in_code_are_left_out() {
        let text = "```\n@fenced.md\n```\n~~~\n@tilde.md\n~~~\nA `@span.md` and @real.md\n";
        assert_eq!(import_targets(text), ["real.md"]);
    }

    #[test]
    fn imports_are_unique_and_bounded() {
        assert_eq!(import_targets("@a.md @a.md @b.md"), ["a.md", "b.md"]);
        let many = (0..IMPORTS_PER_FILE_MAX + 10)
            .map(|n| format!("@f{n}.md"))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(import_targets(&many).len(), IMPORTS_PER_FILE_MAX);
        let long = format!("@{}.md", "a".repeat(IMPORT_TOKEN_MAX));
        assert_eq!(import_targets(&long), Vec::<String>::new());
        let fits = format!("@{}.md", "a".repeat(IMPORT_TOKEN_MAX - 3));
        assert_eq!(import_targets(&fits).len(), 1);
    }

    #[test]
    fn a_home_of_another_user_is_no_import() {
        assert_eq!(import_targets("@~bob/x.md"), Vec::<String>::new());
        assert_eq!(import_targets("@~/x.md"), ["~/x.md"]);
    }

    #[test]
    fn imports_resolve_against_the_folder_of_the_importer() {
        let home = Some("/home/ann");
        let resolve = |base: &str, target: &str| resolve_import(base, target, home);
        assert_eq!(
            resolve("/repo/sub", "a.md").as_deref(),
            Some("/repo/sub/a.md")
        );
        assert_eq!(
            resolve("/repo/sub", "../b.md").as_deref(),
            Some("/repo/b.md")
        );
        assert_eq!(
            resolve("/repo", "../doc/./c.md").as_deref(),
            Some("/doc/c.md")
        );
        assert_eq!(
            resolve("/repo", "~/d.md").as_deref(),
            Some("/home/ann/d.md")
        );
        assert_eq!(resolve("/repo", "/etc/e.md").as_deref(), Some("/etc/e.md"));
        assert_eq!(resolve("/", "../x.md"), None);
        assert_eq!(resolve("/repo", "../../../x.md"), None);
        assert_eq!(resolve_import("/repo", "~/d.md", None), None);
    }

    #[test]
    fn drive_paths_resolve_in_one_spelling() {
        assert_eq!(
            resolve_import("c:\\work\\app", "..\\doc\\a.md", None).as_deref(),
            Some("C:\\work\\doc\\a.md")
        );
        assert_eq!(resolve_import("C:\\a", "..\\..\\x.md", None), None);
    }

    #[test]
    fn network_and_device_imports_are_refused() {
        for target in [
            "//host/share/a.md",
            "\\\\host\\share\\a.md",
            "\\\\?\\C:\\a.md",
        ] {
            assert_eq!(resolve_import("/repo", target, None), None, "{target}");
        }
    }

    #[test]
    fn parent_folders() {
        assert_eq!(parent_folder("/a/b.md"), "/a");
        assert_eq!(parent_folder("/b.md"), "/");
        assert_eq!(parent_folder("C:\\a\\b.md"), "C:\\a");
        assert_eq!(parent_folder("C:\\b.md"), "C:\\");
    }

    fn areas(keys: &[&str]) -> BTreeSet<String> {
        keys.iter().map(|key| (*key).to_owned()).collect()
    }

    fn finding<'a>(
        path: &'a str,
        origin: DiscoveryOrigin,
        from: Option<&'a str>,
        inside: &[&str],
        outside: &[&str],
    ) -> DiscoveryFinding<'a> {
        DiscoveryFinding {
            path,
            origin,
            from,
            inside: areas(inside),
            outside: areas(outside),
        }
    }

    fn state_with(path: &str) -> DiscoveryState {
        let mut state = DiscoveryState::default();
        state.found(finding(
            path,
            DiscoveryOrigin::RepositoryClaudeMd,
            None,
            &["ARC"],
            &[],
        ));
        state
    }

    #[test]
    fn a_switch_the_person_set_survives_the_next_discovery() {
        let mut state = state_with("/r/CLAUDE.md");
        assert!(state.switch("/r/CLAUDE.md", false, None));
        assert!(!state.active("/r/CLAUDE.md"));
        state.found(finding(
            "/r/CLAUDE.md",
            DiscoveryOrigin::Import,
            Some("/r/X.md"),
            &["ARC"],
            &[],
        ));
        let kept = state.get("/r/CLAUDE.md").unwrap();
        assert!(kept.off && kept.found);
        assert_eq!(kept.origin, DiscoveryOrigin::Import);
        assert_eq!(kept.from.as_deref(), Some("/r/X.md"));
        assert!(!state.active("/r/CLAUDE.md"));
        assert!(state.switch("/r/CLAUDE.md", true, None));
        assert!(state.active("/r/CLAUDE.md"));
    }

    #[test]
    fn a_missing_source_counts_again_once_found() {
        let mut state = state_with("C:\\r\\CLAUDE.md");
        assert!(state.missing("C:\\r\\claude.md"));
        assert!(!state.active("C:\\r\\CLAUDE.md"));
        state.found(finding(
            "C:\\r\\CLAUDE.md",
            DiscoveryOrigin::RepositoryClaudeMd,
            None,
            &["ARC"],
            &[],
        ));
        assert!(state.active("C:\\r\\CLAUDE.md"));
    }

    #[test]
    fn a_source_only_outside_its_projects_starts_off_and_waits_for_approval() {
        let mut state = DiscoveryState::default();
        state.found(finding(
            "/doc/R.md",
            DiscoveryOrigin::Import,
            None,
            &[],
            &["ARC"],
        ));
        let first = state.get("/doc/R.md").unwrap();
        assert!(first.off && first.areas.is_empty());
        assert_eq!(first.pending, areas(&["ARC"]));
        // switching on approves the waiting project once and for all
        assert!(state.switch("/doc/R.md", true, None));
        let on = state.get("/doc/R.md").unwrap();
        assert!(!on.off && on.pending.is_empty());
        assert_eq!(on.approved, areas(&["ARC"]));
        state.found(finding(
            "/doc/R.md",
            DiscoveryOrigin::Import,
            None,
            &[],
            &["ARC"],
        ));
        let kept = state.get("/doc/R.md").unwrap();
        assert!(!kept.off && kept.pending.is_empty());
        assert_eq!(kept.areas, areas(&["ARC"]));
    }

    #[test]
    fn a_source_no_area_counts_is_not_active_even_when_it_is_on() {
        let mut state = state_with("/a/x.md");
        state.found(finding(
            "/a/x.md",
            DiscoveryOrigin::Import,
            None,
            &["ARC"],
            &[],
        ));
        assert!(state.active("/a/x.md"));
        // the area stops wanting it while another project waits for approval
        state.found(finding(
            "/a/x.md",
            DiscoveryOrigin::Import,
            None,
            &[],
            &["BRA"],
        ));
        let known = state.get("/a/x.md").unwrap();
        assert!(!known.off && known.areas.is_empty());
        assert!(!state.active("/a/x.md"));
        // the approval brings it back for that project
        assert!(state.switch("/a/x.md", true, None));
        state.found(finding(
            "/a/x.md",
            DiscoveryOrigin::Import,
            None,
            &[],
            &["BRA"],
        ));
        assert!(state.active("/a/x.md"));
        assert_eq!(state.get("/a/x.md").unwrap().areas, areas(&["BRA"]));
    }

    #[test]
    fn a_switch_on_approves_only_the_projects_the_person_saw() {
        let mut state = state_with("/doc/R.md");
        state.found(finding(
            "/doc/R.md",
            DiscoveryOrigin::Import,
            None,
            &[],
            &["ARC", "BRA"],
        ));
        assert!(state.switch("/doc/R.md", true, Some(&areas(&["ARC"]))));
        let known = state.get("/doc/R.md").unwrap();
        assert_eq!(known.approved, areas(&["ARC"]));
        assert_eq!(known.pending, areas(&["BRA"]));
        assert!(!known.off);
        // a project that waits for nothing, or that is approved already, changes nothing
        assert!(state.switch("/doc/R.md", true, Some(&areas(&["ZZZ"]))));
        assert!(state.switch("/doc/R.md", true, Some(&areas(&["ARC"]))));
        let known = state.get("/doc/R.md").unwrap();
        assert_eq!(known.approved, areas(&["ARC"]));
        assert_eq!(known.pending, areas(&["BRA"]));
        // a switch off approves nothing
        assert!(state.switch("/doc/R.md", false, Some(&areas(&["BRA"]))));
        assert_eq!(state.get("/doc/R.md").unwrap().pending, areas(&["BRA"]));
    }

    #[test]
    fn a_project_that_waits_changes_nothing_of_a_source_that_counts_elsewhere() {
        let mut state = state_with("/a/CLAUDE.md");
        state.found(finding(
            "/a/CLAUDE.md",
            DiscoveryOrigin::RepositoryClaudeMd,
            None,
            &["ARC"],
            &["BRA"],
        ));
        let known = state.get("/a/CLAUDE.md").unwrap();
        assert!(!known.off, "the own file of A stays on");
        assert_eq!(known.areas, areas(&["ARC"]));
        assert_eq!(known.pending, areas(&["BRA"]));
        // an approval widens it, and the next search keeps both
        assert!(state.switch("/a/CLAUDE.md", true, None));
        state.found(finding(
            "/a/CLAUDE.md",
            DiscoveryOrigin::RepositoryClaudeMd,
            None,
            &["ARC"],
            &["BRA"],
        ));
        let known = state.get("/a/CLAUDE.md").unwrap();
        assert_eq!(known.areas, areas(&["ARC", "BRA"]));
        assert!(known.pending.is_empty() && !known.off);
    }

    #[test]
    fn the_areas_of_a_source_are_the_ones_of_the_last_discovery() {
        let mut state = DiscoveryState::default();
        state.found(finding(
            "/a/p.md",
            DiscoveryOrigin::Import,
            None,
            &["", "ARC"],
            &[],
        ));
        state.found(finding(
            "/a/p.md",
            DiscoveryOrigin::Import,
            None,
            &["BRA"],
            &[],
        ));
        assert_eq!(state.get("/a/p.md").unwrap().areas, areas(&["BRA"]));
    }

    #[test]
    fn unknown_paths_count_and_cannot_be_switched() {
        let mut state = DiscoveryState::default();
        assert!(state.active("/manual/a.md"));
        assert!(!state.switch("/manual/a.md", false, None));
        assert!(!state.missing("/manual/a.md"));
    }

    #[test]
    fn origins_round_trip_through_their_names() {
        for origin in [
            DiscoveryOrigin::UserClaudeMd,
            DiscoveryOrigin::RepositoryClaudeMd,
            DiscoveryOrigin::Import,
            DiscoveryOrigin::ClaudeMemory,
            DiscoveryOrigin::Remember,
        ] {
            assert_eq!(DiscoveryOrigin::parse(origin.as_str()), Some(origin));
        }
        assert_eq!(DiscoveryOrigin::parse("elsewhere"), None);
    }
}
