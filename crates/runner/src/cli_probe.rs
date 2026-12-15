//! Runs `<codex command> --version` for the daemon: short, capped, off the async threads.

use std::io::{self, Read};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use nullradix_app::dispatch::codex_cli::{CliProbe, ProbeReply};
use nullradix_os::ProcessTree;

use crate::protocol::{AgentFile, SpecFile};
use crate::supervisor::{codex_override, command};

/// The CLI has this long to print its version.
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
/// Output beyond this is dropped.
const OUTPUT_MAX_BYTES: usize = 4096;
/// How long the pipes may stay open once the process has ended.
const DRAIN: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(20);

/// Starts the command the way a Codex run does, so `NULLRADIX_CODEX` and the Windows shims count.
#[derive(Debug, Clone)]
pub struct LocalCliProbe {
    /// `NULLRADIX_CODEX`; replaces only a plain `codex` command, as it does for runs.
    replacement: Option<String>,
    timeout: Duration,
}

impl LocalCliProbe {
    /// Reads `NULLRADIX_CODEX` once.
    #[must_use]
    pub fn new() -> Self {
        Self {
            replacement: std::env::var("NULLRADIX_CODEX").ok(),
            timeout: PROBE_TIMEOUT,
        }
    }

    #[must_use]
    pub fn with_replacement(mut self, replacement: Option<String>) -> Self {
        self.replacement = replacement;
        self
    }

    #[must_use]
    pub const fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// The blocking probe; the trait method runs it off the runtime.
    #[must_use]
    pub fn run(&self, program: &str) -> ProbeReply {
        let spec = SpecFile {
            program: program.to_owned(),
            args: vec![String::from("--version")],
            cwd: std::env::current_dir().unwrap_or_default(),
            agent: Some(AgentFile::Codex),
            ..SpecFile::default()
        };
        let spec = codex_override(&spec, self.replacement.clone());
        let Ok(mut command) = command(&spec) else {
            return ProbeReply::NotFound;
        };
        command
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let mut tree = match ProcessTree::spawn(&mut command) {
            Ok(tree) => tree,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return ProbeReply::NotFound,
            Err(error) => return ProbeReply::Failed(format!("cannot start it: {error}")),
        };
        let (sender, pieces) = mpsc::channel();
        if let Some(stdout) = tree.take_stdout() {
            capped(stdout, false, sender.clone());
        }
        if let Some(stderr) = tree.take_stderr() {
            capped(stderr, true, sender);
        }
        let deadline = Instant::now() + self.timeout;
        let status = loop {
            match tree.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() >= deadline => {
                    let _ = tree.kill();
                    let _ = tree.wait();
                    return ProbeReply::Failed(format!(
                        "no answer within {} s",
                        self.timeout.as_secs().max(1)
                    ));
                }
                Ok(None) => thread::sleep(POLL),
                Err(error) => return ProbeReply::Failed(error.to_string()),
            }
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        // the readers end with the pipes; a grandchild keeping them open is not waited for
        let end = Instant::now() + DRAIN;
        while let Ok((is_error, bytes)) =
            pieces.recv_timeout(end.saturating_duration_since(Instant::now()))
        {
            if is_error {
                err = bytes;
            } else {
                out = bytes;
            }
        }
        let out = String::from_utf8_lossy(&out).into_owned();
        let err = String::from_utf8_lossy(&err).into_owned();
        if status.success() {
            return ProbeReply::Output(if out.trim().is_empty() { err } else { out });
        }
        let said = [err, out]
            .into_iter()
            .find_map(|text| {
                text.lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty())
                    .map(str::to_owned)
            })
            .unwrap_or_default();
        let code = status.code().map_or_else(
            || String::from("a signal"),
            |code| format!("exit code {code}"),
        );
        ProbeReply::Failed(if said.is_empty() {
            format!("ended with {code}")
        } else {
            format!("ended with {code}: {said}")
        })
    }
}

impl Default for LocalCliProbe {
    fn default() -> Self {
        Self::new()
    }
}

/// Reads the pipe to its end, keeps the first [`OUTPUT_MAX_BYTES`] and drops the rest.
fn capped(
    mut pipe: impl Read + Send + 'static,
    is_error: bool,
    sender: mpsc::Sender<(bool, Vec<u8>)>,
) {
    thread::spawn(move || {
        let mut kept = Vec::new();
        let mut chunk = [0_u8; 1024];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    let room = OUTPUT_MAX_BYTES.saturating_sub(kept.len());
                    kept.extend_from_slice(&chunk[..read.min(room)]);
                }
            }
        }
        let _ = sender.send((is_error, kept));
    });
}

