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
