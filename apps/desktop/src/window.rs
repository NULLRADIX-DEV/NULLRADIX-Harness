//! Size and place of the window across starts, and the app menu of macOS.

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::plugin::TauriPlugin;
use tauri::{AppHandle, PhysicalPosition, PhysicalSize, RunEvent, WebviewWindow, Wry};
use tauri_plugin_window_state::{AppHandleExt, StateFlags, WindowExt};

/// How much of the title bar must stay on a monitor to grab the window.
const GRIP: i32 = 80;

/// Everything but visibility: a window hidden in the tray comes back at the next start.
pub(crate) fn kept() -> StateFlags {
    StateFlags::all() - StateFlags::VISIBLE
}

/// Maximized and full screen; setting either shows the window.
fn showing() -> StateFlags {
    StateFlags::MAXIMIZED | StateFlags::FULLSCREEN
}

/// A hidden start must not maximize or go full screen: either would show the window at login.
pub(crate) fn restored(hidden: bool) -> StateFlags {
    if hidden { kept() - showing() } else { kept() }
}

/// Whether the window was shown since this start; until then it keeps the saved maximized state.
static SHOWN: AtomicBool = AtomicBool::new(false);

/// What a save may write: a window never shown is not maximized and must not say so.
fn saved(shown: bool) -> StateFlags {
    restored(!shown)
}

/// Whether the first show still owes the maximized state of the last session; true once.
fn owed_at_show(shown: &AtomicBool) -> bool {
    !shown.swap(true, Ordering::SeqCst)
}

/// A rectangle of the screen in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Area {
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) width: i32,
    pub(crate) height: i32,
}

impl Area {
    fn of(position: PhysicalPosition<i32>, size: PhysicalSize<u32>) -> Self {
        Self {
            x: position.x,
            y: position.y,
            width: i32::try_from(size.width).unwrap_or(i32::MAX),
            height: i32::try_from(size.height).unwrap_or(i32::MAX),
        }
    }

    /// Whether a grip of the title bar lies on this area.
    fn holds_title_of(self, window: Self) -> bool {
        let left = window.x.max(self.x);
        let right = (window.x + window.width).min(self.x + self.width);
        right - left >= GRIP.min(window.width)
            && window.y >= self.y
            && window.y < self.y + self.height
    }
}

/// Where a window whose title bar lies on no monitor moves: the top left of the first monitor.
pub(crate) fn onto_a_monitor(window: Area, monitors: &[Area]) -> Option<(i32, i32)> {
    if monitors
        .iter()
        .any(|monitor| monitor.holds_title_of(window))
    {
        return None;
    }
    let first = monitors.first()?;
    Some((first.x, first.y))
}

pub(crate) fn state_plugin() -> TauriPlugin<Wry> {
    // its save at exit leaves maximized to `save`, which knows whether the window was shown
    tauri_plugin_window_state::Builder::default()
        .with_state_flags(saved(false))
        .skip_initial_state(crate::MAIN)
        .build()
}

/// Puts the window where it was before it is first shown, on a monitor that is still there.
pub(crate) fn restore(window: &WebviewWindow, hidden: bool) {
    let placed = window
        .restore_state(restored(hidden))
        .and_then(|()| keep_on_screen(window));
    if let Err(error) = placed {
        crate::report_failure(&error);
    }
    if !hidden {
        SHOWN.store(true, Ordering::SeqCst);
    }
}

/// Shows the window; the first time after a hidden start, maximized as it was left.
pub(crate) fn reveal(window: &WebviewWindow) -> tauri::Result<()> {
    if owed_at_show(&SHOWN) {
        window.restore_state(showing())?;
    }
    window.show()
}

fn keep_on_screen(window: &WebviewWindow) -> tauri::Result<()> {
    let area = Area::of(window.outer_position()?, window.outer_size()?);
    let monitors: Vec<Area> = window
        .available_monitors()?
        .iter()
        .map(|monitor| Area::of(*monitor.position(), *monitor.size()))
        .collect();
    if let Some((x, y)) = onto_a_monitor(area, &monitors) {
        window.set_position(PhysicalPosition { x, y })?;
    }
    Ok(())
}

/// Writes size and place now: a hidden window may never see a clean exit.
pub(crate) fn save(app: &AppHandle) {
    if let Err(error) = app.save_window_state(saved(SHOWN.load(Ordering::SeqCst))) {
        crate::report_failure(&error);
    }
}

/// The dock icon brings a hidden window back; an exit saves the window as it is.
pub(crate) fn run_event(app: &AppHandle, event: &RunEvent) {
    if let RunEvent::Exit = event {
        save(app);
    }
    #[cfg(target_os = "macos")]
    if let RunEvent::Reopen {
        has_visible_windows: false,
        ..
    } = event
    {
        crate::show(app);
    }
}

/// Id of Quit in the app menu; tray clicks reach the app handler too and use `quit`.
#[cfg(target_os = "macos")]
const QUIT: &str = "app-quit";

