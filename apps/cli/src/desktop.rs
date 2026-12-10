//! What the daemon does on the person's desktop: toasts for notices and the login entry.

use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use nullradix_app::autostart::Autostart;
use nullradix_app::notifications::channel::{ChannelFailure, NoticeChannel, NoticeMessage};
use nullradix_app::notifications::service::{HELPER_MISSING, TOAST_FAILED, TOO_MANY_TOASTS};
use nullradix_app::notifier::toast_failed;
use nullradix_app::secrets::vault::Plaintext;
use nullradix_domain::NotificationSettings;
use nullradix_os::{
    AutostartEntry, autostart_disable, autostart_enable, autostart_retarget, autostart_state,
    show_toast,
};
use tokio::sync::Semaphore;
use tokio::task;

use crate::config::Profile;

/// The desktop shell; a release install puts it next to the daemon.
const SHELL: &str = "nullradix-desktop";
/// Passed to the shell so a login does not open its window.
const HIDDEN: &str = "--hidden";
/// Toasts running or waiting at once; a notice beyond the limit fails.
const IN_FLIGHT: usize = 4;

type Show = dyn Fn(&str, &str, Option<&str>) -> io::Result<()> + Send + Sync;

/// Shows each notice as a desktop toast; the shell shows none.
pub(crate) struct ToastNotifier {
    show: Arc<Show>,
    slots: Arc<Semaphore>,
    /// Clicks open the desktop app; its installer registers the links.
    links: bool,
}

impl ToastNotifier {
    pub(crate) fn new() -> Self {
        let links = env::current_exe().is_ok_and(|daemon| shell_beside(&daemon).is_file());
        Self::with(Arc::new(show_toast), links)
    }

    fn with(show: Arc<Show>, links: bool) -> Self {
        Self {
            show,
            slots: Arc::new(Semaphore::new(IN_FLIGHT)),
            links,
        }
    }
}

fn shell_beside(daemon: &Path) -> PathBuf {
    daemon.with_file_name(format!("{SHELL}{}", env::consts::EXE_SUFFIX))
}

/// The toast's body: both lines, an empty one left out.
fn toast_body(message: &NoticeMessage) -> String {
    [message.line1.as_str(), message.line2.as_str()]
        .into_iter()
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" - ")
}

fn failure_of(error: &io::Error) -> ChannelFailure {
    let code = if error.kind() == io::ErrorKind::NotFound {
        HELPER_MISSING
    } else {
        TOAST_FAILED
    };
    ChannelFailure::new(code, toast_failed(&error.to_string()).message())
}

#[async_trait]
impl NoticeChannel for ToastNotifier {
    async fn send(
        &self,
        message: &NoticeMessage,
        _secret: Option<&Plaintext>,
        _settings: &NotificationSettings,
    ) -> Result<(), ChannelFailure> {
        let Ok(permit) = Arc::clone(&self.slots).try_acquire_owned() else {
            return Err(ChannelFailure::new(
                TOO_MANY_TOASTS,
                "too many toasts at once",
            ));
        };
        let title = message.title.clone();
        let body = toast_body(message);
        let link = self.links.then(|| message.app_link.clone());
        let show = Arc::clone(&self.show);
        // a cold helper takes seconds; the blocking pool keeps the runtime free
        let shown = task::spawn_blocking(move || {
            let _permit = permit;
            show(&title, &body, link.as_deref())
        })
        .await;
        match shown {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(failure_of(&error)),
            Err(_) => Err(ChannelFailure::new(
                TOAST_FAILED,
                "the toast helper stopped unexpectedly",
            )),
        }
    }
}

/// The login entry: the desktop shell when installed, else the daemon alone.
pub(crate) struct LoginEntry {
    profile: Profile,
    daemon: PathBuf,
    appimage: Option<PathBuf>,
}

impl LoginEntry {
    pub(crate) fn new(profile: Profile) -> Option<Self> {
        let daemon = env::current_exe().ok()?;
        Some(Self {
            profile,
            appimage: trusted_appimage(
                &daemon,
                env::var_os("APPIMAGE").as_deref(),
                env::var_os("APPDIR").as_deref(),
            ),
            daemon,
        })
    }

    fn entry(&self) -> AutostartEntry {
        entry_for(
            self.profile,
            &self.daemon,
            self.appimage.as_deref(),
            Path::is_file,
        )
    }
}

