use std::env;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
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
    let system_root = env::var_os("SystemRoot");
    match reveal_call(THIS_PLATFORM, file, system_root.as_deref())? {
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

/// One argument of a call.
#[derive(Debug, PartialEq, Eq)]
enum Arg {
    /// Quoted by the system as needed.
    Plain(OsString),
    /// Written to the command line as it is; Explorer parses its own quotes.
    Raw(OsString),
}

/// A program with its arguments; the file is never part of a shell line.
#[derive(Debug, PartialEq, Eq)]
struct RevealCall {
    program: PathBuf,
    args: Vec<Arg>,
}

/// The call that selects `file` in the file manager; none where only a folder can be shown.
fn reveal_call(
    platform: Platform,
    file: &Path,
    system_root: Option<&OsStr>,
) -> io::Result<Option<RevealCall>> {
    match platform {
        Platform::Windows => {
            let text = file.to_str().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "the path is not text")
            })?;
            // a file name cannot hold a quote, so none can end the quoted path early
            if text.contains('"') {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "the path holds a quote",
                ));
            }
            let root = system_root
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "SystemRoot is not set"))?;
            // Explorer splits at commas and selects only a quoted path with backslashes
            let select = format!("/select,\"{}\"", text.replace('/', "\\"));
            Ok(Some(RevealCall {
                program: Path::new(root).join("explorer.exe"),
                args: vec![Arg::Raw(OsString::from(select))],
            }))
        }
        Platform::MacOs => Ok(Some(RevealCall {
            program: PathBuf::from("/usr/bin/open"),
            args: vec![
                Arg::Plain(OsString::from("-R")),
                Arg::Plain(file.as_os_str().to_owned()),
            ],
        })),
        Platform::Other => Ok(None),
    }
}

fn start(call: &RevealCall) -> io::Result<()> {
    let mut command = Command::new(&call.program);
    for arg in &call.args {
        match arg {
            Arg::Plain(text) => {
                command.arg(text);
            }
            Arg::Raw(text) => add_raw(&mut command, text),
        }
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    // Explorer ends with a failure status after it showed the file, so the status says nothing
    thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(windows)]
fn add_raw(command: &mut Command, text: &OsStr) {
    use std::os::windows::process::CommandExt;
    command.raw_arg(text);
}

/// Only Windows builds raw arguments; elsewhere the text is one plain argument.
#[cfg(not(windows))]
fn add_raw(command: &mut Command, text: &OsStr) {
    command.arg(text);
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = r"C:\Windows";

    fn windows(file: &str) -> io::Result<Option<RevealCall>> {
        reveal_call(Platform::Windows, Path::new(file), Some(OsStr::new(ROOT)))
    }

    fn select(file: &str) -> Vec<Arg> {
        windows(file).unwrap().unwrap().args
    }

    fn raw(text: &str) -> Vec<Arg> {
        vec![Arg::Raw(OsString::from(text))]
    }

    #[test]
    fn windows_quotes_a_path_with_a_comma_and_no_space() {
        // regression: Explorer splits an unquoted argument at the comma and selects another item
        assert_eq!(
            select("C:/work/a,b/repo/docs/adr/0001-a.md"),
            raw(r#"/select,"C:\work\a,b\repo\docs\adr\0001-a.md""#)
        );
    }

    #[test]
    fn windows_quotes_a_path_with_a_space_in_backslash_form() {
        assert_eq!(
            select("C:/work/my repo/GLOSSARY.md"),
            raw(r#"/select,"C:\work\my repo\GLOSSARY.md""#)
        );
    }

    #[test]
    fn windows_never_lets_a_quote_end_the_path_early() {
        let refused = windows(r#"C:\work\x" /e,C:\a.md"#).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn windows_starts_explorer_by_its_full_path() {
        let call = windows("C:/work/a.md").unwrap().unwrap();
        assert_eq!(call.program, Path::new(ROOT).join("explorer.exe"));
        let missing = reveal_call(Platform::Windows, Path::new("C:/work/a.md"), None);
        assert_eq!(missing.unwrap_err().kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn macos_reveals_the_file_as_an_argument_of_its_own() {
        let call = reveal_call(Platform::MacOs, Path::new("/work/my repo/a;b.md"), None)
            .unwrap()
            .unwrap();
        assert_eq!(call.program, Path::new("/usr/bin/open"));
        assert_eq!(
            call.args,
            ["-R", "/work/my repo/a;b.md"].map(|text| Arg::Plain(OsString::from(text)))
        );
    }

    #[test]
    fn other_systems_have_no_select_call_and_show_the_folder() {
        assert_eq!(
            reveal_call(Platform::Other, Path::new("/work/a.md"), None).unwrap(),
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
