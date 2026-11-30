//! `nullradix://` links: from a start of the app, a second start or the system while it runs.

use tauri::AppHandle;
use tauri_plugin_deep_link::DeepLinkExt;

use crate::{launch, nav};

/// Opens the page of a link, or just brings the window up without one.
fn arrived(app: &AppHandle, page: Option<String>) {
    match page {
        Some(page) => crate::open_page(app, &page),
        None => crate::show(app),
    }
}

/// What a second start of the app asks the running one for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SecondStart {
    /// The page of its link.
    Link(String),
    /// A login entry starting again; the window stays as it is.
    Hidden,
    Show,
}

/// Reads the arguments of a second start, its program first.
pub(crate) fn second_start_wants(args: &[String]) -> SecondStart {
    let args: Vec<String> = launch::trusted_args(args.get(1..).unwrap_or_default())
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    if let Some(page) = nav::link_in_args(&args) {
        SecondStart::Link(page)
    } else if args.iter().any(|arg| arg == crate::HIDDEN) {
        SecondStart::Hidden
    } else {
        SecondStart::Show
    }
}

/// A second start hands over its arguments.
pub(crate) fn second_start(app: &AppHandle, args: &[String]) {
    match second_start_wants(args) {
        SecondStart::Link(page) => crate::open_page(app, &page),
        SecondStart::Hidden => {}
        SecondStart::Show => crate::show(app),
    }
}

/// Follows links while the app runs and the one it was started with.
pub(crate) fn listen(app: &AppHandle) {
    // an AppImage has no installer to register the scheme
    #[cfg(target_os = "linux")]
    if std::env::var_os("APPIMAGE").is_some()
        && let Err(error) = app.deep_link().register_all()
    {
        crate::report_problem(&format!("cannot register nullradix:// links: {error}"));
    }
    let handle = app.clone();
    app.deep_link().on_open_url(move |event| {
        let links: Vec<String> = event.urls().iter().map(ToString::to_string).collect();
        arrived(&handle, nav::link_in_args(&links));
    });
    if let Some(page) = start_link(app) {
        crate::open_page(app, &page);
    }
}

/// The link this start came with: an argument checked like every start argument.
#[cfg(not(target_os = "macos"))]
fn start_link(_app: &AppHandle) -> Option<String> {
    let args: Vec<String> = launch::start_args()
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    nav::link_in_args(&args)
}

/// The link this start came with: macOS hands it over as an event, never as an argument.
#[cfg(target_os = "macos")]
fn start_link(app: &AppHandle) -> Option<String> {
    match app.deep_link().get_current() {
        Ok(urls) => {
            let links: Vec<String> = urls.iter().flatten().map(ToString::to_string).collect();
            nav::link_in_args(&links)
        }
        Err(error) => {
            crate::report_problem(&format!("cannot read the link of this start: {error}"));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| (*arg).to_owned()).collect()
    }

    #[test]
    fn a_second_start_shows_the_window_unless_it_is_a_login_or_brings_a_link() {
        assert_eq!(
            second_start_wants(&args(&["nullradix-desktop"])),
            SecondStart::Show
        );
        assert_eq!(
            second_start_wants(&args(&[
                "nullradix-desktop",
                "--hidden",
                "--profile",
                "release"
            ])),
            SecondStart::Hidden
        );
        assert_eq!(
            second_start_wants(&args(&["nullradix-desktop", "nullradix://ticket/ARC-1"])),
            SecondStart::Link(String::from("/open/ticket/ARC-1"))
        );
    }

    #[test]
    fn a_link_with_flags_beside_it_counts_for_nothing() {
        // `"exe" "%1"` with `nullradix://ticket/ARC-1" --home \\host\share "` as the link
        let injected = args(&[
            "nullradix-desktop",
            "nullradix://ticket/ARC-1",
            "--home",
            r"\\host\share",
        ]);
        assert_eq!(second_start_wants(&injected), SecondStart::Show);
        assert_eq!(
            launch::trusted_args(&injected[1..]),
            Vec::<std::ffi::OsString>::new()
        );
        for flag in ["--profile", "--hidden"] {
            let beside = [String::from("NULLRADIX://ticket/ARC-1"), String::from(flag)];
            assert_eq!(
                launch::trusted_args(&beside),
                Vec::<std::ffi::OsString>::new(),
                "{flag}"
            );
        }
        let alone = [String::from("nullradix://ticket/ARC-1")];
        assert_eq!(launch::trusted_args(&alone).len(), 1);
        let flags = ["--hidden", "--profile", "dev"].map(String::from);
        assert_eq!(launch::trusted_args(&flags).len(), 3);
    }

    #[test]
    fn the_installers_register_the_scheme() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(
            config["plugins"]["deep-link"]["desktop"]["schemes"],
            serde_json::json!(["nullradix"])
        );
    }
}
