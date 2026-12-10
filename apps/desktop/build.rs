fn main() {
    // the page of the daemon may call these commands and no others
    let manifest = tauri_build::AppManifest::new().commands(&[
        "pick_folder",
        "open_worktree",
        "open_doc",
        "update_notice",
        "install_update",
        "dismiss_update",
        "dismiss_whats_new",
    ]);
    if let Err(error) =
        tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
    {
        eprintln!("{error:#}");
        std::process::exit(1);
    }
}
