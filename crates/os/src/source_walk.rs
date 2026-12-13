//! Lists and reads the Markdown files of a folder without following links.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

/// Which files a walk picks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WalkFiles {
    /// Every `*.md` file.
    Markdown,
    /// The `SKILL.md` of each skill folder; a skill folder is not entered further.
    Skills,
    /// The files with one of the script extensions.
    Scripts,
}

/// The name of a skill's file, in any letter case.
const SKILL_FILE: &str = "SKILL.md";

/// Which files below a folder a walk returns, and where it stops.
#[derive(Debug, Clone, Copy)]
pub struct WalkRules<'a> {
    pub files: WalkFiles,
    /// File endings with their dot, in any letter case; the files of [`WalkFiles::Scripts`].
    pub script_extensions: &'a [&'a str],
    /// Script files above this size are counted as skipped.
    pub script_bytes: u64,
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
    /// Folders and entries that could not be read, or vanished during the walk.
    pub problems: u64,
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
    /// Not UTF-8.
    Skipped,
    /// Larger than the limit.
    TooLarge,
    /// A link, a folder or nothing any more.
    Gone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Dir,
    Link,
    Other,
}

/// One entry of a folder as a walk sees it.
struct Child {
    name: OsString,
    path: PathBuf,
    kind: io::Result<Kind>,
}

/// The folders a walk reads; the real one is the disk.
trait Folders {
    /// The entries of `dir`; one that cannot be read is an error of its own.
    fn children(&self, dir: &Path) -> io::Result<Vec<io::Result<Child>>>;
    fn size(&self, file: &Path) -> io::Result<u64>;
}

struct Disk;

impl Folders for Disk {
    fn children(&self, dir: &Path) -> io::Result<Vec<io::Result<Child>>> {
        Ok(fs::read_dir(dir)?
            .map(|entry| {
                let entry = entry?;
                let kind = entry.file_type().map(|kind| {
                    if kind.is_symlink() {
                        Kind::Link
                    } else if kind.is_dir() {
                        Kind::Dir
                    } else if kind.is_file() {
                        Kind::File
                    } else {
                        Kind::Other
                    }
                });
                Ok(Child {
                    name: entry.file_name(),
                    path: entry.path(),
                    kind,
                })
            })
            .collect())
    }

    fn size(&self, file: &Path) -> io::Result<u64> {
        Ok(fs::symlink_metadata(file)?.len())
    }
}

fn matches_name(name: &str, list: &[&str]) -> bool {
    list.iter().any(|item| item.eq_ignore_ascii_case(name))
}

/// The size limit of a file the walk picks; none when it does not pick the file.
fn size_limit(rules: &WalkRules<'_>, name: &str) -> Option<u64> {
    match rules.files {
        WalkFiles::Markdown => is_markdown(name).then_some(rules.max_bytes),
        WalkFiles::Skills => name
            .eq_ignore_ascii_case(SKILL_FILE)
            .then_some(rules.max_bytes),
        WalkFiles::Scripts => rules
            .script_extensions
            .iter()
            .any(|end| {
                name.len() > end.len()
                    && name
                        .get(name.len() - end.len()..)
                        .is_some_and(|tail| tail.eq_ignore_ascii_case(end))
            })
            .then_some(rules.script_bytes),
    }
}

fn is_markdown(name: &str) -> bool {
    name.len() > 3
        && name
            .get(name.len() - 3..)
            .is_some_and(|end| end.eq_ignore_ascii_case(".md"))
}

/// The `*.md` files below `root`, no link followed; unreadable parts count in `problems`.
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
    walk_on(&Disk, root, rules)
}

fn walk_on(folders: &dyn Folders, root: &Path, rules: &WalkRules<'_>) -> Result<Walked, WalkError> {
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
        let listed = match folders.children(&dir) {
            Ok(listed) => listed,
            // the folder the person named must be readable; one below it may not be
            Err(error) if dir == root => return Err(error.into()),
            Err(_) => {
                walked.problems += 1;
                continue;
            }
        };
        let mut children = Vec::with_capacity(listed.len());
        for child in listed {
            match child {
                Ok(child) => children.push(child),
                Err(_) => walked.problems += 1,
            }
        }
        children.sort_by(|left, right| left.name.cmp(&right.name));
        // a skill folder holds its own files; what lies below it belongs to the skill
        let skill_folder = rules.files == WalkFiles::Skills
            && children.iter().any(|child| {
                matches!(child.kind, Ok(Kind::File))
                    && child
                        .name
                        .to_str()
                        .is_some_and(|name| name.eq_ignore_ascii_case(SKILL_FILE))
            });
        let mut subfolders = Vec::new();
        for child in children {
            looked += 1;
            if looked > rules.max_entries {
                walked.truncated = true;
                walked.files.sort();
                return Ok(walked);
            }
            let Ok(name) = child.name.into_string() else {
                walked.unnamed += 1;
                continue;
            };
            let Ok(kind) = child.kind else {
                walked.problems += 1;
                continue;
            };
            let relative = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            match kind {
                Kind::Link | Kind::Other => {}
                Kind::Dir => {
                    if !skill_folder && !matches_name(&name, rules.skip_dirs) {
                        let here = inside
                            || rules
                                .only_in_dir
                                .is_some_and(|only| only.eq_ignore_ascii_case(&name));
                        subfolders.push((child.path, relative, here));
                    }
                }
                Kind::File => {
                    if !inside || matches_name(&name, rules.skip_files) {
                        continue;
                    }
                    let Some(limit) = size_limit(rules, &name) else {
                        continue;
                    };
                    match folders.size(&child.path) {
                        Ok(size) if size > limit => walked.skipped.push(relative),
                        Ok(_) if walked.files.len() >= rules.max_files => {
                            walked.truncated = true;
                            walked.files.sort();
                            return Ok(walked);
                        }
                        Ok(_) => walked.files.push(relative),
                        Err(_) => walked.problems += 1,
                    }
                }
            }
        }
        pending.extend(subfolders.into_iter().rev());
    }
    walked.files.sort();
    Ok(walked)
}

