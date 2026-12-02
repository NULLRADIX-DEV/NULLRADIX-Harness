//! Lists and reads the Markdown files of a folder without following links.

use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

/// Which `*.md` files below a folder a walk returns, and where it stops.
#[derive(Debug, Clone, Copy)]
pub struct WalkRules<'a> {
    pub skip_dirs: &'a [&'a str],
    pub skip_files: &'a [&'a str],
    /// Only files below a folder of this name, the walked folder included.
    pub only_in_dir: Option<&'a str>,
    /// Files returned at most; the walk stops at the next one.
    pub max_files: usize,
    /// Files above this size are counted as skipped.
    pub max_bytes: u64,
    /// Directory entries looked at most.
    pub max_entries: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Walked {
    /// Paths below the folder with `/` between names, sorted.
    pub files: Vec<String>,
    /// Matching files above the size limit, by their paths.
    pub skipped: Vec<String>,
    /// Entries whose name is not UTF-8.
    pub unnamed: u64,
    /// A limit stopped the walk before it saw everything.
    pub truncated: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum WalkError {
    #[error("the path does not exist")]
    Missing,
    #[error("the path is not a folder")]
    NotFolder,
    #[error("the path is a link")]
    Link,
    #[error("io error: {0}")]
    Io(#[from] io::Error),
}

/// The file `path` as text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadText {
    Text(String),
    /// Larger than the limit, or not UTF-8.
    Skipped,
    /// A link, a folder or nothing any more.
    Gone,
}

fn matches_name(name: &str, list: &[&str]) -> bool {
    list.iter().any(|item| item.eq_ignore_ascii_case(name))
}

fn is_markdown(name: &str) -> bool {
    name.len() > 3
        && name
            .get(name.len() - 3..)
            .is_some_and(|end| end.eq_ignore_ascii_case(".md"))
}

/// The `*.md` files below `root`: no link is followed and the walk uses no recursion.
pub fn walk_markdown(root: &Path, rules: &WalkRules<'_>) -> Result<Walked, WalkError> {
    let meta = match fs::symlink_metadata(root) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(WalkError::Missing),
        Err(error) => return Err(error.into()),
    };
    if meta.file_type().is_symlink() {
        return Err(WalkError::Link);
    }
    if !meta.is_dir() {
        return Err(WalkError::NotFolder);
    }
    let root_name = root
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let inside = rules
        .only_in_dir
        .is_none_or(|only| only.eq_ignore_ascii_case(root_name));
    let mut walked = Walked::default();
    let mut looked = 0usize;
    // folders still to read: the path, the path below the root and whether files count
    let mut pending: Vec<(PathBuf, String, bool)> =
        vec![(root.to_path_buf(), String::new(), inside)];
    while let Some((dir, prefix, inside)) = pending.pop() {
        let mut children: Vec<_> = fs::read_dir(&dir)?.collect::<Result<_, _>>()?;
        children.sort_by_key(fs::DirEntry::file_name);
        // pushed in reverse so folders come off the stack in name order
        let mut folders = Vec::new();
        for child in children {
            looked += 1;
            if looked > rules.max_entries {
                walked.truncated = true;
                walked.files.sort();
                return Ok(walked);
            }
            let Ok(name) = child.file_name().into_string() else {
                walked.unnamed += 1;
                continue;
            };
            let kind = child.file_type()?;
            if kind.is_symlink() {
                continue;
            }
            let relative = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if kind.is_dir() {
                if !matches_name(&name, rules.skip_dirs) {
                    let here = inside
                        || rules
                            .only_in_dir
                            .is_some_and(|only| only.eq_ignore_ascii_case(&name));
                    folders.push((child.path(), relative, here));
                }
                continue;
            }
            if !kind.is_file()
                || !inside
                || !is_markdown(&name)
                || matches_name(&name, rules.skip_files)
            {
                continue;
            }
            if child.metadata()?.len() > rules.max_bytes {
                walked.skipped.push(relative);
            } else if walked.files.len() >= rules.max_files {
                walked.truncated = true;
                walked.files.sort();
                return Ok(walked);
            } else {
                walked.files.push(relative);
            }
        }
        pending.extend(folders.into_iter().rev());
    }
    walked.files.sort();
    Ok(walked)
}

