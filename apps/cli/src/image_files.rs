//! The folder behind pasted images: one file per checksum, below a budget for all of them.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use nullradix_app::images::{ImageStore, PutError};
use nullradix_domain::{IMAGE_MAX_BYTES, IMAGE_STORE_MAX_BYTES, IMAGE_STORE_MAX_FILES, ImageName};

#[derive(Debug, Clone, Copy)]
struct Budget {
    bytes: u64,
    files: usize,
}

pub(crate) struct FolderImages {
    dir: PathBuf,
    budget: Budget,
    // one writer at a time: two uploads must not both pass the budget check
    writing: Arc<Mutex<()>>,
}

impl FolderImages {
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self::with_budget(dir, IMAGE_STORE_MAX_BYTES, IMAGE_STORE_MAX_FILES)
    }

    fn with_budget(dir: PathBuf, bytes: u64, files: usize) -> Self {
        Self {
            dir,
            budget: Budget { bytes, files },
            writing: Arc::new(Mutex::new(())),
        }
    }
}

const PART: &str = ".part";

/// Bytes and count of the finished images; parts of a broken write do not count.
fn usage(dir: &Path) -> std::io::Result<(u64, usize)> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok((0, 0)),
        Err(error) => return Err(error),
    };
    let (mut bytes, mut files) = (0, 0);
    for entry in entries {
        let entry = entry?;
        let meta = entry.metadata()?;
        let part = entry.file_name().to_string_lossy().ends_with(PART);
        if meta.is_file() && !part {
            bytes += meta.len();
            files += 1;
        }
    }
    Ok((bytes, files))
}

fn put_file(dir: &Path, name: &str, bytes: &[u8], budget: Budget) -> Result<(), PutError> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(name);
    if path.is_file() {
        return Ok(());
    }
    let (used, files) = usage(dir)?;
    let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if files >= budget.files || used.saturating_add(size) > budget.bytes {
        return Err(PutError::Full);
    }
    // a reader never sees half an image: the name appears only once the bytes are written
    let part = dir.join(format!("{name}{PART}"));
    std::fs::write(&part, bytes)?;
    if let Err(error) = std::fs::rename(&part, &path) {
        let _ = std::fs::remove_file(&part);
        return Err(error.into());
    }
    Ok(())
}

fn read_file(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let limit = u64::try_from(IMAGE_MAX_BYTES).unwrap_or(u64::MAX);
    if !meta.is_file() || meta.len() > limit {
        return Ok(None);
    }
    std::fs::read(path).map(Some)
}

#[async_trait]
impl ImageStore for FolderImages {
    async fn put(&self, name: &ImageName, bytes: Vec<u8>) -> Result<(), PutError> {
        let (dir, name, budget, writing) = (
            self.dir.clone(),
            name.file_name(),
            self.budget,
            self.writing.clone(),
        );
        tokio::task::spawn_blocking(move || {
            let _guard = writing
                .lock()
                .map_err(|_| std::io::Error::other("an image write panicked"))?;
            put_file(&dir, &name, &bytes, budget)
        })
        .await
        .map_err(|error| PutError::Failed(std::io::Error::other(error)))?
    }

    async fn get(&self, name: &ImageName) -> std::io::Result<Option<Vec<u8>>> {
        let path = self.dir.join(name.file_name());
        tokio::task::spawn_blocking(move || read_file(&path))
            .await
            .map_err(std::io::Error::other)?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
    const JPEG: &[u8] = b"\xff\xd8\xff\xe0\0\x10JFIF";

    fn name(bytes: &[u8]) -> ImageName {
        ImageName::of(bytes).unwrap()
    }

    #[tokio::test]
    async fn an_image_is_written_once_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let images = FolderImages::new(dir.path().join("images"));
        let png = name(PNG);
        assert_eq!(images.get(&png).await.unwrap(), None);
        images.put(&png, PNG.to_vec()).await.unwrap();
        images.put(&png, PNG.to_vec()).await.unwrap();
        assert_eq!(images.get(&png).await.unwrap().as_deref(), Some(PNG));
        let names: Vec<_> = std::fs::read_dir(dir.path().join("images"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names, [png.file_name()]);
    }

    #[tokio::test]
    async fn a_full_folder_refuses_by_count_and_by_bytes_but_keeps_what_it_has() {
        let dir = tempfile::tempdir().unwrap();
        let by_count = FolderImages::with_budget(dir.path().join("count"), 1024, 1);
        by_count.put(&name(PNG), PNG.to_vec()).await.unwrap();
        let refused = by_count.put(&name(JPEG), JPEG.to_vec()).await;
        assert!(matches!(refused, Err(PutError::Full)), "{refused:?}");
        // the same image again is no new file
        by_count.put(&name(PNG), PNG.to_vec()).await.unwrap();

        let room = u64::try_from(PNG.len() + JPEG.len() - 1).unwrap();
        let by_bytes = FolderImages::with_budget(dir.path().join("bytes"), room, 10);
        by_bytes.put(&name(PNG), PNG.to_vec()).await.unwrap();
        let refused = by_bytes.put(&name(JPEG), JPEG.to_vec()).await;
        assert!(matches!(refused, Err(PutError::Full)), "{refused:?}");
        assert!(by_bytes.get(&name(PNG)).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn a_part_left_by_a_broken_write_is_no_image_and_takes_no_room() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("images");
        std::fs::create_dir_all(&folder).unwrap();
        let png = name(PNG);
        std::fs::write(folder.join(format!("{png}{PART}")), b"half").unwrap();
        let images = FolderImages::with_budget(folder, 1024, 1);
        assert_eq!(images.get(&png).await.unwrap(), None);
        images.put(&png, PNG.to_vec()).await.unwrap();
        assert_eq!(images.get(&png).await.unwrap().as_deref(), Some(PNG));
    }
}
