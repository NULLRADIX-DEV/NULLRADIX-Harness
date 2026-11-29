//! Checks of the Windows installer hooks and the release bundle settings.

const HOOKS: &str = include_str!("../windows/installer-hooks.nsh");
const PROCESSES: &str = include_str!("../windows/nullradix-processes.ps1");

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
    assert!(HOOKS.contains("${NULLRADIX_PATH_ADD}"));
    assert!(HOOKS.contains("${NULLRADIX_PATH_REMOVE}"));
}

#[test]
fn every_mode_the_hooks_ask_for_exists_in_the_script() {
    let declared = PROCESSES
        .lines()
        .find(|line| line.contains("ValidateSet"))
        .unwrap();
    for line in HOOKS.lines() {
        let Some(rest) = line
            .trim()
            .strip_prefix("!insertmacro NULLRADIX_RUN_PROCESS_SCRIPT ")
        else {
            continue;
        };
        assert!(declared.contains(&format!("'{rest}'")), "{rest}");
        assert!(PROCESSES.contains(&format!("    '{rest}' {{")), "{rest}");
    }
}

#[test]
fn the_installer_files_are_ascii() {
    // NSIS and Windows PowerShell 5 read files without a BOM in the ANSI code page
    assert!(HOOKS.is_ascii());
    assert!(PROCESSES.is_ascii());
}

#[test]
fn macos_bundles_are_signed_ad_hoc() {
    let macos = &release()["bundle"]["macOS"];
    assert_eq!(macos["signingIdentity"], "-");
    let base: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
    let icons = base["bundle"]["icon"].as_array().unwrap();
    assert!(icons.iter().any(|icon| icon == "icons/icon.icns"));
}

/// A stand-in for a run supervisor, started by the test below; it only waits to be ended.
#[test]
#[ignore = "started by the installer script test as a process to find"]
fn a_stand_in_process() {
    std::thread::sleep(std::time::Duration::from_secs(120));
}

#[cfg(windows)]
mod windows {
    use std::path::Path;
    use std::process::{Child, Command, Stdio};

    use super::PROCESSES;

    fn script(dir: &Path, mode: &str) -> i32 {
        let file = dir.join("processes.ps1");
        std::fs::write(&file, PROCESSES).unwrap();
        let status = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(&file)
            .args(["-Mode", mode])
            .env("NULLRADIX_BIN_DIR", dir.join("install"))
            .status()
            .unwrap();
        status.code().unwrap()
    }

    fn stand_in(install: &Path, role: &str) -> Child {
        let program = install.join("nullradix.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
        Command::new(&program)
            .args([
                "--ignored",
                "--exact",
                "installer::a_stand_in_process",
                role,
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    }

    #[test]
    fn the_script_counts_runs_moves_their_program_aside_and_ends_them_on_uninstall() {
        let dir = tempfile::tempdir().unwrap();
        let install = dir.path().join("install");
        std::fs::create_dir(&install).unwrap();
        let mut run = stand_in(&install, "run-supervisor");
        assert_eq!(script(dir.path(), "runs"), 1);
        assert_eq!(script(dir.path(), "servers"), 0);

        assert_eq!(script(dir.path(), "update"), 0);
        assert!(
            run.try_wait().unwrap().is_none(),
            "an update keeps runs going"
        );
        assert!(!install.join("nullradix.exe").exists());
        let names: Vec<String> = std::fs::read_dir(&install)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            names
                .iter()
                .any(|name| name.starts_with("nullradix.exe.nullradix-old-")),
            "{names:?}"
        );

        assert_eq!(script(dir.path(), "uninstall"), 0);
        assert!(run.wait().is_ok());
        assert_eq!(std::fs::read_dir(&install).unwrap().count(), 0);
    }

    #[test]
    fn an_update_ends_the_daemon_but_not_a_run() {
        let dir = tempfile::tempdir().unwrap();
        let install = dir.path().join("install");
        std::fs::create_dir(&install).unwrap();
        let mut daemon = stand_in(&install, "serve");
        assert_eq!(script(dir.path(), "servers"), 1);
        assert_eq!(script(dir.path(), "runs"), 0);
        assert_eq!(script(dir.path(), "update"), 0);
        assert!(daemon.wait().is_ok());
        assert_eq!(script(dir.path(), "servers"), 0);
    }
}
