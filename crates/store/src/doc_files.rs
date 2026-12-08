use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

use async_trait::async_trait;
use nullradix_app::AppError;
use nullradix_app::docs::{DocEntry, DocFiles, DocListing, DocRead, ListingState};
use nullradix_domain::{DOC_BYTES_MAX, DOC_TITLE_BYTES, DOCS_MAX, DocPath, Timestamp};
use nullradix_os::{FolderFile, ReadText};

use crate::Store;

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
}
