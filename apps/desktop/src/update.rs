//! The tray item looking for an update and installing one on a click, never on its own.

use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, SystemTime};

use serde::Serialize;
use tauri::menu::MenuItem;
use tauri::{AppHandle, Manager, Wry};
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::launch::{self, LaunchError, Setup};
use crate::whatsnew::{self, Loaded, Note};

/// How long the app runs between two looks for an update.
const CHECK_EVERY: Duration = Duration::from_hours(6);

/// How often the schedule is read; a sleeping computer is late by no more than this.
const POLL: Duration = Duration::from_secs(60);

/// The tray item of the update, kept for the page commands that act like a click on it.
pub(crate) struct TrayItem(pub(crate) MenuItem<Wry>);

/// What the item shows and does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UpdateState {
    /// A development build never looks for updates.
    Off,
    Idle,
    Checking,
    UpToDate,
    Found(String),
    Installing(String),
    /// A process holds the daemon program the installer must replace.
    Waiting {
        version: String,
    },
    Failed(Reason),
}

/// Where a failed update stopped; the details go to the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reason {
    Check,
    Setup,
    Download,
    Daemon,
    Installer,
}

impl Reason {
    const fn word(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::Setup => "setup",
            Self::Download => "download",
            Self::Daemon => "daemon did not stop",
            Self::Installer => "installer",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Check,
    Install,
    /// A look for a newer version while one is on offer; the offer stays meanwhile.
    Recheck,
}

/// How a look at the server ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Checked {
    Newer(String),
    Current,
    Failed,
}

impl UpdateState {
    pub(crate) const fn initial(installed: bool) -> Self {
        if installed { Self::Idle } else { Self::Off }
    }

    pub(crate) fn label(&self) -> String {
        match self {
            Self::Off => String::from("Updates: release builds only"),
            Self::Idle => String::from("Check for updates"),
            Self::Checking => String::from("Checking for updates..."),
            Self::UpToDate => String::from("Up to date (check again)"),
            Self::Found(version) => format!("Install update {version}"),
            Self::Installing(version) => format!("Installing update {version}..."),
            Self::Waiting { version } => {
                format!("Install update {version} (daemon program still in use)")
            }
            Self::Failed(reason) => format!("Update failed: {} (check again)", reason.word()),
        }
    }

    /// What a click does here, and the state it moves to while it works.
    pub(crate) fn press(&self) -> Option<(Action, Self)> {
        match self {
            Self::Idle | Self::UpToDate | Self::Failed(_) => Some((Action::Check, Self::Checking)),
            Self::Found(version) | Self::Waiting { version } => {
                Some((Action::Install, Self::Installing(version.clone())))
            }
            Self::Off | Self::Checking | Self::Installing(_) => None,
        }
    }

    pub(crate) fn enabled(&self) -> bool {
        self.press().is_some()
    }
}

/// Only a check the person asked for reports nothing found or a failure.
pub(crate) fn after_check(checked: Checked, asked: bool) -> UpdateState {
    match checked {
        Checked::Newer(version) => UpdateState::Found(version),
        Checked::Current if asked => UpdateState::UpToDate,
        Checked::Failed if asked => UpdateState::Failed(Reason::Check),
        Checked::Current | Checked::Failed => UpdateState::Idle,
    }
}

/// Why an install for the page did not start a job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shown {
    /// The update on offer is not the one the page shows.
    OfferChanged,
    /// The install of the shown version already runs.
    AlreadyInstalling,
}

/// How an install for the page ended up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Install {
    Started,
    AlreadyInstalling,
    OfferChanged,
    /// Nothing is on offer to install.
    Nothing,
}

fn press_in(inner: &mut Inner, only: Option<Action>) -> Option<(Action, Option<Update>)> {
    let (action, next) = inner.state.press()?;
    if only == Some(Action::Check) && action == Action::Install {
        return Some((Action::Recheck, None));
    }
    if only.is_some_and(|only| only != action) {
        return None;
    }
    if action == Action::Install && inner.found.is_none() {
        inner.state = UpdateState::Idle;
        return None;
    }
    inner.state = next;
    Some((action, inner.found.clone()))
}