#[async_trait]
impl CliProbe for LocalCliProbe {
    async fn version(&self, command: &str) -> ProbeReply {
        let probe = self.clone();
        let command = command.to_owned();
        tokio::task::spawn_blocking(move || probe.run(&command))
            .await
            .unwrap_or_else(|_| ProbeReply::Failed(String::from("the check did not finish")))
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;

    /// A program printing `body`; a shell script, or a batch file on Windows.
    fn script(name: &str, unix: &str, windows: &str) -> (PathBuf, String) {
        static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let number = COUNT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "nullradix-cli-probe-{}-{number}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let (file, body) = if cfg!(windows) {
            (
                dir.join(format!("{name}.cmd")),
                format!("@echo off\r\n{windows}\r\n"),
            )
        } else {
            (dir.join(name), format!("#!/bin/sh\n{unix}\n"))
        };
        std::fs::write(&file, body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = file.to_string_lossy().into_owned();
        (dir, path)
    }

    fn clean(dir: &Path) {
        let _ = std::fs::remove_dir_all(dir);
    }

    fn probe() -> LocalCliProbe {
        LocalCliProbe::new().with_replacement(None)
    }

    #[test]
    fn the_version_of_a_working_command_is_its_output() {
        let (dir, path) = script("ok", "echo codex-cli 0.162.1", "echo codex-cli 0.162.1");
        let reply = probe().run(&path);
        clean(&dir);
        let ProbeReply::Output(text) = reply else {
            panic!("{reply:?}");
        };
        assert_eq!(text.trim(), "codex-cli 0.162.1");
    }

    #[test]
    fn a_missing_command_is_not_found() {
        assert_eq!(
            probe().run("nullradix-no-such-codex-command"),
            ProbeReply::NotFound
        );
        let missing = std::env::temp_dir()
            .join("nullradix-no-such-dir")
            .join("codex");
        assert_eq!(
            probe().run(&missing.to_string_lossy()),
            ProbeReply::NotFound
        );
    }

    #[test]
    fn a_failing_command_says_why() {
        let (dir, path) = script(
            "fail",
            "echo broken >&2; exit 3",
            "echo broken 1>&2\r\nexit /b 3",
        );
        let reply = probe().run(&path);
        clean(&dir);
        let ProbeReply::Failed(reason) = reply else {
            panic!("{reply:?}");
        };
        assert!(reason.contains("exit code 3"), "{reason}");
        assert!(reason.contains("broken"), "{reason}");
    }

    #[test]
    fn a_command_that_never_answers_is_stopped_at_the_timeout() {
        let (dir, path) = script("hang", "sleep 30", "ping -n 30 127.0.0.1 >nul");
        let started = Instant::now();
        let reply = probe().with_timeout(Duration::from_millis(300)).run(&path);
        clean(&dir);
        assert!(
            matches!(reply, ProbeReply::Failed(ref reason) if reason.contains("no answer")),
            "{reply:?}"
        );
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn long_output_is_cut_at_the_cap() {
        let (dir, path) = script(
            "noisy",
            "echo codex-cli 0.162.1; i=0; while [ $i -lt 2000 ]; do echo xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx; i=$((i+1)); done",
            "echo codex-cli 0.162.1\r\nfor /l %%i in (1,1,2000) do @echo xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
        );
        let reply = probe().run(&path);
        clean(&dir);
        let ProbeReply::Output(text) = reply else {
            panic!("{reply:?}");
        };
        assert_eq!(text.len(), OUTPUT_MAX_BYTES);
        assert!(text.starts_with("codex-cli 0.162.1"));
    }

    #[test]
    fn the_environment_replaces_only_a_plain_codex_command() {
        let (dir, path) = script("fake", "echo codex-cli 0.150.0", "echo codex-cli 0.150.0");
        let replaced = LocalCliProbe::new()
            .with_replacement(Some(path.clone()))
            .run("codex");
        let kept = LocalCliProbe::new()
            .with_replacement(Some(path))
            .run("nullradix-no-such-codex-command");
        clean(&dir);
        assert!(
            matches!(replaced, ProbeReply::Output(ref text) if text.contains("0.150.0")),
            "{replaced:?}"
        );
        assert_eq!(kept, ProbeReply::NotFound);
    }

    #[tokio::test]
    async fn the_trait_probe_runs_off_the_runtime() {
        let (dir, path) = script("ok", "echo codex-cli 0.162.1", "echo codex-cli 0.162.1");
        let reply = CliProbe::version(&probe(), &path).await;
        clean(&dir);
        assert!(matches!(reply, ProbeReply::Output(_)), "{reply:?}");
    }
}