/// Which files below a folder a search by name returns, and where it stops.
#[derive(Debug, Clone, Copy)]
pub struct FindRules<'a> {
    /// File names that count, in any letter case.
    pub names: &'a [&'a str],
    pub skip_dirs: &'a [&'a str],
    /// Folders left out by their path below the root, `/` between names, in any letter case.
    pub skip_paths: &'a [&'a str],
    /// Folder levels below the root that are entered; deeper ones are left out.
    pub max_depth: usize,
    /// Files returned at most; the search stops at the next one.
    pub max_files: usize,
    /// Directory entries looked at most.
    pub max_entries: usize,
}

/// The files a search by name found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// Paths below the folder with `/` between names, sorted.
    pub files: Vec<String>,
    /// Folders and entries that could not be read, or vanished during the search.
    pub problems: u64,
    /// A limit stopped the search before it saw everything.
    pub truncated: bool,
}

/// The plain files named in `rules` below `root`, no link followed.
pub fn find_named(root: &Path, rules: &FindRules<'_>) -> Result<Found, WalkError> {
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
    find_on(&Disk, root, rules)
}

fn find_on(folders: &dyn Folders, root: &Path, rules: &FindRules<'_>) -> Result<Found, WalkError> {
    let mut found = Found::default();
    let mut looked = 0usize;
    // folders still to read: the path, the path below the root and the level
    let mut pending: Vec<(PathBuf, String, usize)> = vec![(root.to_path_buf(), String::new(), 0)];
    while let Some((dir, prefix, level)) = pending.pop() {
        let listed = match folders.children(&dir) {
            Ok(listed) => listed,
            Err(error) if dir == root => return Err(error.into()),
            Err(_) => {
                found.problems += 1;
                continue;
            }
        };
        let mut children = Vec::with_capacity(listed.len());
        for child in listed {
            match child {
                Ok(child) => children.push(child),
                Err(_) => found.problems += 1,
            }
        }
        children.sort_by(|left, right| left.name.cmp(&right.name));
        let mut subfolders = Vec::new();
        for child in children {
            looked += 1;
            if looked > rules.max_entries {
                found.truncated = true;
                found.files.sort();
                return Ok(found);
            }
            let Ok(name) = child.name.into_string() else {
                continue;
            };
            let Ok(kind) = child.kind else {
                found.problems += 1;
                continue;
            };
            let relative = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            match kind {
                Kind::Dir => {
                    if level < rules.max_depth
                        && !matches_name(&name, rules.skip_dirs)
                        && !matches_name(&relative, rules.skip_paths)
                    {
                        subfolders.push((child.path, relative, level + 1));
                    }
                }
                Kind::File if matches_name(&name, rules.names) => {
                    if found.files.len() >= rules.max_files {
                        found.truncated = true;
                        found.files.sort();
                        return Ok(found);
                    }
                    found.files.push(relative);
                }
                Kind::Link | Kind::Other | Kind::File => {}
            }
        }
        pending.extend(subfolders.into_iter().rev());
    }
    found.files.sort();
    Ok(found)
}

/// Whether `path` is a link itself; a path that is not there is none.
#[must_use]
pub fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

