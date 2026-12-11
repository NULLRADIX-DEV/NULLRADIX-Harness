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
use nullradix_app::notifier::{NoticeKind, toast_failed};
use nullradix_app::secrets::vault::Plaintext;
use nullradix_domain::NotificationSettings;
#[cfg(windows)]
use nullradix_os::register_toast_app;
#[cfg(any(windows, test))]
use nullradix_os::write_atomic;
use nullradix_os::{
    AutostartEntry, ToastSpec, autostart_disable, autostart_enable, autostart_retarget,
    autostart_state, show_toast,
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
/// The folder of the toast images below the data folder.
#[cfg(any(windows, test))]
const TOAST_DIR: &str = "toast";
#[cfg(any(windows, test))]
const LOGO_APP: &str = "logo-app.png";
const LOGO_READY: &str = "logo-ready.png";
const LOGO_WAITING: &str = "logo-waiting.png";
const LOGO_QUESTION: &str = "logo-question.png";
const HERO_WAITING: &str = "hero-waiting@2x.png";

/// The toast images, shipped in the binary and written to the data folder at start.
#[cfg(any(windows, test))]
const ASSETS: [(&str, &[u8]); 5] = [
    (LOGO_APP, include_bytes!("../assets/toast/logo-app.png")),
    (LOGO_READY, include_bytes!("../assets/toast/logo-ready.png")),
    (
        LOGO_WAITING,
        include_bytes!("../assets/toast/logo-waiting.png"),
    ),
    (
        LOGO_QUESTION,
        include_bytes!("../assets/toast/logo-question.png"),
    ),
    (
        HERO_WAITING,
        include_bytes!("../assets/toast/hero-waiting@2x.png"),
    ),
];

type Show = dyn Fn(&ToastSpec, Option<&str>) -> io::Result<()> + Send + Sync;

/// Shows each notice as a desktop toast; the shell shows none.
pub(crate) struct ToastNotifier {
    show: Arc<Show>,
    slots: Arc<Semaphore>,
    /// Clicks open the desktop app; its installer registers the links.
    links: bool,
    look: Look,
}

/// What a toast shows beside its words: who sends it and the images.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Look {
    /// The registered sender on Windows; none leaves it to PowerShell's own.
    app_id: Option<String>,
    /// The folder of the images; none shows a toast without them.
    images: Option<PathBuf>,
}

impl Look {
    #[cfg(windows)]
    fn prepare(profile: Profile, data: &Path) -> Self {
        prepare_look(profile, data, register_toast_app)
    }

    #[cfg(not(windows))]
    fn prepare(_profile: Profile, _data: &Path) -> Self {
        Self::default()
    }

    fn logo(&self, kind: NoticeKind) -> Option<PathBuf> {
        let name = match kind {
            NoticeKind::SessionReady | NoticeKind::Merged => LOGO_READY,
            NoticeKind::QuestionNew | NoticeKind::Question | NoticeKind::Research => LOGO_QUESTION,
            NoticeKind::SessionWaiting
            | NoticeKind::SessionsWaiting
            | NoticeKind::Review
            | NoticeKind::Blocked
            | NoticeKind::Stuck
            | NoticeKind::MergeWaiting
            | NoticeKind::Paused
            | NoticeKind::BudgetWarning
            | NoticeKind::BudgetReached => LOGO_WAITING,
        };
        self.images.as_ref().map(|dir| dir.join(name))
    }

    fn hero(&self) -> Option<PathBuf> {
        self.images.as_ref().map(|dir| dir.join(HERO_WAITING))
    }
}

/// The sender's id and name for a profile; the dev one stays apart from an installed release.
#[cfg(any(windows, test))]
const fn app_identity(profile: Profile) -> (&'static str, &'static str) {
    match profile {
        Profile::Release => ("NULLRADIX.Notifications", "NULLRADIX"),
        Profile::Dev => ("NULLRADIX.Notifications.Dev", "NULLRADIX dev"),
    }
}