struct Inner {
    state: UpdateState,
    found: Option<Update>,
    /// The release notes of `found`, already capped.
    notes: String,
    /// The version the person put off with "Later" in this run.
    dismissed: Option<String>,
    /// What the update this app runs on announces, until the person has seen it.
    installed: Option<Note>,
}

/// What the page shows about updates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct NoticeState {
    pub(crate) available: Option<Note>,
    pub(crate) installed: Option<Note>,
    pub(crate) installing: bool,
}

pub(crate) struct Updates {
    inner: Mutex<Inner>,
}

impl Updates {
    pub(crate) fn new(installed: bool) -> Self {
        Self {
            inner: Mutex::new(Inner {
                state: UpdateState::initial(installed),
                found: None,
                notes: String::new(),
                dismissed: None,
                installed: None,
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn state(&self) -> UpdateState {
        self.lock().state.clone()
    }

    /// An install is under way and nothing may start the daemon.
    pub(crate) fn installing(&self) -> bool {
        matches!(self.lock().state, UpdateState::Installing(_))
    }

    /// Starts what a click means in the current state; two clicks never start two jobs.
    fn press(&self, only: Option<Action>) -> Option<(Action, Option<Update>)> {
        press_in(&mut self.lock(), only)
    }

    /// An install for the page; `shown` is the version of its dialog, if the page names one.
    fn press_shown(&self, shown: Option<&str>) -> Result<Option<(Action, Option<Update>)>, Shown> {
        let mut inner = self.lock();
        if let Some(shown) = shown {
            match &inner.state {
                UpdateState::Found(offered) | UpdateState::Waiting { version: offered }
                    if offered != shown =>
                {
                    return Err(Shown::OfferChanged);
                }
                // the tray started the same install first; the page only has to watch it
                UpdateState::Installing(running) if running == shown => {
                    return Err(Shown::AlreadyInstalling);
                }
                _ => {}
            }
        }
        Ok(press_in(&mut inner, Some(Action::Install)))
    }

    fn set(&self, state: UpdateState, found: Option<Update>) {
        let notes = found.as_ref().map_or_else(String::new, |update| {
            whatsnew::cap_notes(update.body.as_deref().unwrap_or_default())
        });
        self.store(state, found, notes);
    }

    fn store(&self, state: UpdateState, found: Option<Update>, notes: String) {
        let mut inner = self.lock();
        inner.state = state;
        inner.found = found;
        inner.notes = notes;
    }

    /// The update on offer, unless the person put it off, and the note of the last update.
    pub(crate) fn notice(&self) -> NoticeState {
        let inner = self.lock();
        let offered = match &inner.state {
            UpdateState::Found(version) | UpdateState::Waiting { version } => Some(version),
            _ => None,
        };
        let available = offered
            .filter(|version| inner.dismissed.as_ref() != Some(*version))
            .map(|version| Note {
                version: version.clone(),
                notes: inner.notes.clone(),
            });
        NoticeState {
            available,
            installed: inner.installed.clone(),
            installing: matches!(inner.state, UpdateState::Installing(_)),
        }
    }

    /// A newer version replaces the one on offer; false when nothing is on offer or it is the same.
    fn offer_newer(&self, version: &str, found: Option<Update>, notes: String) -> bool {
        let mut inner = self.lock();
        let (UpdateState::Found(offered) | UpdateState::Waiting { version: offered }) =
            &inner.state
        else {
            return false;
        };
        if offered == version {
            return false;
        }
        inner.state = UpdateState::Found(version.to_owned());
        inner.found = found;
        inner.notes = notes;
        true
    }

    /// "Later": hides the notice of `version` for this run; false when it is not on offer.
    pub(crate) fn dismiss(&self, version: &str) -> bool {
        let mut inner = self.lock();
        let offered = matches!(
            &inner.state,
            UpdateState::Found(found) | UpdateState::Waiting { version: found } if found == version
        );
        if offered {
            inner.dismissed = Some(version.to_owned());
        }
        offered
    }

    pub(crate) fn set_installed(&self, note: Option<Note>) {
        self.lock().installed = note;
    }
}

/// Draws the state until a read after the drawing says it is still the current one.
fn settle(read: impl Fn() -> UpdateState, mut draw: impl FnMut(&UpdateState)) {
    loop {
        let state = read();
        draw(&state);
        if read() == state {
            return;
        }
    }
}

/// Shows the current state on the item; another thread may change it while this one draws.
fn show(item: &MenuItem<Wry>, updates: &Updates) {
    settle(|| updates.state(), |state| render(item, state));
}

fn render(item: &MenuItem<Wry>, state: &UpdateState) {
    if let Err(error) = item
        .set_text(state.label())
        .and_then(|()| item.set_enabled(state.enabled()))
    {
        eprintln!("cannot update the tray: {error}");
    }
}

/// When the next look is due; the wall clock is passed in and counts the time a computer slept.
#[derive(Debug, Clone, Copy)]
struct Schedule {
    last: SystemTime,
    every: Duration,
}

impl Schedule {
    const fn new(last: SystemTime, every: Duration) -> Self {
        Self { last, every }
    }

    /// A clock set back below the last look counts as due; the schedule starts over then.
    fn due(&self, now: SystemTime) -> bool {
        now.duration_since(self.last)
            .map_or(true, |passed| passed >= self.every)
    }

    /// A look at `now` counts, whether or not it found anything.
    fn looked(&mut self, now: SystemTime) {
        self.last = now;
    }
}

/// Looks once now and again every few hours while the app runs; a development build never does.
pub(crate) fn start(app: &AppHandle, item: &MenuItem<Wry>) {
    if app.state::<Arc<Updates>>().state() == UpdateState::Off {
        return;
    }
    run(app, item, Some(Action::Check), false);
    let (app, item) = (app.clone(), item.clone());
    thread::spawn(move || {
        let mut schedule = Schedule::new(SystemTime::now(), CHECK_EVERY);
        loop {
            thread::sleep(POLL);
            let now = SystemTime::now();
            if schedule.due(now) {
                schedule.looked(now);
                run(&app, &item, Some(Action::Check), false);
            }
        }
    });
}

/// The click on the item: looks for an update or installs the one found.
pub(crate) fn click(app: &AppHandle, item: &MenuItem<Wry>) {
    run(app, item, None, true);
}

/// The page's click on the item for the version it shows, if it names one.
pub(crate) fn install_found(app: &AppHandle, item: &MenuItem<Wry>, shown: Option<&str>) -> Install {
    let updates = Arc::clone(app.state::<Arc<Updates>>().inner());
    match updates.press_shown(shown) {
        Err(Shown::OfferChanged) => Install::OfferChanged,
        Err(Shown::AlreadyInstalling) => Install::AlreadyInstalling,
        Ok(pressed) => {
            if spawn_job(app, item, &updates, pressed, true) {
                Install::Started
            } else {
                Install::Nothing
            }
        }
    }
}

/// `only` limits what may start, `asked` tells a click from the clock; false if nothing started.
fn run(app: &AppHandle, item: &MenuItem<Wry>, only: Option<Action>, asked: bool) -> bool {
    let updates = Arc::clone(app.state::<Arc<Updates>>().inner());
    let pressed = updates.press(only);
    spawn_job(app, item, &updates, pressed, asked)
}

fn spawn_job(
    app: &AppHandle,
    item: &MenuItem<Wry>,
    updates: &Arc<Updates>,
    pressed: Option<(Action, Option<Update>)>,
    asked: bool,
) -> bool {
    let Some((action, found)) = pressed else {
        return false;
    };
    show(item, updates);
    let (app, item, updates) = (app.clone(), item.clone(), Arc::clone(updates));
    thread::spawn(move || match action {
        Action::Check => check(&app, &item, &updates, asked),
        Action::Recheck => recheck(&app, &item, &updates),
        Action::Install => {
            if let Some(update) = found {
                install(&app, &item, &updates, &update);
            }
        }
    });
    true
}

fn check(app: &AppHandle, item: &MenuItem<Wry>, updates: &Updates, asked: bool) {
    let looked = app
        .updater()
        .and_then(|updater| tauri::async_runtime::block_on(updater.check()));
    let (checked, found) = match looked {
        Ok(Some(update)) => {
            crate::report_info(&format!(
                "update {} found, this app is {}",
                update.version, update.current_version
            ));
            (Checked::Newer(update.version.clone()), Some(update))
        }
        Ok(None) => (Checked::Current, None),
        Err(error) => {
            crate::report_failure(&UpdateError::Check(error));
            (Checked::Failed, None)
        }
    };
    updates.set(after_check(checked, asked), found);
    show(item, updates);
}

/// A scheduled look while an update is on offer: only a newer version changes the offer.
fn recheck(app: &AppHandle, item: &MenuItem<Wry>, updates: &Updates) {
    let looked = app
        .updater()
        .and_then(|updater| tauri::async_runtime::block_on(updater.check()));
    match looked {
        Ok(Some(update)) => {
            let notes = whatsnew::cap_notes(update.body.as_deref().unwrap_or_default());
            let version = update.version.clone();
            if updates.offer_newer(&version, Some(update), notes) {
                crate::report_info(&format!("update {version} found while an older one waited"));
            }
        }
        Ok(None) => {}
        Err(error) => crate::report_failure(&UpdateError::Check(error)),
    }
    show(item, updates);
}

#[derive(Debug, thiserror::Error)]
enum UpdateError {
    #[error("cannot check for updates: {0}")]
    Check(tauri_plugin_updater::Error),
    #[error("cannot start the update: {0}")]
    Setup(LaunchError),
    #[error("cannot download the update: {0}")]
    Download(tauri_plugin_updater::Error),
    #[error("cannot stop the daemon for the update: {0}")]
    Daemon(LaunchError),
    #[error("the installer failed: {0}")]
    Installer(tauri_plugin_updater::Error),
}

impl UpdateError {
    const fn reason(&self) -> Reason {
        match self {
            Self::Check(_) => Reason::Check,
            Self::Setup(_) => Reason::Setup,
            Self::Download(_) => Reason::Download,
            Self::Daemon(_) => Reason::Daemon,
            Self::Installer(_) => Reason::Installer,
        }
    }

    /// From the stop on the daemon may be down and has to be started again.
    const fn daemon_may_be_down(&self) -> bool {
        matches!(self, Self::Daemon(_) | Self::Installer(_))
    }
}

/// What kept an install from finishing.
enum Blocked {
    /// A process still holds the daemon program, and only waiting helps.
    Held,
    Failed(UpdateError),
}

impl From<UpdateError> for Blocked {
    fn from(error: UpdateError) -> Self {
        Self::Failed(error)
    }
}

impl Blocked {
    /// The state to show and whether the update stays for another click.
    fn outcome(&self, version: &str) -> (UpdateState, bool) {
        match self {
            Self::Held => (
                UpdateState::Waiting {
                    version: version.to_owned(),
                },
                true,
            ),
            Self::Failed(error) => (UpdateState::Failed(error.reason()), false),
        }
    }

    const fn daemon_may_be_down(&self) -> bool {
        match self {
            Self::Held => true,
            Self::Failed(error) => error.daemon_may_be_down(),
        }
    }
}

fn install(app: &AppHandle, item: &MenuItem<Wry>, updates: &Updates, update: &Update) {
    crate::report_info(&format!(
        "installing update {}, this app is {}",
        update.version, update.current_version
    ));
    let blocked = match Setup::from_env() {
        Ok(setup) => {
            launch::hold_daemon_down(&setup, true);
            let Err(blocked) = replace(app, &setup, update) else {
                return;
            };
            launch::hold_daemon_down(&setup, false);
            blocked
        }
        Err(error) => Blocked::Failed(UpdateError::Setup(error)),
    };
    match &blocked {
        Blocked::Failed(error) => crate::report_failure(error),
        Blocked::Held => crate::report_info(&format!(
            "update {} waits: a process still holds the daemon program",
            update.version
        )),
    }
    let (state, keep) = blocked.outcome(&update.version);
    updates.set(state, keep.then(|| update.clone()));
    show(item, updates);
    if blocked.daemon_may_be_down() {
        crate::reconnect(app);
    }
}

/// Keeps what the update announces for the next start; a failure here never stops the update.
fn keep_note(setup: &Setup, update: &Update) {
    let note = Note::new(&update.version, update.body.as_deref());
    let kept = setup
        .paths()
        .map_err(LaunchError::from)
        .map_err(|error| error.to_string())
        .and_then(|paths| whatsnew::keep(&paths.data, &note).map_err(|error| error.to_string()));
    if let Err(error) = kept {
        crate::report_problem(&format!("the release notes are not kept: {error}"));
    }
}

/// Reads what the last update announced; it counts only when this app is the version it named.
pub(crate) fn announce_installed(app: &AppHandle) {
    let running = app.package_info().version.to_string();
    let loaded = Setup::from_env()
        .and_then(|setup| setup.paths().map_err(LaunchError::from))
        .map_err(|error| error.to_string())
        .and_then(|paths| whatsnew::load(&paths.data, &running).map_err(|error| error.to_string()));
    match loaded {
        Ok(Loaded::Announce(note)) => {
            crate::report_info(&format!("this app was updated to {}", note.version));
            app.state::<Arc<Updates>>().set_installed(Some(note));
        }
        Ok(Loaded::Dropped(named)) => crate::report_info(&format!(
            "the update to {named} did not install, this app is {running}"
        )),
        Ok(Loaded::Nothing) => {}
        Err(error) => crate::report_problem(&error),
    }
}

/// Downloads first; the daemon is down only from the stop until the installer has run.
fn replace(app: &AppHandle, setup: &Setup, update: &Update) -> Result<(), Blocked> {
    let bytes = tauri::async_runtime::block_on(update.download(|_, _| {}, || {}))
        .map_err(UpdateError::Download)?;
    launch::stop_daemon(setup).map_err(UpdateError::Daemon)?;
    // runs and CLI calls outlive the daemon and may still hold its program
    if !launch::program_released(&setup.daemon) {
        return Err(Blocked::Held);
    }
    keep_note(setup, update);
    // on Windows the installer ends this process and starts the new app itself
    update.install(&bytes).map_err(UpdateError::Installer)?;
    app.restart()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version() -> String {
        String::from("0.2.0")
    }

    fn waiting() -> UpdateState {
        UpdateState::Waiting { version: version() }
    }

    #[test]
    fn a_development_build_never_checks() {
        assert_eq!(UpdateState::initial(false), UpdateState::Off);
        assert_eq!(UpdateState::initial(true), UpdateState::Idle);
        assert_eq!(UpdateState::Off.press(), None);
        assert!(!UpdateState::Off.enabled());
    }

    #[test]
    fn the_labels_say_what_a_click_does() {
        let found = UpdateState::Found(version());
        assert_eq!(UpdateState::Idle.label(), "Check for updates");
        assert_eq!(found.label(), "Install update 0.2.0");
        assert_eq!(
            UpdateState::Installing(version()).label(),
            "Installing update 0.2.0..."
        );
        assert_eq!(
            waiting().label(),
            "Install update 0.2.0 (daemon program still in use)"
        );
        assert_eq!(
            UpdateState::Failed(Reason::Download).label(),
            "Update failed: download (check again)"
        );
        for state in [
            UpdateState::Off,
            UpdateState::Idle,
            UpdateState::Checking,
            UpdateState::UpToDate,
            found,
            waiting(),
            UpdateState::Failed(Reason::Daemon),
        ] {
            assert!(state.label().is_ascii(), "{state:?}");
        }
    }

    #[test]
    fn a_click_checks_or_installs_but_never_twice_at_once() {
        for state in [
            UpdateState::Idle,
            UpdateState::UpToDate,
            UpdateState::Failed(Reason::Installer),
        ] {
            assert_eq!(state.press(), Some((Action::Check, UpdateState::Checking)));
        }
        let installing = UpdateState::Installing(version());
        for state in [UpdateState::Found(version()), waiting()] {
            assert_eq!(state.press(), Some((Action::Install, installing.clone())));
        }
        assert_eq!(UpdateState::Checking.press(), None);
        assert_eq!(installing.press(), None);
        assert!(!installing.enabled());
    }

    #[test]
    fn only_a_newer_version_shows_without_a_click() {
        let newer = || Checked::Newer(version());
        let found = UpdateState::Found(version());
        assert_eq!(after_check(newer(), false), found);
        assert_eq!(after_check(newer(), true), found);
        assert_eq!(after_check(Checked::Current, false), UpdateState::Idle);
        assert_eq!(after_check(Checked::Failed, false), UpdateState::Idle);
        assert_eq!(after_check(Checked::Current, true), UpdateState::UpToDate);
        assert_eq!(
            after_check(Checked::Failed, true),
            UpdateState::Failed(Reason::Check)
        );
    }

    #[test]
    fn a_failure_names_where_it_stopped_and_whether_the_daemon_may_be_down() {
        let launch = || LaunchError::StopTimeout;
        let installer = || tauri_plugin_updater::Error::EmptyEndpoints;
        let cases = [
            (UpdateError::Setup(launch()), Reason::Setup, false),
            (UpdateError::Download(installer()), Reason::Download, false),
            (UpdateError::Daemon(launch()), Reason::Daemon, true),
            (UpdateError::Installer(installer()), Reason::Installer, true),
        ];
        for (error, reason, down) in cases {
            assert_eq!(error.reason(), reason, "{error}");
            assert_eq!(error.daemon_may_be_down(), down, "{error}");
        }
    }

    #[test]
    fn a_held_program_waits_with_the_update_and_a_failure_drops_it() {
        let (state, keep) = Blocked::Held.outcome("0.2.0");
        assert_eq!(state, waiting());
        assert!(keep && Blocked::Held.daemon_may_be_down());
        let failed = Blocked::from(UpdateError::Download(
            tauri_plugin_updater::Error::EmptyEndpoints,
        ));
        let (state, keep) = failed.outcome("0.2.0");
        assert_eq!(state, UpdateState::Failed(Reason::Download));
        assert!(!keep && !failed.daemon_may_be_down());
    }

    #[test]
    fn the_item_starts_one_job_and_keeps_what_it_found() {
        let updates = Updates::new(true);
        assert!(matches!(updates.press(None), Some((Action::Check, None))));
        assert_eq!(updates.state(), UpdateState::Checking);
        assert!(updates.press(None).is_none());
        updates.set(UpdateState::Found(version()), None);
        // found without an update to install falls back instead of installing nothing
        assert!(updates.press(None).is_none());
        assert_eq!(updates.state(), UpdateState::Idle);
        assert!(Updates::new(false).press(None).is_none());
    }

    #[test]
    fn an_install_of_another_version_than_the_dialog_shows_is_refused() {
        for state in [
            UpdateState::Found(String::from("0.3.0")),
            UpdateState::Waiting {
                version: String::from("0.3.0"),
            },
        ] {
            let updates = Updates::new(true);
            updates.store(state.clone(), None, String::new());
            assert!(matches!(
                updates.press_shown(Some("0.2.0")),
                Err(Shown::OfferChanged)
            ));
            // nothing started and the newer offer stays
            assert_eq!(updates.state(), state);
        }
    }

    // A tauri `Update` has private fields and cannot be built here; the press falls back to idle.
    #[test]
    fn an_install_of_the_version_the_dialog_shows_goes_on() {
        for state in [UpdateState::Found(version()), waiting()] {
            let updates = Updates::new(true);
            updates.store(state, None, String::new());
            assert!(matches!(updates.press_shown(Some("0.2.0")), Ok(None)));
            assert_eq!(updates.state(), UpdateState::Idle);
        }
    }

    #[test]
    fn an_older_page_that_names_no_version_installs_what_is_on_offer() {
        let updates = Updates::new(true);
        updates.store(
            UpdateState::Found(String::from("0.3.0")),
            None,
            String::new(),
        );
        assert!(matches!(updates.press_shown(None), Ok(None)));
        assert_eq!(updates.state(), UpdateState::Idle);
    }

    #[test]
    fn a_press_after_the_tray_started_the_same_install_only_watches() {
        let updates = Updates::new(true);
        updates.store(UpdateState::Installing(version()), None, String::new());
        assert!(matches!(
            updates.press_shown(Some("0.2.0")),
            Err(Shown::AlreadyInstalling)
        ));
        // another version than the one running is nothing to watch
        assert!(matches!(updates.press_shown(Some("0.1.0")), Ok(None)));
        assert!(matches!(updates.press_shown(None), Ok(None)));
        assert_eq!(updates.state(), UpdateState::Installing(version()));
    }

    #[test]
    fn the_start_of_the_app_may_check_but_not_install() {
        let updates = Updates::new(true);
        updates.set(UpdateState::Failed(Reason::Check), None);
        assert!(updates.press(Some(Action::Install)).is_none());
        assert_eq!(updates.state(), UpdateState::Failed(Reason::Check));
        assert!(updates.press(Some(Action::Check)).is_some());
        assert_eq!(updates.state(), UpdateState::Checking);
        let installing = Updates::new(true);
        installing.set(UpdateState::Installing(version()), None);
        assert!(installing.press(Some(Action::Check)).is_none());
        assert_eq!(installing.state(), UpdateState::Installing(version()));
    }

    #[test]
    fn a_scheduled_look_runs_while_an_update_is_on_offer_and_keeps_the_offer() {
        for state in [UpdateState::Found(version()), waiting()] {
            let updates = Updates::new(true);
            updates.store(state.clone(), None, String::from("Notes"));
            assert!(matches!(
                updates.press(Some(Action::Check)),
                Some((Action::Recheck, None))
            ));
            // an install click during the look is not refused
            assert_eq!(updates.state(), state);
            assert_eq!(updates.notice().available, Some(offer("Notes")));
        }
    }

    #[test]
    fn a_newer_version_replaces_the_offer_and_the_same_one_does_not() {
        let updates = Updates::new(true);
        updates.store(UpdateState::Found(version()), None, String::from("Old"));
        updates.dismiss("0.2.0");
        assert!(!updates.offer_newer("0.2.0", None, String::from("Same")));
        assert_eq!(updates.notice().available, None);
        assert!(updates.offer_newer("0.3.0", None, String::from("New")));
        assert_eq!(updates.state(), UpdateState::Found(String::from("0.3.0")));
        assert_eq!(
            updates.notice().available,
            Some(Note {
                version: String::from("0.3.0"),
                notes: String::from("New"),
            })
        );
        updates.store(waiting(), None, String::new());
        assert!(updates.offer_newer("0.4.0", None, String::new()));
        assert_eq!(updates.state(), UpdateState::Found(String::from("0.4.0")));
    }

    #[test]
    fn a_newer_version_never_replaces_an_install_or_fills_an_empty_offer() {
        let updates = Updates::new(true);
        for state in [
            UpdateState::Idle,
            UpdateState::Checking,
            UpdateState::UpToDate,
            UpdateState::Installing(version()),
            UpdateState::Failed(Reason::Download),
        ] {
            updates.store(state.clone(), None, String::new());
            assert!(
                !updates.offer_newer("0.3.0", None, String::new()),
                "{state:?}"
            );
            assert_eq!(updates.state(), state);
        }
    }

    #[test]
    fn the_item_is_drawn_again_when_the_state_changes_meanwhile() {
        let reads = std::cell::Cell::new(0);
        let states = [
            UpdateState::Idle,
            UpdateState::Checking,
            UpdateState::Checking,
        ];
        let mut drawn = Vec::new();
        settle(
            || {
                let at = reads.get().min(states.len() - 1);
                reads.set(reads.get() + 1);
                states[at].clone()
            },
            |state| drawn.push(state.clone()),
        );
        assert_eq!(drawn, [UpdateState::Idle, UpdateState::Checking]);
        let mut once = Vec::new();
        settle(|| UpdateState::Idle, |state| once.push(state.clone()));
        assert_eq!(once, [UpdateState::Idle]);
    }

    #[test]
    fn only_an_install_under_way_holds_the_daemon_down() {
        let updates = Updates::new(true);
        assert!(!updates.installing());
        for state in [
            UpdateState::Checking,
            UpdateState::Found(version()),
            waiting(),
            UpdateState::Failed(Reason::Daemon),
        ] {
            updates.set(state, None);
            assert!(!updates.installing());
        }
        updates.set(UpdateState::Installing(version()), None);
        assert!(updates.installing());
    }

    fn offer(notes: &str) -> Note {
        Note {
            version: version(),
            notes: notes.to_owned(),
        }
    }

    #[test]
    fn the_notice_names_the_update_only_while_one_is_on_offer() {
        let updates = Updates::new(true);
        for state in [
            UpdateState::Idle,
            UpdateState::Checking,
            UpdateState::UpToDate,
            UpdateState::Failed(Reason::Download),
            UpdateState::Installing(version()),
        ] {
            updates.store(state.clone(), None, String::from("Notes"));
            assert_eq!(updates.notice().available, None, "{state:?}");
        }
        for state in [UpdateState::Found(version()), waiting()] {
            updates.store(state.clone(), None, String::from("Notes"));
            assert_eq!(
                updates.notice().available,
                Some(offer("Notes")),
                "{state:?}"
            );
        }
    }

    #[test]
    fn the_notice_says_when_an_install_is_under_way() {
        let updates = Updates::new(true);
        assert!(!updates.notice().installing);
        updates.store(UpdateState::Installing(version()), None, String::new());
        assert!(updates.notice().installing);
    }

    #[test]
    fn later_hides_one_version_for_the_run_and_the_next_version_shows() {
        let updates = Updates::new(true);
        updates.store(UpdateState::Found(version()), None, String::from("Notes"));
        assert!(updates.dismiss("0.2.0"));
        assert_eq!(updates.notice().available, None);
        // the tray item still offers the install
        assert_eq!(updates.state(), UpdateState::Found(version()));
        // a later check that finds the same version again stays quiet
        updates.store(UpdateState::Idle, None, String::new());
        updates.store(UpdateState::Found(version()), None, String::new());
        assert_eq!(updates.notice().available, None);
        updates.store(waiting(), None, String::new());
        assert_eq!(updates.notice().available, None);
        updates.store(
            UpdateState::Found(String::from("0.3.0")),
            None,
            String::new(),
        );
        assert_eq!(
            updates.notice().available.map(|note| note.version),
            Some(String::from("0.3.0"))
        );
    }

    #[test]
    fn later_names_the_version_on_offer_or_nothing_is_kept() {
        let updates = Updates::new(true);
        assert!(!updates.dismiss("0.2.0"));
        updates.store(UpdateState::Found(version()), None, String::new());
        assert!(!updates.dismiss("0.1.0"));
        assert!(!updates.dismiss(&"9".repeat(1 << 16)));
        assert!(updates.notice().available.is_some());
        updates.store(UpdateState::Installing(version()), None, String::new());
        assert!(!updates.dismiss("0.2.0"));
    }

    #[test]
    fn the_note_of_the_last_update_stays_until_it_is_put_away() {
        let updates = Updates::new(true);
        assert_eq!(updates.notice().installed, None);
        updates.set_installed(Some(offer("What changed")));
        assert_eq!(updates.notice().installed, Some(offer("What changed")));
        assert_eq!(updates.notice().installed, Some(offer("What changed")));
        updates.set_installed(None);
        assert_eq!(updates.notice().installed, None);
    }

    #[test]
    fn the_page_reads_the_notice_as_available_installed_and_installing() {
        let updates = Updates::new(true);
        updates.store(UpdateState::Found(version()), None, String::from("Notes"));
        updates.set_installed(Some(offer("Old")));
        assert_eq!(
            serde_json::to_value(updates.notice()).unwrap(),
            serde_json::json!({
                "available": { "version": "0.2.0", "notes": "Notes" },
                "installed": { "version": "0.2.0", "notes": "Old" },
                "installing": false,
            })
        );
        assert_eq!(
            serde_json::to_value(Updates::new(true).notice()).unwrap(),
            serde_json::json!({ "available": null, "installed": null, "installing": false })
        );
    }

    #[test]
    fn the_app_looks_every_six_hours_and_not_sooner() {
        let start = SystemTime::now();
        let mut schedule = Schedule::new(start, CHECK_EVERY);
        assert_eq!(CHECK_EVERY, Duration::from_hours(6));
        assert!(!schedule.due(start));
        assert!(!schedule.due(start + Duration::from_mins(359)));
        assert!(schedule.due(start + CHECK_EVERY));
        // a computer that slept comes back late and looks at once
        let woke = start + CHECK_EVERY * 3;
        assert!(schedule.due(woke));
        schedule.looked(woke);
        assert!(!schedule.due(woke + Duration::from_mins(359)));
        assert!(schedule.due(woke + CHECK_EVERY));
    }

    #[test]
    fn a_clock_set_back_makes_the_look_due() {
        let last = SystemTime::now();
        let schedule = Schedule::new(last, CHECK_EVERY);
        assert!(schedule.due(last - Duration::from_mins(1)));
    }
}