/// The folder in `parent` called `name` in any letter case; links are no folders, bounded.
pub fn folder_named(parent: &Path, name: &str, max_entries: usize) -> io::Result<Option<String>> {
    match fs::symlink_metadata(parent.join(name)) {
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {
            return Ok(Some(name.to_owned()));
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let entries = match fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut matching: Vec<String> = Vec::new();
    for entry in entries.take(max_entries).flatten() {
        let (Ok(kind), Ok(found)) = (entry.file_type(), entry.file_name().into_string()) else {
            continue;
        };
        if kind.is_dir() && !kind.is_symlink() && found.eq_ignore_ascii_case(name) {
            matching.push(found);
        }
    }
    matching.sort();
    Ok(matching.into_iter().next())
}

/// The path below `root`; none when the root or a folder on the way is a link or missing.
fn below(root: &Path, relative: &str, folder: bool) -> io::Result<Option<PathBuf>> {
    match fs::symlink_metadata(root) {
        Ok(meta) if meta.file_type().is_symlink() || (folder && !meta.is_dir()) => {
            return Ok(None);
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    }
    let names: Vec<Component<'_>> = Path::new(relative).components().collect();
    let mut path = root.to_path_buf();
    for (at, part) in names.iter().enumerate() {
        let Component::Normal(name) = part else {
            return Ok(None);
        };
        path.push(name);
        if folder || at + 1 < names.len() {
            match fs::symlink_metadata(&path) {
                Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
                Ok(_) => return Ok(None),
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(error),
            }
        }
    }
    Ok(Some(path))
}

/// The plain file below `root`, opened, and its path as on disk; a swapped-in link is refused.
fn open_below(root: &Path, relative: &str) -> io::Result<Option<(fs::File, PathBuf)>> {
    let Some(path) = below(root, relative, false)? else {
        return Ok(None);
    };
    let Some(file) = open_plain(&path)? else {
        return Ok(None);
    };
    let Some(root) = canonical(root)? else {
        return Ok(None);
    };
    let real = real_path(&file)?;
    Ok(under(&root, &real).map(|rest| (file, rest.to_path_buf())))
}

/// The canonical form of `path`; none when it is gone.
fn canonical(path: &Path) -> io::Result<Option<PathBuf>> {
    match fs::canonicalize(path) {
        Ok(path) => Ok(Some(path)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// What follows `root` in `real`; none when `real` is the root or lies elsewhere.
fn under<'a>(root: &Path, real: &'a Path) -> Option<&'a Path> {
    real.strip_prefix(root)
        .ok()
        .filter(|rest| rest.components().next().is_some())
}

/// The path an open file really has, links resolved.
fn real_path(file: &fs::File) -> io::Result<PathBuf> {
    #[cfg(windows)]
    {
        crate::windows::final_path(file)
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
    }
    #[cfg(target_os = "macos")]
    {
        let mut path = PathBuf::new();
        nix::fcntl::fcntl(file, nix::fcntl::FcntlArg::F_GETPATH(&mut path))
            .map_err(io::Error::from)?;
        Ok(path)
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = file;
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// The file at `relative` below `root` as text; the root and its folders must be no links.
pub fn read_markdown(root: &Path, relative: &str, max_bytes: u64) -> io::Result<ReadText> {
    match open_below(root, relative)? {
        // another letter case than asked for is another document
        Some((file, rest)) if rest == Path::new(relative) => read_open(file, max_bytes),
        _ => Ok(ReadText::Gone),
    }
}

/// The first `max_bytes` of the file at `relative` below `root`, cut at a character boundary.
pub fn read_markdown_head(root: &Path, relative: &str, max_bytes: usize) -> io::Result<ReadText> {
    let Some((file, rest)) = open_below(root, relative)? else {
        return Ok(ReadText::Gone);
    };
    if rest != Path::new(relative) {
        return Ok(ReadText::Gone);
    }
    let mut bytes = Vec::new();
    file.take(max_bytes as u64).read_to_end(&mut bytes)?;
    Ok(match String::from_utf8(bytes) {
        Ok(text) => ReadText::Text(text),
        Err(error) if error.utf8_error().error_len().is_none() => {
            let valid = error.utf8_error().valid_up_to();
            let mut bytes = error.into_bytes();
            bytes.truncate(valid);
            String::from_utf8(bytes).map_or(ReadText::Skipped, ReadText::Text)
        }
        Err(_) => ReadText::Skipped,
    })
}

/// Replaces the file at `relative` below `root`; false when the root or a folder is a link or gone.
pub fn replace_markdown(root: &Path, relative: &str, bytes: &[u8]) -> io::Result<bool> {
    let Some(path) = below(root, relative, false)? else {
        return Ok(false);
    };
    // the rename puts the new file in place of a link at the end, never through it
    crate::files::write_atomic(&path, bytes)?;
    Ok(true)
}

/// A plain file as a folder lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderFile {
    pub name: String,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

/// The plain files of one folder; `truncated` when it held more entries than were looked at.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderFiles {
    /// By name.
    pub files: Vec<FolderFile>,
    pub truncated: bool,
}

fn folder_file(name: String, meta: &fs::Metadata) -> FolderFile {
    FolderFile {
        name,
        size: meta.len(),
        modified: meta.modified().ok(),
    }
}

/// The plain file below `root`, named as on disk (case may differ); none for a link or nothing.
pub fn plain_file(root: &Path, relative: &str) -> io::Result<Option<FolderFile>> {
    let Some((file, rest)) = open_below(root, relative)? else {
        return Ok(None);
    };
    let name = rest
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned);
    let meta = file.metadata()?;
    Ok(name.map(|name| folder_file(name, &meta)))
}

/// The plain files in `folder` below `root` that `keep` accepts; only `max_entries` are looked at.
pub fn plain_files(
    root: &Path,
    folder: &str,
    max_entries: usize,
    keep: impl Fn(&str) -> bool,
) -> io::Result<Option<FolderFiles>> {
    let Some(path) = below(root, folder, true)? else {
        return Ok(None);
    };
    let entries = match fs::read_dir(&path) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut listed = FolderFiles::default();
    for (looked, entry) in entries.enumerate() {
        if looked >= max_entries {
            listed.truncated = true;
            break;
        }
        let Ok(entry) = entry else { continue };
        let (Ok(kind), Ok(name)) = (entry.file_type(), entry.file_name().into_string()) else {
            continue;
        };
        if !kind.is_file() || kind.is_symlink() || !keep(&name) {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            listed.files.push(folder_file(name, &meta));
        }
    }
    // a link swapped in after the folder checks would lead the listing out of the root
    let (Some(root), Some(real)) = (canonical(root)?, canonical(&path)?) else {
        return Ok(None);
    };
    if !real.starts_with(&root) {
        return Ok(None);
    }
    listed
        .files
        .sort_by(|left, right| left.name.cmp(&right.name));
    Ok(Some(listed))
}

/// `FILE_FLAG_OPEN_REPARSE_POINT`: open a link itself instead of what it points to.
#[cfg(windows)]
const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
/// `FILE_ATTRIBUTE_REPARSE_POINT`.
#[cfg(windows)]
const REPARSE_POINT: u32 = 0x0400;

/// Opens `path` without following a link in its last part; a named pipe opens at once.
fn open_no_follow(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use nix::fcntl::OFlag;
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags((OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK).bits());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(OPEN_REPARSE_POINT);
    }
    options.open(path)
}

/// What an opened handle turned out to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Handle {
    Plain,
    /// A link, a folder, a pipe or the like: no file to read.
    Other,
    /// A reparse point that is no link, such as a cloud placeholder: open it normally.
    Placeholder,
}

/// `link` is a name-surrogate reparse point (symlink or junction), the rule of `is_symlink`.
fn handle_of(link: bool, reparse: bool, file: bool) -> Handle {
    if link {
        Handle::Other
    } else if reparse {
        Handle::Placeholder
    } else if file {
        Handle::Plain
    } else {
        Handle::Other
    }
}

fn handle_kind(file: &fs::File) -> io::Result<Handle> {
    let meta = file.metadata()?;
    #[cfg(windows)]
    let reparse = {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & REPARSE_POINT != 0
    };
    #[cfg(not(windows))]
    let reparse = false;
    Ok(handle_of(
        meta.file_type().is_symlink(),
        reparse,
        meta.is_file(),
    ))
}

/// The file `path` opened as a plain file; none for a link, a folder, a pipe or nothing.
fn open_plain(path: &Path) -> io::Result<Option<fs::File>> {
    // a pipe or a folder is told before anything is opened
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => {}
        Ok(_) => return Ok(None),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    }
    let file = match open_no_follow(path) {
        Ok(file) => file,
        // swapped for a link or a folder since the check, or removed
        Err(error) => {
            return match fs::symlink_metadata(path) {
                Ok(meta) if !meta.is_file() || meta.file_type().is_symlink() => Ok(None),
                Err(gone) if gone.kind() == io::ErrorKind::NotFound => Ok(None),
                _ => Err(error),
            };
        }
    };
    Ok(Some(match handle_kind(&file)? {
        Handle::Plain => file,
        Handle::Other => return Ok(None),
        // the provider of the placeholder fetches the content on a normal open
        Handle::Placeholder => {
            let normal = fs::File::open(path)?;
            if !normal.metadata()?.is_file() {
                return Ok(None);
            }
            normal
        }
    }))
}

/// The file `path` itself as text; a link in its last part is never followed.
pub fn read_file(path: &Path, max_bytes: u64) -> io::Result<ReadText> {
    match open_plain(path)? {
        Some(file) => read_open(file, max_bytes),
        None => Ok(ReadText::Gone),
    }
}

fn read_open(file: fs::File, max_bytes: u64) -> io::Result<ReadText> {
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Ok(ReadText::TooLarge);
    }
    Ok(String::from_utf8(bytes).map_or(ReadText::Skipped, ReadText::Text))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULES: WalkRules<'static> = WalkRules {
        files: WalkFiles::Markdown,
        script_extensions: &[],
        script_bytes: 0,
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
            ReadText::TooLarge
        );
    }

    const SCRIPTS: &[&str] = &[".sh", ".PS1", ".py"];

    #[test]
    fn a_skills_walk_takes_the_skill_file_of_each_folder_and_nothing_below_it() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "a/SKILL.md", "a");
        touch(dir.path(), "a/more.md", "no");
        touch(dir.path(), "a/scripts/run.sh", "no");
        touch(dir.path(), "a/nested/SKILL.md", "no, inside a skill");
        touch(dir.path(), "group/b/skill.MD", "b");
        touch(dir.path(), "group/readme.md", "no");
        touch(dir.path(), "loose.md", "no");
        touch(dir.path(), "node_modules/c/SKILL.md", "no");
        let rules = WalkRules {
            files: WalkFiles::Skills,
            ..RULES
        };
        let walked = walk_markdown(dir.path(), &rules).unwrap();
        assert_eq!(walked.files, ["a/SKILL.md", "group/b/skill.MD"]);
        // the folder itself may be a skill
        let inside = walk_markdown(&dir.path().join("a"), &rules).unwrap();
        assert_eq!(inside.files, ["SKILL.md"]);
    }

    #[test]
    fn a_scripts_walk_takes_script_endings_under_their_own_size_limit() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "a.sh", "ok");
        touch(dir.path(), "sub/B.PS1", "ok");
        touch(dir.path(), "sub/c.py", "0123456789ab");
        touch(dir.path(), "sub/d.md", "no");
        touch(dir.path(), "sub/sh", "no ending");
        touch(dir.path(), ".sh", "no name");
        touch(dir.path(), "node_modules/e.sh", "no");
        let rules = WalkRules {
            files: WalkFiles::Scripts,
            script_extensions: SCRIPTS,
            script_bytes: 10,
            ..RULES
        };
        let walked = walk_markdown(dir.path(), &rules).unwrap();
        assert_eq!(walked.files, ["a.sh", "sub/B.PS1"]);
        assert_eq!(walked.skipped, ["sub/c.py"]);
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

    /// A name, its kind and its size or the error reading it.
    type Entry = (&'static str, Kind, io::Result<u64>);

    /// Folders in memory: a folder maps to its entries, a missing key cannot be read.
    struct Faulty {
        folders: Vec<(PathBuf, Vec<Entry>)>,
    }

    impl Folders for Faulty {
        fn children(&self, dir: &Path) -> io::Result<Vec<io::Result<Child>>> {
            let Some((_, entries)) = self.folders.iter().find(|(path, _)| path == dir) else {
                return Err(io::Error::from(io::ErrorKind::PermissionDenied));
            };
            Ok(entries
                .iter()
                .map(|(name, kind, _)| {
                    Ok(Child {
                        name: OsString::from(name),
                        path: dir.join(name),
                        kind: Ok(*kind),
                    })
                })
                .collect())
        }

        fn size(&self, file: &Path) -> io::Result<u64> {
            let name = file.file_name().unwrap().to_str().unwrap();
            let parent = file.parent().unwrap();
            let (_, entries) = self
                .folders
                .iter()
                .find(|(path, _)| path == parent)
                .unwrap();
            let (_, _, size) = entries.iter().find(|(entry, _, _)| *entry == name).unwrap();
            match size {
                Ok(size) => Ok(*size),
                Err(error) => Err(io::Error::from(error.kind())),
            }
        }
    }

    #[test]
    fn an_unreadable_folder_is_counted_and_the_rest_is_still_listed() {
        let root = PathBuf::from("/repo");
        let faulty = Faulty {
            folders: vec![(
                root.clone(),
                vec![
                    ("a.md", Kind::File, Ok(1)),
                    ("locked", Kind::Dir, Ok(0)),
                    ("z.md", Kind::File, Ok(1)),
                ],
            )],
        };
        let walked = walk_on(&faulty, &root, &RULES).unwrap();
        assert_eq!(walked.files, ["a.md", "z.md"]);
        assert_eq!(walked.problems, 1);
        assert!(!walked.truncated);
    }

    #[test]
    fn a_file_that_vanishes_during_the_walk_is_counted_not_fatal() {
        let root = PathBuf::from("/repo");
        let faulty = Faulty {
            folders: vec![(
                root.clone(),
                vec![
                    ("a.md", Kind::File, Ok(1)),
                    (
                        "gone.md",
                        Kind::File,
                        Err(io::Error::from(io::ErrorKind::NotFound)),
                    ),
                ],
            )],
        };
        let walked = walk_on(&faulty, &root, &RULES).unwrap();
        assert_eq!(walked.files, ["a.md"]);
        assert_eq!(walked.problems, 1);
    }

    #[test]
    fn the_folder_the_person_named_must_be_readable() {
        let faulty = Faulty { folders: vec![] };
        let error = walk_on(&faulty, Path::new("/repo"), &RULES).unwrap_err();
        assert!(matches!(error, WalkError::Io(_)));
    }

    #[test]
    fn a_link_in_a_folder_on_the_way_reads_as_gone() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        touch(outside.path(), "secret.md", "s");
        touch(dir.path(), "real/a.md", "a");
        make_dir_link(outside.path(), &dir.path().join("linked"));
        assert_eq!(
            read_markdown(dir.path(), "linked/secret.md", 100).unwrap(),
            ReadText::Gone
        );
        assert_eq!(
            read_markdown(dir.path(), "real/a.md", 100).unwrap(),
            ReadText::Text(String::from("a"))
        );
    }

    #[test]
    fn a_link_as_the_root_reads_as_gone() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        touch(outside.path(), "secret.md", "s");
        let link = dir.path().join("rootlink");
        make_dir_link(outside.path(), &link);
        assert_eq!(
            read_markdown(&link, "secret.md", 100).unwrap(),
            ReadText::Gone
        );
    }

    #[test]
    fn a_file_is_replaced_in_place() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "docs/a.md", "old");
        touch(dir.path(), "docs/b.md", "other");
        assert!(replace_markdown(dir.path(), "docs/a.md", b"new\r\n").unwrap());
        assert_eq!(fs::read(dir.path().join("docs/a.md")).unwrap(), b"new\r\n");
        assert_eq!(fs::read(dir.path().join("docs/b.md")).unwrap(), b"other");
    }

    #[test]
    fn nothing_is_written_through_a_link_on_the_way_or_at_the_root() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        touch(outside.path(), "secret.md", "s");
        make_dir_link(outside.path(), &dir.path().join("linked"));
        assert!(!replace_markdown(dir.path(), "linked/secret.md", b"x").unwrap());
        let root_link = dir.path().join("rootlink");
        make_dir_link(outside.path(), &root_link);
        assert!(!replace_markdown(&root_link, "secret.md", b"x").unwrap());
        assert_eq!(fs::read(outside.path().join("secret.md")).unwrap(), b"s");
    }

    #[test]
    fn a_folder_or_root_that_is_gone_is_not_made() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!replace_markdown(dir.path(), "docs/a.md", b"x").unwrap());
        assert!(!replace_markdown(&dir.path().join("none"), "a.md", b"x").unwrap());
        assert!(!dir.path().join("docs").exists());
    }

    #[test]
    #[cfg_attr(
        windows,
        ignore = "creating a file symlink needs the symlink privilege of Windows"
    )]
    fn a_link_at_the_end_is_replaced_and_its_target_stays() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "secret.md", "s");
        let link = dir.path().join("l.md");
        make_file_link(&dir.path().join("secret.md"), &link);
        assert!(replace_markdown(dir.path(), "l.md", b"x").unwrap());
        assert_eq!(fs::read(dir.path().join("secret.md")).unwrap(), b"s");
        assert!(
            !fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    #[cfg(unix)]
    fn make_file_link(target: &Path, link: &Path) {
        std::os::unix::fs::symlink(target, link).unwrap();
    }

    #[cfg(windows)]
    fn make_file_link(target: &Path, link: &Path) {
        std::os::windows::fs::symlink_file(target, link).unwrap();
    }

    #[cfg(unix)]
    fn make_dir_link(target: &Path, link: &Path) {
        std::os::unix::fs::symlink(target, link).unwrap();
    }

    #[cfg(windows)]
    fn make_dir_link(target: &Path, link: &Path) {
        let made = std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }

    #[cfg(unix)]
    #[test]
    fn opening_a_link_swapped_in_after_the_check_fails_without_following_it() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "secret.md", "s");
        let link = dir.path().join("l.md");
        std::os::unix::fs::symlink(dir.path().join("secret.md"), &link).unwrap();
        assert!(open_no_follow(&link).is_err());
        assert_eq!(read_file(&link, 100).unwrap(), ReadText::Gone);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "creating a file symlink needs the symlink privilege of Windows"]
    fn opening_a_file_link_swapped_in_after_the_check_reads_as_gone() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "secret.md", "s");
        let link = dir.path().join("l.md");
        std::os::windows::fs::symlink_file(dir.path().join("secret.md"), &link).unwrap();
        assert_eq!(read_file(&link, 100).unwrap(), ReadText::Gone);
    }

    #[test]
    fn only_name_surrogates_and_non_files_are_refused_and_other_reparse_points_are_read() {
        // link, reparse point, file
        assert_eq!(handle_of(false, false, true), Handle::Plain);
        assert_eq!(handle_of(true, true, false), Handle::Other);
        assert_eq!(handle_of(true, true, true), Handle::Other);
        assert_eq!(handle_of(false, true, true), Handle::Placeholder);
        assert_eq!(handle_of(false, false, false), Handle::Other);
    }

    #[cfg(unix)]
    fn make_fifo(path: &Path) {
        nix::unistd::mkfifo(path, nix::sys::stat::Mode::S_IRWXU).unwrap();
    }

    /// Runs `work` on a thread; a call that blocks fails the test instead of hanging it.
    #[cfg(unix)]
    fn within_a_few_seconds<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(work());
        });
        receiver
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the call blocked")
    }

    #[cfg(unix)]
    #[test]
    fn a_named_pipe_reads_as_gone_without_blocking() {
        let dir = tempfile::tempdir().unwrap();
        let pipe = dir.path().join("x.md");
        make_fifo(&pipe);
        let read = within_a_few_seconds(move || read_file(&pipe, 100).unwrap());
        assert_eq!(read, ReadText::Gone);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_swapped_for_a_named_pipe_after_the_check_does_not_block_the_open() {
        let dir = tempfile::tempdir().unwrap();
        let pipe = dir.path().join("x.md");
        make_fifo(&pipe);
        let kind = within_a_few_seconds(move || {
            let file = open_no_follow(&pipe).unwrap();
            handle_kind(&file).unwrap()
        });
        assert_eq!(kind, Handle::Other);
    }

    #[test]
    fn a_head_is_cut_at_a_character_boundary() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "a.md", "a\u{e4}b");
        let head = |bytes| read_markdown_head(dir.path(), "a.md", bytes).unwrap();
        assert_eq!(head(1), ReadText::Text(String::from("a")));
        assert_eq!(head(2), ReadText::Text(String::from("a")));
        assert_eq!(head(3), ReadText::Text(String::from("a\u{e4}")));
        assert_eq!(head(100), ReadText::Text(String::from("a\u{e4}b")));
    }

    #[test]
    fn a_head_with_bytes_that_are_no_text_is_skipped() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("b.md"), [0xff, b'a']).unwrap();
        assert_eq!(
            read_markdown_head(dir.path(), "b.md", 100).unwrap(),
            ReadText::Skipped
        );
        assert_eq!(
            read_markdown_head(dir.path(), "none.md", 100).unwrap(),
            ReadText::Gone
        );
    }

    #[test]
    fn a_head_behind_a_link_reads_as_gone() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        touch(outside.path(), "secret.md", "s");
        make_dir_link(outside.path(), &dir.path().join("linked"));
        assert_eq!(
            read_markdown_head(dir.path(), "linked/secret.md", 100).unwrap(),
            ReadText::Gone
        );
    }

    #[test]
    fn a_folder_lists_its_own_plain_files_by_name() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "docs/b.md", "bb");
        touch(dir.path(), "docs/a.md", "a");
        touch(dir.path(), "docs/sub/c.md", "c");
        let listed = plain_files(dir.path(), "docs", 100, |_| true)
            .unwrap()
            .unwrap();
        let names: Vec<&str> = listed.files.iter().map(|file| file.name.as_str()).collect();
        assert_eq!(names, ["a.md", "b.md"]);
        assert_eq!(listed.files[1].size, 2);
        assert!(listed.files[1].modified.is_some());
        assert!(!listed.truncated);
    }

    #[test]
    fn a_folder_that_is_missing_or_a_link_lists_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        touch(outside.path(), "x/secret.md", "s");
        touch(dir.path(), "plain.md", "p");
        make_dir_link(outside.path(), &dir.path().join("linked"));
        assert_eq!(
            plain_files(dir.path(), "nothing", 100, |_| true).unwrap(),
            None
        );
        assert_eq!(
            plain_files(dir.path(), "linked/x", 100, |_| true).unwrap(),
            None
        );
        assert_eq!(
            plain_files(dir.path(), "linked", 100, |_| true).unwrap(),
            None
        );
        assert_eq!(
            plain_files(dir.path(), "plain.md", 100, |_| true).unwrap(),
            None
        );
    }

    #[test]
    fn a_folder_with_more_entries_than_asked_is_cut() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.md", "b.md", "c.md"] {
            touch(dir.path(), name, "x");
        }
        let listed = plain_files(dir.path(), "", 2, |_| true).unwrap().unwrap();
        assert_eq!(listed.files.len(), 2);
        assert!(listed.truncated);
        assert!(
            !plain_files(dir.path(), "", 3, |_| true)
                .unwrap()
                .unwrap()
                .truncated
        );
    }

    #[test]
    fn a_listing_leaves_out_the_names_the_caller_does_not_keep() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.md", "b.txt", "c.MD"] {
            touch(dir.path(), name, "x");
        }
        let keep = |name: &str| name.to_ascii_lowercase().ends_with(".md");
        let listed = plain_files(dir.path(), "", 100, keep).unwrap().unwrap();
        let names: Vec<&str> = listed.files.iter().map(|file| file.name.as_str()).collect();
        assert_eq!(names, ["a.md", "c.MD"]);
    }

    #[test]
    fn a_path_is_below_a_root_only_when_it_continues_it() {
        let root = Path::new("/work/repo");
        assert_eq!(
            under(root, Path::new("/work/repo/docs/a.md")),
            Some(Path::new("docs/a.md"))
        );
        assert_eq!(under(root, Path::new("/work/repo")), None);
        assert_eq!(under(root, Path::new("/work/repo2/a.md")), None);
        assert_eq!(under(root, Path::new("/elsewhere/repo/a.md")), None);
    }

    #[test]
    fn an_open_file_tells_the_path_it_really_has() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "docs/a.md", "a");
        let file = open_plain(&dir.path().join("docs/a.md")).unwrap().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        let real = real_path(&file).unwrap();
        assert_eq!(under(&root, &real), Some(Path::new("docs/a.md")));
    }

    #[test]
    fn a_file_reached_through_a_link_swapped_in_after_the_check_lies_outside() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        touch(outside.path(), "secret.md", "s");
        make_dir_link(outside.path(), &dir.path().join("docs"));
        // what a swap after the folder check would open: the link is followed in the middle
        let file = open_plain(&dir.path().join("docs/secret.md"))
            .unwrap()
            .unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        assert_eq!(under(&root, &real_path(&file).unwrap()), None);
    }

    #[cfg(windows)]
    #[test]
    fn a_file_asked_for_in_another_letter_case_is_named_as_on_disk_and_not_read() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "docs/a.md", "a");
        let found = plain_file(dir.path(), "docs/A.md").unwrap().unwrap();
        assert_eq!(found.name, "a.md");
        assert_eq!(
            read_markdown(dir.path(), "docs/A.md", 100).unwrap(),
            ReadText::Gone
        );
        assert_eq!(
            read_markdown_head(dir.path(), "docs/A.md", 100).unwrap(),
            ReadText::Gone
        );
        assert_eq!(
            read_markdown(dir.path(), "docs/a.md", 100).unwrap(),
            ReadText::Text(String::from("a"))
        );
    }

    #[test]
    fn one_plain_file_is_found_by_its_path() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        touch(dir.path(), "GLOSSARY.md", "g");
        touch(outside.path(), "x.md", "s");
        make_dir_link(outside.path(), &dir.path().join("linked"));
        let found = plain_file(dir.path(), "GLOSSARY.md").unwrap().unwrap();
        assert_eq!((found.name.as_str(), found.size), ("GLOSSARY.md", 1));
        assert_eq!(plain_file(dir.path(), "none.md").unwrap(), None);
        assert_eq!(plain_file(dir.path(), "linked/x.md").unwrap(), None);
        assert_eq!(plain_file(dir.path(), "linked").unwrap(), None);
    }

    const FIND: FindRules<'static> = FindRules {
        names: &["CLAUDE.md"],
        skip_dirs: &[".git", "node_modules"],
        skip_paths: &[".claude/worktrees"],
        max_depth: 3,
        max_files: 100,
        max_entries: 10_000,
    };

    #[test]
    fn named_files_are_found_in_any_case_below_folders_that_are_not_skipped() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "CLAUDE.md", "a");
        touch(dir.path(), "web/claude.MD", "b");
        touch(dir.path(), ".claude/CLAUDE.md", "c");
        touch(dir.path(), "node_modules/x/CLAUDE.md", "skipped");
        touch(dir.path(), ".git/CLAUDE.md", "skipped");
        touch(dir.path(), "docs/README.md", "other name");
        let found = find_named(dir.path(), &FIND).unwrap();
        assert_eq!(
            found.files,
            [".claude/CLAUDE.md", "CLAUDE.md", "web/claude.MD"]
        );
        assert!(!found.truncated && found.problems == 0);
    }

    #[test]
    fn a_search_enters_folders_down_to_the_depth_limit_only() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "a/b/c/CLAUDE.md", "level three");
        touch(dir.path(), "a/b/c/d/CLAUDE.md", "level four");
        let found = find_named(dir.path(), &FIND).unwrap();
        assert_eq!(found.files, ["a/b/c/CLAUDE.md"]);
    }

    #[test]
    fn a_search_stops_at_the_file_limit_and_the_entry_limit() {
        let dir = tempfile::tempdir().unwrap();
        for n in 0..4 {
            touch(dir.path(), &format!("d{n}/CLAUDE.md"), "x");
        }
        let few = FindRules {
            max_files: 3,
            ..FIND
        };
        let found = find_named(dir.path(), &few).unwrap();
        assert_eq!(found.files.len(), 3);
        assert!(found.truncated);
        let exact = FindRules {
            max_files: 4,
            ..FIND
        };
        let found = find_named(dir.path(), &exact).unwrap();
        assert_eq!(found.files.len(), 4);
        assert!(!found.truncated);
        let entries = FindRules {
            max_entries: 3,
            ..FIND
        };
        assert!(find_named(dir.path(), &entries).unwrap().truncated);
    }

    #[test]
    fn a_search_skips_folders_by_their_path_below_the_root() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "CLAUDE.md", "a");
        touch(dir.path(), ".claude/worktrees/w1/CLAUDE.md", "w");
        touch(dir.path(), ".Claude/Worktrees/w2/CLAUDE.md", "w");
        touch(dir.path(), ".claude/other/CLAUDE.md", "o");
        touch(dir.path(), "sub/.claude/worktrees/CLAUDE.md", "deeper");
        let found = find_named(dir.path(), &FIND).unwrap();
        assert_eq!(
            found.files,
            [
                ".claude/other/CLAUDE.md",
                "CLAUDE.md",
                "sub/.claude/worktrees/CLAUDE.md"
            ]
        );
    }

    #[test]
    fn a_link_is_told_from_a_file_a_folder_and_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        touch(dir.path(), "a.md", "a");
        make_dir_link(outside.path(), &dir.path().join("linked"));
        assert!(is_link(&dir.path().join("linked")));
        assert!(!is_link(&dir.path().join("a.md")));
        assert!(!is_link(dir.path()));
        assert!(!is_link(&dir.path().join("none")));
    }

    #[test]
    fn a_search_follows_no_link() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        touch(outside.path(), "CLAUDE.md", "secret");
        touch(dir.path(), "real/CLAUDE.md", "r");
        make_dir_link(outside.path(), &dir.path().join("linked"));
        let found = find_named(dir.path(), &FIND).unwrap();
        assert_eq!(found.files, ["real/CLAUDE.md"]);
        let root_link = tempfile::tempdir().unwrap();
        let link = root_link.path().join("root");
        make_dir_link(dir.path(), &link);
        assert!(matches!(find_named(&link, &FIND), Err(WalkError::Link)));
    }

    #[test]
    fn a_search_tells_a_missing_root_and_a_file_apart() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "CLAUDE.md", "a");
        assert!(matches!(
            find_named(&dir.path().join("none"), &FIND),
            Err(WalkError::Missing)
        ));
        assert!(matches!(
            find_named(&dir.path().join("CLAUDE.md"), &FIND),
            Err(WalkError::NotFolder)
        ));
    }

    #[test]
    fn a_folder_is_found_in_the_exact_spelling_first_then_in_another_case() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("C--Work")).unwrap();
        fs::create_dir_all(dir.path().join("c--work-x")).unwrap();
        assert_eq!(
            folder_named(dir.path(), "C--Work", 100).unwrap().as_deref(),
            Some("C--Work")
        );
        // a file system that ignores letter cases answers with the spelling asked for
        let other = folder_named(dir.path(), "C--WORK-X", 100).unwrap().unwrap();
        assert!(other.eq_ignore_ascii_case("c--work-x"), "{other}");
        assert_eq!(folder_named(dir.path(), "none", 100).unwrap(), None);
        assert_eq!(
            folder_named(&dir.path().join("gone"), "x", 100).unwrap(),
            None
        );
    }

    #[test]
    fn a_link_and_a_file_are_no_folder_of_that_name() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        make_dir_link(outside.path(), &dir.path().join("Linked"));
        touch(dir.path(), "file", "x");
        assert_eq!(folder_named(dir.path(), "linked", 100).unwrap(), None);
        assert_eq!(folder_named(dir.path(), "FILE", 100).unwrap(), None);
    }
}
