use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex, PoisonError, Weak};
use std::time::UNIX_EPOCH;

use async_trait::async_trait;
use nullradix_app::AppError;
use nullradix_app::docs::{DocEntry, DocFiles, DocListing, DocRead, DocWrite, ListingState};
use nullradix_domain::doc::doc_hash;
use nullradix_domain::{DOC_BYTES_MAX, DOC_TITLE_BYTES, DOCS_MAX, DocPath, Timestamp};
use nullradix_os::{FolderFile, ReadText};

use crate::Store;

/// One lock per document being written; a lock nobody holds any more is dropped on the next use.
#[derive(Debug, Default)]
struct DocLocks(Mutex<HashMap<String, Weak<Mutex<()>>>>);

/// Every store handle writes the same files, so the locks are not per handle.
static LOCKS: LazyLock<DocLocks> = LazyLock::new(DocLocks::default);

impl DocLocks {
    /// The lock of the file with this key; callers share one while any of them holds it.
    fn of(&self, key: String) -> Arc<Mutex<()>> {
        let mut locks = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(held) = locks.get(&key).and_then(Weak::upgrade) {
            return held;
        }
        locks.retain(|_, lock| lock.strong_count() > 0);
        let lock = Arc::new(Mutex::new(()));
        locks.insert(key, Arc::downgrade(&lock));
        lock
    }
}

/// The folders documents live in, below the root; they are not walked deeper.
const FOLDERS: [&str; 4] = [
    "docs/superpowers/specs",
    "docs/superpowers/plans",
    "docs/clarification",
    "docs/adr",
];

/// The one document at the root.
const GLOSSARY: &str = "GLOSSARY.md";

/// Entries looked at in one folder, in system order; a bigger folder is cut regardless of age.
const FOLDER_ENTRIES_MAX: usize = 20_000;

fn modified(file: &FolderFile) -> Timestamp {
    let millis = file
        .modified
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .and_then(|age| i64::try_from(age.as_millis()).ok())
        .unwrap_or_default();
    Timestamp::from_millis(millis)
}

/// A name that can be a document; the rest of the rules are those of `DocPath`.
fn is_markdown(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() > 3 && bytes[bytes.len() - 3..].eq_ignore_ascii_case(b".md")
}

fn failed(error: std::io::Error) -> AppError {
    AppError::internal(error)
}

