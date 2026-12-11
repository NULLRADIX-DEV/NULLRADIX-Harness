//! The desktop shell: starts or finds the daemon, signs its window in and stays in the tray.

mod bridge;
mod doc;
#[cfg(test)]
mod installer;
mod launch;
mod links;
mod local_path;
mod nav;
mod notice;
mod pages;
mod picker;
mod tray;
mod update;
mod whatsnew;
mod window;
mod worktree;

use std::collections::HashSet;
use std::io::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;
use std::{env, fs, thread};

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::{App, AppHandle, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use url::Url;

use crate::launch::{LaunchError, Setup};

pub(crate) const MAIN: &str = "main";
/// Passed by the login entry the daemon writes; a login does not open the window.
pub(crate) const HIDDEN: &str = "--hidden";
/// Release builds only; a development shell never takes over the installed one.
const INSTALLED: bool = !cfg!(debug_assertions);

/// What the shell knows while it runs.
#[derive(Debug, Default)]
struct Shell {
    /// The daemon the window is signed in to; the only remote origin it may show.
    daemon: Mutex<Option<Url>>,
    signing_in: AtomicBool,
    /// Capabilities of the page commands already granted, by origin.
    granted: Mutex<HashSet<String>>,
    has_tray: AtomicBool,
    pages: pages::Pages,
}

impl Shell {
    fn daemon(&self) -> Option<Url> {
        self.daemon
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Whether `id` was not granted before; a grant is noted at once.
    fn first_grant(&self, id: &str) -> bool {
        self.granted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id.to_owned())
    }

    fn revoke_grant(&self, id: &str) {
        self.granted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(id);
    }

    fn set_daemon(&self, origin: Option<Url>) {
        *self.daemon.lock().unwrap_or_else(PoisonError::into_inner) = origin;
    }

    /// Whether `shown` is a page of the daemon the window is signed in to.
    fn signed_in(&self, shown: Option<&Url>) -> bool {
        confirm_target(shown, self.daemon().as_ref()) == ConfirmTarget::Deliver
    }
}

pub fn run() -> Result<(), tauri::Error> {
    let shell = Arc::new(Shell::default());
    let mut builder = tauri::Builder::default();
    // a second start hands over and ends in the single instance plugin, before any other plugin
    if INSTALLED {
        builder = builder
            .plugin(tauri_plugin_single_instance::init(|app, args, _| {
                links::second_start(app, &args);
            }))
            .plugin(tauri_plugin_deep_link::init())
            .plugin(tauri_plugin_updater::Builder::new().build());
    }
    builder = builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(window::state_plugin());
    #[cfg(target_os = "macos")]
    {
        builder = builder
            .menu(window::app_menu)
            .on_menu_event(|app, event| window::menu_clicked(app, event.id()));
    }
    let window_shell = Arc::clone(&shell);
    let (live, woken) = tray::Live::new();
    builder
        .invoke_handler(tauri::generate_handler![
            picker::pick_folder,
            worktree::open_worktree,
            doc::open_doc,
            notice::update_notice,
            notice::install_update,
            notice::dismiss_update,
            notice::dismiss_whats_new
        ])
        .manage(Arc::clone(&shell))
        .manage(Arc::new(update::Updates::new(INSTALLED)))
        .manage(live)
        .setup(move |app| {
            let hidden = launch::start_args().iter().any(|arg| arg == HIDDEN);
            let guard = Arc::clone(&window_shell);
            let loaded = Arc::clone(&window_shell);
            let window = WebviewWindowBuilder::new(app, MAIN, WebviewUrl::App("index.html".into()))
                .title("NULLRADIX")
                .inner_size(1280.0, 840.0)
                .min_inner_size(720.0, 480.0)
                // WebView2 blocks HTML5 drag and drop while this handler is on
                .disable_drag_drop_handler()
                .visible(false)
                .on_navigation(move |url| allow(&guard, url))
                .on_page_load(move |window, payload| {
                    let signed_in = loaded.signed_in(Some(payload.url()));
                    match payload.event() {
                        PageLoadEvent::Started if signed_in => loaded.pages.started(),
                        PageLoadEvent::Started => {}
                        PageLoadEvent::Finished => {
                            if let Some(path) = loaded.pages.finished(signed_in, Instant::now()) {
                                go_to(&window, &path);
                            }
                        }
                    }
                })
                .on_new_window(|url, _| {
                    open_outside(&url);
                    if new_window_allowed(&url) {
                        NewWindowResponse::Allow
                    } else {
                        NewWindowResponse::Deny
                    }
                })
                .build()?;
            window::restore(&window, hidden);
            if !hidden {
                window::reveal(&window)?;
            }
            // links can open the window from here on; it already sits where it was left
            if INSTALLED {
                links::listen(app.handle());
                update::announce_installed(app.handle());
            }
            set_up_tray(app, &window_shell, woken);
            reconnect(app.handle());
            Ok(())
        })
        .on_window_event(move |shown, event| {
            // with a tray, closing hides; the daemon and its runs go on either way
            match event {
                WindowEvent::CloseRequested { api, .. }
                    if shell.has_tray.load(Ordering::SeqCst) =>
                {
                    api.prevent_close();
                    window::save(shown.app_handle());
                    if let Err(error) = shown.hide() {
                        report_failure(&error);
                    }
                }
                // a move or resize ends with the window losing the focus or being hidden
                WindowEvent::Focused(false) => window::save(shown.app_handle()),
                _ => {}
            }
        })
        .build(tauri::generate_context!())?
        .run(|app, event| window::run_event(app, &event));
    Ok(())
}

fn is_local(url: &Url) -> bool {
    url.scheme() == "tauri" || url.host_str() == Some("tauri.localhost")
}

/// The local page and the signed-in daemon stay in the window; other links open in the browser.
fn allow(shell: &Shell, url: &Url) -> bool {
    let daemon = shell.daemon();
    if is_local(url) || daemon.is_some_and(|daemon| daemon.origin() == url.origin()) {
        return true;
    }
    open_outside(url);
    false
}

/// The address for the system browser: web links, never a page of the app itself.
fn outside_target(url: &Url) -> Option<&str> {
    (matches!(url.scheme(), "http" | "https") && !is_local(url)).then(|| url.as_str())
}

fn open_outside(url: &Url) {
    if let Some(target) = outside_target(url) {
        let _ = nullradix_os::open_url(target);
    }
}

/// A request for a new window never gets one; web links go to the system browser instead.
const fn new_window_allowed(_url: &Url) -> bool {
    false
}

/// The bundled page showing progress, or a failure passed as `?error=`.
fn local_page(error: Option<&str>) -> Option<Url> {
    let base = if cfg!(windows) {
        "http://tauri.localhost/index.html"
    } else {
        "tauri://localhost/index.html"
    };
    let mut page = Url::parse(base).ok()?;
    if let Some(error) = error {
        page.query_pairs_mut().append_pair("error", error);
    }
    Some(page)
}

/// Signs the window in again in the background; false when no sign-in is coming.
fn reconnect(app: &AppHandle) -> bool {
    // a sign-in now would start the daemon again under the installer
    if app.state::<Arc<update::Updates>>().installing() {
        return false;
    }
    let shell = app.state::<Arc<Shell>>().inner().clone();
    if shell.signing_in.swap(true, Ordering::SeqCst) {
        return true;
    }
    let app = app.clone();
    thread::spawn(move || {
        sign_in(&app, &shell);
        shell.signing_in.store(false, Ordering::SeqCst);
    });
    true
}

/// Tells the person what a click in the tray could not do.
pub(crate) fn tell(text: &str) {
    eprintln!("{text}");
    let text = text.to_owned();
    thread::spawn(move || {
        if let Err(error) = nullradix_os::show_toast(
            &nullradix_os::ToastSpec::plain("NULLRADIX", &text, ""),
            None,
        ) {
            report_problem(&format!("cannot show the notice: {error}"));
        }
    });
}

/// Points the window at the daemon's web UI, or at the local page with the reason it cannot.
fn sign_in(app: &AppHandle, shell: &Shell) {
    let resources = app.path().resource_dir().ok();
    let target = Setup::from_env()
        .map(|setup| setup.with_resources(resources.as_deref()))
        .and_then(|setup| launch::sign_in_url(&setup));
    let Some(window) = app.get_webview_window(MAIN) else {
        return;
    };
    let url = match target {
        Ok(url) => {
            let origin = Url::parse(&url.origin().ascii_serialization()).ok();
            // the grant comes first: the page may ask as soon as it loads
            if let Some(origin) = &origin {
                bridge::grant(app, shell, origin);
            }
            shell.set_daemon(origin);
            Some(url)
        }
        Err(error) => {
            shell.set_daemon(None);
            local_page(Some(&error.to_string()))
        }
    };
    if let Some(url) = url
        && let Err(error) = window.navigate(url)
    {
        eprintln!("cannot show the page: {error}");
    }
}

/// Whether the window may be handed a confirmation code.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ConfirmTarget {
    /// The window shows the daemon it was signed in to.
    Deliver,
    /// The window shows the local page or another origin.
    NotSignedIn,
}

