//! What the page of the signed-in daemon asks about updates, answered only for that window.

use std::sync::Arc;

use serde::Serialize;
use tauri::Manager;
use url::Url;

use crate::bridge::Refusal;
use crate::launch::{LaunchError, Setup};
use crate::update::{self, NoticeState, TrayItem, Updates};
use crate::whatsnew;
use crate::{ConfirmTarget, Shell, confirm_target};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum NoticeCode {
    NotSignedIn,
    NothingFound,
    NotSaved,
}

pub(crate) type NoticeRefusal = Refusal<NoticeCode>;

/// Only a window still showing the signed-in daemon may ask about updates.
fn check_page(shown: Option<&Url>, daemon: Option<&Url>) -> Result<(), NoticeRefusal> {
    match confirm_target(shown, daemon) {
        ConfirmTarget::Deliver => Ok(()),
        ConfirmTarget::NotSignedIn => Err(NoticeRefusal::new(
            NoticeCode::NotSignedIn,
            "Updates work only in the window signed in to the daemon. \
             Choose Reconnect in the tray menu and try again.",
        )),
    }
}

fn nothing_found() -> NoticeRefusal {
    NoticeRefusal::new(NoticeCode::NothingFound, "There is no update to act on.")
}

/// The update on offer and the note of the last update.
#[tauri::command]
pub(crate) async fn update_notice(
    webview: tauri::Webview,
    shell: tauri::State<'_, Arc<Shell>>,
    updates: tauri::State<'_, Arc<Updates>>,
) -> Result<NoticeState, NoticeRefusal> {
    check_page(webview.url().ok().as_ref(), shell.daemon().as_ref())?;
    Ok(updates.notice())
}

/// The same as a click on the tray item while an update is on offer; it starts the install.
#[tauri::command]
pub(crate) async fn install_update(
    webview: tauri::Webview,
    shell: tauri::State<'_, Arc<Shell>>,
) -> Result<(), NoticeRefusal> {
    check_page(webview.url().ok().as_ref(), shell.daemon().as_ref())?;
    let app = webview.app_handle();
    let item = app.try_state::<TrayItem>().ok_or_else(nothing_found)?;
    if update::install_found(app, &item.0) {
        Ok(())
    } else {
        Err(nothing_found())
    }
}

/// "Later": the notice stays away for this version until the app starts again.
#[tauri::command]
pub(crate) async fn dismiss_update(
    webview: tauri::Webview,
    shell: tauri::State<'_, Arc<Shell>>,
    updates: tauri::State<'_, Arc<Updates>>,
    version: String,
) -> Result<(), NoticeRefusal> {
    check_page(webview.url().ok().as_ref(), shell.daemon().as_ref())?;
    if updates.dismiss(&version) {
        Ok(())
    } else {
        Err(nothing_found())
    }
}

/// The note of the last update has been seen; it does not come back at the next start.
#[tauri::command]
pub(crate) async fn dismiss_whats_new(
    webview: tauri::Webview,
    shell: tauri::State<'_, Arc<Shell>>,
    updates: tauri::State<'_, Arc<Updates>>,
) -> Result<(), NoticeRefusal> {
    check_page(webview.url().ok().as_ref(), shell.daemon().as_ref())?;
    let not_saved = |error: &dyn std::fmt::Display| {
        NoticeRefusal::new(
            NoticeCode::NotSaved,
            format!("The note could not be put away: {error}"),
        )
    };
    tauri::async_runtime::spawn_blocking(|| {
        let setup = Setup::from_env().map_err(|error| error.to_string())?;
        let paths = setup
            .paths()
            .map_err(|error| LaunchError::from(error).to_string())?;
        whatsnew::clear(&paths.data).map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| not_saved(&error))?
    .map_err(|error| not_saved(&error))?;
    updates.set_installed(None);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    #[test]
    fn a_window_showing_the_signed_in_daemon_may_ask() {
        let daemon = url("http://127.0.0.1:4711/");
        let shown = url("http://127.0.0.1:4711/board?x=1");
        assert_eq!(check_page(Some(&shown), Some(&daemon)), Ok(()));
    }

    #[test]
    fn any_other_window_is_refused_with_the_text_of_these_commands() {
        let daemon = url("http://127.0.0.1:4711/");
        for (shown, known) in [
            (
                Some(url("http://tauri.localhost/index.html")),
                Some(&daemon),
            ),
            (Some(url("tauri://localhost/index.html")), Some(&daemon)),
            (Some(url("http://127.0.0.1:4712/board")), Some(&daemon)),
            (Some(url("https://example.com/")), Some(&daemon)),
            (Some(url("http://127.0.0.1:4711/board")), None),
            (None, Some(&daemon)),
        ] {
            let error = check_page(shown.as_ref(), known).unwrap_err();
            assert_eq!(error.code, NoticeCode::NotSignedIn);
            assert!(error.message.contains("Updates work"), "{}", error.message);
            assert_ne!(error.message, crate::NOT_SIGNED_IN);
        }
    }

    #[test]
    fn the_page_reads_a_refusal_as_code_and_message() {
        let error = NoticeRefusal::new(NoticeCode::NothingFound, "x");
        assert_eq!(
            serde_json::to_value(error).unwrap(),
            serde_json::json!({ "code": "nothing-found", "message": "x" })
        );
        let error = NoticeRefusal::new(NoticeCode::NotSaved, "x");
        assert_eq!(
            serde_json::to_value(error).unwrap(),
            serde_json::json!({ "code": "not-saved", "message": "x" })
        );
    }
}