/// Builds the entry; `exists` tells whether the shell binary is there.
fn entry_for(
    profile: Profile,
    daemon: &Path,
    appimage: Option<&Path>,
    exists: impl Fn(&Path) -> bool,
) -> AutostartEntry {
    let shell = shell_beside(daemon);
    let profile_args = ["--profile", profile.flag()].map(OsString::from);
    let hidden = |program: PathBuf| {
        let mut args = vec![OsString::from(HIDDEN)];
        args.extend(profile_args.clone());
        (program, args)
    };
    // the daemon of an image runs from a mount gone after the next start
    let (program, args) = if let Some(image) = appimage {
        hidden(image.to_path_buf())
    } else if exists(&shell) {
        hidden(shell)
    } else {
        let mut args = profile_args.to_vec();
        args.push(OsString::from("serve"));
        (daemon.to_path_buf(), args)
    };
    AutostartEntry {
        name: profile.app_name().to_owned(),
        label: String::from(match profile {
            Profile::Release => "NULLRADIX",
            Profile::Dev => "NULLRADIX (dev)",
        }),
        program,
        args,
    }
}

/// `$APPIMAGE` reaches every child of an image; it counts only for a daemon running inside it.
fn trusted_appimage(
    exe: &Path,
    appimage: Option<&OsStr>,
    appdir: Option<&OsStr>,
) -> Option<PathBuf> {
    let image = appimage.filter(|path| !path.is_empty())?;
    let mounted = exe
        .components()
        .any(|part| part.as_os_str().to_string_lossy().starts_with(".mount_"));
    let inside = appdir
        .filter(|dir| !dir.is_empty())
        .is_some_and(|dir| exe.starts_with(dir));
    (mounted || inside).then(|| PathBuf::from(image))
}

/// A refresh moves the entry only when its program is gone or the new one replaces it in place.
fn refresh_wanted(current: Option<&Path>, new: &Path, exists: impl Fn(&Path) -> bool) -> bool {
    match current {
        Some(old) if exists(old) => match (old.parent(), new.parent()) {
            (Some(old), Some(new)) => same_folder(old, new),
            _ => false,
        },
        _ => true,
    }
}

