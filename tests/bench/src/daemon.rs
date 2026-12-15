use std::env;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::Value;

use crate::api::{Api, healthy, probe};

const STARTUP: Duration = Duration::from_secs(60);
const STOP: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(2);

/// Variables of a developer's shell changing what the daemon does.
const SCRUBBED: &[&str] = &[
    "NULLRADIX_PORT",
    "NULLRADIX_BIND",
    "NULLRADIX_LOG",
    "NULLRADIX_WEB_DIR",
    "NULLRADIX_DEBUG",
    "NULLRADIX_TICKET",
    "NULLRADIX_RUN",
    "NULLRADIX_SESSION",
    "NULLRADIX_CLAUDE",
    "NULLRADIX_CODEX",
    "NULLRADIX_THEME_CATALOG_LOCAL",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_ENV_FILE",
    "ANTHROPIC_API_KEY",
];

/// The `nullradix` binary next to the benchmark, built by `cargo build --release -p nullradix-cli`.
pub fn locate_daemon() -> Result<PathBuf> {
    let name = format!("nullradix{}", env::consts::EXE_SUFFIX);
    let bench = env::current_exe().context("cannot locate the benchmark binary")?;
    bench
        .ancestors()
        .map(|dir| dir.join(&name))
        .find(|path| path.is_file())
        .with_context(|| {
            format!(
                "no {name} above {}; build it with `cargo build --release -p nullradix-cli`",
                bench.display()
            )
        })
}

/// A daemon with its own home, killed when dropped.
#[derive(Debug)]
pub struct Daemon {
    child: Child,
    address: SocketAddr,
    token: String,
}

impl Daemon {
    /// Starts the daemon on `home` and returns the time until its first health answer.
    pub fn start(binary: &Path, home: &Path) -> Result<(Self, Duration)> {
        let log = fs::File::create(home.join("daemon.stderr"))?;
        let started = Instant::now();
        let child = command(binary, home)
            .args(["serve", "--port", "0"])
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .context("cannot start the daemon")?;
        let pid = u64::from(child.id());
        let mut daemon = Self {
            child,
            address: SocketAddr::from(([127, 0, 0, 1], 0)),
            token: String::new(),
        };
        let discovery = home.join("data").join("daemon.json");
        let probe = probe();
        let mut found = false;
        loop {
            if !found && let Some(record) = read_json(&discovery) {
                // the file of a killed daemon may be read before the new one replaces it
                if record["pid"].as_u64() == Some(pid) {
                    daemon.address = record["address"]
                        .as_str()
                        .context("discovery without address")?
                        .parse()?;
                    found = true;
                }
            }
            if found && healthy(&probe, daemon.address) {
                break;
            }
            if let Some(status) = daemon.child.try_wait()? {
                let stderr = fs::read_to_string(home.join("daemon.stderr")).unwrap_or_default();
                bail!("the daemon stopped with {status}: {}", stderr.trim());
            }
            if started.elapsed() > STARTUP {
                bail!("the daemon did not answer in time");
            }
            thread::sleep(POLL);
        }
        let took = started.elapsed();
        let token = home.join("config").join("cli-token");
        daemon.token = fs::read_to_string(&token)
            .with_context(|| format!("cannot read {}", token.display()))?
            .trim()
            .to_owned();
        Ok((daemon, took))
    }

    #[must_use]
    pub fn api(&self) -> Api {
        Api::new(self.address, &self.token)
    }

    /// Asks the daemon to stop and waits until it has exited.
    pub fn stop(mut self) -> Result<()> {
        self.api().post_empty("/api/v1/daemon/stop")?;
        let deadline = Instant::now() + STOP;
        while self.child.try_wait()?.is_none() {
            if Instant::now() > deadline {
                bail!("the daemon did not stop in time");
            }
            thread::sleep(POLL);
        }
        Ok(())
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn command(binary: &Path, home: &Path) -> Command {
    let mut command = Command::new(binary);
    for name in SCRUBBED {
        command.env_remove(name);
    }
    command
        .env("NULLRADIX_HOME", home)
        .env("NULLRADIX_PROFILE", "dev")
        .env("NULLRADIX_PERSON", "bench")
        .env("NULLRADIX_NO_DEFAULT_THEME_CATALOG", "true")
        .env("CLAUDE_CONFIG_DIR", home.join("claude-config"));
    command
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

/// Copies a stopped daemon's home; a later start finds the same data.
pub fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}
