use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex, PoisonError, TryLockError, Weak};
use std::time::UNIX_EPOCH;

use async_trait::async_trait;
use nullradix_app::AppError;
use nullradix_app::docs::{
    DocEntry, DocFiles, DocListing, DocRead, DocWrite, ListingState, SidecarRead, SidecarScan,
    SidecarWrite,
};
use nullradix_domain::doc::doc_hash;
use nullradix_domain::{
    DOC_BYTES_MAX, DOC_TITLE_BYTES, DOCS_MAX, DocPath, SIDECAR_BYTES_MAX, Timestamp, sidecar_hash,
};
use nullradix_os::{FolderFile, ReadText};

use crate::Store;

/// One lock per document being written; a lock nobody holds any more is dropped on the next use.
#[derive(Debug, Default)]
struct DocLocks {
    held: Mutex<HashMap<String, Weak<Mutex<()>>>>,
    /// A test-only signal that a writer waits for a held lock; `run` raises it.
    #[cfg(test)]
    watchers: Mutex<HashMap<String, tokio::sync::mpsc::UnboundedSender<()>>>,
}

/// Every store handle writes the same files, so the locks are not per handle.
static LOCKS: LazyLock<DocLocks> = LazyLock::new(DocLocks::default);

impl DocLocks {
    /// The lock of the file with this key; callers share one while any of them holds it.
    fn of(&self, key: &str) -> Arc<Mutex<()>> {
        let mut locks = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(held) = locks.get(key).and_then(Weak::upgrade) {
            return held;
        }
        locks.retain(|_, lock| lock.strong_count() > 0);
        let lock = Arc::new(Mutex::new(()));
        locks.insert(key.to_owned(), Arc::downgrade(&lock));
        lock
    }

    /// Runs `work` while holding the lock of the file with this key; never held across an await.
    fn run<T>(&self, key: &str, work: impl FnOnce() -> T) -> T {
        let lock = self.of(key);
        // try_lock before lock is the seam the lock test needs; do not fold it into a plain lock()
        let _held = match lock.try_lock() {
            Ok(held) => held,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => {
                #[cfg(test)]
                self.announce_wait(key);
                lock.lock().unwrap_or_else(PoisonError::into_inner)
            }
        };
        work()
    }
}

#[cfg(test)]
impl DocLocks {
    /// Hears of each writer that finds the file of `key` held and waits for it.
    fn watch(&self, key: &str) -> tokio::sync::mpsc::UnboundedReceiver<()> {
        let (announce, waiting) = tokio::sync::mpsc::unbounded_channel();
        let mut watchers = self.watchers.lock().unwrap();
        watchers.insert(key.to_owned(), announce);
        waiting
    }

