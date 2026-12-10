use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;

/// Opens `url` in the default browser without waiting for it.
pub fn open_url(url: &str) -> io::Result<()> {
    open::that_detached(url)
}

/// Shows `folder` in the file manager without waiting for it.
pub fn open_folder(folder: &Path) -> io::Result<()> {
    open::that_detached(folder)
}

/// Shows `file` selected in the file manager without waiting for it.
pub fn reveal_file(file: &Path) -> io::Result<()> {
    if !file.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a file is revealed by its full path",
        ));
    }
    match reveal_call(THIS_PLATFORM, file)? {
        Some(call) => start(&call),
        None => match file.parent() {
            Some(folder) => open_folder(folder),
            None => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the file has no folder",
            )),
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Platform {
    Windows,
    MacOs,
    Other,
}

const THIS_PLATFORM: Platform = if cfg!(windows) {
    Platform::Windows
} else if cfg!(target_os = "macos") {
    Platform::MacOs
} else {
    Platform::Other
};

/// A program with its arguments; the file is one argument of its own, never part of a line.
#[derive(Debug, PartialEq, Eq)]
struct RevealCall {
    program: &'static str,
    args: Vec<OsString>,
}

/// The call that selects `file` in the file manager; none where only a folder can be shown.
fn reveal_call(platform: Platform, file: &Path) -> io::Result<Option<RevealCall>> {
    match platform {
        Platform::Windows => {
            let text = file.to_str().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "the path is not text")
            })?;
            // Explorer selects only a path written with backslashes
            Ok(Some(RevealCall {
                program: "explorer.exe",
                args: vec![OsString::from(format!(
                    "/select,{}",
                    text.replace('/', "\\")
                ))],
            }))
        }
        Platform::MacOs => Ok(Some(RevealCall {
            program: "/usr/bin/open",
            args: vec![OsString::from("-R"), file.as_os_str().to_owned()],
        })),
        Platform::Other => Ok(None),
    }
}

fn start(call: &RevealCall) -> io::Result<()> {
    let mut child = Command::new(call.program)
        .args(&call.args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    // Explorer ends with a failure status after it showed the file, so the status says nothing
    thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_selects_the_file_with_one_argument_in_backslash_form() {
        let call = reveal_call(Platform::Windows, Path::new("C:/work/my repo/docs/a,b.md"))
            .unwrap()
            .unwrap();
        assert_eq!(call.program, "explorer.exe");
        assert_eq!(
            call.args,
            [OsString::from(r"/select,C:\work\my repo\docs\a,b.md")]
        );
    }

    #[test]
    fn macos_reveals_the_file_as_an_argument_of_its_own() {
        let call = reveal_call(Platform::MacOs, Path::new("/work/my repo/a;b.md"))
            .unwrap()
            .unwrap();
        assert_eq!(call.program, "/usr/bin/open");
        assert_eq!(
            call.args,
            ["-R", "/work/my repo/a;b.md"].map(OsString::from)
        );
    }

    #[test]
    fn other_systems_have_no_select_call_and_show_the_folder() {
        assert_eq!(
            reveal_call(Platform::Other, Path::new("/work/a.md")).unwrap(),
            None
        );
    }

    #[test]
    fn a_relative_path_is_refused_before_anything_starts() {
        for relative in ["a.md", "docs/a.md", "-R", ""] {
            let refused = reveal_file(Path::new(relative)).unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::InvalidInput, "{relative}");
        }
    }
}
