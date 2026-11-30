//! Opens the worktree of a ticket in VS Code, a terminal or the file manager.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::thread;

use nullradix_domain::{PathTarget, classify_path};
use serde::Serialize;
use url::Url;

use crate::bridge::Refusal;
use crate::launch::{self, Setup};
use crate::{ConfirmTarget, Shell, confirm_target, nav};

/// Links followed at most on the way to the worktree; more is a loop.
const LINK_HOPS: u32 = 40;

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
    #[error("The worktree path has more than {LINK_HOPS} links: {0}")]
    Links(String),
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
        .and_then(|setup| launch::running_client(&setup))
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
    // a link or junction on the way may point at a share; it is read, never followed
    local_links(path, 0)?;
    if !path.is_dir() {
        return Err(OpenError::Gone(folder));
    }
    Ok(folder)
}

/// Checks every link on the way to `path` and the links its targets pass through.
fn local_links(path: &Path, hops: u32) -> Result<(), OpenError> {
    let mut walked = PathBuf::new();
    let mut parts = path.components();
    while let Some(part) = parts.next() {
        walked.push(part);
        if !matches!(part, Component::Normal(_)) {
            continue;
        }
        // a missing part leaves the rest to the check for a folder
        let Ok(meta) = fs::symlink_metadata(&walked) else {
            return Ok(());
        };
        if !meta.file_type().is_symlink() {
            continue;
        }
        let shown = walked.display().to_string();
        let target = fs::read_link(&walked).map_err(|error| OpenError::Open(error.to_string()))?;
        let target = local_target(&walked, &target)
            .map_err(|text| OpenError::Remote(format!("{shown} -> {text}")))?;
        if hops >= LINK_HOPS {
            return Err(OpenError::Links(path.display().to_string()));
        }
        return local_links(&target.join(parts.as_path()), hops + 1);
    }
    Ok(())
}

/// Where a link points when local; else the target as it reads.
fn local_target(link: &Path, target: &Path) -> Result<PathBuf, String> {
    // as written first: joined to the folder of the link, a share would read as a name
    let written = target.to_string_lossy();
    if classify_path(&written) != PathTarget::Local {
        return Err(written.into_owned());
    }
    let resolved = link_target(link, target);
    let text = resolved.to_string_lossy();
    if classify_path(&text) != PathTarget::Local {
        return Err(text.into_owned());
    }
    Ok(resolved)
}

/// Where a link points, as a plain path: relative to its folder, a local disk without `\\?\`.
fn link_target(link: &Path, target: &Path) -> PathBuf {
    let text = target.to_string_lossy();
    for prefix in [r"\\?\", r"\??\"] {
        if let Some(rest) = text.strip_prefix(prefix)
            && let [drive, b':', ..] = rest.as_bytes()
            && drive.is_ascii_alphabetic()
        {
            return PathBuf::from(rest);
        }
    }
    match link.parent() {
        Some(folder) if target.is_relative() => folder.join(target),
        _ => target.to_path_buf(),
    }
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
    kind: Kind,
}

/// The sign of an opened terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// It hands the window to another process and ends; its exit status tells the outcome.
    HandsOver,
    /// It is the window; its start is the only sign, see decisions.md.
    #[cfg_attr(
        all(target_os = "macos", not(test)),
        expect(dead_code, reason = "macOS opens Terminal through `open`, a launcher")
    )]
    IsTheWindow,
}

impl Launch {
    fn new(program: &'static str, args: &[&str], kind: Kind) -> Self {
        Self {
            program,
            args: args.iter().map(OsString::from).collect(),
            kind,
        }
    }
}

/// Windows Terminal splits its arguments at `;`; the folder is never one of them.
#[cfg(windows)]
fn terminals(_folder: &Path) -> Vec<Launch> {
    // a new console exists once CreateProcess returns; the start of a shell is its window
    vec![
        Launch::new("wt.exe", &["-d", "."], Kind::HandsOver),
        Launch::new("powershell.exe", &["-NoExit"], Kind::IsTheWindow),
        Launch::new("cmd.exe", &[], Kind::IsTheWindow),
    ]
}

