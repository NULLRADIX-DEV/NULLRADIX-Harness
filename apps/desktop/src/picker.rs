//! The folder dialog the web UI asks for, answered only for the signed-in daemon.

use std::path::PathBuf;
use std::sync::Arc;

use nullradix_domain::{PathTarget, classify_path};
use serde::Serialize;
use tauri_plugin_dialog::DialogExt;
use tokio::sync::oneshot;
use url::Url;

use crate::bridge::Refusal;
use crate::{ConfirmTarget, Shell, confirm_target};

/// The longest start folder the page may name.
const START_MAX_BYTES: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum PickCode {
    NotSignedIn,
    InvalidFolder,
    DialogClosed,
}

pub(crate) type PickError = Refusal<PickCode>;

/// Only a window still showing the signed-in daemon may ask for a folder.
fn check_pick(shown: Option<&Url>, daemon: Option<&Url>) -> Result<(), PickError> {
    match confirm_target(shown, daemon) {
        ConfirmTarget::Deliver => Ok(()),
        ConfirmTarget::NotSignedIn => Err(PickError::new(
            PickCode::NotSignedIn,
            "Choosing a folder works only in the window signed in to the daemon. \
             Choose Reconnect in the tray menu and try again.",
        )),
    }
}

/// The folder the dialog opens in: a local path of sane length; a share would get the login hash.
fn dialog_start(start: Option<&str>) -> Option<PathBuf> {
    let text = start?;
    let usable = !text.trim().is_empty()
        && text.len() <= START_MAX_BYTES
        && classify_path(text) == PathTarget::Local;
    usable.then(|| PathBuf::from(text))
}

/// Asks for a folder with the system dialog; `None` when the person cancels.
#[tauri::command]
pub(crate) async fn pick_folder(
    webview: tauri::Webview,
    shell: tauri::State<'_, Arc<Shell>>,
    start: Option<String>,
) -> Result<Option<String>, PickError> {
    check_pick(webview.url().ok().as_ref(), shell.daemon().as_ref())?;
    let mut dialog = webview.dialog().file().set_parent(&webview.window());
    if let Some(folder) = dialog_start(start.as_deref()) {
        dialog = dialog.set_directory(folder);
    }
    let (send, receive) = oneshot::channel();
    dialog.pick_folder(move |chosen| {
        // a send fails only when the page stopped waiting for the answer
        let _ = send.send(chosen);
    });
    let closed = || {
        PickError::new(
            PickCode::DialogClosed,
            "The folder dialog ended without an answer.",
        )
    };
    let Some(chosen) = receive.await.map_err(|_| closed())? else {
        return Ok(None);
    };
    let invalid = || {
        PickError::new(
            PickCode::InvalidFolder,
            "The folder name is not valid text.",
        )
    };
    let path = chosen.into_path().map_err(|_| invalid())?;
    path.to_str()
        .map(|text| Some(text.to_owned()))
        .ok_or_else(invalid)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    #[test]
    fn only_a_local_folder_of_sane_length_starts_the_dialog() {
        let kept = |text: &str| dialog_start(Some(text));
        assert_eq!(
            kept(r"C:\work\arches"),
            Some(PathBuf::from(r"C:\work\arches"))
        );
        assert_eq!(
            kept("/home/ben/arches"),
            Some(PathBuf::from("/home/ben/arches"))
        );
        assert_eq!(dialog_start(None), None);
        assert_eq!(kept(""), None);
        assert_eq!(kept("   "), None);
        let longest = format!("/{}", "a".repeat(START_MAX_BYTES - 1));
        assert_eq!(kept(&longest), Some(PathBuf::from(&longest)));
        assert_eq!(kept(&format!("{longest}a")), None);
    }

    #[test]
    fn a_share_or_a_device_never_starts_the_dialog() {
        for text in [
            r"\\host\share",
            r"\\host\share\folder",
            "//host/share",
            "//host",
            r"\\?\UNC\host\share",
            r"\\?\unc\host\share",
            r"\\.\pipe\name",
            r"\\.\C:",
            r"\\?\C:\work",
            r"\??\C:\work",
            r"  \\host\share",
        ] {
            assert_eq!(dialog_start(Some(text)), None, "{text}");
        }
    }

    #[test]
    fn a_window_showing_the_signed_in_daemon_may_ask() {
        let daemon = url("http://127.0.0.1:4711/");
        let shown = url("http://127.0.0.1:4711/board?x=1");
        assert_eq!(check_pick(Some(&shown), Some(&daemon)), Ok(()));
    }

    #[test]
    fn any_other_window_is_refused_with_the_text_of_this_command() {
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
            let error = check_pick(shown.as_ref(), known).unwrap_err();
            assert_eq!(error.code, PickCode::NotSignedIn);
            assert!(
                error.message.contains("Choosing a folder"),
                "{}",
                error.message
            );
            assert_ne!(error.message, crate::NOT_SIGNED_IN);
        }
    }

    #[test]
    fn the_page_reads_a_refusal_as_code_and_message() {
        let error = PickError::new(PickCode::InvalidFolder, "x");
        assert_eq!(
            serde_json::to_value(error).unwrap(),
            serde_json::json!({ "code": "invalid-folder", "message": "x" })
        );
    }
}
