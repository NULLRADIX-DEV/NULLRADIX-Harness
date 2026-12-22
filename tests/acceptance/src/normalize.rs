use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

/// A UUID, or the id of a document comment such as `K-1a2b3c4d`; both are random per run.
static UUID: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"(?i:[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})|\bK-[0-9a-f]{8}\b",
    )
    .ok()
});
static SECRET: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\b[0-9a-f]{64}\b").ok());
/// A full git object name, as `git worktree list --porcelain` prints commits.
static COMMIT: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\b[0-9a-f]{40}\b").ok());
/// The short commit a merge note names, such as `merged into main (7b8d004)`.
static MERGED: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(into \S+ \()[0-9a-f]{7,12}(\))").ok());
/// A moment as the CLI prints it, such as `2026-11-25T10:00:00.000Z`.
static MOMENT: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"\b\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z\b").ok());
/// A local clock time in a pause comment; it follows the wall clock.
static CLOCK: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(until|from) (\d{4}-\d{2}-\d{2} )?\d{2}:\d{2}").ok());
static PID: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\bpid \d+").ok());
/// The moment in a backup name, such as `nullradix-20261129-101500-123-manual.db`.
static BACKUP: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"\bnullradix-\d{8}-\d{6}-\d{3}-").ok());
/// A memory page cursor of a list without search: it holds the time of a change.
static CURSOR: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\bc\d+-\d+\b").ok());
/// The time of a log search cursor, such as `1764000000123.0190a0b0-0000-7000-8000-000000000001.5`.
static LOG_CURSOR: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"\b\d{10,}(\.[0-9a-f]{8}-[0-9a-f]{4}-)").ok());
/// The rest of a path behind a placeholder; Windows and Unix record the same separators.
static PATH_TAIL: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r#"(<[A-Z_]+>)((?:[\\/][^\s"'<>]*)+)"#).ok());

/// The resume command of a Windows folder; Linux and macOS spell it with `cd`.
static POWERSHELL_RESUME: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"Set-Location -LiteralPath ('<[A-Z]+>[^']*'); claude").ok());

/// A pattern for `literal` with a word boundary only where the literal has a word edge.
fn whole_word(literal: &str) -> String {
    let word = |letter: char| letter.is_alphanumeric() || letter == '_';
    let edge = |letter: Option<char>| if letter.is_some_and(word) { r"\b" } else { "" };
    format!(
        "{}{}{}",
        edge(literal.chars().next()),
        regex::escape(literal),
        edge(literal.chars().next_back())
    )
}

/// Replaces what differs between runs with stable placeholders; ids keep their identity.
#[derive(Debug, Default)]
pub(crate) struct Normalizer {
    paths: Vec<(String, String)>,
    literals: Vec<(Regex, String)>,
    ids: HashMap<String, usize>,
}

impl Normalizer {
    #[must_use]
    /// `paths` are matched in all their spellings, `literals` as written.
    pub(crate) fn new(paths: &[(&str, &Path)], literals: &[(&str, String)]) -> Self {
        let mut rules = Vec::new();
        for (name, path) in paths {
            for spelling in spellings(path) {
                rules.push((spelling, format!("<{name}>")));
            }
        }
        // the longest spelling first; a parent never eats part of its child
        rules.sort_by_key(|(spelling, _)| std::cmp::Reverse(spelling.len()));
        // whole words only; a version never matches inside a longer number
        let literals = literals
            .iter()
            .filter_map(|(name, literal)| {
                let pattern = whole_word(literal);
                Regex::new(&pattern)
                    .ok()
                    .map(|found| (found, format!("<{name}>")))
            })
            .collect();
        Self {
            paths: rules,
            literals,
            ids: HashMap::new(),
        }
    }

