//! Checks of the Windows installer hooks and the release bundle settings.

const HOOKS: &str = include_str!("../windows/installer-hooks.nsh");
const SCRIPT: &str = include_str!("../windows/nullradix-installer.ps1");

fn release() -> serde_json::Value {
    serde_json::from_str(include_str!("../tauri.release.conf.json")).unwrap()
}

#[test]
fn the_installer_uses_the_hooks_and_installs_for_the_user() {
    let nsis = &release()["bundle"]["windows"]["nsis"];
    assert_eq!(nsis["installerHooks"], "windows/installer-hooks.nsh");
    // the hooks write below HKCU and the user PATH
    assert_eq!(nsis["installMode"], "currentUser");
}

#[test]
fn the_hooks_cover_install_update_and_uninstall() {
    for hook in [
        "!macro NSIS_HOOK_PREINSTALL",
        "!macro NSIS_HOOK_POSTINSTALL",
        "!macro NSIS_HOOK_PREUNINSTALL",
        "!macro NSIS_HOOK_POSTUNINSTALL",
        "Function NullradixWelcomeLeave",
        "Function .onInstFailed",
    ] {
        assert!(HOOKS.contains(hook), "{hook}");
    }
}

/// The modes the hooks run, in the order they appear.
fn modes_used() -> Vec<&'static str> {
    HOOKS
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            line.strip_prefix("!insertmacro NULLRADIX_RUN_SCRIPT ")
                .or_else(|| line.strip_prefix("!insertmacro NULLRADIX_STEP "))
                .and_then(|rest| rest.split_whitespace().next())
                .filter(|mode| !mode.starts_with('$'))
        })
        .collect()
}

#[test]
fn every_mode_the_hooks_run_exists_in_the_script() {
    let declared = SCRIPT
        .lines()
        .find(|line| line.contains("ValidateSet"))
        .unwrap();
    let used = modes_used();
    for mode in [
        "install",
        "update",
        "runs",
        "servers",
        "uninstall",
        "path-add",
        "path-remove",
    ] {
        assert!(used.contains(&mode), "the hooks never run {mode}");
    }
    for mode in used {
        assert!(declared.contains(&format!("'{mode}'")), "{mode}");
        assert!(SCRIPT.contains(&format!("'{mode}' {{")), "{mode}");
    }
}

#[test]
fn every_step_that_changes_something_reports_its_result() {
    for line in HOOKS.lines().map(str::trim) {
        let Some(mode) = line.strip_prefix("!insertmacro NULLRADIX_RUN_SCRIPT ") else {
            continue;
        };
        // only counts run bare; their caller reads the number in $0
        assert!(
            ["runs", "servers", "${MODE}"].contains(&mode),
            "{mode} runs without a check"
        );
    }
    assert!(HOOKS.contains("StrCmp $0 0 +2"));
}

/// Width and height of a bitmap from its header.
fn bitmap_size(bytes: &[u8]) -> (u32, u32) {
    assert_eq!(&bytes[..2], b"BM");
    let number = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    (number(18), number(22))
}

#[test]
fn the_installer_carries_the_images_and_icon_of_legacy() {
    let nsis = &release()["bundle"]["windows"]["nsis"];
    assert_eq!(nsis["installerIcon"], "icons/icon.ico");
    assert_eq!(nsis["headerImage"], "windows/installer-header.bmp");
    assert_eq!(nsis["sidebarImage"], "windows/installer-sidebar.bmp");
    // the sizes the NSIS pages draw without scaling
    assert_eq!(
        bitmap_size(include_bytes!("../windows/installer-header.bmp")),
        (150, 57)
    );
    assert_eq!(
        bitmap_size(include_bytes!("../windows/installer-sidebar.bmp")),
        (164, 314)
    );
}

#[test]
fn the_uninstaller_removes_the_toast_sender_of_the_release_only() {
    let uninstall = HOOKS
        .split("!macro NSIS_HOOK_POSTUNINSTALL")
        .nth(1)
        .and_then(|rest| rest.split("!macroend").next())
        .unwrap();
    let key = r#"DeleteRegKey HKCU "Software\Classes\AppUserModelId\NULLRADIX.Notifications""#;
    let delete = uninstall.find(key).unwrap();
    // an update, in either form the pre-uninstall hook knows, keeps the sender
    for guard in [
        "StrCmp $UpdateMode 1 nullradix_sender_kept",
        "StrCmp $EXEDIR $INSTDIR nullradix_sender_kept",
    ] {
        let at = uninstall.find(guard).unwrap_or(usize::MAX);
        assert!(at < delete, "{guard} must come before the delete");
    }
    assert!(
        uninstall.contains("\n  nullradix_sender_kept:\n"),
        "{uninstall}"
    );
    // the dev sender belongs to no install and is never touched
    assert!(!HOOKS.contains("NULLRADIX.Notifications.Dev"));
}

#[test]
fn the_installer_files_are_ascii() {
    // NSIS and Windows PowerShell 5 read files without a BOM in the ANSI code page
    assert!(HOOKS.is_ascii());
    assert!(SCRIPT.is_ascii());
}

#[test]
fn macos_bundles_are_signed_ad_hoc() {
    let macos = &release()["bundle"]["macOS"];
    assert_eq!(macos["signingIdentity"], "-");
    let base: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
    let icons = base["bundle"]["icon"].as_array().unwrap();
    assert!(icons.iter().any(|icon| icon == "icons/icon.icns"));
}