/// The same folder however it is spelled: resolved when both exist, else compared by text.
fn same_folder(a: &Path, b: &Path) -> bool {
    if let (Ok(a), Ok(b)) = (fs::canonicalize(a), fs::canonicalize(b)) {
        return a == b;
    }
    let text = |path: &Path| {
        let text = path.to_string_lossy().into_owned();
        if cfg!(windows) {
            let trimmed = text.strip_prefix(r"\\?\").unwrap_or(&text);
            trimmed.to_lowercase()
        } else {
            text
        }
    };
    text(a) == text(b)
}

#[async_trait]
impl Autostart for LoginEntry {
    fn available(&self) -> bool {
        cfg!(any(windows, target_os = "linux"))
    }

    async fn is_enabled(&self) -> Result<bool, String> {
        let name = self.profile.app_name();
        blocking(move || Ok(autostart_state(name)?.enabled())).await
    }

    async fn set(&self, enabled: bool) -> Result<(), String> {
        let entry = self.entry();
        // turning it on points the entry at the program running now
        blocking(move || {
            if enabled {
                autostart_enable(&entry)
            } else {
                autostart_disable(&entry.name)
            }
        })
        .await
    }

    async fn refresh(&self) -> Result<(), String> {
        let entry = self.entry();
        blocking(move || {
            let state = autostart_state(&entry.name)?;
            if state.exists
                && refresh_wanted(state.program.as_deref(), &entry.program, Path::is_file)
            {
                autostart_retarget(&entry)?;
            }
            Ok(())
        })
        .await
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> Result<T, String> {
    task::spawn_blocking(work)
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    use nullradix_app::notifier::{Notice, NoticeKind, NoticeSubject};

    use super::*;

    fn message(kind: NoticeKind, key: &str, title: &str, text: &str) -> NoticeMessage {
        let notice = Notice {
            kind,
            subject: NoticeSubject::Ticket(key.to_owned()),
            title: title.to_owned(),
            text: text.to_owned(),
        };
        NoticeMessage::new(&notice, &NotificationSettings::default())
    }

    async fn send(notifier: &ToastNotifier, message: &NoticeMessage) -> Result<(), ChannelFailure> {
        notifier
            .send(message, None, &NotificationSettings::default())
            .await
    }

    #[test]
    fn a_toast_has_the_heading_and_both_lines() {
        let merged = message(
            NoticeKind::Merged,
            "ARC-0001",
            "Add search",
            "merged into main (abc123)",
        );
        assert_eq!(merged.title, "Merged");
        assert_eq!(
            toast_body(&merged),
            "ARC-0001 Add search - merged into main (abc123)"
        );
        let only_title = message(NoticeKind::Review, "ARC-0002", "", "");
        assert_eq!(toast_body(&only_title), "ARC-0002");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_toast_waits_for_the_system_and_reports_its_failure() {
        let ok: Arc<Show> = Arc::new(|_, _, _| Ok(()));
        let one = message(NoticeKind::Merged, "ARC-0001", "t", "x");
        assert_eq!(send(&ToastNotifier::with(ok, false), &one).await, Ok(()));
        let broken: Arc<Show> = Arc::new(|_, _, _| Err(io::Error::other("boom")));
        let failure = send(&ToastNotifier::with(broken, false), &one)
            .await
            .unwrap_err();
        assert_eq!(failure.code, TOAST_FAILED);
        assert!(failure.text.contains("boom"), "{failure:?}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_missing_helper_has_its_own_code() {
        let missing: Arc<Show> = Arc::new(|_, _, _| Err(io::Error::from(io::ErrorKind::NotFound)));
        let one = message(NoticeKind::Merged, "ARC-1", "t", "x");
        let failure = send(&ToastNotifier::with(missing, false), &one)
            .await
            .unwrap_err();
        assert_eq!(failure.code, HELPER_MISSING);
    }

    async fn until(condition: impl Fn() -> bool) {
        for _ in 0..2000 {
            if condition() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("the condition never held");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_toasts_in_flight_are_bounded_and_the_rest_fail() {
        let (release, gate) = mpsc::channel::<()>();
        let gate = Arc::new(Mutex::new(gate));
        let started = Arc::new(AtomicUsize::new(0));
        let show: Arc<Show> = {
            let (gate, started) = (gate.clone(), started.clone());
            Arc::new(move |_, _, _| {
                started.fetch_add(1, Ordering::SeqCst);
                // blocks until the test lets go
                let _ = gate.lock().unwrap().recv();
                Ok(())
            })
        };
        let notifier = Arc::new(ToastNotifier::with(show, false));
        let one = message(NoticeKind::Merged, "A-1", "t", "x");
        let mut held = Vec::new();
        for _ in 0..IN_FLIGHT {
            let (notifier, one) = (notifier.clone(), one.clone());
            held.push(tokio::spawn(async move { send(&notifier, &one).await }));
        }
        until(|| started.load(Ordering::SeqCst) == IN_FLIGHT).await;
        let refused = send(&notifier, &one).await.unwrap_err();
        assert_eq!(refused.code, TOO_MANY_TOASTS);
        assert_eq!(refused.text, "too many toasts at once");
        assert_eq!(started.load(Ordering::SeqCst), IN_FLIGHT);
        for _ in 0..IN_FLIGHT {
            let _ = release.send(());
        }
        for toast in held {
            assert_eq!(toast.await.unwrap(), Ok(()));
        }
        // the slots are free again afterwards
        let _ = release.send(());
        assert_eq!(send(&notifier, &one).await, Ok(()));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_link_goes_along_only_with_the_desktop_app_installed() {
        for links in [true, false] {
            let (sent, received) = mpsc::channel::<Option<String>>();
            let sent = Mutex::new(sent);
            let show: Arc<Show> = Arc::new(move |_, _, link| {
                let _ = sent.lock().unwrap().send(link.map(str::to_owned));
                Ok(())
            });
            let notifier = ToastNotifier::with(show, links);
            let one = message(NoticeKind::Review, "ARC-0007", "t", "x");
            send(&notifier, &one).await.unwrap();
            let link = received.recv_timeout(Duration::from_secs(10)).unwrap();
            assert_eq!(
                link.as_deref(),
                links.then_some("nullradix://ticket/ARC-0007"),
                "{links}"
            );
        }
    }

    #[test]
    fn the_entry_starts_the_shell_hidden_when_it_is_installed() {
        let daemon = Path::new("/opt/nullradix/nullradix");
        let entry = entry_for(Profile::Release, daemon, None, |_| true);
        assert_eq!(entry.name, "nullradix");
        assert!(
            entry
                .program
                .to_string_lossy()
                .contains(&format!("{SHELL}{}", env::consts::EXE_SUFFIX))
        );
        assert_eq!(
            entry.args,
            ["--hidden", "--profile", "release"].map(OsString::from)
        );
    }

    #[test]
    fn without_the_shell_the_entry_starts_the_daemon() {
        let daemon = Path::new("/opt/nullradix/nullradix");
        let entry = entry_for(Profile::Dev, daemon, None, |_| false);
        assert_eq!(entry.name, "nullradix-dev");
        assert_eq!(entry.program, daemon);
        assert_eq!(
            entry.args,
            ["--profile", "dev", "serve"].map(OsString::from)
        );
    }

    #[test]
    fn an_appimage_starts_itself_not_the_daemon_inside_its_mount() {
        let daemon = Path::new("/tmp/.mount_nullraXYZ/usr/bin/nullradix");
        let image = Path::new("/home/ada/Apps/NULLRADIX.AppImage");
        let entry = entry_for(Profile::Release, daemon, Some(image), |_| true);
        assert_eq!(entry.program, image);
        assert_eq!(entry.args[0], OsString::from("--hidden"));
    }

    #[test]
    fn appimage_counts_only_for_a_daemon_inside_the_image() {
        let image = OsStr::new("/home/ada/Apps/NULLRADIX.AppImage");
        let mounted = Path::new("/tmp/.mount_nullraXYZ/usr/bin/nullradix");
        let inside = Path::new("/opt/image/usr/bin/nullradix");
        let elsewhere = Path::new("/usr/bin/nullradix");
        let appdir = OsStr::new("/opt/image");
        assert_eq!(
            trusted_appimage(mounted, Some(image), None),
            Some(PathBuf::from(image))
        );
        assert_eq!(
            trusted_appimage(inside, Some(image), Some(appdir)),
            Some(PathBuf::from(image))
        );
        // a child of some other image inherits the variables but runs from outside
        assert_eq!(trusted_appimage(elsewhere, Some(image), Some(appdir)), None);
        assert_eq!(trusted_appimage(elsewhere, Some(image), None), None);
        assert_eq!(trusted_appimage(mounted, None, None), None);
        assert_eq!(trusted_appimage(mounted, Some(OsStr::new("")), None), None);
    }

    #[test]
    fn a_refresh_moves_the_entry_only_when_its_program_is_gone_or_upgraded_in_place() {
        let exists = |path: &Path| path.starts_with("/usr/bin");
        let current = Some(Path::new("/usr/bin/nullradix-desktop"));
        // same folder: an upgrade in place
        assert!(refresh_wanted(
            current,
            Path::new("/usr/bin/nullradix"),
            exists
        ));
        // another folder: a cargo install or an archive must not take a working entry over
        let cargo = Path::new("/home/ada/.cargo/bin/nullradix");
        assert!(!refresh_wanted(current, cargo, exists));
        let build = Path::new("/src/target/debug/nullradix");
        assert!(!refresh_wanted(current, build, exists));
        // a gone program, or no program known, is replaced
        assert!(refresh_wanted(
            Some(Path::new("/gone/x")),
            Path::new("/a/b"),
            exists
        ));
        assert!(refresh_wanted(None, Path::new("/a/b"), exists));
    }

    #[test]
    fn an_upgrade_in_place_is_found_through_another_spelling_of_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        fs::create_dir(&bin).unwrap();
        let old = bin.join("nullradix-desktop");
        let new = bin.join("..").join("bin").join("nullradix");
        assert!(refresh_wanted(Some(&old), &new, |_| true));
        let other = dir.path().join("other").join("nullradix");
        assert!(!refresh_wanted(Some(&old), &other, |_| true));
    }

    #[test]
    fn folders_are_the_same_however_they_are_spelled() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("bin");
        fs::create_dir(&real).unwrap();
        assert!(same_folder(&real, &real));
        assert!(same_folder(&real, &real.join("..").join("bin")));
        assert!(!same_folder(&real, dir.path()));
        // folders missing on disk are compared by their text
        assert!(same_folder(
            Path::new("/no/such/bin"),
            Path::new("/no/such/bin")
        ));
        assert!(!same_folder(
            Path::new("/no/such/bin"),
            Path::new("/no/such/other")
        ));
    }

    #[cfg(windows)]
    #[test]
    fn windows_folders_ignore_case_and_the_verbatim_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("Bin");
        fs::create_dir(&real).unwrap();
        let shouted = PathBuf::from(real.to_string_lossy().to_uppercase());
        assert!(same_folder(&real, &shouted));
        let verbatim = fs::canonicalize(&real).unwrap();
        assert!(same_folder(&verbatim, &real));
        assert!(same_folder(
            Path::new(r"\\?\C:\No\Such"),
            Path::new(r"c:\no\such")
        ));
    }
}
