//! The folder behind pasted images: one file per checksum, below a budget for all of them.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use async_trait::async_trait;
use nullradix_app::images::{ImageStore, PutError};
use nullradix_domain::{IMAGE_MAX_BYTES, IMAGE_STORE_MAX_BYTES, IMAGE_STORE_MAX_FILES, ImageName};

#[derive(Debug, Clone, Copy)]
struct Budget {
    bytes: u64,
    files: usize,
}

/// Bytes and count of the finished images in a folder.
pub(crate) trait Usage: Send + Sync + 'static {
    fn measure(&self, dir: &Path) -> std::io::Result<(u64, usize)>;
}

/// The usage the files on disk add up to.
pub(crate) struct DiskUsage;

impl Usage for DiskUsage {
    fn measure(&self, dir: &Path) -> std::io::Result<(u64, usize)> {
        usage(dir)
    }
}

pub(crate) struct FolderImages<U = DiskUsage> {
    dir: PathBuf,
    budget: Budget,
    // one writer at a time: two uploads must not both pass the budget check
    writing: Arc<Mutex<()>>,
    usage: Arc<U>,
}

impl FolderImages {
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self::with_budget(dir, IMAGE_STORE_MAX_BYTES, IMAGE_STORE_MAX_FILES, DiskUsage)
    }
}

impl<U: Usage> FolderImages<U> {
    fn lock(writing: &Mutex<()>) -> std::io::Result<MutexGuard<'_, ()>> {
        writing
            .lock()
            .map_err(|_| std::io::Error::other("an image write panicked"))
    }

    fn with_budget(dir: PathBuf, bytes: u64, files: usize, usage: U) -> Self {
        Self {
            dir,
            budget: Budget { bytes, files },
            writing: Arc::new(Mutex::new(())),
            usage: Arc::new(usage),
        }
    }
}

const PART: &str = ".part";

/// Bytes and count of the finished images; parts of a broken write are removed.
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
        if !meta.is_file() {
            continue;
        }
        // the caller holds the write lock: a part left now is from a write that broke off
        if entry.file_name().to_string_lossy().ends_with(PART) {
            std::fs::remove_file(entry.path())?;
        } else {
            bytes += meta.len();
            files += 1;
        }
    }
    Ok((bytes, files))
}

fn put_file(
    dir: &Path,
    name: &str,
    bytes: &[u8],
    budget: Budget,
    usage: &impl Usage,
) -> Result<(), PutError> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(name);
    if path.is_file() {
        // pasted again: the sweep counts its grace from now
        std::fs::File::options()
            .append(true)
            .open(&path)?
            .set_modified(SystemTime::now())?;
        return Ok(());
    }
    let (used, files) = usage.measure(dir)?;
    let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if files >= budget.files || used.saturating_add(size) > budget.bytes {
        return Err(PutError::Full);
    }
    // a reader never sees half an image: the name appears only once the bytes are written
    let part = dir.join(format!("{name}{PART}"));
    std::fs::write(&part, bytes)?;
    if let Err(error) = std::fs::rename(&part, &path) {
        if let Err(cleanup) = std::fs::remove_file(&part) {
            tracing::warn!(error = %cleanup, part = %part.display(), "cannot remove the part of an image; the next write removes it");
        }
        return Err(error.into());
    }
    Ok(())
}

