//! Checks of a path on this machine before the shell hands it to another program.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use nullradix_domain::{PathTarget, classify_path};

/// Links followed at most on the way to a path; more is a loop.
const LINK_HOPS: u32 = 40;

#[derive(Debug, thiserror::Error)]
pub(crate) enum LocalPathError {
    #[error("The path lies on another machine or a device and is not opened: {0}")]
    Remote(String),
    #[error("The path is not a full path: {0}")]
    Relative(String),
    #[error("The folder is gone: {0}")]
    Gone(String),
    #[error("The file is gone or is not a plain file: {0}")]
    NotAFile(String),
    #[error("The path has more than {LINK_HOPS} links: {0}")]
    Links(String),
    #[error("The path goes through a link inside the checkout and is not opened: {0}")]
    Linked(String),
    #[error("Cannot read the path: {0}")]
    Open(String),
}

/// A share or a device is refused before any file call: touching one sends the login.
pub(crate) fn local_folder(folder: String) -> Result<String, LocalPathError> {
    let path = full_local_path(&folder)?;
    // a link or junction on the way may point at a share; it is read, never followed
    local_links(path, 0)?;
    if !path.is_dir() {
        return Err(LocalPathError::Gone(folder));
    }
    Ok(folder)
}

/// Like `local_folder` for the folder of the file; the file itself must be a plain file.
pub(crate) fn local_file(file: String) -> Result<String, LocalPathError> {
    let path = full_local_path(&file)?;
    if let Some(folder) = path.parent() {
        local_links(folder, 0)?;
    }
    // the file is looked at, never followed: a link is no plain file
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(file),
        Ok(_) => Err(LocalPathError::NotAFile(file)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Err(LocalPathError::NotAFile(file))
        }
        Err(error) => Err(LocalPathError::Open(error.to_string())),
    }
}

/// The file `relative` below the checkout `root`, with no link below the root.
pub(crate) fn local_file_below(root: &str, relative: &str) -> Result<String, LocalPathError> {
    let root = local_folder(root.to_owned())?;
    let mut walked = PathBuf::from(&root);
    for part in relative.split('/') {
        walked.push(part);
        match fs::symlink_metadata(&walked) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(LocalPathError::Linked(walked.display().to_string()));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(LocalPathError::NotAFile(walked.display().to_string()));
            }
            Err(error) => return Err(LocalPathError::Open(error.to_string())),
        }
    }
    local_file(walked.to_string_lossy().into_owned())
}

/// The path when it is local and full.
fn full_local_path(text: &str) -> Result<&Path, LocalPathError> {
    if classify_path(text) != PathTarget::Local {
        return Err(LocalPathError::Remote(text.to_owned()));
    }
    let path = Path::new(text);
    if !path.is_absolute() {
        return Err(LocalPathError::Relative(text.to_owned()));
    }
    Ok(path)
}

/// Checks every link on the way to `path` and the links its targets pass through.
fn local_links(path: &Path, hops: u32) -> Result<(), LocalPathError> {
    let mut walked = PathBuf::new();
    let mut parts = path.components();
    while let Some(part) = parts.next() {
        walked.push(part);
        if !matches!(part, Component::Normal(_)) {
            continue;
        }
        // a missing part leaves the rest to the check for a folder
        let Ok(meta) = fs::symlink_metadata(&walked) else {
            return Ok(());
        };
        if !meta.file_type().is_symlink() {
            continue;
        }
        let shown = walked.display().to_string();
        let target =
            fs::read_link(&walked).map_err(|error| LocalPathError::Open(error.to_string()))?;
        let target = local_target(&walked, &target)
            .map_err(|text| LocalPathError::Remote(format!("{shown} -> {text}")))?;
        if hops >= LINK_HOPS {
            return Err(LocalPathError::Links(path.display().to_string()));
        }
        return local_links(&target.join(parts.as_path()), hops + 1);
    }
    Ok(())
}

/// Where a link points when local; else the target as it reads.
fn local_target(link: &Path, target: &Path) -> Result<PathBuf, String> {
    // as written first: joined to the folder of the link, a share would read as a name
    let written = target.to_string_lossy();
    if classify_path(&written) != PathTarget::Local {
        return Err(written.into_owned());
    }
    let resolved = link_target(link, target);
    let text = resolved.to_string_lossy();
    if classify_path(&text) != PathTarget::Local {
        return Err(text.into_owned());
    }
    Ok(resolved)
}