/// Only a window still showing the signed-in daemon gets a code, never another page.
pub(crate) fn confirm_target(shown: Option<&Url>, daemon: Option<&Url>) -> ConfirmTarget {
    match (shown, daemon) {
        (Some(shown), Some(daemon)) if !is_local(shown) && shown.origin() == daemon.origin() => {
            ConfirmTarget::Deliver
        }
        _ => ConfirmTarget::NotSignedIn,
    }
}

pub(crate) const NOT_SIGNED_IN: &str =
    "This window is not signed in. Choose Reconnect in the tray menu, then confirm again.";

/// Brings the window to the front, also from the tray or when it is minimized.
fn raise(window: &tauri::WebviewWindow) {
    let raised = window
        .unminimize()
        .and_then(|()| window::reveal(window))
        .and_then(|()| window.set_focus());
    if let Err(error) = raised {
        report_failure(&error);
    }
}

/// Says on the local page what is wrong: the window is not signed in.
fn report_not_signed_in(window: &tauri::WebviewWindow) {
    raise(window);
    if let Some(page) = local_page(Some(NOT_SIGNED_IN))
        && let Err(error) = window.navigate(page)
    {
        eprintln!("cannot show the page: {error}");
    }
}

/// Hands the signed-in window a code in its fragment: no other page can read it.
fn confirm_changes(app: &AppHandle) {
    let Some(window) = app.get_webview_window(MAIN) else {
        return;
    };
    let shell = app.state::<Arc<Shell>>().inner().clone();
    let target = |window: &tauri::WebviewWindow| {
        confirm_target(window.url().ok().as_ref(), shell.daemon().as_ref())
    };
    if target(&window) == ConfirmTarget::NotSignedIn {
        report_not_signed_in(&window);
        return;
    }
    let resources = app.path().resource_dir().ok();
    let code = Setup::from_env()
        .map(|setup| setup.with_resources(resources.as_deref()))
        .and_then(|setup| launch::step_up_code(&setup));
    match code {
        // the window may have moved on while the code was made
        Ok(_) if target(&window) == ConfirmTarget::NotSignedIn => report_not_signed_in(&window),
        // hex needs no quoting in a script string
        Ok(code) => {
            if let Err(error) = window.eval(format!("window.location.hash = 'confirm={code}'")) {
                eprintln!("cannot confirm: {error}");
            }
            raise(&window);
        }
        Err(error) => eprintln!("cannot confirm: {error}"),
    }
}

