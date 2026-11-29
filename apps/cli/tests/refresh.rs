#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

mod common;

use common::Daemon;

const WAIT: Duration = Duration::from_secs(30);
const PROGRAM: &str = if cfg!(windows) {
    "nullradix.exe"
} else {
    "nullradix"
};

fn marketplace(home: &Path) -> PathBuf {
    home.join("data").join("plugin")
}

/// The plugin of the dev profile as an older program left it, with its copy of the program.
fn stage_older(home: &Path, recorded: &str) -> PathBuf {
    let root = marketplace(home);
    let plugin = root.join("nullradix-dev");
    fs::create_dir_all(plugin.join(".claude-plugin")).unwrap();
    fs::create_dir_all(plugin.join("bin")).unwrap();
    fs::write(plugin.join(".claude-plugin/plugin.json"), "{}").unwrap();
    fs::write(
        root.join(".nullradix-stage.json"),
        format!(r#"{{"hash":1,"version":"0.0.1","binary":"{recorded}"}}"#),
    )
    .unwrap();
    let copy = plugin.join("bin").join(PROGRAM);
    fs::write(&copy, b"stale program").unwrap();
    copy
}

/// A `claude` that answers every call with success; the refresh probes it first.
fn fake_claude(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    if cfg!(windows) {
        fs::write(
            dir.join("claude.cmd"),
            "@echo off
echo 2.0.0
",
        )
        .unwrap();
    } else {
        let script = dir.join("claude");
        fs::write(
            &script,
            "#!/bin/sh
echo 2.0.0
",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
}

fn wait_until(what: &str, ready: impl Fn() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !ready() {
        assert!(Instant::now() < deadline, "{what}");
        thread::sleep(Duration::from_millis(50));
    }
}

fn logged(home: &Path, text: &str) -> bool {
    let Ok(entries) = fs::read_dir(home.join("logs")) else {
        return false;
    };
    entries
        .flatten()
        .any(|entry| fs::read_to_string(entry.path()).is_ok_and(|log| log.contains(text)))
}

#[test]
fn a_daemon_of_a_newer_version_refreshes_the_copy_an_older_one_staged() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let copy = stage_older(&home, "0.0.1");
    let this_program = fs::read(env!("CARGO_BIN_EXE_nullradix")).unwrap();
    let tools = temp.path().join("tools");
    fake_claude(&tools);

    let _daemon = Daemon::start_with_path_first(&home, &tools);

    let state_file = marketplace(&home).join(".nullradix-stage.json");
    // the state is written last
    wait_until("the staged plugin was never refreshed", || {
        fs::read_to_string(&state_file).is_ok_and(|text| text.contains(env!("CARGO_PKG_VERSION")))
    });
    assert_eq!(fs::read(&copy).unwrap(), this_program);
    let state: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&state_file).unwrap()).unwrap();
    assert_eq!(state["binary"], env!("CARGO_PKG_VERSION"));
    assert_ne!(state["version"], "0.0.1");
    let manifest =
        fs::read_to_string(marketplace(&home).join("nullradix-dev/.claude-plugin/plugin.json"))
            .unwrap();
    assert!(manifest.contains("nullradix-dev"), "{manifest}");
}

#[test]
fn a_daemon_never_replaces_a_copy_a_newer_program_staged() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let copy = stage_older(&home, "99.0.0");

    let _daemon = Daemon::start(&home);

    wait_until("the daemon never looked at the plugin", || {
        logged(&home, "comes from a newer program")
    });
    assert_eq!(fs::read(&copy).unwrap(), b"stale program");
    let state = fs::read_to_string(marketplace(&home).join(".nullradix-stage.json")).unwrap();
    assert!(state.contains("99.0.0"), "{state}");
}
