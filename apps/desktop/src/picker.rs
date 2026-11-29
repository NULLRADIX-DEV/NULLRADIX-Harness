//! The folder dialog the web UI asks for: one command, granted to the signed-in daemon alone.

use std::path::PathBuf;
use std::sync::Arc;

use nullradix_domain::{PathTarget, classify_path};
use serde::Serialize;
use tauri::ipc::CapabilityBuilder;
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::DialogExt;
use tokio::sync::oneshot;
use url::Url;

use crate::{ConfirmTarget, MAIN, Shell, confirm_target};

/// The longest start folder the page may name.
const START_MAX_BYTES: usize = 1024;

/// The permission `build.rs` generates for the command.
const PERMISSION: &str = "allow-pick-folder";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum PickCode {
    NotSignedIn,
    InvalidFolder,
    DialogClosed,
}

/// What the page reads from a refused command; Tauri's own refusals arrive as plain text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PickError {
    code: PickCode,
    message: &'static str,
}

impl PickError {
    const fn new(code: PickCode, message: &'static str) -> Self {
        Self { code, message }
    }
}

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

/// The folder the dialog opens in: a local path of sane length, never a share or a device.
///
/// The dialog would reach out to a share, and Windows sends the login hash with it.
fn dialog_start(start: Option<&str>) -> Option<PathBuf> {
    let text = start?;
    let usable = !text.trim().is_empty()
        && text.len() <= START_MAX_BYTES
        && classify_path(text) == PathTarget::Local;
    usable.then(|| PathBuf::from(text))
}

/// A name for the capability of one daemon origin.
fn capability_id(origin: &Url) -> String {
    let slug: String = origin
        .origin()
        .ascii_serialization()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    format!("folder-picker-{slug}")
}

/// Lets the main window ask for a folder while it shows exactly this daemon.
fn folder_capability(origin: &Url) -> CapabilityBuilder {
    CapabilityBuilder::new(capability_id(origin))
        .local(false)
        .window(MAIN)
        .remote(format!("{}/*", origin.origin().ascii_serialization()))
        .permission(PERMISSION)
}

/// Grants the folder dialog to the daemon the window is signed in to, once per origin.
pub(crate) fn grant(app: &AppHandle, shell: &Shell, origin: &Url) {
    let id = capability_id(origin);
    if !shell.first_grant(&id) {
        return;
    }
    if let Err(error) = app.add_capability(folder_capability(origin)) {
        shell.revoke_grant(&id);
        eprintln!("the folder dialog stays off for {origin}: {error}");
    }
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
    use tauri::ipc::RuntimeCapability;
    use tauri::utils::acl::capability::CapabilityFile;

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

    #[test]
    fn the_capability_names_the_main_window_and_the_signed_in_origin_only() {
        let origin = url("http://127.0.0.1:4711/board?x=1");
        let CapabilityFile::Capability(capability) = folder_capability(&origin).build() else {
            panic!("a builder makes one capability");
        };
        let json = serde_json::to_value(&capability).unwrap();
        assert_eq!(json["identifier"], "folder-picker-http---127-0-0-1-4711");
        assert_eq!(json["local"], false);
        assert_eq!(json["windows"], serde_json::json!(["main"]));
        assert_eq!(
            json["remote"]["urls"],
            serde_json::json!(["http://127.0.0.1:4711/*"])
        );
        assert_eq!(
            json["permissions"],
            serde_json::json!(["allow-pick-folder"])
        );
    }

    #[test]
    fn another_origin_gets_a_capability_of_its_own() {
        let first = capability_id(&url("http://127.0.0.1:4711/"));
        assert_ne!(first, capability_id(&url("http://127.0.0.1:4712/")));
        assert_ne!(first, capability_id(&url("http://[::1]:4711/")));
        assert_eq!(first, capability_id(&url("http://127.0.0.1:4711/other")));
    }

    #[test]
    fn the_permission_of_the_capability_is_the_one_the_build_generates() {
        let text = include_str!("../permissions/autogenerated/pick_folder.toml");
        let manifest: toml::Table = text.parse().unwrap();
        let allow = manifest["permission"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["identifier"].as_str() == Some(PERMISSION))
            .unwrap();
        let commands: Vec<&str> = allow["commands"]["allow"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(toml::Value::as_str)
            .collect();
        assert_eq!(commands, ["pick_folder"]);
    }
}
