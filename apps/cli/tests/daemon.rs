#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Output;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

mod common;

use common::{Daemon, local_client, nullradix};

fn status(home: &Path) -> Output {
    nullradix(home).arg("status").output().unwrap()
}

#[test]
fn status_follows_the_daemon_and_only_one_daemon_runs_per_profile() {
    let home = nullradix_testkit::tempdir();
    let before = status(home.path());
    assert!(!before.status.success());
    assert!(String::from_utf8_lossy(&before.stdout).contains("not running"));

    let daemon = Daemon::start(home.path());
    let running = status(home.path());
    assert!(running.status.success());
    assert!(String::from_utf8_lossy(&running.stdout).contains("is running"));

    let second = nullradix(home.path())
        .args(["serve", "--port", "0"])
        .output()
        .unwrap();
    assert!(!second.status.success());
    assert!(String::from_utf8_lossy(&second.stderr).contains("already running"));

    drop(daemon);
    let after = status(home.path());
    assert!(!after.status.success());
    assert!(String::from_utf8_lossy(&after.stdout).contains("stale"));
}

#[test]
fn the_daemon_refuses_to_listen_beyond_loopback() {
    let home = nullradix_testkit::tempdir();
    let output = nullradix(home.path())
        .args(["serve", "--bind", "0.0.0.0", "--port", "0"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("refusing to listen"));
}

fn run(home: &Path, args: &[&str]) -> Output {
    nullradix(home).args(args).output().unwrap()
}

#[test]
fn manages_projects_through_the_daemon() {
    let home = nullradix_testkit::tempdir();
    let _daemon = Daemon::start(home.path());

    let created = run(home.path(), &["project", "create", "ARC", "Arches"]);
    assert!(created.status.success(), "{created:?}");

    let listed = run(home.path(), &["project", "list", "--json"]);
    let projects: serde_json::Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(projects[0]["key"], "ARC");
    assert_eq!(projects[0]["name"], "Arches");

    let renamed = run(home.path(), &["project", "rename", "ARC", "Arches 2"]);
    assert!(renamed.status.success(), "{renamed:?}");
    let table = run(home.path(), &["project", "list"]);
    assert!(String::from_utf8_lossy(&table.stdout).contains("Arches 2"));

    let taken = run(home.path(), &["project", "create", "arc", "Lower"]);
    assert!(!taken.status.success());
    assert!(String::from_utf8_lossy(&taken.stderr).contains("project-exists"));

    let deleted = run(home.path(), &["project", "delete", "ARC"]);
    assert!(deleted.status.success(), "{deleted:?}");
    let missing = run(home.path(), &["project", "delete", "ARC"]);
    assert!(!missing.status.success());
}

fn shell(script: &str) -> Vec<&str> {
    if cfg!(windows) {
        vec!["cmd", "/C", script]
    } else {
        vec!["sh", "-c", script]
    }
}

fn start_run(home: &Path, extra: &[&str], script: &str) -> Output {
    let mut args = vec!["run", "start"];
    args.extend_from_slice(extra);
    args.push("--");
    args.extend(shell(script));
    run(home, &args)
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

const LONG: &str = if cfg!(windows) {
    "ping -n 30 127.0.0.1 > NUL"
} else {
    "sleep 30"
};

#[test]
fn runs_commands_and_exits_like_them() {
    let home = nullradix_testkit::tempdir();
    let _daemon = Daemon::start(home.path());

    let script = if cfg!(windows) {
        "echo hello& exit 3"
    } else {
        "echo hello; exit 3"
    };
    let started = start_run(home.path(), &["--label", "greet"], script);
    assert_eq!(started.status.code(), Some(3), "{started:?}");
    assert_eq!(stdout(&started).trim(), "hello");

    let listed = run(home.path(), &["run", "list", "--json"]);
    let runs: serde_json::Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(runs[0]["label"], "greet");
    assert_eq!(runs[0]["status"], "failed");
    assert_eq!(runs[0]["exitCode"], 3);

    let id = runs[0]["id"].as_str().unwrap();
    let logs = run(home.path(), &["run", "logs", id]);
    assert!(logs.status.success(), "{logs:?}");
    assert_eq!(stdout(&logs).trim(), "hello");

    let missing = run(
        home.path(),
        &["run", "start", "--", "nullradix-no-such-program"],
    );
    assert!(!missing.status.success());
    assert!(
        stderr(&missing).contains("nullradix-no-such-program"),
        "{missing:?}"
    );
}

#[test]
fn cancels_runs_and_stops_them_at_the_timeout() {
    let home = nullradix_testkit::tempdir();
    let _daemon = Daemon::start(home.path());

    let detached = start_run(home.path(), &["--detach"], LONG);
    assert!(detached.status.success(), "{detached:?}");
    let id = stdout(&detached).trim().to_owned();
    let cancel = run(home.path(), &["run", "cancel", &id]);
    assert!(cancel.status.success(), "{cancel:?}");
    let followed = run(home.path(), &["run", "logs", &id, "--follow"]);
    assert!(!followed.status.success());
    assert!(stderr(&followed).contains("cancelled"), "{followed:?}");
    let again = run(home.path(), &["run", "cancel", &id]);
    assert!(stderr(&again).contains("run-finished"), "{again:?}");

    let begun = Instant::now();
    let timed_out = start_run(home.path(), &["--timeout", "1"], LONG);
    assert!(begun.elapsed() < Duration::from_secs(20));
    assert!(stderr(&timed_out).contains("timed-out"), "{timed_out:?}");
}

#[test]
fn a_run_outlives_a_daemon_restart() {
    // the space checks the supervisor gets its run dir intact
    let home = nullradix_testkit::tempdir_with_prefix("nullradix home");
    let daemon = Daemon::start(home.path());
    let script = if cfg!(windows) {
        "ping -n 4 127.0.0.1 > NUL & echo done"
    } else {
        "sleep 3; echo done"
    };
    let detached = start_run(home.path(), &["--detach"], script);
    assert!(detached.status.success(), "{detached:?}");
    let id = stdout(&detached).trim().to_owned();

    drop(daemon);
    let _daemon = Daemon::start(home.path());
    let followed = run(home.path(), &["run", "logs", &id, "--follow"]);
    assert!(followed.status.success(), "{followed:?}");
    assert_eq!(stdout(&followed).trim(), "done");
}

use nullradix_client::STOP_GRACE;

fn discovered(home: &Path) -> serde_json::Value {
    let text = std::fs::read_to_string(home.join("data").join("daemon.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

#[test]
fn stop_ends_the_daemon_and_says_so_when_none_runs() {
    let home = nullradix_testkit::tempdir();
    let idle = run(home.path(), &["stop"]);
    assert!(idle.status.success());
    assert_eq!(stdout(&idle).trim(), "daemon is not running");

    let ended = Daemon::start(home.path()).reaped();
    let stopped = run(home.path(), &["stop"]);
    assert!(stopped.status.success(), "{}", stderr(&stopped));
    assert_eq!(stdout(&stopped).trim(), "daemon stopped");
    // the command returns only after the daemon is gone, its discovery file with it
    assert!(!home.path().join("data").join("daemon.json").exists());
    assert!(ended.recv().unwrap().unwrap().success());
    assert!(stdout(&status(home.path())).contains("not running"));
}

#[test]
fn stop_restart_starts_a_new_daemon_on_the_same_port() {
    let home = nullradix_testkit::tempdir();
    let ended = Daemon::start_with(home.path(), &["--theme-catalog-local"]).reaped();
    let before = discovered(home.path());
    let restarted = run(home.path(), &["stop", "--restart"]);
    assert!(restarted.status.success(), "{}", stderr(&restarted));
    assert!(ended.recv().unwrap().unwrap().success());
    let after = discovered(home.path());
    assert_ne!(after["pid"], before["pid"]);
    assert_eq!(after["address"], before["address"]);
    assert_eq!(
        after["serveArgs"],
        serde_json::json!(["--theme-catalog-local"])
    );
    assert_eq!(after["serveArgs"], before["serveArgs"]);
    assert!(stdout(&restarted).starts_with("daemon restarted at "));
    assert!(status(home.path()).status.success());

    let stopped = run(home.path(), &["stop"]);
    assert!(stopped.status.success(), "{}", stderr(&stopped));
    assert!(stdout(&status(home.path())).contains("not running"));
}

#[test]
fn no_restart_while_the_desktop_app_installs_an_update() {
    let home = nullradix_testkit::tempdir();
    let _daemon = Daemon::start(home.path());
    // the updater's hold, held by a living process: this test
    let hold = nullradix_client::StartHold::in_dir(&home.path().join("data"));
    hold.hold().unwrap();
    let refused = run(home.path(), &["stop", "--restart"]);
    assert!(!refused.status.success());
    assert!(
        stderr(&refused).contains("an update is installing"),
        "{}",
        stderr(&refused)
    );
    assert!(
        status(home.path()).status.success(),
        "the daemon must keep running"
    );
    hold.release().unwrap();
}

const ACCEPTED: &[u8] = b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
const REFUSED: &[u8] = b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

/// A daemon an update left behind: it speaks another API version and answers only the stop.
struct OldDaemon {
    requests: mpsc::Receiver<String>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Drop for OldDaemon {
    fn drop(&mut self) {
        // the thread owns the other home and process; they must end before the test does
        let end = Instant::now() + Duration::from_secs(10);
        if let Some(thread) = self.thread.take() {
            while !thread.is_finished() && Instant::now() < end {
                thread::sleep(Duration::from_millis(20));
            }
            if thread.is_finished() {
                let _ = thread.join();
            }
        }
    }
}

impl OldDaemon {
    /// Takes over the discovery of `home`; on the stop it runs `on_stop`, then its process ends.
    fn start(home: &Path, on_stop: impl FnOnce() + Send + 'static) -> Self {
        let other = nullradix_testkit::tempdir();
        // a process living until the stop: a real daemon of another home
        let process = Daemon::start(other.path());
        let pid = discovered(other.path())["pid"].as_u64().unwrap();
        let token = std::fs::read_to_string(other.path().join("config").join("cli-token")).unwrap();
        std::fs::create_dir_all(home.join("config")).unwrap();
        std::fs::write(home.join("config").join("cli-token"), &token).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let record = serde_json::json!({
            "pid": pid,
            "address": listener.local_addr().unwrap().to_string(),
            "version": "0.1.0",
            "apiVersion": 999,
            "startedAt": 0,
        });
        std::fs::create_dir_all(home.join("data")).unwrap();
        std::fs::write(home.join("data").join("daemon.json"), record.to_string()).unwrap();
        let (sent, requests) = mpsc::channel();
        let bearer = format!("authorization: bearer {}", token.trim());
        let thread = thread::spawn(move || {
            let _other = other;
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut head = Vec::new();
                let mut byte = [0_u8; 1];
                while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap() == 1 {
                    head.push(byte[0]);
                }
                let head = String::from_utf8_lossy(&head).to_lowercase();
                let line = head.lines().next().unwrap_or("").to_owned();
                let stop = line.starts_with("post /api/v1/daemon/stop") && head.contains(&bearer);
                sent.send(line).unwrap();
                if stop {
                    stream.write_all(ACCEPTED).unwrap();
                    drop(stream);
                    on_stop();
                    drop(process);
                    return;
                }
                stream.write_all(REFUSED).unwrap();
            }
        });
        Self {
            requests,
            thread: Some(thread),
        }
    }

    fn requests(&self) -> Vec<String> {
        self.requests.try_iter().collect()
    }
}

#[test]
fn stop_ends_a_daemon_of_another_api_version() {
    let home = nullradix_testkit::tempdir();
    let old = OldDaemon::start(home.path(), || {});
    let stopped = run(home.path(), &["stop"]);
    assert!(stopped.status.success(), "{}", stderr(&stopped));
    assert_eq!(stdout(&stopped).trim(), "daemon stopped");
    // the stop alone, with the token; a handshake would refuse the old version
    assert_eq!(old.requests(), ["post /api/v1/daemon/stop http/1.1"]);
}

#[test]
fn no_restart_when_an_update_begins_while_the_daemon_stops() {
    let home = nullradix_testkit::tempdir();
    let data = home.path().join("data");
    let hold = nullradix_client::StartHold::in_dir(&data);
    let updater = nullradix_client::StartHold::in_dir(&data);
    let _old = OldDaemon::start(home.path(), move || updater.hold().unwrap());
    let refused = run(home.path(), &["stop", "--restart"]);
    assert!(!refused.status.success());
    assert!(
        stderr(&refused).contains("an update began installing"),
        "{}",
        stderr(&refused)
    );
    assert!(
        stdout(&status(home.path())).contains("not running"),
        "no daemon may hold the program the update replaces"
    );
    hold.release().unwrap();
}

#[test]
fn stop_with_a_pid_ends_only_that_daemon() {
    let home = nullradix_testkit::tempdir();
    let ended = Daemon::start(home.path()).reaped();
    let pid = discovered(home.path())["pid"].as_u64().unwrap();
    let other = run(home.path(), &["stop", "--pid", &(pid + 1).to_string()]);
    assert!(!other.status.success());
    assert!(
        stderr(&other).contains(&format!("is process {pid}")),
        "{}",
        stderr(&other)
    );
    assert!(
        status(home.path()).status.success(),
        "another daemon must keep running"
    );
    let stopped = run(home.path(), &["stop", "--pid", &pid.to_string()]);
    assert!(stopped.status.success(), "{}", stderr(&stopped));
    assert!(ended.recv().unwrap().unwrap().success());
    // the named daemon is gone: the installer hears of the failed stop
    let gone = run(home.path(), &["stop", "--pid", &pid.to_string()]);
    assert!(!gone.status.success());
    assert!(
        stderr(&gone).contains(&format!("runs as process {pid}")),
        "{}",
        stderr(&gone)
    );
}

#[test]
fn an_agent_cannot_stop_the_daemon() {
    let home = nullradix_testkit::tempdir();
    let _daemon = Daemon::start(home.path());
    let refused = nullradix(home.path())
        .args(["stop"])
        .env("NULLRADIX_RUN", "0190a0b0-0000-7000-8000-000000000001")
        .output()
        .unwrap();
    assert!(!refused.status.success());
    assert!(stderr(&refused).contains("only the person can stop the daemon"));
    assert!(status(home.path()).status.success());
}

#[test]
fn the_stop_route_ends_the_daemon_and_removes_its_discovery_file() {
    let home = nullradix_testkit::tempdir();
    let mut daemon = Daemon::start(home.path());
    let discovery = home.path().join("data").join("daemon.json");
    assert!(discovery.is_file());
    local_client(home.path()).stop_daemon().unwrap();
    let status = daemon.wait_for_exit(STOP_GRACE);
    assert!(
        status.is_some_and(|status| status.success()),
        "the daemon did not end cleanly: {status:?}"
    );
    assert!(!discovery.exists());
}
