//! The local Claude settings of a project folder and the git exclude file of its repository.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::write_atomic;

/// The untracked local settings of a project, relative to its root.
pub const LOCAL_SETTINGS: &str = ".claude/settings.local.json";

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("{} is not valid JSON", .0.display())]
    Invalid(PathBuf),
    #[error("{} leads out of the project folder through a link", .0.display())]
    Outside(PathBuf),
    #[error("{}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> SettingsError {
    let path = path.to_path_buf();
    move |source| SettingsError::Io { path, source }
}

fn read_text(path: &Path) -> Result<Option<String>, SettingsError> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io_error(path)(error)),
    }
}

fn write(path: &Path, text: &str) -> Result<(), SettingsError> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(io_error(dir))?;
    }
    write_atomic(path, text.as_bytes()).map_err(io_error(path))
}

/// Refuses `file` when a link on its way, or the file itself, leads out of `root`.
pub fn ensure_inside(root: &Path, file: &Path) -> Result<(), SettingsError> {
    let real_root = fs::canonicalize(root).map_err(io_error(root))?;
    // the nearest part that exists decides, the missing rest is made below it
    let mut part = file;
    loop {
        match fs::canonicalize(part) {
            Ok(real) if real.starts_with(&real_root) => return Ok(()),
            Ok(_) => return Err(SettingsError::Outside(file.to_path_buf())),
            Err(error) if error.kind() == ErrorKind::NotFound => {
                // a link whose target is gone still points out
                if fs::symlink_metadata(part).is_ok() {
                    return Err(SettingsError::Outside(file.to_path_buf()));
                }
                match part.parent() {
                    Some(parent) => part = parent,
                    None => return Ok(()),
                }
            }
            Err(error) => return Err(io_error(part)(error)),
        }
    }
}

/// Turns the plugin on in the local settings; true when written, broken JSON is never changed.
pub fn enable_plugin(root: &Path, id: &str) -> Result<bool, SettingsError> {
    let file = root.join(LOCAL_SETTINGS);
    ensure_inside(root, &file)?;
    let mut settings = match read_text(&file)? {
        Some(text) if !text.trim().is_empty() => match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(settings)) => settings,
            _ => return Err(SettingsError::Invalid(file)),
        },
        _ => Map::new(),
    };
    let mut plugins = match settings.remove("enabledPlugins") {
        Some(Value::Object(plugins)) => plugins,
        _ => Map::new(),
    };
    if plugins.get(id) == Some(&Value::Bool(true)) {
        return Ok(false);
    }
    plugins.insert(id.to_owned(), Value::Bool(true));
    settings.insert("enabledPlugins".to_owned(), Value::Object(plugins));
    let text = serde_json::to_string_pretty(&Value::Object(settings))
        .map_err(|error| io_error(&file)(io::Error::other(error)))?;
    write(&file, &(text + "\n"))?;
    Ok(true)
}

/// Adds the missing lines to `info/exclude` of the common git folder; true when written.
pub fn add_git_excludes(common_dir: &Path, lines: &[String]) -> Result<bool, SettingsError> {
    let file = common_dir.join("info").join("exclude");
    let mut text = read_text(&file)?.unwrap_or_default();
    let mut changed = false;
    for line in lines {
        if !text.lines().any(|known| known == line) {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(line);
            text.push('\n');
            changed = true;
        }
    }
    if changed {
        write(&file, &text)?;
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "nullradix-dev@nullradix-dev-local";

    #[test]
    fn enables_once_and_keeps_other_settings() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(LOCAL_SETTINGS);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(
            &file,
            r#"{"permissions":{"allow":["Bash"]},"enabledPlugins":{"x@y":true}}"#,
        )
        .unwrap();

        assert!(enable_plugin(dir.path(), ID).unwrap());
        assert!(!enable_plugin(dir.path(), ID).unwrap());

        let kept: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(kept["permissions"]["allow"][0], "Bash");
        assert_eq!(kept["enabledPlugins"]["x@y"], true);
        assert_eq!(kept["enabledPlugins"][ID], true);
    }

    #[test]
    fn broken_settings_are_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(LOCAL_SETTINGS);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "{ not json").unwrap();

        let error = enable_plugin(dir.path(), ID).unwrap_err();

        assert!(matches!(error, SettingsError::Invalid(_)));
        assert_eq!(fs::read_to_string(&file).unwrap(), "{ not json");
    }

    /// Makes `link` a link to the folder `target`; a junction on Windows needs no rights.
    fn link_dir(target: &Path, link: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
        #[cfg(windows)]
        assert!(
            std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap()
                .success()
        );
    }

    /// A project folder and a folder beside it, with `.claude` of the project linked to `target`.
    fn linked_project(target: &str) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        let target = target
            .split('/')
            .fold(dir.path().to_path_buf(), |path, part| path.join(part));
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&target).unwrap();
        link_dir(&target, &root.join(".claude"));
        (dir, root, target)
    }

    #[test]
    fn a_claude_folder_that_links_out_of_the_project_is_never_written() {
        let (_dir, root, outside) = linked_project("elsewhere");
        let error = enable_plugin(&root, ID).unwrap_err();
        assert!(matches!(error, SettingsError::Outside(_)), "{error}");
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
        assert!(matches!(
            ensure_inside(&root, &root.join(".claude/rules/x.md")),
            Err(SettingsError::Outside(_))
        ));
    }

    #[test]
    fn a_claude_folder_that_links_to_a_folder_inside_the_project_is_followed() {
        let (_dir, root, inside) = linked_project("repo/tools-claude");
        assert!(enable_plugin(&root, ID).unwrap());
        assert!(inside.join("settings.local.json").is_file());
    }

    #[test]
    fn a_link_to_nothing_is_refused_too() {
        let (_dir, root, outside) = linked_project("elsewhere");
        fs::remove_dir_all(&outside).unwrap();
        let error = enable_plugin(&root, ID).unwrap_err();
        assert!(matches!(error, SettingsError::Outside(_)), "{error}");
        assert!(!outside.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_settings_file_that_links_out_of_the_project_is_never_read_or_written() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        fs::create_dir_all(root.join(".claude")).unwrap();
        let secret = dir.path().join("secret.json");
        fs::write(&secret, "{}").unwrap();
        std::os::unix::fs::symlink(&secret, root.join(LOCAL_SETTINGS)).unwrap();
        let error = enable_plugin(&root, ID).unwrap_err();
        assert!(matches!(error, SettingsError::Outside(_)), "{error}");
        assert_eq!(fs::read_to_string(&secret).unwrap(), "{}");
    }

    #[test]
    fn excludes_are_appended_once_after_the_own_lines() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("info")).unwrap();
        fs::write(dir.path().join("info/exclude"), "/mine").unwrap();
        let lines = vec![String::from("/a"), String::from("/b")];

        assert!(add_git_excludes(dir.path(), &lines).unwrap());
        assert!(!add_git_excludes(dir.path(), &lines).unwrap());

        assert_eq!(
            fs::read_to_string(dir.path().join("info/exclude")).unwrap(),
            "/mine\n/a\n/b\n"
        );
    }
}