#[cfg(target_os = "macos")]
fn terminals(folder: &Path) -> Vec<Launch> {
    // `open` ends once Terminal has the folder, and fails when it cannot
    let mut open = Launch::new("/usr/bin/open", &["-a", "Terminal"], Kind::HandsOver);
    open.args.push(folder.as_os_str().to_owned());
    vec![open]
}

/// Terminals sharing one process ignore the folder they start in and take a flag.
#[cfg(not(any(windows, target_os = "macos")))]
fn terminals(folder: &Path) -> Vec<Launch> {
    let flagged = |program: &'static str, flag: &str, kind: Kind| {
        let mut option = OsString::from(flag);
        option.push(folder.as_os_str());
        Launch {
            program,
            args: vec![option],
            kind,
        }
    };
    // only gnome-terminal is always a client of its server; the others may be the window
    vec![
        Launch::new("x-terminal-emulator", &[], Kind::IsTheWindow),
        flagged("gnome-terminal", "--working-directory=", Kind::HandsOver),
        flagged("ptyxis", "--working-directory=", Kind::IsTheWindow),
        flagged("kgx", "--working-directory=", Kind::IsTheWindow),
        flagged("konsole", "--workdir=", Kind::IsTheWindow),
        flagged("xfce4-terminal", "--working-directory=", Kind::IsTheWindow),
        Launch::new("xterm", &[], Kind::IsTheWindow),
    ]
}

fn open_terminal(folder: &Path) -> Result<(), OpenError> {
    start_first(terminals(folder), folder)
}

