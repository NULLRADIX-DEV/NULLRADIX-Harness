use std::fs::{self, File};
use std::io::{self, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// Written by the running daemon so clients can find it without the database.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Discovery {
    pub pid: u32,
    pub address: SocketAddr,
    pub version: String,
    pub api_version: u32,
    pub started_at: i64,
    /// The flags after `serve` it was started with, the port left out; a restart repeats them.
    #[serde(default)]
    pub serve_args: Vec<String>,
}

/// Shutdown waits up to 10 s each for requests, the scheduler, a pass and setups.
pub const STOP_GRACE: Duration = Duration::from_secs(60);
const GONE_POLL: Duration = Duration::from_millis(150);

impl Discovery {
    /// False when the recorded process is gone; the file is then stale without a network call.
    #[must_use]
    pub fn process_alive(&self) -> bool {
        nullradix_os::process_alive(self.pid)
    }

    /// Waits until the recorded process is gone; false when it still runs after `within`.
    #[must_use]
    pub fn wait_until_gone(&self, within: Duration) -> bool {
        let deadline = Instant::now() + within;
        while self.process_alive() {
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(GONE_POLL);
        }
        true
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DiscoveryError {
    #[error("cannot access {path}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("invalid discovery file {path}")]
    Invalid {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
}

#[derive(Debug, Clone)]
pub struct DiscoveryFile {
    path: PathBuf,
}

impl DiscoveryFile {
    #[must_use]
    pub fn in_dir(dir: &Path) -> Self {
        Self {
            path: dir.join("daemon.json"),
        }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The recorded daemon while its process lives.
    pub fn alive(&self) -> Result<Option<Discovery>, DiscoveryError> {
        Ok(self.read()?.filter(Discovery::process_alive))
    }

    pub fn read(&self) -> Result<Option<Discovery>, DiscoveryError> {
        let text = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(self.io(source)),
        };
        serde_json::from_str(&text)
            .map(Some)
            .map_err(|source| DiscoveryError::Invalid {
                path: self.path.clone(),
                source,
            })
    }

    /// Replaces the file in one rename so readers never see a partial write.
    pub fn write(&self, discovery: &Discovery) -> Result<(), DiscoveryError> {
        let json =
            serde_json::to_vec_pretty(discovery).map_err(|source| DiscoveryError::Invalid {
                path: self.path.clone(),
                source,
            })?;
        let staging = self.path.with_extension("json.tmp");
        let mut file = File::create(&staging).map_err(|source| self.io(source))?;
        file.write_all(&json)
            .and_then(|()| file.sync_all())
            .map_err(|source| self.io(source))?;
        drop(file);
        fs::rename(&staging, &self.path).map_err(|source| self.io(source))
    }

    pub fn remove(&self) -> Result<(), DiscoveryError> {
        match fs::remove_file(&self.path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(self.io(error)),
            _ => Ok(()),
        }
    }

    fn io(&self, source: io::Error) -> DiscoveryError {
        DiscoveryError::Io {
            path: self.path.clone(),
            source,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Discovery {
        Discovery {
            pid: 42,
            address: "127.0.0.1:4711".parse().unwrap(),
            version: String::from("0.1.0"),
            api_version: 1,
            started_at: 1_000,
            serve_args: vec![String::from("--log"), String::from("debug")],
        }
    }

    #[test]
    fn a_file_of_an_older_daemon_reads_without_serve_args() {
        let dir = tempfile::tempdir().unwrap();
        let file = DiscoveryFile::in_dir(dir.path());
        fs::write(
            file.path(),
            r#"{"pid":7,"address":"127.0.0.1:1","version":"0.4.0","apiVersion":1,"startedAt":0}"#,
        )
        .unwrap();
        assert_eq!(
            file.read().unwrap().unwrap().serve_args,
            Vec::<String>::new()
        );
    }

    #[test]
    fn only_a_living_process_counts_and_its_end_is_seen() {
        let dir = tempfile::tempdir().unwrap();
        let file = DiscoveryFile::in_dir(dir.path());
        let gone = Discovery {
            pid: u32::MAX - 1,
            ..sample()
        };
        file.write(&gone).unwrap();
        assert_eq!(file.alive().unwrap(), None);
        assert!(gone.wait_until_gone(Duration::ZERO));
        let me = Discovery {
            pid: std::process::id(),
            ..sample()
        };
        file.write(&me).unwrap();
        assert_eq!(file.alive().unwrap(), Some(me.clone()));
        assert!(!me.wait_until_gone(Duration::ZERO));
    }

    #[test]
    fn round_trips_and_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let file = DiscoveryFile::in_dir(dir.path());
        assert_eq!(file.read().unwrap(), None);
        file.write(&sample()).unwrap();
        let mut newer = sample();
        newer.pid = 43;
        file.write(&newer).unwrap();
        assert_eq!(file.read().unwrap(), Some(newer));
    }

    #[test]
    fn remove_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let file = DiscoveryFile::in_dir(dir.path());
        file.write(&sample()).unwrap();
        file.remove().unwrap();
        file.remove().unwrap();
        assert_eq!(file.read().unwrap(), None);
    }

    #[test]
    fn rejects_garbage() {
        let dir = tempfile::tempdir().unwrap();
        let file = DiscoveryFile::in_dir(dir.path());
        fs::write(file.path(), "{ nope").unwrap();
        assert!(matches!(file.read(), Err(DiscoveryError::Invalid { .. })));
    }
}