    pub(crate) fn text(&mut self, text: &str) -> String {
        let mut text = text.replace("\r\n", "\n");
        for (spelling, placeholder) in &self.paths {
            text = text.replace(spelling.as_str(), placeholder);
        }
        for (literal, placeholder) in &self.literals {
            text = literal
                .replace_all(&text, placeholder.as_str())
                .into_owned();
        }
        if let Some(tail) = PATH_TAIL.as_ref() {
            text = tail
                .replace_all(&text, |found: &regex::Captures<'_>| {
                    let tail = found[2].replace("\\\\", "/").replace('\\', "/");
                    format!("{}{tail}", &found[1])
                })
                .into_owned();
        }
        if let Some(resume) = POWERSHELL_RESUME.as_ref() {
            text = resume.replace_all(&text, "cd $1 && claude").into_owned();
        }
        if let Some(cursor) = LOG_CURSOR.as_ref() {
            text = cursor.replace_all(&text, "<TIME>$1").into_owned();
        }
        if let Some(uuid) = UUID.as_ref() {
            let mut result = String::new();
            let mut last = 0;
            for found in uuid.find_iter(&text) {
                result.push_str(&text[last..found.start()]);
                let next = self.ids.len() + 1;
                let index = *self
                    .ids
                    .entry(found.as_str().to_lowercase())
                    .or_insert(next);
                result.push_str("<ID-");
                result.push_str(&index.to_string());
                result.push('>');
                last = found.end();
            }
            result.push_str(&text[last..]);
            text = result;
        }
        if let Some(secret) = SECRET.as_ref() {
            text = secret.replace_all(&text, "<SECRET>").into_owned();
        }
        if let Some(commit) = COMMIT.as_ref() {
            text = commit.replace_all(&text, "<COMMIT>").into_owned();
        }
        if let Some(merged) = MERGED.as_ref() {
            text = merged.replace_all(&text, "$1<COMMIT>$2").into_owned();
        }
        if let Some(moment) = MOMENT.as_ref() {
            text = moment.replace_all(&text, "<TIME>").into_owned();
        }
        if let Some(clock) = CLOCK.as_ref() {
            text = clock.replace_all(&text, "$1 <CLOCK>").into_owned();
        }
        if let Some(pid) = PID.as_ref() {
            text = pid.replace_all(&text, "pid <PID>").into_owned();
        }
        if let Some(backup) = BACKUP.as_ref() {
            text = backup.replace_all(&text, "nullradix-<STAMP>-").into_owned();
        }
        if let Some(cursor) = CURSOR.as_ref() {
            text = cursor.replace_all(&text, "<CURSOR>").into_owned();
        }
        text
    }

    pub(crate) fn value(&mut self, value: &mut Value) -> anyhow::Result<()> {
        match value {
            Value::String(text) => *text = self.text(text),
            Value::Array(items) => {
                for item in items {
                    self.value(item)?;
                }
            }
            Value::Object(fields) => self.object(fields)?,
            _ => {}
        }
        Ok(())
    }

    fn object(&mut self, fields: &mut Map<String, Value>) -> anyhow::Result<()> {
        // a key may hold an id as well, such as the boards of the folded columns
        let keyed = std::mem::take(fields);
        for (key, field) in keyed {
            let renamed = self.text(&key);
            if fields.contains_key(&renamed) {
                anyhow::bail!("the keys of an object both read `{renamed}` once normalized");
            }
            fields.insert(renamed, field);
        }
        for (key, field) in fields.iter_mut() {
            let moment = key == "at" || key.ends_with("At") || key.ends_with("Until");
            if moment && field.is_number() {
                *field = Value::from("<TIME>");
            } else if key == "mergedCommit" && field.is_string() {
                *field = Value::from("<COMMIT>");
            } else if key == "runtimeMs" && field.is_number() {
                *field = Value::from("<DURATION>");
            } else if matches!(key.as_str(), "pid" | "port") && field.is_number() {
                *field = Value::from(0);
            } else if key == "version" && field.is_string() {
                *field = Value::from("<VERSION>");
            } else {
                self.value(field)?;
            }
        }
        Ok(())
    }
}