/// The menu of macOS: the usual entries, Cmd+Q quits through the app so its state is saved.
#[cfg(target_os = "macos")]
pub(crate) fn app_menu(app: &AppHandle) -> tauri::Result<tauri::menu::Menu<Wry>> {
    use tauri::menu::{AboutMetadata, Menu, MenuItemBuilder, PredefinedMenuItem, Submenu};
    let info = app.package_info();
    let about = AboutMetadata {
        name: Some(info.name.clone()),
        version: Some(info.version.to_string()),
        ..Default::default()
    };
    let quit = MenuItemBuilder::with_id(QUIT, format!("Quit {}", info.name))
        .accelerator("CmdOrCtrl+Q")
        .build(app)?;
    let separator = || PredefinedMenuItem::separator(app);
    Menu::with_items(
        app,
        &[
            &Submenu::with_items(
                app,
                info.name.clone(),
                true,
                &[
                    &PredefinedMenuItem::about(app, None, Some(about))?,
                    &separator()?,
                    &PredefinedMenuItem::services(app, None)?,
                    &separator()?,
                    &PredefinedMenuItem::hide(app, None)?,
                    &PredefinedMenuItem::hide_others(app, None)?,
                    &PredefinedMenuItem::show_all(app, None)?,
                    &separator()?,
                    &quit,
                ],
            )?,
            &Submenu::with_items(
                app,
                "Edit",
                true,
                &[
                    &PredefinedMenuItem::undo(app, None)?,
                    &PredefinedMenuItem::redo(app, None)?,
                    &separator()?,
                    &PredefinedMenuItem::cut(app, None)?,
                    &PredefinedMenuItem::copy(app, None)?,
                    &PredefinedMenuItem::paste(app, None)?,
                    &PredefinedMenuItem::select_all(app, None)?,
                ],
            )?,
            &Submenu::with_items(
                app,
                "View",
                true,
                &[&PredefinedMenuItem::fullscreen(app, None)?],
            )?,
            &Submenu::with_items(
                app,
                "Window",
                true,
                &[
                    &PredefinedMenuItem::minimize(app, None)?,
                    &PredefinedMenuItem::maximize(app, None)?,
                    &separator()?,
                    &PredefinedMenuItem::close_window(app, None)?,
                ],
            )?,
        ],
    )
}

#[cfg(target_os = "macos")]
pub(crate) fn menu_clicked(app: &AppHandle, id: &tauri::menu::MenuId) {
    if id.as_ref() == QUIT {
        app.exit(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_place_and_maximized_are_kept_but_not_visibility() {
        assert!(!kept().contains(StateFlags::VISIBLE));
        for flag in [
            StateFlags::SIZE,
            StateFlags::POSITION,
            StateFlags::MAXIMIZED,
            StateFlags::FULLSCREEN,
        ] {
            assert!(kept().contains(flag), "{flag:?}");
        }
    }

    #[test]
    fn a_window_never_shown_keeps_the_maximized_state_it_was_left_in() {
        // the plugin saves at exit with these; maximized stays where `save` put it
        assert!(!saved(false).intersects(showing()));
        assert!(saved(false).contains(StateFlags::SIZE | StateFlags::POSITION));
        assert_eq!(saved(true).bits(), kept().bits());
        let shown = AtomicBool::new(false);
        assert!(owed_at_show(&shown), "the first show maximizes as before");
        assert!(
            !owed_at_show(&shown),
            "later shows keep what the person did"
        );
        assert!(!owed_at_show(&AtomicBool::new(true)));
    }

    #[test]
    fn a_hidden_start_restores_size_and_place_without_maximizing() {
        assert_eq!(restored(false).bits(), kept().bits());
        let hidden = restored(true);
        assert!(!hidden.contains(StateFlags::MAXIMIZED));
        assert!(!hidden.contains(StateFlags::FULLSCREEN));
        assert!(!hidden.contains(StateFlags::VISIBLE));
        assert!(hidden.contains(StateFlags::SIZE) && hidden.contains(StateFlags::POSITION));
    }

    const SCREEN: Area = Area {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    };
    const RIGHT: Area = Area {
        x: 1920,
        y: 0,
        width: 1280,
        height: 1024,
    };

    fn window(x: i32, y: i32) -> Area {
        Area {
            x,
            y,
            width: 1280,
            height: 840,
        }
    }

    #[test]
    fn a_window_with_its_title_on_a_monitor_stays() {
        assert_eq!(onto_a_monitor(window(100, 100), &[SCREEN]), None);
        // mostly off the right edge, a grip of the title still on screen
        assert_eq!(onto_a_monitor(window(1920 - GRIP, 100), &[SCREEN]), None);
        // on the second monitor
        assert_eq!(onto_a_monitor(window(2000, 50), &[SCREEN, RIGHT]), None);
    }

    #[test]
    fn a_window_left_on_a_monitor_now_gone_moves_onto_the_first() {
        assert_eq!(onto_a_monitor(window(2000, 50), &[SCREEN]), Some((0, 0)));
        assert_eq!(
            onto_a_monitor(window(1920 - GRIP + 1, 100), &[SCREEN]),
            Some((0, 0))
        );
        // the title bar above the top edge cannot be grabbed
        assert_eq!(onto_a_monitor(window(100, -30), &[SCREEN]), Some((0, 0)));
        assert_eq!(onto_a_monitor(window(100, 100), &[]), None);
    }
}
