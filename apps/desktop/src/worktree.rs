//! Opens the worktree of a ticket in VS Code, a terminal or the file manager.

use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::process::Command;
use std::thread;

use std::sync::Arc;

use nullradix_domain::{PathTarget, classify_path};
use serde::Serialize;
use url::Url;

use crate::bridge::Refusal;
use crate::launch::Setup;
use crate::{ConfirmTarget, Shell, confirm_target, nav, tray};

/// Where the worktree opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    Code,
    Terminal,
    Folder,
}

impl Target {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "code" => Some(Self::Code),
            "terminal" => Some(Self::Terminal),
            "folder" => Some(Self::Folder),
            _ => None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum OpenError {
    #[error("Unknown place to open the worktree in.")]
    Target,
    #[error("Not a ticket key: {0}")]
    Key(String),
    #[error("The daemon does not run.")]
    NoDaemon,
    #[error("Cannot reach the daemon: {0}")]
    Daemon(String),
    #[error("Cannot read the ticket: {0}")]
    Ticket(String),
    #[error("The ticket has no worktree yet.")]
    NoWorktree,
    #[error("The worktree lies on another machine or a device and is not opened: {0}")]
    Remote(String),
    #[error("The worktree is not a full path: {0}")]
    Relative(String),
    #[error("The worktree folder is gone: {0}")]
    Gone(String),
    #[error("Cannot open the worktree: {0}")]
    Open(String),
    #[error("No terminal could be started: {0}")]
    Terminal(io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum WorktreeCode {
    NotSignedIn,
    NotOpened,
}

/// Only a window still showing the signed-in daemon may open a worktree.
fn check_open(shown: Option<&Url>, daemon: Option<&Url>) -> Result<(), Refusal<WorktreeCode>> {
    match confirm_target(shown, daemon) {
        ConfirmTarget::Deliver => Ok(()),
        ConfirmTarget::NotSignedIn => Err(Refusal::new(
            WorktreeCode::NotSignedIn,
            "Opening the worktree works only in the window signed in to the daemon. \
             Choose Reconnect in the tray menu and try again.",
        )),
    }
}

/// Opens the worktree of a ticket; the page names the ticket, the daemon the folder.
#[tauri::command]
pub(crate) async fn open_worktree(
    webview: tauri::Webview,
    shell: tauri::State<'_, Arc<Shell>>,
    ticket: String,
    target: String,
) -> Result<(), Refusal<WorktreeCode>> {
    check_open(webview.url().ok().as_ref(), shell.daemon().as_ref())?;
    let not_opened =
        |error: &dyn std::fmt::Display| Refusal::new(WorktreeCode::NotOpened, error.to_string());
    tauri::async_runtime::spawn_blocking(move || open(&ticket, &target))
        .await
        .map_err(|error| not_opened(&error))?
        .map_err(|error| not_opened(&error))
}

/// Asks the daemon for the ticket's worktree; the page names only the ticket, never a path.
fn worktree_of(key: &str) -> Result<String, OpenError> {
    if !nav::is_key(key) {
        return Err(OpenError::Key(key.to_owned()));
    }
    let client = Setup::from_env()
        .and_then(|setup| tray::daemon(&setup))
        .map_err(|error| OpenError::Daemon(error.to_string()))?
        .ok_or(OpenError::NoDaemon)?;
    let detail = client
        .get_ticket(key)
        .map_err(|error| OpenError::Ticket(error.to_string()))?;
    detail.ticket.worktree.ok_or(OpenError::NoWorktree)
}

/// A share or a device is refused before any file call: touching one sends the login.
fn local_folder(folder: String) -> Result<String, OpenError> {
    if classify_path(&folder) != PathTarget::Local {
        return Err(OpenError::Remote(folder));
    }
    let path = Path::new(&folder);
    if !path.is_absolute() {
        return Err(OpenError::Relative(folder));
    }
    if !path.is_dir() {
        return Err(OpenError::Gone(folder));
    }
    Ok(folder)
}

/// The address VS Code opens a folder by; forward slashes on every platform.
pub(crate) fn vscode_url(folder: &str) -> Result<Url, url::ParseError> {
    // a literal percent sign would read as an escape
    let forward = folder.replace('%', "%25").replace('\\', "/");
    let mut url = Url::parse("vscode://file")?;
    if forward.starts_with('/') {
        url.set_path(&forward);
    } else {
        url.set_path(&format!("/{forward}"));
    }
    Ok(url)
}

fn open(key: &str, target: &str) -> Result<(), OpenError> {
    let target = Target::parse(target).ok_or(OpenError::Target)?;
    let folder = local_folder(worktree_of(key)?)?;
    let opened =
        |result: io::Result<()>| result.map_err(|error| OpenError::Open(error.to_string()));
    match target {
        Target::Code => {
            let url = vscode_url(&folder).map_err(|error| OpenError::Open(error.to_string()))?;
            opened(nullradix_os::open_url(url.as_str()))
        }
        Target::Folder => opened(nullradix_os::open_folder(Path::new(&folder))),
        Target::Terminal => open_terminal(Path::new(&folder)),
    }
}

/// A terminal program and its arguments.
#[derive(Debug, PartialEq, Eq)]
struct Launch {
    program: &'static str,
    args: Vec<OsString>,
}

impl Launch {
    fn new(program: &'static str, args: &[&str]) -> Self {
        Self {
            program,
            args: args.iter().map(OsString::from).collect(),
        }
    }
}

/// Windows Terminal splits its arguments at `;`; the folder is never one of them.
#[cfg(windows)]
fn terminals(_folder: &Path) -> Vec<Launch> {
    vec![
        Launch::new("wt.exe", &["-d", "."]),
        Launch::new("powershell.exe", &["-NoExit"]),
        Launch::new("cmd.exe", &[]),
    ]
}

#[cfg(target_os = "macos")]
fn terminals(folder: &Path) -> Vec<Launch> {
    let mut open = Launch::new("/usr/bin/open", &["-a", "Terminal"]);
    open.args.push(folder.as_os_str().to_owned());
    vec![open]
}

/// Terminals sharing one process ignore the folder they start in and take a flag.
#[cfg(not(any(windows, target_os = "macos")))]
fn terminals(folder: &Path) -> Vec<Launch> {
    let flagged = |program: &'static str, flag: &str| {
        let mut option = OsString::from(flag);
        option.push(folder.as_os_str());
        Launch {
            program,
            args: vec![option],
        }
    };
    vec![
        Launch::new("x-terminal-emulator", &[]),
        flagged("gnome-terminal", "--working-directory="),
        flagged("ptyxis", "--working-directory="),
        flagged("kgx", "--working-directory="),
        flagged("konsole", "--workdir="),
        flagged("xfce4-terminal", "--working-directory="),
        Launch::new("xterm", &[]),
    ]
}

/// The first terminal to start wins; each starts in the worktree.
fn open_terminal(folder: &Path) -> Result<(), OpenError> {
    let mut last = io::Error::from(io::ErrorKind::NotFound);
    for launch in terminals(folder) {
        let mut command = Command::new(launch.program);
        command.args(&launch.args).current_dir(folder);
        own_window(&mut command);
        match command.spawn() {
            Ok(mut child) => {
                // reaped in the background; it never lingers as a zombie
                thread::spawn(move || child.wait());
                return Ok(());
            }
            Err(error) => last = error,
        }
    }
    Err(OpenError::Terminal(last))
}

/// A console of its own with its own input and output; a shell without them ends at once.
#[cfg(windows)]
fn own_window(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    command.creation_flags(CREATE_NEW_CONSOLE);
}

/// The terminal opens its own window; the pipes of the shell are not for it.
#[cfg(not(windows))]
fn own_window(command: &mut Command) {
    use std::process::Stdio;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_window_showing_the_signed_in_daemon_may_open_a_worktree() {
        let daemon = Url::parse("http://127.0.0.1:4711/").unwrap();
        let board = Url::parse("http://127.0.0.1:4711/board").unwrap();
        assert_eq!(check_open(Some(&board), Some(&daemon)), Ok(()));
        let other = Url::parse("http://127.0.0.1:4712/board").unwrap();
        for (shown, known) in [
            (Some(&other), Some(&daemon)),
            (Some(&board), None),
            (None, Some(&daemon)),
        ] {
            let refusal = check_open(shown, known).unwrap_err();
            assert_eq!(refusal.code, WorktreeCode::NotSignedIn);
            assert!(refusal.message.starts_with("Opening the worktree"));
        }
    }

    #[test]
    fn only_the_three_places_are_known() {
        assert_eq!(Target::parse("code"), Some(Target::Code));
        assert_eq!(Target::parse("terminal"), Some(Target::Terminal));
        assert_eq!(Target::parse("folder"), Some(Target::Folder));
        for text in ["", "Code", "shell", "folder "] {
            assert_eq!(Target::parse(text), None, "{text}");
        }
    }

    #[test]
    fn vscode_gets_forward_slashes_and_escaped_names() {
        assert_eq!(
            vscode_url(r"C:\work\my tree\a#b").unwrap().as_str(),
            "vscode://file/C:/work/my%20tree/a%23b"
        );
        assert_eq!(
            vscode_url("/home/ada/wt/ARC-1").unwrap().as_str(),
            "vscode://file/home/ada/wt/ARC-1"
        );
        // a folder really named `a%20b` must not open `a b`
        assert_eq!(
            vscode_url("/wt/a%20b/100%").unwrap().as_str(),
            "vscode://file/wt/a%2520b/100%25"
        );
    }

    #[test]
    fn a_key_the_page_made_up_never_reaches_the_daemon() {
        for key in ["../etc", "ARC-1/../../x", "arc-1", ""] {
            assert!(matches!(worktree_of(key), Err(OpenError::Key(_))), "{key}");
        }
    }

    #[test]
    fn shares_and_devices_are_refused_before_any_file_call() {
        for folder in [
            "//host/share/x",
            r"\\host\share\x",
            r"\\?\UNC\host\share\x",
            r"\\.\pipe\x",
            r"\\?\C:\work\x",
            r"\??\C:\work\x",
        ] {
            let refused = local_folder(folder.to_owned());
            assert!(matches!(refused, Err(OpenError::Remote(_))), "{folder}");
        }
    }

    #[test]
    fn only_a_full_path_to_an_existing_folder_opens() {
        for folder in ["wt/ARC-1", "ARC-1", ""] {
            let refused = local_folder(folder.to_owned());
            assert!(matches!(refused, Err(OpenError::Relative(_))), "{folder}");
        }
        let dir = tempfile::tempdir().unwrap();
        let here = dir.path().to_string_lossy().into_owned();
        assert_eq!(local_folder(here.clone()).unwrap(), here);
        let gone = dir.path().join("gone").to_string_lossy().into_owned();
        assert!(matches!(local_folder(gone), Err(OpenError::Gone(_))));
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_name_never_reaches_the_arguments_of_a_windows_terminal() {
        let hostile = Path::new(r"C:\wt\x;powershell -c calc #");
        let launches = terminals(hostile);
        assert_eq!(launches[0], Launch::new("wt.exe", &["-d", "."]));
        for launch in &launches {
            for arg in &launch.args {
                assert!(!arg.to_string_lossy().contains("calc"), "{launch:?}");
            }
        }
        let programs: Vec<&str> = launches.iter().map(|launch| launch.program).collect();
        assert_eq!(programs, ["wt.exe", "powershell.exe", "cmd.exe"]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_terminal_of_macos_gets_the_folder_as_its_own_argument() {
        let launches = terminals(Path::new("/wt/a b"));
        assert_eq!(launches.len(), 1);
        assert_eq!(launches[0].program, "/usr/bin/open");
        assert_eq!(
            launches[0].args,
            ["-a", "Terminal", "/wt/a b"].map(OsString::from)
        );
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    #[test]
    fn linux_terminals_sharing_a_process_get_the_folder_as_one_argument() {
        let launches = terminals(Path::new("/wt/a b;x"));
        let named = |program: &str| {
            launches
                .iter()
                .find(|launch| launch.program == program)
                .map(|launch| launch.args.clone())
        };
        let flag = |text: &str| Some(vec![OsString::from(text)]);
        assert_eq!(named("x-terminal-emulator"), Some(Vec::new()));
        assert_eq!(
            named("gnome-terminal"),
            flag("--working-directory=/wt/a b;x")
        );
        assert_eq!(named("ptyxis"), flag("--working-directory=/wt/a b;x"));
        assert_eq!(named("kgx"), flag("--working-directory=/wt/a b;x"));
        assert_eq!(named("konsole"), flag("--workdir=/wt/a b;x"));
        assert_eq!(launches[0].program, "x-terminal-emulator");
    }
}