/// The first terminal to open wins; each starts in the worktree.
fn start_first(launches: Vec<Launch>, folder: &Path) -> Result<(), OpenError> {
    let mut last = io::Error::from(io::ErrorKind::NotFound);
    for launch in launches {
        let mut command = Command::new(launch.program);
        command.args(&launch.args).current_dir(folder);
        own_window(&mut command);
        let opened = command.spawn().and_then(|mut child| match launch.kind {
            Kind::HandsOver => match child.wait()? {
                status if status.success() => Ok(()),
                status => Err(io::Error::other(format!(
                    "{} ended with {status}",
                    launch.program
                ))),
            },
            Kind::IsTheWindow => {
                // reaped in the background while the window stays open
                thread::spawn(move || {
                    if let Err(error) = child.wait() {
                        crate::report_problem(&format!("cannot wait for the terminal: {error}"));
                    }
                });
                Ok(())
            }
        });
        match opened {
            Ok(()) => return Ok(()),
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

    #[test]
    fn a_link_on_the_way_to_a_share_is_refused() {
        let link = Path::new("/wt/link");
        for target in ["//host/share/x", r"\\host\share\x", r"\\?\UNC\host\share\x"] {
            assert_eq!(
                local_target(link, Path::new(target)),
                Err(target.to_owned()),
                "{target}"
            );
        }
        assert_eq!(
            local_target(link, Path::new("other")),
            Ok(PathBuf::from("/wt/other"))
        );
    }

    #[test]
    fn a_link_to_a_local_folder_reads_as_a_plain_path() {
        let link = Path::new("/wt/link");
        assert_eq!(
            link_target(link, Path::new("other")),
            Path::new("/wt/other")
        );
        for target in [r"\\?\C:\work\x", r"\??\C:\work\x"] {
            assert_eq!(
                link_target(link, Path::new(target)),
                Path::new(r"C:\work\x")
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_to_a_share_is_never_followed() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("wt");
        std::os::unix::fs::symlink("//host/share/x", &link).unwrap();
        let folder = link.join("ARC-1").to_string_lossy().into_owned();
        assert!(matches!(local_folder(folder), Err(OpenError::Remote(_))));
        let local = dir.path().join("local");
        fs::create_dir(&local).unwrap();
        let chain = dir.path().join("chain");
        std::os::unix::fs::symlink(&local, &chain).unwrap();
        let ok = chain.to_string_lossy().into_owned();
        assert_eq!(local_folder(ok.clone()).unwrap(), ok);
        let around = dir.path().join("around");
        std::os::unix::fs::symlink(&around, &around).unwrap();
        let looped = around.to_string_lossy().into_owned();
        assert!(matches!(local_folder(looped), Err(OpenError::Links(_))));
    }

    #[cfg(windows)]
    #[test]
    fn a_junction_to_a_local_folder_opens() {
        let dir = tempfile::tempdir().unwrap();
        let local = dir.path().join("local");
        fs::create_dir(&local).unwrap();
        let junction = dir.path().join("junction");
        let made = Command::new("cmd.exe")
            .arg("/c")
            .arg("mklink")
            .arg("/J")
            .arg(&junction)
            .arg(&local)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        assert!(
            fs::symlink_metadata(&junction)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        let folder = junction.to_string_lossy().into_owned();
        assert_eq!(local_folder(folder.clone()).unwrap(), folder);
    }

    /// A shell running `code` and ending with its status.
    fn shell(code: &'static str, kind: Kind) -> Launch {
        #[cfg(windows)]
        return Launch::new("cmd.exe", &["/c", code], kind);
        #[cfg(not(windows))]
        return Launch::new("sh", &["-c", code], kind);
    }

    #[test]
    fn a_launcher_that_fails_gives_way_to_the_next() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            start_first(vec![shell("exit 3", Kind::HandsOver)], dir.path()),
            Err(OpenError::Terminal(error)) if error.to_string().contains("ended with")
        ));
        let pair = vec![
            shell("exit 3", Kind::HandsOver),
            shell("exit 0", Kind::HandsOver),
        ];
        assert_eq!(start_first(pair, dir.path()).ok(), Some(()));
    }

    #[test]
    fn a_terminal_that_is_the_window_counts_once_it_starts() {
        let dir = tempfile::tempdir().unwrap();
        // its later end belongs to the window; only a failed start counts against it
        let window = vec![shell("exit 3", Kind::IsTheWindow)];
        assert_eq!(start_first(window, dir.path()).ok(), Some(()));
        let missing = Launch::new("nullradix-no-such-terminal", &[], Kind::IsTheWindow);
        assert!(matches!(
            start_first(vec![missing], dir.path()),
            Err(OpenError::Terminal(error)) if error.kind() == io::ErrorKind::NotFound
        ));
    }

    #[cfg(windows)]
    #[test]
    fn a_fallback_shell_gets_a_console_of_its_own() {
        // regression: a shell sharing no console of its own ended at once from the app
        let dir = tempfile::tempdir().unwrap();
        let count = dir.path().join("count");
        let script = format!(
            "Add-Type -Name C -Namespace W -MemberDefinition '[DllImport(\"kernel32.dll\")] \
             public static extern uint GetConsoleProcessList(uint[] l, uint n);'; \
             [W.C]::GetConsoleProcessList((New-Object UInt32[] 16), 16) | Out-File -Encoding ascii '{}'",
            count.display()
        );
        let mut command = Command::new("powershell.exe");
        command.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
        own_window(&mut command);
        assert!(command.status().unwrap().success());
        // only the shell itself is on its console, not this test
        assert_eq!(fs::read_to_string(&count).unwrap().trim(), "1");
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_name_never_reaches_the_arguments_of_a_windows_terminal() {
        let hostile = Path::new(r"C:\wt\x;powershell -c calc #");
        let launches = terminals(hostile);
        assert_eq!(
            launches[0],
            Launch::new("wt.exe", &["-d", "."], Kind::HandsOver)
        );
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
