//! Helpers shared by the tests of the other crates.
#![allow(clippy::expect_used, reason = "a test helper fails loudly")]

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

const PAUSE: Duration = Duration::from_millis(50);
const PATIENCE: Duration = Duration::from_secs(10);

thread_local! {
    static LEFT: RefCell<Left> = const { RefCell::new(Left(Vec::new())) };
}

/// Folders still held when their test body ended; removed when the test thread exits.
struct Left(Vec<PathBuf>);

impl Drop for Left {
    fn drop(&mut self) {
        let end = Instant::now() + PATIENCE;
        for path in &self.0 {
            while fs::remove_dir_all(path).is_err() && path.exists() && Instant::now() < end {
                thread::sleep(PAUSE);
            }
            if path.exists() {
                eprintln!("test folder left behind: {}", path.display());
            }
        }
    }
}

/// A temporary folder removed again when the test thread ends, if files were still open before.
#[derive(Debug)]
pub struct TestDir(Option<tempfile::TempDir>);

/// Creates an empty temporary folder, like `tempfile::tempdir`; panics when it cannot.
#[must_use]
pub fn tempdir() -> TestDir {
    TestDir(Some(
        tempfile::tempdir().expect("create a temporary folder"),
    ))
}

/// Like [`tempdir`], with a name starting with `prefix`.
#[must_use]
pub fn tempdir_with_prefix(prefix: &str) -> TestDir {
    let dir = tempfile::Builder::new()
        .prefix(prefix)
        .tempdir()
        .expect("create a temporary folder");
    TestDir(Some(dir))
}

impl TestDir {
    #[must_use]
    pub fn path(&self) -> &Path {
        self.0
            .as_ref()
            .map_or(Path::new(""), tempfile::TempDir::path)
    }
}

impl AsRef<Path> for TestDir {
    fn as_ref(&self) -> &Path {
        self.path()
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let Some(dir) = self.0.take() else { return };
        let path = dir.keep();
        if fs::remove_dir_all(&path).is_err() && path.exists() {
            // the end of the test thread comes after its runtime released the files
            if let Err(path) = LEFT
                .try_with(|left| left.borrow_mut().0.push(path.clone()))
                .map_err(|_| path)
            {
                eprintln!("test folder left behind: {}", path.display());
            }
        }
    }
}
