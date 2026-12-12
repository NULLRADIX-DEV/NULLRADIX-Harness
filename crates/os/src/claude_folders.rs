//! The folders Claude Code keeps per working folder, and the folder each one ran in.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;
use std::time::SystemTime;

use serde_json::Value;

/// How much of a session file is read to find its working folder.
const HEAD_BYTES: usize = 64 * 1024;

/// A folder of Claude Code's `projects` folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeProjectFolder {
    pub name: String,
    /// The `cwd` the newest session file names; none when no session file says.
    pub cwd: Option<String>,
}

/// The folders in `projects` by name, no links; false when the listing stopped at `max`.
pub fn claude_project_folders(
    projects: &Path,
    max: usize,
) -> io::Result<(Vec<ClaudeProjectFolder>, bool)> {
    let entries = match fs::read_dir(projects) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok((Vec::new(), true)),
        Err(error) => return Err(error),
    };
    let mut names = Vec::new();
    let mut complete = true;
    for entry in entries.flatten() {
        let (Ok(kind), Ok(name)) = (entry.file_type(), entry.file_name().into_string()) else {
            continue;
        };
        if !kind.is_dir() || kind.is_symlink() {
            continue;
        }
        if names.len() >= max {
            complete = false;
            break;
        }
        names.push(name);
    }
    names.sort();
    let folders = names
        .into_iter()
        .map(|name| {
            let cwd = session_cwd(&projects.join(&name));
            ClaudeProjectFolder { name, cwd }
        })
        .collect();
    Ok((folders, complete))
}

/// The `cwd` of the newest `.jsonl` file straight in `folder`.
fn session_cwd(folder: &Path) -> Option<String> {
    let mut newest: Option<(SystemTime, std::path::PathBuf)> = None;
    for entry in fs::read_dir(folder).ok()?.flatten() {
        let path = entry.path();
        if path
            .extension()
            .is_none_or(|extension| extension != "jsonl")
        {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let at = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        if newest.as_ref().is_none_or(|(best, _)| at > *best) {
            newest = Some((at, path));
        }
    }
    let mut head = Vec::new();
    File::open(newest?.1)
        .ok()?
        .take(u64::try_from(HEAD_BYTES).unwrap_or(u64::MAX))
        .read_to_end(&mut head)
        .ok()?;
    String::from_utf8_lossy(&head).lines().find_map(|line| {
        // a line cut at the limit does not parse and is passed over
        let value: Value = serde_json::from_str(line).ok()?;
        let cwd = value.get("cwd")?.as_str()?.trim();
        (!cwd.is_empty()).then(|| cwd.to_owned())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(folder: &Path, name: &str, text: &str) {
        fs::create_dir_all(folder).unwrap();
        fs::write(folder.join(name), text).unwrap();
    }

    #[test]
    fn the_working_folder_comes_from_the_first_line_that_names_one() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("C--work-arches");
        session(
            &folder,
            "a.jsonl",
            "{\"type\":\"summary\"}\nnot json\n{\"cwd\":\"C:\\\\work\\\\arches\",\"x\":1}\n{\"cwd\":\"other\"}\n",
        );
        let (found, complete) = claude_project_folders(dir.path(), 10).unwrap();
        assert!(complete);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "C--work-arches");
        assert_eq!(found[0].cwd.as_deref(), Some("C:\\work\\arches"));
    }

    #[test]
    fn a_folder_without_a_session_or_a_cwd_has_none() {
        let dir = tempfile::tempdir().unwrap();
        session(&dir.path().join("a"), "notes.txt", "{\"cwd\":\"/x\"}");
        session(&dir.path().join("b"), "s.jsonl", "{\"cwd\":\"  \"}\n{}\n");
        fs::create_dir_all(dir.path().join("c").join("memory")).unwrap();
        fs::write(dir.path().join("loose.jsonl"), "{\"cwd\":\"/x\"}").unwrap();
        let (found, _) = claude_project_folders(dir.path(), 10).unwrap();
        let names: Vec<_> = found.iter().map(|folder| folder.name.as_str()).collect();
        assert_eq!(names, ["a", "b", "c"]);
        assert!(found.iter().all(|folder| folder.cwd.is_none()));
    }

    #[test]
    fn the_newest_session_decides() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("f");
        session(&folder, "old.jsonl", "{\"cwd\":\"/old\"}\n");
        let old = File::options()
            .write(true)
            .open(folder.join("old.jsonl"))
            .unwrap();
        old.set_modified(SystemTime::UNIX_EPOCH).unwrap();
        session(&folder, "new.jsonl", "{\"cwd\":\"/new\"}\n");
        let (found, _) = claude_project_folders(dir.path(), 10).unwrap();
        assert_eq!(found[0].cwd.as_deref(), Some("/new"));
    }

    #[test]
    fn a_missing_folder_has_none_and_the_listing_is_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let (found, complete) = claude_project_folders(&dir.path().join("none"), 10).unwrap();
        assert!(found.is_empty() && complete);
        for name in ["a", "b", "c"] {
            fs::create_dir_all(dir.path().join(name)).unwrap();
        }
        let (found, complete) = claude_project_folders(dir.path(), 2).unwrap();
        assert_eq!(found.len(), 2);
        assert!(!complete);
    }

    #[test]
    fn only_the_start_of_a_big_file_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("f");
        let filler = format!("{{\"text\":\"{}\"}}\n", "x".repeat(HEAD_BYTES));
        session(
            &folder,
            "s.jsonl",
            &format!("{filler}{{\"cwd\":\"/late\"}}\n"),
        );
        let (found, _) = claude_project_folders(dir.path(), 10).unwrap();
        assert_eq!(found[0].cwd, None);
    }
}