/// Writes the images and registers the sender; each failure is logged once and costs only its part.
#[cfg(any(windows, test))]
fn prepare_look(
    profile: Profile,
    data: &Path,
    register: impl Fn(&str, &str, &Path) -> io::Result<()>,
) -> Look {
    let dir = data.join(TOAST_DIR);
    let images = match write_assets(&dir, &ASSETS) {
        Ok(()) => Some(dir.clone()),
        Err(error) => {
            tracing::warn!(%error, "cannot write the toast images, toasts show none");
            None
        }
    };
    let (id, name) = app_identity(profile);
    let app_id = match register(id, name, &dir.join(LOGO_APP)) {
        Ok(()) => Some(id.to_owned()),
        Err(error) => {
            tracing::warn!(%error, "cannot register the toast sender, toasts come from PowerShell");
            None
        }
    };
    Look { app_id, images }
}

/// Writes each file that is missing or different; an equal one stays as it is.
#[cfg(any(windows, test))]
fn write_assets(dir: &Path, assets: &[(&str, &[u8])]) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    for (name, bytes) in assets {
        let path = dir.join(name);
        if fs::read(&path).is_ok_and(|current| current == *bytes) {
            continue;
        }
        write_atomic(&path, bytes)?;
    }
    Ok(())
}

impl ToastNotifier {
    /// Prepares the sender and the images off the runtime.
    pub(crate) async fn new(profile: Profile, data: PathBuf) -> Self {
        let links = env::current_exe().is_ok_and(|daemon| shell_beside(&daemon).is_file());
        let look = match task::spawn_blocking(move || Look::prepare(profile, &data)).await {
            Ok(look) => look,
            Err(error) => {
                tracing::warn!(%error, "cannot prepare the toast images");
                Look::default()
            }
        };
        Self::with(Arc::new(show_toast), links, look)
    }

    fn with(show: Arc<Show>, links: bool, look: Look) -> Self {
        Self {
            show,
            slots: Arc::new(Semaphore::new(IN_FLIGHT)),
            links,
            look,
        }
    }
}

fn shell_beside(daemon: &Path) -> PathBuf {
    daemon.with_file_name(format!("{SHELL}{}", env::consts::EXE_SUFFIX))
}

/// The one button: what a click on the link opens.
fn action_label(link: &str) -> &'static str {
    if link.starts_with("nullradix://ticket/") {
        "Open ticket"
    } else if link.starts_with("nullradix://question/") {
        "Open question"
    } else if link.starts_with("nullradix://open/sessions") {
        "Open sessions"
    } else if link.starts_with("nullradix://open/costs") {
        "Open costs"
    } else {
        "Open board"
    }
}

