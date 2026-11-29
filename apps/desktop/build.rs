fn main() {
    // the page of the daemon may ask for a folder and open a worktree, nothing else
    let manifest = tauri_build::AppManifest::new().commands(&["pick_folder", "open_worktree"]);
    if let Err(error) =
        tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
    {
        eprintln!("{error:#}");
        std::process::exit(1);
    }
}