    fn announce_wait(&self, key: &str) {
        if let Some(announce) = self.watchers.lock().unwrap().get(key) {
            let _ = announce.send(());
        }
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

/// The first bytes of one document, as the listing reads them.
type HeadReader<'a> = &'a dyn Fn(&Path, &DocPath) -> std::io::Result<ReadText>;

fn head_of(root: &Path, path: &DocPath) -> std::io::Result<ReadText> {
    nullradix_os::read_markdown_head(root, path.as_str(), DOC_TITLE_BYTES)
}

/// The documents below `root`, the newest `DOCS_MAX` when there are more, by path.
fn listed(root: &Path, head: HeadReader<'_>) -> Result<DocListing, AppError> {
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
        match head(root, &path) {
            Ok(ReadText::Text(head)) => entries.push(DocEntry {
                modified_at: modified(&file),
                size: file.size,
                head,
                path,
            }),
            // vanished meanwhile, or no text: not a document
            Ok(ReadText::Gone | ReadText::Skipped | ReadText::TooLarge) => {}
            // one file the system will not open must not take the whole list down
            Err(error) => {
                tracing::warn!(path = path.as_str(), %error, "cannot read a document, left out");
            }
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

/// Reads one document for a search.
type DocReader<'a> = &'a dyn Fn(&Path, &DocPath) -> Result<DocRead, AppError>;

/// The text of each document that reads as text, one after the other.
fn read_many(root: &Path, paths: &[DocPath], read_one: DocReader<'_>) -> Vec<(DocPath, String)> {
    let mut texts = Vec::with_capacity(paths.len());
    for path in paths {
        match read_one(root, path) {
            Ok(DocRead::Text { text, .. }) => texts.push((path.clone(), text)),
            Ok(_) => {}
            // one file the system will not open must not fail the search
            Err(error) => {
                tracing::warn!(path = path.as_str(), %error, "cannot read a document, left out");
            }
        }
    }
    texts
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
    after_replace(root, path)
}

/// The text is on disk by now; the time is unknown if the file is gone again or a link.
fn after_replace(root: &Path, path: &DocPath) -> Result<DocWrite, AppError> {
    let file = nullradix_os::plain_file(root, path.as_str()).map_err(failed)?;
    Ok(DocWrite::Written {
        modified_at: file.as_ref().map(modified),
    })
}

/// The document is a plain file of this very name.
fn document_is_there(root: &Path, path: &DocPath) -> std::io::Result<bool> {
    Ok(nullradix_os::plain_file(root, path.as_str())?
        .is_some_and(|file| file.name == path.file_name()))
}

/// The calls that touch the disk for a comments file; a test swaps one for a failing call.
#[derive(Clone, Copy)]
struct SidecarIo {
    open: fn(&Path, &str, u64) -> std::io::Result<ReadText>,
    document_is_there: fn(&Path, &DocPath) -> std::io::Result<bool>,
}

const DISK: SidecarIo = SidecarIo {
    open: nullradix_os::read_markdown,
    document_is_there,
};

/// The comments file of a document; whether the document or the root is there is not asked.
fn sidecar_text(io: SidecarIo, root: &Path, path: &DocPath) -> SidecarRead {
    let sidecar = path.sidecar();
    match (io.open)(root, &sidecar, SIDECAR_BYTES_MAX as u64) {
        Ok(ReadText::Text(text)) => SidecarRead::Text {
            hash: sidecar_hash(&text),
            text,
        },
        Ok(ReadText::TooLarge | ReadText::Skipped) => SidecarRead::Unreadable,
        // nothing, or a link or folder that is not read: only nothing may be written over
        Ok(ReadText::Gone) => match fs::symlink_metadata(root.join(&sidecar)) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => SidecarRead::Missing,
            _ => SidecarRead::Unreadable,
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => SidecarRead::Missing,
        // a file the system will not open (no right, in use) is a file nothing may be written over
        Err(error) => {
            tracing::warn!(path = sidecar.as_str(), %error, "cannot open a comments file");
            SidecarRead::Unreadable
        }
    }
}

/// Whether the document is there; one the system will not even look at is no ground for a write.
fn document_state(io: SidecarIo, root: &Path, path: &DocPath) -> Option<bool> {
    match (io.document_is_there)(root, path) {
        Ok(there) => Some(there),
        Err(error) => {
            tracing::warn!(path = path.as_str(), %error, "cannot look at a document");
            None
        }
    }
}

fn read_sidecar(io: SidecarIo, root: &Path, path: &DocPath) -> Result<SidecarRead, AppError> {
    if !root_is_folder(root)? {
        return Ok(SidecarRead::RootMissing);
    }
    match document_state(io, root, path) {
        Some(true) => Ok(sidecar_text(io, root, path)),
        Some(false) => Ok(SidecarRead::DocGone),
        None => Ok(SidecarRead::Unreadable),
    }
}

/// Reads one comments file for a scan.
type SidecarReader<'a> = &'a dyn Fn(&Path, &DocPath) -> Result<SidecarRead, AppError>;

fn read_sidecars(
    root: &Path,
    paths: &[DocPath],
    budget: u64,
    read_one: SidecarReader<'_>,
) -> Result<SidecarScan, AppError> {
    let mut scan = SidecarScan {
        files: Vec::new(),
        truncated: false,
    };
    if !root_is_folder(root)? {
        return Ok(scan);
    }
    let mut left = budget;
    for path in paths {
        let found = match read_one(root, path) {
            Ok(found) => found,
            // one file the system will not open must not fail the scan of the others
            Err(error) => {
                tracing::warn!(path = path.as_str(), %error, "cannot read a comments file");
                SidecarRead::Unreadable
            }
        };
        match &found {
            SidecarRead::Text { text, .. } => {
                let size = text.len() as u64;
                if size > left {
                    scan.truncated = true;
                    break;
                }
                left -= size;
            }
            SidecarRead::Unreadable => {}
            SidecarRead::Missing | SidecarRead::DocGone | SidecarRead::RootMissing => continue,
        }
        scan.files.push((path.clone(), found));
    }
    Ok(scan)
}

/// Writes the comments file if it still is what the writer read; the caller holds its lock.
fn written_sidecar(
    io: SidecarIo,
    root: &Path,
    path: &DocPath,
    text: &str,
    expected: Option<&str>,
) -> Result<SidecarWrite, AppError> {
    if !root_is_folder(root)? {
        return Ok(SidecarWrite::RootMissing);
    }
    match document_state(io, root, path) {
        Some(true) => {}
        Some(false) => return Ok(SidecarWrite::DocGone),
        // not what the writer read
        None => return Ok(SidecarWrite::Stale),
    }
    if text.len() > SIDECAR_BYTES_MAX {
        return Ok(SidecarWrite::TooLarge);
    }
    match (sidecar_text(io, root, path), expected) {
        (SidecarRead::Missing, None) => {}
        (SidecarRead::Text { hash, .. }, Some(expected)) if hash == expected => {}
        _ => return Ok(SidecarWrite::Stale),
    }
    if !nullradix_os::replace_markdown(root, &path.sidecar(), text.as_bytes()).map_err(failed)? {
        return Ok(SidecarWrite::DocGone);
    }
    Ok(SidecarWrite::Written)
}

/// The key of a file in the lock table: the real folder and the name in lower case.
fn lock_key(root: &str, relative: &str) -> String {
    let root = Path::new(root);
    let real = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    real.join(relative).to_string_lossy().to_lowercase()
}

#[async_trait]
impl DocFiles for Store {
    async fn list(&self, root: &str) -> Result<DocListing, AppError> {
        let root = root.to_owned();
        tokio::task::spawn_blocking(move || listed(Path::new(&root), &head_of))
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
        tokio::task::spawn_blocking(move || read_many(Path::new(&root), &paths, &read))
            .await
            .map_err(AppError::internal)
    }

    async fn write(
        &self,
        root: &str,
        path: &DocPath,
        text: String,
        expected_hash: &str,
    ) -> Result<DocWrite, AppError> {
        let (root, path, expected_hash) = (root.to_owned(), path.clone(), expected_hash.to_owned());
        tokio::task::spawn_blocking(move || {
            let key = lock_key(&root, path.as_str());
            LOCKS.run(&key, || {
                written(Path::new(&root), &path, &text, &expected_hash)
            })
        })
        .await
        .map_err(AppError::internal)?
    }

    async fn read_sidecar(&self, root: &str, path: &DocPath) -> Result<SidecarRead, AppError> {
        let (root, path) = (root.to_owned(), path.clone());
        tokio::task::spawn_blocking(move || read_sidecar(DISK, Path::new(&root), &path))
            .await
            .map_err(AppError::internal)?
    }

    async fn read_sidecars(
        &self,
        root: &str,
        paths: Vec<DocPath>,
        budget: u64,
    ) -> Result<SidecarScan, AppError> {
        let root = root.to_owned();
        tokio::task::spawn_blocking(move || {
            read_sidecars(Path::new(&root), &paths, budget, &|root, path| {
                Ok(sidecar_text(DISK, root, path))
            })
        })
        .await
        .map_err(AppError::internal)?
    }

    async fn write_sidecar(
        &self,
        root: &str,
        path: &DocPath,
        text: String,
        expected: Option<&str>,
    ) -> Result<SidecarWrite, AppError> {
        let (root, path, expected) = (root.to_owned(), path.clone(), expected.map(str::to_owned));
        tokio::task::spawn_blocking(move || {
            let key = lock_key(&root, &path.sidecar());
            LOCKS.run(&key, || {
                written_sidecar(DISK, Path::new(&root), &path, &text, expected.as_deref())
            })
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
        let first = locks.of("a");
        assert!(Arc::ptr_eq(&first, &locks.of("a")));
        assert!(!Arc::ptr_eq(&first, &locks.of("b")));
    }

    #[test]
    fn a_lock_nobody_holds_is_gone_with_the_next_new_one() {
        let locks = DocLocks::default();
        drop(locks.of("a"));
        let kept = locks.of("b");
        drop(locks.of("c"));
        assert_eq!(locks.held.lock().unwrap().len(), 2);
        assert!(locks.held.lock().unwrap().contains_key("b"));
        drop(kept);
    }

    #[tokio::test]
    async fn a_write_waits_for_the_lock_of_its_file_and_then_sees_what_the_holder_did() {
        let dir = nullradix_testkit::tempdir();
        let file = dir.path().join("docs/adr/a.md");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "old").unwrap();
        let root = dir.path().to_str().unwrap().to_owned();
        let path = DocPath::parse("docs/adr/a.md").unwrap();
        let key = lock_key(&root, path.as_str());
        let lock = LOCKS.of(&key);
        let mut waiting = LOCKS.watch(&key);
        let (locked, is_locked) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let holder = std::thread::spawn(move || {
            let _held = lock.lock().unwrap();
            locked.send(()).unwrap();
            released.recv().unwrap();
        });
        is_locked.recv().unwrap();
        let store = Store::in_memory().await.unwrap();
        let mut write = tokio::spawn(async move {
            DocFiles::write(&store, &root, &path, String::from("mine"), &doc_hash("old")).await
        });
        // the writer reports the held lock before it blocks; one that ignores the lock finishes
        tokio::select! {
            _ = waiting.recv() => {}
            _ = &mut write => panic!("the write finished without waiting for the holder"),
        }
        fs::write(&file, "the holder was here").unwrap();
        release.send(()).unwrap();
        holder.join().unwrap();
        assert_eq!(write.await.unwrap().unwrap(), DocWrite::Stale);
        assert_eq!(fs::read_to_string(&file).unwrap(), "the holder was here");
    }

    #[test]
    fn a_file_gone_after_the_write_still_counts_as_written_without_a_time() {
        let dir = nullradix_testkit::tempdir();
        let path = DocPath::parse("docs/adr/a.md").unwrap();
        assert_eq!(
            after_replace(dir.path(), &path).unwrap(),
            DocWrite::Written { modified_at: None }
        );
    }

    #[test]
    fn a_file_still_there_after_the_write_gives_its_own_modification_time() {
        let dir = nullradix_testkit::tempdir();
        let file = dir.path().join("docs/adr/a.md");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "text").unwrap();
        let path = DocPath::parse("docs/adr/a.md").unwrap();
        let on_disk = fs::metadata(&file).unwrap().modified().unwrap();
        let expected = on_disk.duration_since(UNIX_EPOCH).unwrap().as_millis();
        let DocWrite::Written {
            modified_at: Some(modified_at),
        } = after_replace(dir.path(), &path).unwrap()
        else {
            panic!("the file is there");
        };
        assert_eq!(
            i128::from(modified_at.as_millis()),
            i128::try_from(expected).unwrap()
        );
    }

    fn two_documents(dir: &nullradix_testkit::TestDir) -> [DocPath; 2] {
        for name in ["a", "b"] {
            let file = dir.path().join(format!("docs/adr/{name}.md"));
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(
                &file,
                format!(
                    "# {name}
"
                ),
            )
            .unwrap();
        }
        [
            DocPath::parse("docs/adr/a.md").unwrap(),
            DocPath::parse("docs/adr/b.md").unwrap(),
        ]
    }

    fn denied(path: &DocPath) -> bool {
        path.file_name() == "a.md"
    }

    #[test]
    fn a_document_the_system_will_not_open_is_left_out_of_the_list_and_the_rest_stays() {
        let dir = nullradix_testkit::tempdir();
        two_documents(&dir);
        let head = |root: &Path, path: &DocPath| {
            if denied(path) {
                Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
            } else {
                head_of(root, path)
            }
        };
        let listing = listed(dir.path(), &head).unwrap();
        let names: Vec<&str> = listing
            .entries
            .iter()
            .map(|entry| entry.path.file_name())
            .collect();
        assert_eq!(names, ["b.md"]);
        assert_eq!(listing.state, ListingState::Ready);
    }

    #[test]
    fn a_document_the_system_will_not_open_is_left_out_of_a_search_and_the_rest_is_read() {
        let dir = nullradix_testkit::tempdir();
        let paths = two_documents(&dir);
        let read_one = |root: &Path, path: &DocPath| {
            if denied(path) {
                Err(AppError::internal(std::io::Error::from(
                    std::io::ErrorKind::PermissionDenied,
                )))
            } else {
                read(root, path)
            }
        };
        let texts = read_many(dir.path(), &paths, &read_one);
        assert_eq!(
            texts,
            [(
                paths[1].clone(),
                String::from(
                    "# b
"
                )
            )]
        );
    }

    #[test]
    fn a_comments_file_the_system_will_not_open_is_unreadable_and_the_scan_goes_on() {
        let dir = nullradix_testkit::tempdir();
        let paths = two_documents(&dir);
        fs::write(dir.path().join("docs/adr/b.comments.json"), "{}").unwrap();
        let read_one = |root: &Path, path: &DocPath| {
            if denied(path) {
                Err(AppError::internal(std::io::Error::from(
                    std::io::ErrorKind::PermissionDenied,
                )))
            } else {
                Ok(sidecar_text(DISK, root, path))
            }
        };
        let scan = read_sidecars(dir.path(), &paths, 1000, &read_one).unwrap();
        assert!(!scan.truncated);
        assert_eq!(scan.files.len(), 2);
        assert_eq!(scan.files[0], (paths[0].clone(), SidecarRead::Unreadable));
        assert!(matches!(&scan.files[1], (_, SidecarRead::Text { text, .. }) if text == "{}"));
    }

    fn denied_open(_: &Path, _: &str, _: u64) -> std::io::Result<ReadText> {
        Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
    }

    fn denied_look(_: &Path, _: &DocPath) -> std::io::Result<bool> {
        Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
    }

    fn vanished_open(_: &Path, _: &str, _: u64) -> std::io::Result<ReadText> {
        Err(std::io::Error::from(std::io::ErrorKind::NotFound))
    }

    #[test]
    fn a_comments_file_the_system_will_not_open_reads_as_unreadable_and_is_never_written_over() {
        let dir = nullradix_testkit::tempdir();
        let [path, _] = two_documents(&dir);
        let sidecar = dir.path().join(path.sidecar());
        fs::write(&sidecar, "{}").unwrap();
        let io = SidecarIo {
            open: denied_open,
            ..DISK
        };
        assert_eq!(
            read_sidecar(io, dir.path(), &path).unwrap(),
            SidecarRead::Unreadable
        );
        // a writer that read the file, and one that saw none, are both behind the times
        for expected in [Some(sidecar_hash("{}")), None] {
            let written =
                written_sidecar(io, dir.path(), &path, "mine", expected.as_deref()).unwrap();
            assert_eq!(written, SidecarWrite::Stale);
        }
        assert_eq!(fs::read_to_string(&sidecar).unwrap(), "{}");
    }

    #[test]
    fn a_comments_file_that_vanishes_while_it_is_opened_reads_as_missing() {
        let dir = nullradix_testkit::tempdir();
        let [path, _] = two_documents(&dir);
        let io = SidecarIo {
            open: vanished_open,
            ..DISK
        };
        assert_eq!(
            read_sidecar(io, dir.path(), &path).unwrap(),
            SidecarRead::Missing
        );
    }

    #[test]
    fn a_document_the_system_will_not_look_at_has_comments_that_read_as_unreadable() {
        let dir = nullradix_testkit::tempdir();
        let [path, _] = two_documents(&dir);
        let io = SidecarIo {
            document_is_there: denied_look,
            ..DISK
        };
        assert_eq!(
            read_sidecar(io, dir.path(), &path).unwrap(),
            SidecarRead::Unreadable
        );
        let written = written_sidecar(io, dir.path(), &path, "mine", None).unwrap();
        assert_eq!(written, SidecarWrite::Stale);
        assert!(!dir.path().join(path.sidecar()).exists());
    }

    #[test]
    fn two_spellings_of_one_checkout_share_the_lock_of_a_file() {
        let dir = nullradix_testkit::tempdir();
        fs::create_dir_all(dir.path().join("elsewhere")).unwrap();
        let plain = dir.path().to_str().unwrap().to_owned();
        let dotted = dir.path().join(".").to_str().unwrap().to_owned();
        let around = dir
            .path()
            .join("elsewhere")
            .join("..")
            .to_str()
            .unwrap()
            .to_owned();
        let key = lock_key(&plain, "docs/adr/a.comments.json");
        assert_eq!(lock_key(&dotted, "docs/adr/a.comments.json"), key);
        assert_eq!(lock_key(&around, "docs/adr/a.comments.json"), key);
        assert_eq!(lock_key(&plain, "docs/adr/A.comments.json"), key);
        assert_ne!(lock_key(&plain, "docs/adr/b.comments.json"), key);
        // a root that is not there is a key of its own spelling
        let gone = dir.path().join("gone").to_str().unwrap().to_owned();
        assert!(lock_key(&gone, "a.md").ends_with("a.md"));
    }

    #[tokio::test]
    async fn a_sidecar_write_waits_for_the_lock_of_its_file_and_then_sees_what_the_holder_did() {
        let dir = nullradix_testkit::tempdir();
        let [path, _] = two_documents(&dir);
        let sidecar = dir.path().join(path.sidecar());
        let root = dir.path().to_str().unwrap().to_owned();
        let key = lock_key(&root, &path.sidecar());
        let lock = LOCKS.of(&key);
        let mut waiting = LOCKS.watch(&key);
        let (locked, is_locked) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let holder = std::thread::spawn(move || {
            let _held = lock.lock().unwrap();
            locked.send(()).unwrap();
            released.recv().unwrap();
        });
        is_locked.recv().unwrap();
        let store = Store::in_memory().await.unwrap();
        let mut write = tokio::spawn(async move {
            DocFiles::write_sidecar(&store, &root, &path, String::from("mine"), None).await
        });
        // the writer reports the held lock before it blocks; one that ignores the lock finishes
        tokio::select! {
            _ = waiting.recv() => {}
            _ = &mut write => panic!("the write finished without waiting for the holder"),
        }
        fs::write(&sidecar, "the holder was here").unwrap();
        release.send(()).unwrap();
        holder.join().unwrap();
        assert_eq!(write.await.unwrap().unwrap(), SidecarWrite::Stale);
        assert_eq!(fs::read_to_string(&sidecar).unwrap(), "the holder was here");
    }
}