/// The root is a real folder; a link, a file or nothing is a missing checkout.
fn root_is_folder(root: &Path) -> Result<bool, AppError> {
    match fs::symlink_metadata(root) {
        Ok(meta) => Ok(meta.is_dir() && !meta.file_type().is_symlink()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(failed(error)),
    }
}

/// The documents below `root`, the newest `DOCS_MAX` when there are more, by path.
fn listed(root: &Path) -> Result<DocListing, AppError> {
    if !root_is_folder(root)? {
        return Ok(DocListing {
            state: ListingState::Missing,
            entries: Vec::new(),
            truncated: false,
        });
    }
    let mut found: Vec<(DocPath, FolderFile)> = Vec::new();
    let mut truncated = false;
    for folder in FOLDERS {
        let Some(listing) =
            nullradix_os::plain_files(root, folder, FOLDER_ENTRIES_MAX, is_markdown)
                .map_err(failed)?
        else {
            continue;
        };
        truncated |= listing.truncated;
        for file in listing.files {
            if let Ok(path) = DocPath::parse(&format!("{folder}/{}", file.name)) {
                found.push((path, file));
            }
        }
    }
    if let Some(file) = nullradix_os::plain_file(root, GLOSSARY).map_err(failed)?
        && let Ok(path) = DocPath::parse(GLOSSARY)
    {
        found.push((path, file));
    }
    if found.len() > DOCS_MAX {
        truncated = true;
        found.sort_by(|left, right| {
            right
                .1
                .modified
                .cmp(&left.1.modified)
                .then_with(|| left.0.as_str().cmp(right.0.as_str()))
        });
        found.truncate(DOCS_MAX);
    }
    found.sort_by(|left, right| left.0.as_str().cmp(right.0.as_str()));
    let mut entries = Vec::with_capacity(found.len());
    for (path, file) in found {
        match nullradix_os::read_markdown_head(root, path.as_str(), DOC_TITLE_BYTES)
            .map_err(failed)?
        {
            ReadText::Text(head) => entries.push(DocEntry {
                modified_at: modified(&file),
                size: file.size,
                head,
                path,
            }),
            // vanished meanwhile, or no text: not a document
            ReadText::Gone | ReadText::Skipped | ReadText::TooLarge => {}
        }
    }
    Ok(DocListing {
        state: ListingState::Ready,
        entries,
        truncated,
    })
}

fn read(root: &Path, path: &DocPath) -> Result<DocRead, AppError> {
    if !root_is_folder(root)? {
        return Ok(DocRead::RootMissing);
    }
    // the time first: a change after it only makes the reader look again
    let Some(file) = nullradix_os::plain_file(root, path.as_str()).map_err(failed)? else {
        return Ok(DocRead::Gone);
    };
    // on a folder that ignores letter case, another case is another document
    if file.name != path.file_name() {
        return Ok(DocRead::Gone);
    }
    if file.size > DOC_BYTES_MAX as u64 {
        return Ok(DocRead::TooLarge);
    }
    let modified_at = modified(&file);
    Ok(
        match nullradix_os::read_markdown(root, path.as_str(), DOC_BYTES_MAX as u64)
            .map_err(failed)?
        {
            ReadText::Text(text) => DocRead::Text { text, modified_at },
            ReadText::TooLarge => DocRead::TooLarge,
            ReadText::Skipped | ReadText::Gone => DocRead::Gone,
        },
    )
}

/// The text of each document that reads as text, one after the other.
fn read_many(root: &Path, paths: &[DocPath]) -> Result<Vec<(DocPath, String)>, AppError> {
    let mut texts = Vec::with_capacity(paths.len());
    for path in paths {
        if let DocRead::Text { text, .. } = read(root, path)? {
            texts.push((path.clone(), text));
        }
    }
    Ok(texts)
}

/// Writes `text` if the file still has the hash `expected_hash`; the caller holds the file's lock.
fn written(
    root: &Path,
    path: &DocPath,
    text: &str,
    expected_hash: &str,
) -> Result<DocWrite, AppError> {
    if !root_is_folder(root)? {
        return Ok(DocWrite::RootMissing);
    }
    match nullradix_os::read_markdown(root, path.as_str(), DOC_BYTES_MAX as u64).map_err(failed)? {
        ReadText::Text(current) if doc_hash(&current) == expected_hash => {}
        // grown past the limit or no text any more: not what the writer read
        ReadText::Text(_) | ReadText::TooLarge | ReadText::Skipped => return Ok(DocWrite::Stale),
        ReadText::Gone => return Ok(DocWrite::Gone),
    }
    if !nullradix_os::replace_markdown(root, path.as_str(), text.as_bytes()).map_err(failed)? {
        return Ok(DocWrite::Gone);
    }
    Ok(
        match nullradix_os::plain_file(root, path.as_str()).map_err(failed)? {
            Some(file) => DocWrite::Written {
                modified_at: modified(&file),
            },
            None => DocWrite::Gone,
        },
    )
}

#[async_trait]
impl DocFiles for Store {
    async fn list(&self, root: &str) -> Result<DocListing, AppError> {
        let root = root.to_owned();
        tokio::task::spawn_blocking(move || listed(Path::new(&root)))
            .await
            .map_err(AppError::internal)?
    }

    async fn read(&self, root: &str, path: &DocPath) -> Result<DocRead, AppError> {
        let (root, path) = (root.to_owned(), path.clone());
        tokio::task::spawn_blocking(move || read(Path::new(&root), &path))
            .await
            .map_err(AppError::internal)?
    }

    async fn read_many(
        &self,
        root: &str,
        paths: Vec<DocPath>,
    ) -> Result<Vec<(DocPath, String)>, AppError> {
        let root = root.to_owned();
        tokio::task::spawn_blocking(move || read_many(Path::new(&root), &paths))
            .await
            .map_err(AppError::internal)?
    }

    async fn write(
        &self,
        root: &str,
        path: &DocPath,
        text: String,
        expected_hash: &str,
    ) -> Result<DocWrite, AppError> {
        let key = Path::new(root)
            .join(path.as_str())
            .to_string_lossy()
            .to_lowercase();
        let (root, path, expected_hash) = (root.to_owned(), path.clone(), expected_hash.to_owned());
        tokio::task::spawn_blocking(move || {
            // the lock is taken and given back inside this call, never across an await
            let lock = LOCKS.of(key);
            let _held = lock.lock().unwrap_or_else(PoisonError::into_inner);
            written(Path::new(&root), &path, &text, &expected_hash)
        })
        .await
        .map_err(AppError::internal)?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_modification_time_reads_as_zero() {
        let file = FolderFile {
            name: String::from("a.md"),
            size: 1,
            modified: None,
        };
        assert_eq!(modified(&file), Timestamp::from_millis(0));
        let at = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(1234);
        let file = FolderFile {
            modified: Some(at),
            ..file
        };
        assert_eq!(modified(&file), Timestamp::from_millis(1234));
    }

    #[test]
    fn writers_of_one_file_share_a_lock_and_other_files_have_their_own() {
        let locks = DocLocks::default();
        let first = locks.of(String::from("a"));
        assert!(Arc::ptr_eq(&first, &locks.of(String::from("a"))));
        assert!(!Arc::ptr_eq(&first, &locks.of(String::from("b"))));
    }

    #[test]
    fn a_lock_nobody_holds_is_gone_with_the_next_new_one() {
        let locks = DocLocks::default();
        drop(locks.of(String::from("a")));
        let kept = locks.of(String::from("b"));
        drop(locks.of(String::from("c")));
        assert_eq!(locks.0.lock().unwrap().len(), 2);
        assert!(locks.0.lock().unwrap().contains_key("b"));
        drop(kept);
    }

    #[tokio::test]
    async fn a_write_waits_for_the_lock_of_its_file_and_then_sees_what_the_holder_did() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("docs/adr/a.md");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "old").unwrap();
        let root = dir.path().to_str().unwrap().to_owned();
        let path = DocPath::parse("docs/adr/a.md").unwrap();
        let key = Path::new(&root)
            .join(path.as_str())
            .to_string_lossy()
            .to_lowercase();
        let lock = LOCKS.of(key);
        let (locked, is_locked) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let holder = std::thread::spawn(move || {
            let _held = lock.lock().unwrap();
            locked.send(()).unwrap();
            released.recv().unwrap();
        });
        is_locked.recv().unwrap();
        let store = Store::in_memory().await.unwrap();
        let write = tokio::spawn(async move {
            DocFiles::write(&store, &root, &path, String::from("mine"), &doc_hash("old")).await
        });
        // the pool thread has every chance to run; a write without the lock is done by now
        for _ in 0..5000 {
            tokio::task::yield_now().await;
        }
        assert!(!write.is_finished());
        fs::write(&file, "the holder was here").unwrap();
        release.send(()).unwrap();
        holder.join().unwrap();
        assert_eq!(write.await.unwrap().unwrap(), DocWrite::Stale);
        assert_eq!(fs::read_to_string(&file).unwrap(), "the holder was here");
    }
}
