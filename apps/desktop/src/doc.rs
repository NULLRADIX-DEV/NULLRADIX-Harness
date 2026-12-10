//! Opens a document of a board in VS Code or shows it in the file manager.

use std::path::PathBuf;
use std::sync::Arc;

use nullradix_api::{DocListDto, DocSourceStateDto};
use nullradix_domain::{Board, DocPath, Id, Project};
use serde::Serialize;
use url::Url;

use crate::bridge::Refusal;
use crate::launch::{self, Setup};
use crate::local_path::{LocalPathError, local_file_below};
use crate::worktree::vscode_url;
use crate::{ConfirmTarget, Shell, confirm_target};

/// Where the document opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Code,
    Folder,
}

impl Place {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "code" => Some(Self::Code),
            "folder" => Some(Self::Folder),
            _ => None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
enum OpenError {
    #[error("Unknown place to open the document in.")]
    Place,
    #[error("Not a project id.")]
    Project,
    #[error("Not a board id.")]
    Board,
    #[error("The path is not a document of a board.")]
    Path,
    #[error("The daemon does not run.")]
    NoDaemon,
    #[error("Cannot reach the daemon: {0}")]
    Daemon(String),
    #[error("Cannot read the documents of the board: {0}")]
    Listing(String),
    #[error("The board has no repository.")]
    NoRepository,
    #[error("The board has no checkout on this machine.")]
    NoCheckout,
    #[error("The checkout folder of the board is gone: {0}")]
    CheckoutGone(String),
    #[error("The document is not on this board.")]
    NotOnBoard,
    #[error(transparent)]
    Local(#[from] LocalPathError),
    #[error("Cannot open the document: {0}")]
    Open(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum DocCode {
    NotSignedIn,
    NotOpened,
}

/// What the page asked for, read and bounded before the daemon is asked anything.
#[derive(Debug)]
struct Request {
    project: Id<Project>,
    board: Id<Board>,
    path: DocPath,
    place: Place,
}

impl Request {
    fn parse(project: &str, board: &str, path: &str, place: &str) -> Result<Self, OpenError> {
        Ok(Self {
            place: Place::parse(place).ok_or(OpenError::Place)?,
            project: project.parse().map_err(|_| OpenError::Project)?,
            board: board.parse().map_err(|_| OpenError::Board)?,
            path: DocPath::parse(path).map_err(|_| OpenError::Path)?,
        })
    }
}

/// What to start; only a request that passed every check becomes one.
#[derive(Debug, PartialEq, Eq)]
enum Opening {
    Code(Url),
    Reveal(PathBuf),
}

/// Only a window still showing the signed-in daemon may open a document.
fn check_open(shown: Option<&Url>, daemon: Option<&Url>) -> Result<(), Refusal<DocCode>> {
    match confirm_target(shown, daemon) {
        ConfirmTarget::Deliver => Ok(()),
        ConfirmTarget::NotSignedIn => Err(Refusal::new(
            DocCode::NotSignedIn,
            "Opening a document works only in the window signed in to the daemon. \
             Choose Reconnect in the tray menu and try again.",
        )),
    }
}

/// Opens a document of a board; the page names board and path, the daemon the checkout.
#[tauri::command]
pub(crate) async fn open_doc(
    webview: tauri::Webview,
    shell: tauri::State<'_, Arc<Shell>>,
    project: String,
    board: String,
    path: String,
    target: String,
) -> Result<(), Refusal<DocCode>> {
    check_open(webview.url().ok().as_ref(), shell.daemon().as_ref())?;
    let not_opened =
        |error: &dyn std::fmt::Display| Refusal::new(DocCode::NotOpened, error.to_string());
    let request = Request::parse(&project, &board, &path, &target).map_err(|e| not_opened(&e))?;
    tauri::async_runtime::spawn_blocking(move || open(&request))
        .await
        .map_err(|error| not_opened(&error))?
        .map_err(|error| not_opened(&error))
}

fn open(request: &Request) -> Result<(), OpenError> {
    let opening = plan(&listing_of(request)?, request)?;
    let started = match opening {
        Opening::Code(url) => nullradix_os::open_url(url.as_str()),
        Opening::Reveal(file) => nullradix_os::reveal_file(&file),
    };
    started.map_err(|error| OpenError::Open(error.to_string()))
}

/// Asks the daemon for the documents of the board; the page names no path of the checkout.
fn listing_of(request: &Request) -> Result<DocListDto, OpenError> {
    let client = Setup::from_env()
        .and_then(|setup| launch::running_client(&setup))
        .map_err(|error| OpenError::Daemon(error.to_string()))?
        .ok_or(OpenError::NoDaemon)?;
    client
        .docs(request.project.as_uuid(), request.board.as_uuid())
        .map_err(|error| OpenError::Listing(error.to_string()))
}

/// The document as a file of the checkout on this machine, and what opens it.
fn plan(listing: &DocListDto, request: &Request) -> Result<Opening, OpenError> {
    let root = match (&listing.source.state, &listing.source.root) {
        (DocSourceStateDto::Ready, Some(root)) => root,
        (DocSourceStateDto::NoRepository, _) => return Err(OpenError::NoRepository),
        (DocSourceStateDto::CheckoutGone, root) => {
            return Err(OpenError::CheckoutGone(root.clone().unwrap_or_default()));
        }
        (DocSourceStateDto::Ready | DocSourceStateDto::NoCheckout, _) => {
            return Err(OpenError::NoCheckout);
        }
    };
    let path = request.path.as_str();
    if !listing.items.iter().any(|item| item.path == path) {
        return Err(OpenError::NotOnBoard);
    }
    let file = local_file_below(root, path)?;
    match request.place {
        Place::Code => vscode_url(&file)
            .map(Opening::Code)
            .map_err(|error| OpenError::Open(error.to_string())),
        Place::Folder => Ok(Opening::Reveal(PathBuf::from(file))),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::json;

    use super::*;

    const PROJECT: &str = "019ae1a0-0000-7000-8000-000000000001";
    const BOARD: &str = "019ae1a0-0000-7000-8000-000000000002";
    const SPEC: &str = "docs/superpowers/specs/2026-12-01-login-design.md";

    fn request(path: &str, place: &str) -> Request {
        Request::parse(PROJECT, BOARD, path, place).unwrap()
    }

    fn listing(state: &str, root: Option<&str>, paths: &[&str]) -> DocListDto {
        let items: Vec<_> = paths
            .iter()
            .map(|path| {
                json!({
                    "path": path, "title": "T", "group": "spec", "editable": true,
                    "date": null, "topic": "t", "modifiedAt": 1, "size": 1,
                    "tooLarge": false, "specNames": [],
                })
            })
            .collect();
        serde_json::from_value(json!({
            "source": { "state": state, "root": root, "repositoryName": "r" },
            "items": items,
            "truncated": false,
        }))
        .unwrap()
    }

    /// A checkout holding the spec; the root as text.
    fn checkout() -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("docs/superpowers/specs");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("2026-12-01-login-design.md"), "# Login\n").unwrap();
        let root = dir.path().to_string_lossy().into_owned();
        (dir, root)
    }

    #[test]
    fn only_a_window_showing_the_signed_in_daemon_may_open_a_document() {
        let daemon = Url::parse("http://127.0.0.1:4711/").unwrap();
        let docs = Url::parse("http://127.0.0.1:4711/docs").unwrap();
        assert_eq!(check_open(Some(&docs), Some(&daemon)), Ok(()));
        let other = Url::parse("http://127.0.0.1:4712/docs").unwrap();
        for (shown, known) in [
            (Some(&other), Some(&daemon)),
            (Some(&docs), None),
            (None, Some(&daemon)),
        ] {
            let refusal = check_open(shown, known).unwrap_err();
            assert_eq!(refusal.code, DocCode::NotSignedIn);
            assert!(refusal.message.starts_with("Opening a document"));
        }
    }

    #[test]
    fn only_the_two_places_are_known() {
        assert_eq!(Place::parse("code"), Some(Place::Code));
        assert_eq!(Place::parse("folder"), Some(Place::Folder));
        for text in ["", "Code", "terminal", "folder ", "explorer"] {
            assert_eq!(Place::parse(text), None, "{text}");
            let refused = Request::parse(PROJECT, BOARD, SPEC, text);
            assert!(matches!(refused, Err(OpenError::Place)), "{text}");
        }
    }

    #[test]
    fn ids_the_page_made_up_never_reach_the_daemon() {
        for text in [
            "",
            "ARC",
            "../projects",
            "019ae1a0-0000-7000-8000-00000000000z",
        ] {
            let project = Request::parse(text, BOARD, SPEC, "code");
            assert!(matches!(project, Err(OpenError::Project)), "{text}");
            let board = Request::parse(PROJECT, text, SPEC, "code");
            assert!(matches!(board, Err(OpenError::Board)), "{text}");
        }
    }

    #[test]
    fn a_path_outside_the_allow_list_is_refused_before_the_daemon_is_asked() {
        for path in [
            "",
            "../secret.md",
            "docs/superpowers/specs/../../../secret.md",
            "/etc/passwd",
            r"docs\adr\a.md",
            "C:/work/a.md",
            "docs/superpowers/specs/notes.txt",
            "docs/superpowers/specs/sub/x.md",
            "README.md",
            ".git/config",
        ] {
            let refused = Request::parse(PROJECT, BOARD, path, "code");
            assert!(matches!(refused, Err(OpenError::Path)), "{path}");
        }
        assert!(Request::parse(PROJECT, BOARD, "GLOSSARY.md", "folder").is_ok());
    }

    #[test]
    fn a_listed_document_opens_in_code_or_the_file_manager() {
        let (_dir, root) = checkout();
        let list = listing("ready", Some(&root), &[SPEC]);
        let file = PathBuf::from(local_file_below(&root, SPEC).unwrap());
        assert!(file.is_file());
        assert_eq!(
            plan(&list, &request(SPEC, "folder")).unwrap(),
            Opening::Reveal(file.clone())
        );
        let Opening::Code(url) = plan(&list, &request(SPEC, "code")).unwrap() else {
            panic!("code opens a vscode address");
        };
        assert_eq!(url, vscode_url(&file.to_string_lossy()).unwrap());
        assert_eq!(url.scheme(), "vscode");
    }

    #[test]
    fn a_document_the_board_does_not_list_is_refused_although_the_file_exists() {
        let (_dir, root) = checkout();
        let list = listing("ready", Some(&root), &["GLOSSARY.md"]);
        for place in ["code", "folder"] {
            let refused = plan(&list, &request(SPEC, place));
            assert!(matches!(refused, Err(OpenError::NotOnBoard)), "{place}");
        }
        assert_eq!(
            OpenError::NotOnBoard.to_string(),
            "The document is not on this board."
        );
    }

    #[test]
    fn a_board_without_a_usable_checkout_opens_nothing() {
        let (_dir, root) = checkout();
        let refused = plan(&listing("no-repository", None, &[]), &request(SPEC, "code"));
        assert!(matches!(refused, Err(OpenError::NoRepository)));
        let refused = plan(&listing("no-checkout", None, &[]), &request(SPEC, "code"));
        let Err(refusal @ OpenError::NoCheckout) = refused else {
            panic!("no checkout is refused");
        };
        assert_eq!(
            refusal.to_string(),
            "The board has no checkout on this machine."
        );
        let refused = plan(
            &listing("checkout-gone", Some(&root), &[SPEC]),
            &request(SPEC, "code"),
        );
        assert!(matches!(refused, Err(OpenError::CheckoutGone(gone)) if gone == root));
        // a ready board that names no folder has nothing to open either
        let refused = plan(&listing("ready", None, &[SPEC]), &request(SPEC, "code"));
        assert!(matches!(refused, Err(OpenError::NoCheckout)));
    }

    #[test]
    fn a_checkout_on_a_share_is_refused_before_any_file_call() {
        for root in [
            "//host/share/x",
            r"\\host\share\x",
            r"\\?\UNC\host\share\x",
            "repo",
        ] {
            let list = listing("ready", Some(root), &[SPEC]);
            let refused = plan(&list, &request(SPEC, "code"));
            assert!(matches!(refused, Err(OpenError::Local(_))), "{root}");
        }
    }

    #[test]
    fn a_listed_document_that_is_gone_is_refused() {
        let (dir, root) = checkout();
        let list = listing("ready", Some(&root), &[SPEC, "docs/adr/0001-a.md"]);
        fs::remove_file(dir.path().join(SPEC)).unwrap();
        for path in [SPEC, "docs/adr/0001-a.md"] {
            let refused = plan(&list, &request(path, "folder"));
            assert!(matches!(refused, Err(OpenError::Local(_))), "{path}");
        }
    }

    #[test]
    fn a_folder_is_no_document() {
        let (dir, root) = checkout();
        fs::create_dir_all(dir.path().join("docs/adr/0001-a.md")).unwrap();
        let list = listing("ready", Some(&root), &["docs/adr/0001-a.md"]);
        let refused = plan(&list, &request("docs/adr/0001-a.md", "code"));
        assert!(matches!(refused, Err(OpenError::Local(_))));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_file_outside_the_checkout_is_never_opened() {
        let (dir, root) = checkout();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("secret.md"), "# Secret\n").unwrap();
        fs::create_dir_all(dir.path().join("docs/adr")).unwrap();
        std::os::unix::fs::symlink(
            outside.path().join("secret.md"),
            dir.path().join("docs/adr/0001-a.md"),
        )
        .unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("docs/clarification")).unwrap();
        let list = listing(
            "ready",
            Some(&root),
            &["docs/adr/0001-a.md", "docs/clarification/secret.md"],
        );
        for path in ["docs/adr/0001-a.md", "docs/clarification/secret.md"] {
            for place in ["code", "folder"] {
                let refused = plan(&list, &request(path, place));
                assert!(
                    matches!(refused, Err(OpenError::Local(_))),
                    "{path} {place}"
                );
            }
        }
    }
}