/// Where a link points, as a plain path: relative to its folder, a local disk without `\\?\`.
fn link_target(link: &Path, target: &Path) -> PathBuf {
    let text = target.to_string_lossy();
    for prefix in [r"\\?\", r"\??\"] {
        if let Some(rest) = text.strip_prefix(prefix)
            && let [drive, b':', ..] = rest.as_bytes()
            && drive.is_ascii_alphabetic()
        {
            return PathBuf::from(rest);
        }
    }
    match link.parent() {
        Some(folder) if target.is_relative() => folder.join(target),
        _ => target.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_and_devices_are_refused_before_any_file_call() {
        for folder in [
            "//host/share/x",
            r"\\host\share\x",
            r"\\?\UNC\host\share\x",
            r"\\.\pipe\x",
            r"\\?\C:\work\x",
            r"\??\C:\work\x",
        ] {
            let refused = local_folder(folder.to_owned());
            assert!(
                matches!(refused, Err(LocalPathError::Remote(_))),
                "{folder}"
            );
            let refused = local_file(folder.to_owned());
            assert!(
                matches!(refused, Err(LocalPathError::Remote(_))),
                "{folder}"
            );
            let refused = local_file_below(folder, "docs/adr/a.md");
            assert!(
                matches!(refused, Err(LocalPathError::Remote(_))),
                "{folder}"
            );
        }
    }

    #[test]
    fn only_a_full_path_to_an_existing_folder_opens() {
        for folder in ["wt/ARC-1", "ARC-1", ""] {
            let refused = local_folder(folder.to_owned());
            assert!(
                matches!(refused, Err(LocalPathError::Relative(_))),
                "{folder}"
            );
        }
        let dir = tempfile::tempdir().unwrap();
        let here = dir.path().to_string_lossy().into_owned();
        assert_eq!(local_folder(here.clone()).unwrap(), here);
        let gone = dir.path().join("gone").to_string_lossy().into_owned();
        assert!(matches!(local_folder(gone), Err(LocalPathError::Gone(_))));
    }

    #[test]
    fn only_a_full_path_to_an_existing_plain_file_opens() {
        for file in ["a.md", "docs/a.md", ""] {
            let refused = local_file(file.to_owned());
            assert!(
                matches!(refused, Err(LocalPathError::Relative(_))),
                "{file}"
            );
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.md");
        fs::write(&file, "# A\n").unwrap();
        let text = file.to_string_lossy().into_owned();
        assert_eq!(local_file(text.clone()).unwrap(), text);
        let gone = dir.path().join("gone.md").to_string_lossy().into_owned();
        assert!(matches!(local_file(gone), Err(LocalPathError::NotAFile(_))));
        // a folder is no file
        let folder = dir.path().to_string_lossy().into_owned();
        assert!(matches!(
            local_file(folder),
            Err(LocalPathError::NotAFile(_))
        ));
    }

    #[test]
    fn a_file_below_the_checkout_opens_and_a_missing_one_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("docs").join("adr");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("0001-a.md"), "# A\n").unwrap();
        let root = dir.path().to_string_lossy().into_owned();
        let opened = local_file_below(&root, "docs/adr/0001-a.md").unwrap();
        assert_eq!(PathBuf::from(opened), folder.join("0001-a.md"));
        for missing in ["docs/adr/0002-b.md", "docs/plans/a.md", "GLOSSARY.md"] {
            let refused = local_file_below(&root, missing);
            assert!(
                matches!(refused, Err(LocalPathError::NotAFile(_))),
                "{missing}"
            );
        }
        let gone = dir.path().join("gone").to_string_lossy().into_owned();
        assert!(matches!(
            local_file_below(&gone, "GLOSSARY.md"),
            Err(LocalPathError::Gone(_))
        ));
    }

    #[test]
    fn a_link_on_the_way_to_a_share_is_refused() {
        let link = Path::new("/wt/link");
        for target in ["//host/share/x", r"\\host\share\x", r"\\?\UNC\host\share\x"] {
            assert_eq!(
                local_target(link, Path::new(target)),
                Err(target.to_owned()),
                "{target}"
            );
        }
        assert_eq!(
            local_target(link, Path::new("other")),
            Ok(PathBuf::from("/wt/other"))
        );
    }

    #[test]
    fn a_link_to_a_local_folder_reads_as_a_plain_path() {
        let link = Path::new("/wt/link");
        assert_eq!(
            link_target(link, Path::new("other")),
            Path::new("/wt/other")
        );
        for target in [r"\\?\C:\work\x", r"\??\C:\work\x"] {
            assert_eq!(
                link_target(link, Path::new(target)),
                Path::new(r"C:\work\x")
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_to_a_share_is_never_followed() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("wt");
        std::os::unix::fs::symlink("//host/share/x", &link).unwrap();
        let folder = link.join("ARC-1").to_string_lossy().into_owned();
        assert!(matches!(
            local_folder(folder.clone()),
            Err(LocalPathError::Remote(_))
        ));
        assert!(matches!(local_file(folder), Err(LocalPathError::Remote(_))));
        let local = dir.path().join("local");
        fs::create_dir(&local).unwrap();
        let chain = dir.path().join("chain");
        std::os::unix::fs::symlink(&local, &chain).unwrap();
        let ok = chain.to_string_lossy().into_owned();
        assert_eq!(local_folder(ok.clone()).unwrap(), ok);
        let around = dir.path().join("around");
        std::os::unix::fs::symlink(&around, &around).unwrap();
        let looped = around.to_string_lossy().into_owned();
        assert!(matches!(
            local_folder(looped),
            Err(LocalPathError::Links(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_below_the_checkout_is_refused_whatever_it_points_at() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("secret.md"), "# Secret\n").unwrap();
        fs::create_dir_all(dir.path().join("docs")).unwrap();
        // a linked folder of the allow-list
        std::os::unix::fs::symlink(outside.path(), dir.path().join("docs/adr")).unwrap();
        // a linked file
        std::os::unix::fs::symlink(
            outside.path().join("secret.md"),
            dir.path().join("GLOSSARY.md"),
        )
        .unwrap();
        let root = dir.path().to_string_lossy().into_owned();
        for relative in ["docs/adr/secret.md", "GLOSSARY.md"] {
            let refused = local_file_below(&root, relative);
            assert!(
                matches!(refused, Err(LocalPathError::Linked(_))),
                "{relative}"
            );
        }
        // and a file made a link after the folder was listed is no plain file for `local_file`
        let linked = dir
            .path()
            .join("GLOSSARY.md")
            .to_string_lossy()
            .into_owned();
        assert!(matches!(
            local_file(linked),
            Err(LocalPathError::NotAFile(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_checkout_behind_a_local_link_opens() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        fs::create_dir(&real).unwrap();
        fs::write(real.join("GLOSSARY.md"), "# Terms\n").unwrap();
        let linked = dir.path().join("linked");
        std::os::unix::fs::symlink(&real, &linked).unwrap();
        let root = linked.to_string_lossy().into_owned();
        assert!(local_file_below(&root, "GLOSSARY.md").is_ok());
    }

    #[cfg(windows)]
    fn junction(link: &Path, target: &Path) {
        let made = std::process::Command::new("cmd.exe")
            .arg("/c")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        assert!(fs::symlink_metadata(link).unwrap().file_type().is_symlink());
    }

    #[cfg(windows)]
    #[test]
    fn a_junction_to_a_local_folder_opens() {
        let dir = tempfile::tempdir().unwrap();
        let local = dir.path().join("local");
        fs::create_dir(&local).unwrap();
        let link = dir.path().join("junction");
        junction(&link, &local);
        let folder = link.to_string_lossy().into_owned();
        assert_eq!(local_folder(folder.clone()).unwrap(), folder);
    }

    #[cfg(windows)]
    #[test]
    fn a_junction_below_the_checkout_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("secret.md"), "# Secret\n").unwrap();
        fs::create_dir_all(dir.path().join("docs")).unwrap();
        junction(&dir.path().join("docs").join("adr"), outside.path());
        let root = dir.path().to_string_lossy().into_owned();
        let refused = local_file_below(&root, "docs/adr/secret.md");
        assert!(matches!(refused, Err(LocalPathError::Linked(_))));
    }
}