/// The file at `relative` below `root` as text; `relative` holds plain names only.
pub fn read_markdown(root: &Path, relative: &str, max_bytes: u64) -> io::Result<ReadText> {
    let mut path = root.to_path_buf();
    for part in Path::new(relative).components() {
        match part {
            Component::Normal(name) => path.push(name),
            _ => return Ok(ReadText::Gone),
        }
    }
    read_file(&path, max_bytes)
}

/// The file `path` itself as text.
pub fn read_file(path: &Path, max_bytes: u64) -> io::Result<ReadText> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(ReadText::Gone),
        Err(error) => return Err(error),
    };
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Ok(ReadText::Gone);
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Ok(ReadText::Skipped);
    }
    Ok(String::from_utf8(bytes).map_or(ReadText::Skipped, ReadText::Text))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULES: WalkRules<'static> = WalkRules {
        skip_dirs: &[".git", "node_modules"],
        skip_files: &["MEMORY.md"],
        only_in_dir: None,
        max_files: 2000,
        max_bytes: 256 * 1024,
        max_entries: 200_000,
    };

    fn touch(root: &Path, relative: &str, text: &str) {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn markdown_files_below_the_folder_are_found_in_name_order() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "b.md", "b");
        touch(dir.path(), "a/z.MD", "z");
        touch(dir.path(), "a/y.md", "y");
        touch(dir.path(), "notes.txt", "t");
        touch(dir.path(), "md", "no extension");
        let walked = walk_markdown(dir.path(), &RULES).unwrap();
        assert_eq!(walked.files, ["a/y.md", "a/z.MD", "b.md"]);
        assert_eq!(walked.skipped, Vec::<String>::new());
        assert!(!walked.truncated);
    }

    #[test]
    fn git_and_node_modules_folders_and_skipped_names_are_left_out() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), ".git/x.md", "x");
        touch(dir.path(), "NODE_MODULES/x.md", "x");
        touch(dir.path(), "sub/node_modules/x.md", "x");
        touch(dir.path(), "memory.md", "index in any letter case");
        touch(dir.path(), "sub/MEMORY.md", "index");
        touch(dir.path(), "sub/real.md", "r");
        let walked = walk_markdown(dir.path(), &RULES).unwrap();
        assert_eq!(walked.files, ["sub/real.md"]);
    }

    #[test]
    fn only_files_below_a_named_folder_count_when_asked() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "one/memory/a.md", "a");
        touch(dir.path(), "one/memory/deep/b.md", "b");
        touch(dir.path(), "one/session.md", "s");
        touch(dir.path(), "two/Memory/c.md", "c");
        touch(dir.path(), "top.md", "t");
        let rules = WalkRules {
            only_in_dir: Some("memory"),
            ..RULES
        };
        let walked = walk_markdown(dir.path(), &rules).unwrap();
        assert_eq!(
            walked.files,
            ["one/memory/a.md", "one/memory/deep/b.md", "two/Memory/c.md"]
        );
        let memory = dir.path().join("one").join("memory");
        let inside = walk_markdown(&memory, &rules).unwrap();
        assert_eq!(inside.files, ["a.md", "deep/b.md"]);
    }

    #[test]
    fn a_file_over_the_size_limit_is_skipped_and_counted() {
        let dir = tempfile::tempdir().unwrap();
        let rules = WalkRules {
            max_bytes: 10,
            ..RULES
        };
        touch(dir.path(), "fits.md", "0123456789");
        touch(dir.path(), "big.md", "0123456789a");
        let walked = walk_markdown(dir.path(), &rules).unwrap();
        assert_eq!(walked.files, ["fits.md"]);
        assert_eq!(walked.skipped, ["big.md"]);
        assert_eq!(
            read_markdown(dir.path(), "fits.md", 10).unwrap(),
            ReadText::Text(String::from("0123456789"))
        );
        assert_eq!(
            read_markdown(dir.path(), "big.md", 10).unwrap(),
            ReadText::Skipped
        );
    }

    #[test]
    fn the_file_count_limit_stops_the_walk_at_the_next_file() {
        let dir = tempfile::tempdir().unwrap();
        for n in 0..4 {
            touch(dir.path(), &format!("f{n}.md"), "x");
        }
        let rules = WalkRules {
            max_files: 3,
            ..RULES
        };
        let walked = walk_markdown(dir.path(), &rules).unwrap();
        assert_eq!(walked.files, ["f0.md", "f1.md", "f2.md"]);
        assert!(walked.truncated);
        let exact = WalkRules {
            max_files: 4,
            ..RULES
        };
        let walked = walk_markdown(dir.path(), &exact).unwrap();
        assert_eq!(walked.files.len(), 4);
        assert!(!walked.truncated);
    }

    #[test]
    fn the_entry_limit_stops_a_walk_through_a_huge_folder() {
        let dir = tempfile::tempdir().unwrap();
        for n in 0..5 {
            touch(dir.path(), &format!("f{n}.txt"), "x");
        }
        let rules = WalkRules {
            max_entries: 4,
            ..RULES
        };
        let walked = walk_markdown(dir.path(), &rules).unwrap();
        assert!(walked.truncated);
    }

    #[test]
    fn a_missing_path_and_a_file_instead_of_a_folder_are_told_apart() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "a.md", "a");
        assert!(matches!(
            walk_markdown(&dir.path().join("none"), &RULES),
            Err(WalkError::Missing)
        ));
        assert!(matches!(
            walk_markdown(&dir.path().join("a.md"), &RULES),
            Err(WalkError::NotFolder)
        ));
    }

    #[test]
    fn text_that_is_not_utf8_is_skipped_and_a_missing_file_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("bin.md"), [0xff, 0xfe, 0x00]).unwrap();
        assert_eq!(
            read_markdown(dir.path(), "bin.md", 100).unwrap(),
            ReadText::Skipped
        );
        assert_eq!(
            read_markdown(dir.path(), "none.md", 100).unwrap(),
            ReadText::Gone
        );
    }

    #[test]
    fn a_relative_path_that_leaves_the_folder_reads_as_gone() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "inner/a.md", "a");
        let inner = dir.path().join("inner");
        touch(dir.path(), "outside.md", "o");
        assert_eq!(
            read_markdown(&inner, "../outside.md", 100).unwrap(),
            ReadText::Gone
        );
        assert_eq!(
            read_markdown(&inner, "/etc/passwd", 100).unwrap(),
            ReadText::Gone
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_to_files_and_folders_are_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        touch(outside.path(), "secret.md", "s");
        touch(dir.path(), "real.md", "r");
        std::os::unix::fs::symlink(outside.path(), dir.path().join("linked")).unwrap();
        std::os::unix::fs::symlink(outside.path().join("secret.md"), dir.path().join("l.md"))
            .unwrap();
        let walked = walk_markdown(dir.path(), &RULES).unwrap();
        assert_eq!(walked.files, ["real.md"]);
        assert_eq!(
            read_markdown(dir.path(), "l.md", 100).unwrap(),
            ReadText::Gone
        );
        let root_link = dir.path().join("rootlink");
        std::os::unix::fs::symlink(dir.path(), &root_link).unwrap();
        assert!(matches!(
            walk_markdown(&root_link, &RULES),
            Err(WalkError::Link)
        ));
    }

    #[cfg(windows)]
    #[test]
    fn junctions_are_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        touch(outside.path(), "secret.md", "s");
        touch(dir.path(), "real.md", "r");
        let link = dir.path().join("linked");
        let made = std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(&link)
            .arg(outside.path())
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        let walked = walk_markdown(dir.path(), &RULES).unwrap();
        assert_eq!(walked.files, ["real.md"]);
        assert!(matches!(walk_markdown(&link, &RULES), Err(WalkError::Link)));
    }
}
