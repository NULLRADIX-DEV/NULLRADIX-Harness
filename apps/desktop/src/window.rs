//! Size and place of the window across starts, and the app menu of macOS.

use tauri::plugin::TauriPlugin;
use tauri::{AppHandle, RunEvent, WebviewWindow, Wry};
use tauri_plugin_window_state::{StateFlags, WindowExt};

/// Everything but visibility: a window hidden in the tray comes back at the next start.
pub(crate) fn kept() -> StateFlags {
    StateFlags::all() - StateFlags::VISIBLE
}

/// A hidden start must not maximize: it would show the window at login.
pub(crate) fn restored(hidden: bool) -> StateFlags {
    if hidden {
        kept() - StateFlags::MAXIMIZED
    } else {
        kept()
    }
}

pub(crate) fn state_plugin() -> TauriPlugin<Wry> {
    tauri_plugin_window_state::Builder::default()
        .with_state_flags(kept())
        .skip_initial_state(crate::MAIN)
        .build()
}

/// Puts the window where it was before it is first shown.
pub(crate) fn restore(window: &WebviewWindow, hidden: bool) {
    if let Err(error) = window.restore_state(restored(hidden)) {
        eprintln!("cannot restore the window: {error}");
    }
}

/// The dock icon brings a hidden window back.
pub(crate) fn run_event(app: &AppHandle, event: &RunEvent) {
    #[cfg(target_os = "macos")]
    if let RunEvent::Reopen {
        has_visible_windows: false,
        ..
    } = event
    {
        crate::show(app);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, event);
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
pub(crate) fn menu_clicked(app: &AppHandle, event: tauri::menu::MenuEvent) {
    if event.id().as_ref() == QUIT {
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
    fn a_hidden_start_restores_size_and_place_without_maximizing() {
        assert_eq!(restored(false).bits(), kept().bits());
        let hidden = restored(true);
        assert!(!hidden.contains(StateFlags::MAXIMIZED));
        assert!(!hidden.contains(StateFlags::VISIBLE));
        assert!(hidden.contains(StateFlags::SIZE) && hidden.contains(StateFlags::POSITION));
    }
}