/// The ways a path may show up: as given, with forward slashes and fully resolved.
fn spellings(path: &Path) -> Vec<String> {
    let mut found = vec![path.to_string_lossy().into_owned()];
    if let Ok(resolved) = std::fs::canonicalize(path) {
        let text = resolved.to_string_lossy().into_owned();
        found.push(
            text.strip_prefix(r"\\?\")
                .map_or(text.clone(), str::to_owned),
        );
    }
    let slashed: Vec<String> = found.iter().map(|text| text.replace('\\', "/")).collect();
    // JSON printed as text doubles each backslash
    let escaped: Vec<String> = found
        .iter()
        .filter(|text| text.contains('\\'))
        .map(|text| text.replace('\\', "\\\\"))
        .collect();
    found.extend(slashed);
    found.extend(escaped);
    found.sort();
    found.dedup();
    found
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn keys_are_normalized_and_two_that_collide_fail_loudly() {
        let home = std::env::temp_dir();
        let mut normalizer = Normalizer::new(&[("HOME", &home)], &[]);
        let id = "0190a0b0-0000-7000-8000-000000000001";
        let mut value = json!({ id: [1], "plain": 2 });
        normalizer.value(&mut value).unwrap();
        assert_eq!(value, json!({ "<ID-1>": [1], "plain": 2 }));
        let spelled = format!("{}/x", home.to_string_lossy().replace('\\', "/"));
        let mut clash = json!({ spelled: 1, "<HOME>/x": 2 });
        let error = normalizer.value(&mut clash).unwrap_err().to_string();
        assert!(error.contains("<HOME>/x"), "{error}");
    }

    #[test]
    fn a_comment_id_is_an_id_and_lower_case_k_or_a_longer_word_is_not() {
        let home = std::env::temp_dir();
        let mut normalizer = Normalizer::new(&[("HOME", &home)], &[]);
        assert_eq!(
            normalizer.text("K-1a2b3c4d, K-1a2b3c4d and K-00000002"),
            "<ID-1>, <ID-1> and <ID-2>"
        );
        assert_eq!(
            normalizer.text("k-1a2b3c4d K-1a2b3c4d5 K-1a2b3c4"),
            "k-1a2b3c4d K-1a2b3c4d5 K-1a2b3c4"
        );
    }

    #[test]
    fn ids_keep_their_identity_and_volatile_fields_become_stable() {
        let home = std::env::temp_dir();
        let mut normalizer = Normalizer::new(
            &[("HOME", &home)],
            &[("ADDRESS", String::from("127.0.0.1:9"))],
        );
        let first = "0190a0b0-0000-7000-8000-000000000001";
        let mut value = json!({
            "id": first,
            "parent": "0190A0B0-0000-7000-8000-000000000002",
            "again": first,
            "createdAt": 17,
            "pid": 4242,
            "version": "0.1.0",
            "rows": 2,
            "cwd": format!("{}/work", home.to_string_lossy().replace('\\', "/")),
            "code": "a".repeat(64),
        });
        normalizer.value(&mut value).unwrap();
        assert_eq!(
            value,
            json!({
                "id": "<ID-1>",
                "parent": "<ID-2>",
                "again": "<ID-1>",
                "createdAt": "<TIME>",
                "pid": 0,
                "version": "<VERSION>",
                "rows": 2,
                "cwd": "<HOME>/work",
                "code": "<SECRET>",
            })
        );
        assert_eq!(normalizer.text("a\r\nb"), "a\nb");
        assert_eq!(
            normalizer.text("Set-Location -LiteralPath '<HOME>/x'; claude --resume s"),
            "cd '<HOME>/x' && claude --resume s"
        );
        assert_eq!(
            normalizer.text("running at 127.0.0.1:9 (pid 4242)"),
            "running at <ADDRESS> (pid <PID>)"
        );
        assert_eq!(
            normalizer.text("(note of 2026-11-25T03:00:00.123Z, seen at ARC-0001)"),
            "(note of <TIME>, seen at ARC-0001)"
        );
        assert_eq!(
            normalizer.text("/api/v1/memory?before=c1764000000123-3 r3fd0-2 abc1-2"),
            "/api/v1/memory?before=<CURSOR> r3fd0-2 abc1-2"
        );
        assert_eq!(
            normalizer.text(&format!(
                "/search/logs?before=1764000000123.{first}.5 and 1764000000123.7"
            )),
            "/search/logs?before=<TIME>.<ID-1>.5 and 1764000000123.7"
        );
        // literals match whole words only, secrets whole words of exactly 64 digits
        assert_eq!(normalizer.text("at 127.0.0.19"), "at 127.0.0.19");
        assert_eq!(normalizer.text(&"b".repeat(128)), "b".repeat(128));
        assert_eq!(
            normalizer.text(&format!("x {} [main]", "c".repeat(40))),
            "x <COMMIT> [main]"
        );
        assert_eq!(
            normalizer.text("[dispatch] merged into main (7b8d004). Branch"),
            "[dispatch] merged into main (<COMMIT>). Branch"
        );
        if home.to_string_lossy().contains('\\') {
            let escaped = format!("{}\\\\data", home.to_string_lossy().replace('\\', "\\\\"));
            assert_eq!(normalizer.text(&escaped), "<HOME>/data");
        }
        let windows = format!("{}\\data\\runs x", home.to_string_lossy());
        assert_eq!(normalizer.text(&windows), "<HOME>/data/runs x");
    }

    #[test]
    fn a_folder_name_starting_with_a_dash_is_replaced_as_on_linux() {
        let work = Path::new("/tmp/nullradix-acceptance0GxR90/work");
        let folder = String::from("-tmp-nullradix-acceptance0GxR90-work-arches");
        let mut normalizer = Normalizer::new(&[("WORK", work)], &[("ARCHES_CLAUDE", folder)]);
        assert_eq!(
            normalizer.text(
                "/tmp/nullradix-acceptance0GxR90/work/claude-config/projects/\
                 -tmp-nullradix-acceptance0GxR90-work-arches/memory/note.md"
            ),
            "<WORK>/claude-config/projects/<ARCHES_CLAUDE>/memory/note.md"
        );
        // a dash after the name ends the word, so it still matches
        assert_eq!(
            normalizer.text("projects/-tmp-nullradix-acceptance0GxR90-work-arches-2/memory"),
            "projects/<ARCHES_CLAUDE>-2/memory"
        );
        // the Windows form starts with a letter and keeps its word boundary
        let mut windows = Normalizer::new(
            &[],
            &[("ARCHES_CLAUDE", String::from("C--Users-me-work-arches"))],
        );
        assert_eq!(
            windows.text("x/C--Users-me-work-arches/y"),
            "x/<ARCHES_CLAUDE>/y"
        );
        assert_eq!(
            windows.text("xC--Users-me-work-arches"),
            "xC--Users-me-work-arches"
        );
    }
}