/// Switches the window to a page of the web UI, signing in first when it shows none.
fn open_page(app: &AppHandle, path: &str) {
    let Some(window) = app.get_webview_window(MAIN) else {
        return;
    };
    raise(&window);
    let shell = app.state::<Arc<Shell>>().inner().clone();
    let signed_in = shell.signed_in(window.url().ok().as_ref());
    if let Some(path) = shell.pages.ask(path, signed_in, Instant::now()) {
        go_to(&window, &path);
    } else if !signed_in && !reconnect(app) && shell.pages.forget().is_some() {
        tell("The page cannot open while an update installs.");
    }
}

fn go_to(window: &tauri::WebviewWindow, path: &str) {
    let sent = nav::script(path)
        .map_err(|error| error.to_string())
        .and_then(|script| window.eval(script).map_err(|error| error.to_string()));
    if let Err(error) = sent {
        tell(&format!("The page {path} could not open: {error}"));
    }
}

/// Brings the window up and signs in again when it is not showing the daemon.
fn show(app: &AppHandle) {
    let Some(window) = app.get_webview_window(MAIN) else {
        return;
    };
    raise(&window);
    if window.url().is_ok_and(|url| is_local(&url)) {
        reconnect(app);
    }
}

/// The tray icon with its menu, the status watch and the look for updates.
fn set_up_tray(app: &App, shell: &Shell, woken: Receiver<()>) {
    match tray(app) {
        Ok((rows, update_item)) => {
            shell.has_tray.store(true, Ordering::SeqCst);
            tray::watch(app.handle(), rows, woken);
            app.manage(update::TrayItem(update_item.clone()));
            update::start(app.handle(), &update_item);
        }
        Err(error) => eprintln!("no tray icon, closing the window quits: {error}"),
    }
}

