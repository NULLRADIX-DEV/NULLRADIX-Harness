//! `nullradix://` links: from a start of the app, a second start or the system while it runs.

use tauri::AppHandle;
use tauri_plugin_deep_link::DeepLinkExt;

use crate::nav;

/// Opens the page of a link, or just brings the window up without one.
fn arrived(app: &AppHandle, page: Option<String>) {
    match page {
        Some(page) => crate::open_page(app, &page),
        None => crate::show(app),
    }
}

/// A second start hands over its arguments; its links arrive as link events.
pub(crate) fn second_start(app: &AppHandle, args: &[String]) {
    if nav::link_in_args(args).is_none() {
        crate::show(app);
    }
}

/// Follows links while the app runs and the one it was started with.
pub(crate) fn listen(app: &AppHandle) {
    // an AppImage has no installer to register the scheme
    #[cfg(target_os = "linux")]
    if std::env::var_os("APPIMAGE").is_some()
        && let Err(error) = app.deep_link().register_all()
    {
        eprintln!("cannot register nullradix:// links: {error}");
    }
    let handle = app.clone();
    app.deep_link().on_open_url(move |event| {
        let links: Vec<String> = event.urls().iter().map(ToString::to_string).collect();
        arrived(&handle, nav::link_in_args(&links));
    });
    match app.deep_link().get_current() {
        Ok(Some(urls)) => {
            let links: Vec<String> = urls.iter().map(ToString::to_string).collect();
            if let Some(page) = nav::link_in_args(&links) {
                crate::open_page(app, &page);
            }
        }
        Ok(None) => {}
        Err(error) => eprintln!("cannot read the link of this start: {error}"),
    }
}

#[cfg(test)]
mod tests {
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
