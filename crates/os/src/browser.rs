use std::io;
use std::path::Path;

/// Opens `url` in the default browser without waiting for it.
pub fn open_url(url: &str) -> io::Result<()> {
    open::that_detached(url)
}

/// Shows `folder` in the file manager without waiting for it.
pub fn open_folder(folder: &Path) -> io::Result<()> {
    open::that_detached(folder)
}