/// Removes the images outside `keep` written longer than `grace` ago; other files stay.
fn sweep_files(dir: &Path, keep: &BTreeSet<String>, grace: Duration) -> std::io::Result<usize> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error),
    };
    let now = SystemTime::now();
    let mut removed = 0;
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let ours = ImageName::parse(&name).is_ok();
        let meta = entry.metadata()?;
        // a clock set back makes a file look new, never old
        let age = now.duration_since(meta.modified()?).unwrap_or_default();
        if ours && meta.is_file() && !keep.contains(&name) && age >= grace {
            std::fs::remove_file(entry.path())?;
            removed += 1;
        }
    }
    Ok(removed)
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
impl<U: Usage> ImageStore for FolderImages<U> {
    async fn put(&self, name: &ImageName, bytes: Vec<u8>) -> Result<(), PutError> {
        let (dir, name, budget, writing, usage) = (
            self.dir.clone(),
            name.file_name(),
            self.budget,
            self.writing.clone(),
            self.usage.clone(),
        );
        tokio::task::spawn_blocking(move || {
            let _guard = Self::lock(&writing)?;
            put_file(&dir, &name, &bytes, budget, usage.as_ref())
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

    async fn sweep(&self, keep: &BTreeSet<String>, grace: Duration) -> std::io::Result<usize> {
        let (dir, keep, writing) = (self.dir.clone(), keep.clone(), self.writing.clone());
        // under the write lock: an upload of the same bytes cannot slip between check and removal
        tokio::task::spawn_blocking(move || {
            let _guard = Self::lock(&writing)?;
            sweep_files(&dir, &keep, grace)
        })
        .await
        .map_err(std::io::Error::other)?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x10\0\0\0\x10";
    const JPEG: &[u8] = b"\xff\xd8\xff\xc0\0\x11\x08\0\x10\0\x20\x03";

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
        let by_count = FolderImages::with_budget(dir.path().join("count"), 1024, 1, DiskUsage);
        by_count.put(&name(PNG), PNG.to_vec()).await.unwrap();
        let refused = by_count.put(&name(JPEG), JPEG.to_vec()).await;
        assert!(matches!(refused, Err(PutError::Full)), "{refused:?}");
        // the same image again is no new file
        by_count.put(&name(PNG), PNG.to_vec()).await.unwrap();

        let room = u64::try_from(PNG.len() + JPEG.len() - 1).unwrap();
        let by_bytes = FolderImages::with_budget(dir.path().join("bytes"), room, 10, DiskUsage);
        by_bytes.put(&name(PNG), PNG.to_vec()).await.unwrap();
        let refused = by_bytes.put(&name(JPEG), JPEG.to_vec()).await;
        assert!(matches!(refused, Err(PutError::Full)), "{refused:?}");
        assert!(by_bytes.get(&name(PNG)).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn a_part_left_by_a_broken_write_is_no_image_and_goes_with_the_next_write() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("images");
        std::fs::create_dir_all(&folder).unwrap();
        let png = name(PNG);
        let stale = folder.join(format!("{}{PART}", name(JPEG)));
        std::fs::write(&stale, b"half").unwrap();
        let images = FolderImages::with_budget(folder, 1024, 1, DiskUsage);
        assert_eq!(images.get(&name(JPEG)).await.unwrap(), None);
        images.put(&png, PNG.to_vec()).await.unwrap();
        assert_eq!(images.get(&png).await.unwrap().as_deref(), Some(PNG));
        assert!(!stale.exists());
    }

    #[tokio::test]
    async fn a_file_larger_than_an_image_may_be_is_never_read() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("images");
        std::fs::create_dir_all(&folder).unwrap();
        let png = name(PNG);
        let mut big = PNG.to_vec();
        big.resize(IMAGE_MAX_BYTES + 1, 0);
        std::fs::write(folder.join(png.file_name()), &big).unwrap();
        let images = FolderImages::new(folder);
        assert_eq!(images.get(&png).await.unwrap(), None);
    }

    /// Measures the disk, reports the check and holds the write until released.
    struct HeldUsage {
        checked: Mutex<std::sync::mpsc::Sender<()>>,
        release: Mutex<std::sync::mpsc::Receiver<()>>,
    }

    impl Usage for HeldUsage {
        fn measure(&self, dir: &Path) -> std::io::Result<(u64, usize)> {
            let measured = DiskUsage.measure(dir);
            self.checked.lock().unwrap().send(()).unwrap();
            self.release.lock().unwrap().recv().unwrap();
            measured
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn two_uploads_never_both_pass_the_budget_check() {
        let dir = tempfile::tempdir().unwrap();
        let (checked_tx, checked) = std::sync::mpsc::channel::<()>();
        let (release, release_rx) = std::sync::mpsc::channel::<()>();
        let held = HeldUsage {
            checked: Mutex::new(checked_tx),
            release: Mutex::new(release_rx),
        };
        let images = Arc::new(FolderImages::with_budget(
            dir.path().join("images"),
            1024,
            1,
            held,
        ));
        let put = |bytes: &'static [u8]| {
            let images = images.clone();
            tokio::spawn(async move { images.put(&name(bytes), bytes.to_vec()).await })
        };
        let first = put(PNG);
        checked.recv().unwrap();
        let second = put(JPEG);
        // proving a wait needs a deadline; without the lock the second check arrives at once
        let raced = checked.recv_timeout(std::time::Duration::from_millis(300));
        assert!(
            raced.is_err(),
            "the second upload passed the check while the first wrote"
        );
        // one release for each measurement
        release.send(()).unwrap();
        release.send(()).unwrap();
        first.await.unwrap().unwrap();
        let refused = second.await.unwrap();
        assert!(matches!(refused, Err(PutError::Full)), "{refused:?}");
    }

    fn age(path: &Path, days: u64) {
        let then = SystemTime::now() - Duration::from_hours(24 * days);
        std::fs::File::options()
            .append(true)
            .open(path)
            .unwrap()
            .set_modified(then)
            .unwrap();
    }

    #[tokio::test]
    async fn a_sweep_removes_only_old_images_no_text_names() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("images");
        let images = FolderImages::new(folder.clone());
        let (png, jpeg) = (name(PNG), name(JPEG));
        images.put(&png, PNG.to_vec()).await.unwrap();
        images.put(&jpeg, JPEG.to_vec()).await.unwrap();
        let other = folder.join("notes.txt");
        std::fs::write(&other, b"not an image").unwrap();
        for path in [
            folder.join(png.file_name()),
            folder.join(jpeg.file_name()),
            other.clone(),
        ] {
            age(&path, 8);
        }
        let fresh_bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x20\0\0\0\x20";
        images
            .put(&name(fresh_bytes), fresh_bytes.to_vec())
            .await
            .unwrap();
        let keep = BTreeSet::from([png.file_name()]);
        let grace = Duration::from_hours(24 * 7);
        assert_eq!(images.sweep(&keep, grace).await.unwrap(), 1);
        assert!(images.get(&png).await.unwrap().is_some());
        assert!(images.get(&jpeg).await.unwrap().is_none());
        assert!(images.get(&name(fresh_bytes)).await.unwrap().is_some());
        assert!(other.exists());
    }

    #[tokio::test]
    async fn pasting_an_old_image_again_starts_its_grace_anew() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("images");
        let images = FolderImages::new(folder.clone());
        let png = name(PNG);
        images.put(&png, PNG.to_vec()).await.unwrap();
        age(&folder.join(png.file_name()), 8);
        images.put(&png, PNG.to_vec()).await.unwrap();
        let grace = Duration::from_hours(24 * 7);
        assert_eq!(images.sweep(&BTreeSet::new(), grace).await.unwrap(), 0);
        assert!(images.get(&png).await.unwrap().is_some());
    }
}
