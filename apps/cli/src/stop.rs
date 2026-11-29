//! `nullradix stop`: ends the running daemon, and with `--restart` starts it again on its port.

use std::env;
use std::ffi::OsString;
use std::net::SocketAddr;
use std::path::Path;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use clap::Args;
use nullradix_client::{Client, Discovery, DiscoveryError, DiscoveryFile};
use nullradix_os::{Paths, process_alive, spawn_detached};

use crate::config::Profile;
use crate::connect::connect;

/// Shutdown waits up to 10 s each for requests, the scheduler, a pass and setups.
const STOP: Duration = Duration::from_secs(60);
const STARTUP: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(150);
const CONNECT_TIMEOUT: Duration = Duration::from_millis(500);
const TIMEOUT: Duration = Duration::from_secs(2);

pub(crate) const STOP_AFTER: &str = "Runs go on while the daemon is down. \
The next command that needs the daemon, the desktop app or `nullradix serve` starts it again.";

#[derive(Args)]
pub(crate) struct StopArgs {
    /// Start the daemon again on the same port when it was running
    #[arg(long)]
    restart: bool,
}

pub(crate) fn run(
    args: &StopArgs,
    profile: Profile,
    home: Option<&Path>,
) -> anyhow::Result<ExitCode> {
    let paths = Paths::resolve(profile.app_name(), home)?;
    let Some(old) = alive(&paths)? else {
        println!("daemon is not running");
        return Ok(ExitCode::SUCCESS);
    };
    connect(profile, home)?.stop_daemon()?;
    wait_until_gone(old.pid)?;
    if !args.restart {
        println!("daemon stopped");
        return Ok(ExitCode::SUCCESS);
    }
    let program = env::current_exe().context("cannot find this program")?;
    let serve = serve_args(profile, home, old.address);
    spawn_detached(&program, &serve, &paths.data)
        .with_context(|| format!("cannot start {}", program.display()))?;
    let new = wait_until_ready(&paths, old.pid)?;
    println!("daemon restarted at {} (pid {})", new.address, new.pid);
    Ok(ExitCode::SUCCESS)
}

/// The daemon of these paths while its process lives; a damaged file counts as none.
fn alive(paths: &Paths) -> anyhow::Result<Option<Discovery>> {
    match DiscoveryFile::in_dir(&paths.data).read() {
        Ok(found) => Ok(found.filter(Discovery::process_alive)),
        Err(DiscoveryError::Invalid { .. }) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// The same data and port as the stopped daemon.
fn serve_args(profile: Profile, home: Option<&Path>, address: SocketAddr) -> Vec<OsString> {
    let mut args = vec![OsString::from("--profile"), OsString::from(profile.flag())];
    if let Some(home) = home {
        args.push(OsString::from("--home"));
        args.push(home.as_os_str().to_owned());
    }
    args.extend(["serve", "--port"].map(OsString::from));
    args.push(OsString::from(address.port().to_string()));
    args
}

fn wait_until_gone(pid: u32) -> anyhow::Result<()> {
    let deadline = Instant::now() + STOP;
    while process_alive(pid) {
        if Instant::now() >= deadline {
            bail!("the daemon did not stop within {} seconds", STOP.as_secs());
        }
        thread::sleep(POLL);
    }
    Ok(())
}

/// Waits for a new daemon to answer; the stopped one never counts.
fn wait_until_ready(paths: &Paths, old_pid: u32) -> anyhow::Result<Discovery> {
    let deadline = Instant::now() + STARTUP;
    loop {
        if let Some(found) = alive(paths)?.filter(|found| found.pid != old_pid)
            && Client::new(found.address, CONNECT_TIMEOUT, TIMEOUT)
                .handshake()
                .is_ok()
        {
            return Ok(found);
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
    use std::net::{IpAddr, Ipv4Addr};

    use super::*;

    #[test]
    fn a_restart_keeps_the_data_and_the_port() {
        let address = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 47_011);
        let args = serve_args(Profile::Dev, Some(Path::new("/tmp/nx")), address);
        let expected = [
            "--profile",
            "dev",
            "--home",
            "/tmp/nx",
            "serve",
            "--port",
            "47011",
        ];
        assert_eq!(args, expected.map(OsString::from));
        let bare = serve_args(Profile::Release, None, address);
        assert_eq!(
            bare,
            ["--profile", "release", "serve", "--port", "47011"].map(OsString::from)
        );
    }
}