/// The toast of a message: images by kind, the button and the click only with links.
fn toast_spec(message: &NoticeMessage, look: &Look, links: bool) -> ToastSpec {
    let link = links.then(|| message.app_link.clone());
    ToastSpec {
        title: message.title.clone(),
        line1: message.line1.clone(),
        line2: message.line2.clone(),
        action: link.as_deref().map(action_label),
        link,
        logo: look.logo(message.kind),
        hero: if message.hero { look.hero() } else { None },
        urgent: message.urgent,
        tag: message.tag.clone(),
    }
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
        let spec = toast_spec(message, &self.look, self.links);
        let app_id = self.look.app_id.clone();
        let show = Arc::clone(&self.show);
        // a cold helper takes seconds; the blocking pool keeps the runtime free
        let shown = task::spawn_blocking(move || {
            let _permit = permit;
            show(&spec, app_id.as_deref())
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

    use nullradix_app::notifier::{Notice, NoticeSubject};
    use uuid::Uuid;

    use super::*;

    fn about(kind: NoticeKind, subject: NoticeSubject, title: &str, text: &str) -> NoticeMessage {
        let notice = Notice {
            kind,
            subject,
            title: title.to_owned(),
            text: text.to_owned(),
        };
        NoticeMessage::new(&notice, &NotificationSettings::default())
    }

    fn message(kind: NoticeKind, key: &str, title: &str, text: &str) -> NoticeMessage {
        about(kind, NoticeSubject::Ticket(key.to_owned()), title, text)
    }

    fn looks() -> Look {
        Look {
            app_id: Some(String::from("NULLRADIX.Notifications")),
            images: Some(PathBuf::from("img")),
        }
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
        let spec = toast_spec(&merged, &Look::default(), false);
        assert_eq!(spec.title, "Merged");
        assert_eq!(spec.line1, "ARC-0001 Add search");
        assert_eq!(spec.line2, "merged into main (abc123)");
        assert_eq!(spec.tag, "t-ARC-0001");
        assert!(!spec.urgent);
        assert!(
            toast_spec(
                &message(NoticeKind::Review, "ARC-0002", "", ""),
                &Look::default(),
                false
            )
            .urgent
        );
    }

    #[test]
    fn the_logo_follows_the_kind() {
        let logo = |kind| {
            let spec = toast_spec(&message(kind, "ARC-1", "t", "x"), &looks(), true);
            spec.logo
                .unwrap()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        };
        for kind in [NoticeKind::SessionReady, NoticeKind::Merged] {
            assert_eq!(logo(kind), "logo-ready.png", "{kind:?}");
        }
        for kind in [
            NoticeKind::QuestionNew,
            NoticeKind::Question,
            NoticeKind::Research,
        ] {
            assert_eq!(logo(kind), "logo-question.png", "{kind:?}");
        }
        for kind in [
            NoticeKind::SessionWaiting,
            NoticeKind::SessionsWaiting,
            NoticeKind::Review,
            NoticeKind::Blocked,
            NoticeKind::Stuck,
            NoticeKind::MergeWaiting,
            NoticeKind::Paused,
            NoticeKind::BudgetWarning,
            NoticeKind::BudgetReached,
        ] {
            assert_eq!(logo(kind), "logo-waiting.png", "{kind:?}");
        }
        // no images folder: a toast without images
        let bare = toast_spec(
            &message(NoticeKind::Merged, "ARC-1", "t", "x"),
            &Look::default(),
            true,
        );
        assert_eq!((bare.logo, bare.hero), (None, None));
    }

    #[test]
    fn the_hero_is_for_waiting_sessions_with_the_setting_on() {
        let wanted = NotificationSettings {
            hero_image: true,
            ..NotificationSettings::default()
        };
        let hero = |kind, settings: &NotificationSettings| {
            let notice = Notice {
                kind,
                subject: NoticeSubject::None,
                title: String::from("repo"),
                text: String::from("text"),
            };
            toast_spec(&NoticeMessage::new(&notice, settings), &looks(), true).hero
        };
        for kind in [NoticeKind::SessionWaiting, NoticeKind::SessionsWaiting] {
            assert_eq!(
                hero(kind, &wanted),
                Some(PathBuf::from("img").join(HERO_WAITING))
            );
            assert_eq!(
                hero(kind, &NotificationSettings::default()),
                None,
                "{kind:?}"
            );
        }
        for kind in [
            NoticeKind::SessionReady,
            NoticeKind::Review,
            NoticeKind::Question,
        ] {
            assert_eq!(hero(kind, &wanted), None, "{kind:?}");
        }
    }

    #[test]
    fn the_button_says_what_the_click_opens() {
        let session = Uuid::now_v7().to_string();
        let cases = [
            (
                NoticeKind::Review,
                NoticeSubject::Ticket(String::from("ARC-0003")),
                "Open ticket",
            ),
            (
                NoticeKind::Question,
                NoticeSubject::Question(String::from("ARC-Q0004")),
                "Open question",
            ),
            (
                NoticeKind::SessionWaiting,
                NoticeSubject::Session(session),
                "Open sessions",
            ),
            (
                NoticeKind::SessionsWaiting,
                NoticeSubject::None,
                "Open sessions",
            ),
            (NoticeKind::Paused, NoticeSubject::None, "Open board"),
            (
                NoticeKind::BudgetReached,
                NoticeSubject::Costs,
                "Open costs",
            ),
            // an id that is no key leads to the board, and so does the label
            (
                NoticeKind::Review,
                NoticeSubject::Ticket(String::from("not a key")),
                "Open board",
            ),
        ];
        for (kind, subject, label) in cases {
            let message = about(kind, subject.clone(), "t", "x");
            let spec = toast_spec(&message, &looks(), true);
            assert_eq!(spec.action, Some(label), "{kind:?} {subject:?}");
            assert_eq!(spec.link.as_deref(), Some(message.app_link.as_str()));
        }
    }

    #[test]
    fn without_the_desktop_app_there_is_neither_a_link_nor_a_button() {
        let one = message(NoticeKind::Review, "ARC-0003", "t", "x");
        let spec = toast_spec(&one, &looks(), false);
        assert_eq!((spec.link, spec.action), (None, None));
    }

    #[test]
    fn the_sender_id_follows_the_profile() {
        assert_eq!(
            app_identity(Profile::Release),
            ("NULLRADIX.Notifications", "NULLRADIX")
        );
        assert_eq!(
            app_identity(Profile::Dev),
            ("NULLRADIX.Notifications.Dev", "NULLRADIX dev")
        );
    }

    fn files() -> [(&'static str, &'static [u8]); 2] {
        [("a.png", b"first"), ("b.png", b"second")]
    }

    #[test]
    fn a_missing_image_is_written_an_equal_one_left_alone_and_a_different_one_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let toast = dir.path().join("toast");
        write_assets(&toast, &files()).unwrap();
        assert_eq!(fs::read(toast.join("a.png")).unwrap(), b"first");
        assert_eq!(fs::read(toast.join("b.png")).unwrap(), b"second");
        // an equal file keeps its time, a changed one is replaced
        let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        for name in ["a.png", "b.png"] {
            let file = fs::File::options()
                .write(true)
                .open(toast.join(name))
                .unwrap();
            file.set_modified(old).unwrap();
        }
        fs::write(toast.join("b.png"), b"changed").unwrap();
        fs::File::options()
            .write(true)
            .open(toast.join("b.png"))
            .unwrap()
            .set_modified(old)
            .unwrap();
        write_assets(&toast, &files()).unwrap();
        let modified = |name: &str| fs::metadata(toast.join(name)).unwrap().modified().unwrap();
        assert_eq!(modified("a.png"), old);
        assert_ne!(modified("b.png"), old);
        assert_eq!(fs::read(toast.join("b.png")).unwrap(), b"second");
        // a file in the way is an error, not a panic
        let blocked = dir.path().join("blocked");
        fs::write(&blocked, b"x").unwrap();
        assert!(write_assets(&blocked, &files()).is_err());
    }

    #[test]
    fn the_shipped_images_are_valid_pngs() {
        for (name, bytes) in ASSETS {
            assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"), "{name}");
        }
    }

    #[test]
    fn the_images_and_the_sender_are_prepared_and_each_failure_costs_only_its_part() {
        let dir = tempfile::tempdir().unwrap();
        let registered = std::sync::Mutex::new(Vec::new());
        let ok = |id: &str, name: &str, icon: &Path| {
            registered
                .lock()
                .unwrap()
                .push((id.to_owned(), name.to_owned(), icon.to_path_buf()));
            Ok(())
        };
        let look = prepare_look(Profile::Dev, dir.path(), ok);
        let toast = dir.path().join(TOAST_DIR);
        assert_eq!(look.images, Some(toast.clone()));
        assert_eq!(look.app_id.as_deref(), Some("NULLRADIX.Notifications.Dev"));
        assert_eq!(
            registered.lock().unwrap().as_slice(),
            [(
                String::from("NULLRADIX.Notifications.Dev"),
                String::from("NULLRADIX dev"),
                toast.join(LOGO_APP)
            )]
        );
        for (name, bytes) in ASSETS {
            assert_eq!(fs::read(toast.join(name)).unwrap(), bytes, "{name}");
        }
        let broken = |_: &str, _: &str, _: &Path| Err(io::Error::other("no registry"));
        let unregistered = prepare_look(Profile::Release, dir.path(), broken);
        assert_eq!(unregistered.app_id, None);
        assert_eq!(unregistered.images, Some(toast));
        // images that cannot be written leave a toast without them but with its sender
        let file = dir.path().join("a-file");
        fs::write(&file, b"x").unwrap();
        let imageless = prepare_look(Profile::Release, &file, |_, _, _| Ok(()));
        assert_eq!(imageless.images, None);
        assert_eq!(imageless.app_id.as_deref(), Some("NULLRADIX.Notifications"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_toast_waits_for_the_system_and_reports_its_failure() {
        let ok: Arc<Show> = Arc::new(|_, _| Ok(()));
        let one = message(NoticeKind::Merged, "ARC-0001", "t", "x");
        assert_eq!(
            send(&ToastNotifier::with(ok, false, Look::default()), &one).await,
            Ok(())
        );
        let broken: Arc<Show> = Arc::new(|_, _| Err(io::Error::other("boom")));
        let failure = send(&ToastNotifier::with(broken, false, Look::default()), &one)
            .await
            .unwrap_err();
        assert_eq!(failure.code, TOAST_FAILED);
        assert!(failure.text.contains("boom"), "{failure:?}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_missing_helper_has_its_own_code() {
        let missing: Arc<Show> = Arc::new(|_, _| Err(io::Error::from(io::ErrorKind::NotFound)));
        let one = message(NoticeKind::Merged, "ARC-1", "t", "x");
        let failure = send(&ToastNotifier::with(missing, false, Look::default()), &one)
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
            Arc::new(move |_, _| {
                started.fetch_add(1, Ordering::SeqCst);
                // blocks until the test lets go
                let _ = gate.lock().unwrap().recv();
                Ok(())
            })
        };
        let notifier = Arc::new(ToastNotifier::with(show, false, Look::default()));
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
            let show: Arc<Show> = Arc::new(move |spec, _| {
                let _ = sent.lock().unwrap().send(spec.link.clone());
                Ok(())
            });
            let notifier = ToastNotifier::with(show, links, Look::default());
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

    #[tokio::test(flavor = "multi_thread")]
    async fn a_toast_goes_out_with_its_sender_and_the_spec_of_its_message() {
        let (sent, received) = mpsc::channel::<(ToastSpec, Option<String>)>();
        let sent = Mutex::new(sent);
        let show: Arc<Show> = Arc::new(move |spec, app_id| {
            let _ = sent
                .lock()
                .unwrap()
                .send((spec.clone(), app_id.map(str::to_owned)));
            Ok(())
        });
        let notifier = ToastNotifier::with(show, true, looks());
        let one = message(NoticeKind::Review, "ARC-0009", "Add search", "ready");
        send(&notifier, &one).await.unwrap();
        let (spec, app_id) = received.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(app_id.as_deref(), Some("NULLRADIX.Notifications"));
        assert_eq!(spec, toast_spec(&one, &looks(), true));
        assert_eq!(spec.tag, "t-ARC-0009");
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

    #[cfg(windows)]
    struct TestSender(String);

    #[cfg(windows)]
    impl Drop for TestSender {
        fn drop(&mut self) {
            let key = format!(r"HKCU\Software\Classes\AppUserModelId\{}", self.0);
            let _ = std::process::Command::new("reg")
                .args(["delete", key.as_str(), "/f"])
                .output();
        }
    }

    #[cfg(windows)]
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "shows a real toast and registers a test sender on this desktop"]
    async fn a_real_toast_shows_the_images_the_button_and_the_sound() {
        let dir = tempfile::tempdir().unwrap();
        let toast = dir.path().join(TOAST_DIR);
        write_assets(&toast, &ASSETS).unwrap();
        let id = format!("NULLRADIX.Test.{}", std::process::id());
        let _sender = TestSender(id.clone());
        register_toast_app(&id, "NULLRADIX test", &toast.join(LOGO_APP)).unwrap();
        let look = Look {
            app_id: Some(id),
            images: Some(toast),
        };
        let notifier = ToastNotifier::with(Arc::new(show_toast), true, look);
        let settings = NotificationSettings {
            hero_image: true,
            ..NotificationSettings::default()
        };
        let notice = Notice {
            kind: NoticeKind::SessionWaiting,
            subject: NoticeSubject::Session(Uuid::now_v7().to_string()),
            title: String::from("harness"),
            text: String::from("Which branch should I use?"),
        };
        let message = NoticeMessage::new(&notice, &settings);
        notifier.send(&message, None, &settings).await.unwrap();
        // the person or the screenshot needs a moment before the sender goes away
        let hold = env::var("NULLRADIX_TOAST_HOLD")
            .ok()
            .and_then(|seconds| seconds.parse().ok())
            .unwrap_or(0);
        tokio::time::sleep(Duration::from_secs(hold)).await;
    }
}
