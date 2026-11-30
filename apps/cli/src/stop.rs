//! `nullradix stop`: ends the running daemon, and with `--restart` starts it again on its port.

use std::env;
use std::ffi::OsString;
use std::path::Path;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use clap::Args;
use nullradix_client::{Client, Discovery, DiscoveryFile, STOP_GRACE, StartHold};
use nullradix_os::{Paths, spawn_detached};

use crate::config::Profile;
use crate::connect::local_client;

const STARTUP: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(150);
const CONNECT_TIMEOUT: Duration = Duration::from_millis(500);
const TIMEOUT: Duration = Duration::from_secs(2);

pub(crate) const STOP_AFTER: &str = "Runs go on while the daemon is down. \
The desktop app or `nullradix serve` starts it again; `--restart` does it right away.";

#[derive(Args)]
pub(crate) struct StopArgs {
    /// Start the daemon again on the same port and with the same flags when it was running
    #[arg(long)]
    restart: bool,
    /// Stop only when the running daemon is this process; the installer names its own
    #[arg(long, value_name = "PID", conflicts_with = "restart")]
    pid: Option<u32>,
}

pub(crate) fn run(
    args: &StopArgs,
    profile: Profile,
    home: Option<&Path>,
) -> anyhow::Result<ExitCode> {
    let paths = Paths::resolve(profile.app_name(), home)?;
    let discovery = DiscoveryFile::in_dir(&paths.data);
    let Some(old) = discovery.alive()? else {
        // the installer names a daemon it saw; one it cannot find here is not stopped
        if let Some(pid) = args.pid {
            bail!("no daemon of this profile and home runs as process {pid}");
        }
        println!("daemon is not running");
        return Ok(ExitCode::SUCCESS);
    };
    if let Some(pid) = args.pid
        && pid != old.pid
    {
        bail!("the running daemon is process {}, not {pid}", old.pid);
    }
    let hold = StartHold::in_dir(&paths.data);
    if args.restart
        && let Some(holder) = hold.holder()?
    {
        bail!(
            "an update is installing (pid {holder}); stop without --restart or try again after it"
        );
    }
    // no handshake: the daemon an update left behind may speak another API version
    local_client(&paths, &old)?.stop_daemon()?;
    if !old.wait_until_gone(STOP_GRACE) {
        bail!(
            "the daemon did not stop within {} seconds",
            STOP_GRACE.as_secs()
        );
    }
    if !args.restart {
        println!("daemon stopped");
        return Ok(ExitCode::SUCCESS);
    }
    // the updater replaces the program; a daemon started now would hold it
    if let Some(holder) = hold.holder()? {
        bail!(
            "the daemon stopped; an update began installing (pid {holder}) and the desktop app starts it again"
        );
    }
    let program = env::current_exe().context("cannot find this program")?;
    let started = spawn_detached(&program, &serve_args(profile, home, &old), &paths.data)
        .with_context(|| format!("cannot start {}", program.display()))?;
    let new = wait_until_ready(&discovery, started, &paths)?;
    println!("daemon restarted at {} (pid {})", new.address, new.pid);
    Ok(ExitCode::SUCCESS)
}

/// The same data, flags and port as the stopped daemon.
fn serve_args(profile: Profile, home: Option<&Path>, old: &Discovery) -> Vec<OsString> {
    let mut args = vec![OsString::from("--profile"), OsString::from(profile.flag())];
    if let Some(home) = home {
        args.push(OsString::from("--home"));
        args.push(home.as_os_str().to_owned());
    }
    args.push(OsString::from("serve"));
    args.extend(old.serve_args.iter().map(OsString::from));
    args.push(OsString::from("--port"));
    args.push(OsString::from(old.address.port().to_string()));
    args
}

/// Waits for the daemon this command started to answer; any other one does not count.
fn wait_until_ready(
    discovery: &DiscoveryFile,
    started: u32,
    paths: &Paths,
) -> anyhow::Result<Discovery> {
    let deadline = Instant::now() + STARTUP;
    loop {
        if let Some(found) = discovery.alive()?.filter(|found| found.pid == started)
            && Client::new(found.address, CONNECT_TIMEOUT, TIMEOUT)
                .handshake()
                .is_ok()
        {
            return Ok(found);
        }
        if !nullradix_os::process_alive(started) {
            bail!(
                "the daemon ended right after it started; its log is in {}",
                paths.logs.display()
            );
        }
        if Instant::now() >= deadline {
            bail!(
                "the daemon did not start again within {} seconds; its log is in {}",
                STARTUP.as_secs(),
                paths.logs.display()
            );
        }
        thread::sleep(POLL);
    }
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};

    use super::*;

    fn stopped(serve_args: &[&str]) -> Discovery {
        Discovery {
            pid: 1,
            address: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 47_011),
            version: String::from("0.5.0"),
            api_version: 1,
            started_at: 0,
            serve_args: serve_args.iter().map(|arg| (*arg).to_owned()).collect(),
        }
    }

    #[test]
    fn a_restart_keeps_the_data_the_flags_and_the_port() {
        let old = stopped(&["--log", "debug", "--theme-catalog-local"]);
        let args = serve_args(Profile::Dev, Some(Path::new("/tmp/nx")), &old);
        let expected = [
            "--profile",
            "dev",
            "--home",
            "/tmp/nx",
            "serve",
            "--log",
            "debug",
            "--theme-catalog-local",
            "--port",
            "47011",
        ];
        assert_eq!(args, expected.map(OsString::from));
        let bare = serve_args(Profile::Release, None, &stopped(&[]));
        assert_eq!(
            bare,
            ["--profile", "release", "serve", "--port", "47011"].map(OsString::from)
        );
    }
}
