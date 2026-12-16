use std::path::Path;

use super::Violation;

/// Crates whose tests hold databases or daemon homes and must use the testkit helper.
const COVERED: &[&str] = &[
    "crates/api",
    "crates/store",
    "crates/client",
    "crates/runner",
    "apps/cli",
    "tests/acceptance",
    "tests/bench",
];
const SOURCE: &str = "raw temp folder; use nullradix_testkit::tempdir()";
const MANIFEST: &str = "tempfile dependency; use nullradix-testkit";

fn is_tempfile_key(line: &str) -> bool {
    let line = line.trim_start();
    line.strip_prefix("tempfile").is_some_and(|rest| {
        !rest.starts_with(|c: char| c.is_alphanumeric() || c == '-' || c == '_')
    }) || line.starts_with("[dependencies.tempfile]")
        || line.starts_with("[dev-dependencies.tempfile]")
}

fn uses_raw_folder(line: &str) -> bool {
    !line.trim_start().starts_with("//")
        && (line.contains("tempfile::") || line.contains("TempDir"))
}

pub(super) fn check(path: &Path, content: &str) -> Vec<Violation> {
    if !COVERED.iter().any(|covered| path.starts_with(covered)) {
        return Vec::new();
    }
    let (matches, message): (fn(&str) -> bool, &str) = match path.file_name() {
        Some(name) if name == "Cargo.toml" => (is_tempfile_key, MANIFEST),
        _ if path.extension().is_some_and(|extension| extension == "rs") => {
            (uses_raw_folder, SOURCE)
        }
        _ => return Vec::new(),
    };
    content
        .lines()
        .enumerate()
        .filter(|(_, line)| matches(line))
        .map(|(index, _)| Violation {
            path: path.to_path_buf(),
            line: index + 1,
            message: message.to_owned(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(path: &str, content: &str) -> Vec<usize> {
        check(Path::new(path), content)
            .into_iter()
            .map(|v| v.line)
            .collect()
    }

    #[test]
    fn rejects_raw_temp_folders_in_covered_sources() {
        let content = "let a = tempfile::tempdir().unwrap();\nlet b = 1;\nlet c: TempDir;\n";
        assert_eq!(lines("crates/store/tests/a.rs", content), vec![1, 3]);
        assert_eq!(lines("apps/cli/src/a.rs", content), vec![1, 3]);
        assert_eq!(lines("tests/bench/benches/a.rs", content), vec![1, 3]);
    }

    #[test]
    fn accepts_the_testkit_helper_and_comments() {
        let content = "let a = nullradix_testkit::tempdir();\n// tempfile::tempdir()\n";
        assert_eq!(lines("crates/api/src/a.rs", content), Vec::<usize>::new());
    }

    #[test]
    fn ignores_other_crates() {
        let content = "let a = tempfile::tempdir().unwrap();\n";
        assert_eq!(lines("crates/os/src/a.rs", content), Vec::<usize>::new());
        assert_eq!(
            lines("crates/testkit/src/lib.rs", content),
            Vec::<usize>::new()
        );
    }

    #[test]
    fn rejects_the_tempfile_dependency_in_covered_manifests() {
        let content = "[dev-dependencies]\ntempfile.workspace = true\ntempfile = \"3\"\n";
        assert_eq!(lines("crates/runner/Cargo.toml", content), vec![2, 3]);
        assert_eq!(
            lines("crates/runner/Cargo.toml", "[dev-dependencies.tempfile]\n"),
            vec![1]
        );
        assert_eq!(lines("crates/os/Cargo.toml", content), Vec::<usize>::new());
    }

    #[test]
    fn accepts_the_testkit_dependency() {
        let content = "nullradix-testkit.workspace = true\ntempfile-like = \"1\"\n";
        assert_eq!(
            lines("crates/client/Cargo.toml", content),
            Vec::<usize>::new()
        );
    }
}