fn tray(app: &App) -> tauri::Result<(tray::Rows<tauri::Wry>, MenuItem<tauri::Wry>)> {
    let nothing = tray::Snapshot::default();
    let initial = tray::texts(&nothing);
    let open = MenuItem::with_id(app, "open", "Open NULLRADIX", true, None::<&str>)?;
    let board = MenuItem::with_id(app, "open-board", "Open board", true, None::<&str>)?;
    let new_ticket = MenuItem::with_id(app, "new-ticket", "New ticket", true, None::<&str>)?;
    let (pause, agents) = tray::dispatcher_rows(app, &nothing)?;
    let again = MenuItem::with_id(app, "reconnect", "Reconnect", true, None::<&str>)?;
    let confirm = MenuItem::with_id(app, "confirm", "Confirm changes", true, None::<&str>)?;
    let update_state = app.state::<Arc<update::Updates>>().state();
    let update_item = MenuItem::with_id(
        app,
        "update",
        update_state.label(),
        update_state.enabled(),
        None::<&str>,
    )?;
    // the status lines only show; they cannot be clicked
    let dispatcher = MenuItem::with_id(
        app,
        "status-dispatcher",
        &initial.dispatcher,
        false,
        None::<&str>,
    )?;
    let inbox = MenuItem::with_id(app, "status-inbox", &initial.inbox, false, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &open,
            &board,
            &new_ticket,
            &PredefinedMenuItem::separator(app)?,
            &pause,
            &agents,
            &dispatcher,
            &inbox,
            &PredefinedMenuItem::separator(app)?,
            &again,
            &confirm,
            &update_item,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )?;
    let clicked = update_item.clone();
    let mut builder = TrayIconBuilder::with_id(tray::TRAY_ID)
        .tooltip(&initial.tooltip)
        .menu(&menu)
        // on macOS a left click opens the menu; the window needs no click of its own there
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_menu_event(move |app, event| menu_clicked(app, event.id().as_ref(), &clicked))
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
                && !cfg!(target_os = "macos")
            {
                show(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok((
        tray::Rows {
            dispatcher,
            inbox,
            pause,
            agents,
        },
        update_item,
    ))
}

fn menu_clicked(app: &AppHandle, id: &str, update_item: &MenuItem<tauri::Wry>) {
    match id {
        "open" => show(app),
        "open-board" => open_page(app, nav::BOARD),
        "new-ticket" => open_page(app, nav::NEW_TICKET),
        "pause" => tray::toggle_pause(app),
        "reconnect" => {
            if !reconnect(app) {
                tell("NULLRADIX reconnects once the update is installed.");
            }
        }
        "confirm" => {
            let app = app.clone();
            thread::spawn(move || confirm_changes(&app));
        }
        "update" => update::click(app, update_item),
        "quit" => app.exit(0),
        id => {
            if let Some(page) = tray::agent_page(id) {
                open_page(app, page);
            }
        }
    }
}

/// Leaves a failure where a windowed build without a console can show it later.
pub fn report_failure(error: &dyn std::error::Error) {
    report_problem(&error.to_string());
}

/// The same for a problem told in words.
pub(crate) fn report_problem(text: &str) {
    record(&log_line(Severity::Error, text));
}

/// The same for something that happened and is no problem.
pub(crate) fn report_info(text: &str) {
    record(&log_line(Severity::Info, text));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Severity {
    Info,
    Error,
}

fn log_line(severity: Severity, text: &str) -> String {
    match severity {
        Severity::Info => text.to_owned(),
        Severity::Error => format!("error: {text}"),
    }
}

fn record(line: &str) {
    eprintln!("{line}");
    let logs = Setup::from_env()
        .and_then(|setup| setup.paths().map_err(LaunchError::from))
        .map(|paths| paths.logs);
    if let Ok(logs) = logs {
        // stderr above already has it; an unwritable log has no one to tell
        let _ = append_log(&logs, line, LOG_MAX);
    }
}

/// Bytes `desktop.log` grows to before it moves to `desktop.old.log` and starts again.
const LOG_MAX: u64 = 1 << 20;

/// Adds a line to `desktop.log`; at most one full log and the one before it are kept.
fn append_log(logs: &std::path::Path, text: &str, max: u64) -> std::io::Result<()> {
    fs::create_dir_all(logs)?;
    let log = logs.join("desktop.log");
    if fs::metadata(&log).is_ok_and(|meta| meta.len() >= max) {
        fs::rename(&log, logs.join("desktop.old.log"))?;
    }
    let mut file = fs::OpenOptions::new().create(true).append(true).open(log)?;
    writeln!(file, "{text}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_keeps_one_full_file_and_the_one_before() {
        let dir = tempfile::tempdir().unwrap();
        let read = |name: &str| fs::read_to_string(dir.path().join(name)).unwrap();
        append_log(dir.path(), "first", 12).unwrap();
        append_log(dir.path(), "second", 12).unwrap();
        assert_eq!(read("desktop.log"), "first\nsecond\n");
        // full: it moves aside and the next line starts a new log
        append_log(dir.path(), "third", 12).unwrap();
        assert_eq!(read("desktop.old.log"), "first\nsecond\n");
        assert_eq!(read("desktop.log"), "third\n");
        append_log(dir.path(), "fourth", 12).unwrap();
        append_log(dir.path(), "fifth", 12).unwrap();
        assert_eq!(read("desktop.old.log"), "third\nfourth\n");
        assert_eq!(read("desktop.log"), "fifth\n");
    }

    #[test]
    fn only_a_problem_is_logged_with_the_error_prefix() {
        assert_eq!(log_line(Severity::Error, "no luck"), "error: no luck");
        assert_eq!(
            log_line(Severity::Info, "update 0.9.0 found"),
            "update 0.9.0 found"
        );
    }

    #[test]
    fn only_the_local_page_and_the_signed_in_daemon_stay_in_the_window() {
        let shell = Shell::default();
        let page = local_page(None).unwrap();
        assert!(allow(&shell, &page));
        let daemon = Url::parse("http://127.0.0.1:4711/").unwrap();
        let board = daemon.join("/board").unwrap();
        assert!(!allow(
            &shell,
            &Url::parse("ftp://127.0.0.1:4711/board").unwrap()
        ));
        shell.set_daemon(Some(daemon));
        assert!(allow(&shell, &board));
        assert!(!allow(
            &shell,
            &Url::parse("ftp://127.0.0.1:4712/").unwrap()
        ));
    }

    #[test]
    fn a_new_window_never_opens_and_only_web_links_leave_for_the_browser() {
        let target = |text: &str| outside_target(&Url::parse(text).unwrap()).map(str::to_owned);
        assert_eq!(
            target("https://example.com/a"),
            Some(String::from("https://example.com/a"))
        );
        assert_eq!(
            target("http://127.0.0.1:4711/board"),
            Some(String::from("http://127.0.0.1:4711/board"))
        );
        for text in [
            "tauri://localhost/index.html",
            "http://tauri.localhost/index.html",
            "https://tauri.localhost/board",
            "ftp://example.com/x",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,x",
            "about:blank",
        ] {
            assert_eq!(target(text), None, "{text}");
        }
    }

    #[test]
    fn a_new_window_is_always_denied() {
        for text in [
            "about:blank",
            "tauri://localhost/index.html",
            "http://tauri.localhost/index.html",
            "https://example.com/a",
            "file:///etc/passwd",
        ] {
            assert!(!new_window_allowed(&Url::parse(text).unwrap()), "{text}");
        }
    }

    #[test]
    fn a_code_goes_only_to_a_window_that_shows_the_signed_in_daemon() {
        let daemon = Url::parse("http://127.0.0.1:4711/").unwrap();
        let board = daemon.join("/board").unwrap();
        let other_port = Url::parse("http://127.0.0.1:4712/board").unwrap();
        let elsewhere = Url::parse("https://example.com/").unwrap();
        let local = local_page(None).unwrap();
        let deliver = |shown: &Url| confirm_target(Some(shown), Some(&daemon));
        assert_eq!(deliver(&board), ConfirmTarget::Deliver);
        assert_eq!(deliver(&other_port), ConfirmTarget::NotSignedIn);
        assert_eq!(deliver(&elsewhere), ConfirmTarget::NotSignedIn);
        assert_eq!(deliver(&local), ConfirmTarget::NotSignedIn);
        assert_eq!(
            confirm_target(Some(&board), None),
            ConfirmTarget::NotSignedIn
        );
        assert_eq!(
            confirm_target(None, Some(&daemon)),
            ConfirmTarget::NotSignedIn
        );
    }

    #[test]
    fn only_a_page_of_the_signed_in_daemon_counts_as_signed_in() {
        let shell = Shell::default();
        let daemon = Url::parse("http://127.0.0.1:4711/").unwrap();
        let board = daemon.join("/board").unwrap();
        assert!(!shell.signed_in(Some(&board)));
        shell.set_daemon(Some(daemon));
        assert!(shell.signed_in(Some(&board)));
        let other = Url::parse("http://127.0.0.1:4712/board").unwrap();
        assert!(!shell.signed_in(Some(&other)));
        assert!(!shell.signed_in(Some(&local_page(None).unwrap())));
        assert!(!shell.signed_in(None));
    }

    fn config(text: &str) -> serde_json::Value {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn the_updater_config_is_one_the_plugin_accepts() {
        let base = config(include_str!("../tauri.conf.json"));
        let updater: tauri_plugin_updater::Config =
            serde_json::from_value(base["plugins"]["updater"].clone()).unwrap();
        assert_eq!(updater.endpoints.len(), 1);
        assert!(updater.endpoints.iter().all(|url| url.scheme() == "https"));
        assert!(updater.pubkey.len() > 100);
        assert!(
            updater
                .windows
                .is_some_and(|windows| windows.install_mode.to_string() == "passive")
        );
    }

    #[test]
    fn only_release_builds_make_signed_updater_files() {
        let release = config(include_str!("../tauri.release.conf.json"));
        assert_eq!(release["bundle"]["createUpdaterArtifacts"], true);
        // a development build has no signing key
        let base = config(include_str!("../tauri.conf.json"));
        assert!(base["bundle"].get("createUpdaterArtifacts").is_none());
    }

    #[test]
    fn failures_travel_to_the_local_page_encoded() {
        let page = local_page(Some("no daemon & no luck")).unwrap();
        assert!(is_local(&page));
        let error = page
            .query_pairs()
            .find(|(key, _)| key == "error")
            .map(|(_, value)| value.into_owned());
        assert_eq!(error.as_deref(), Some("no daemon & no luck"));
    }
}
