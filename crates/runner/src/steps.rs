//! One shell command of a worktree setup or check, run in its folder inside the worktree.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use nullradix_app::repositories::network_path_refused;
use nullradix_domain::{CHECK_OUTPUT_MAX, NetworkShares};
use nullradix_os::ProcessTree;
use tokio_util::sync::CancellationToken;

/// Characters of a step's output kept, from the end.
pub(crate) const OUTPUT_KEPT: usize = CHECK_OUTPUT_MAX;
const POLL: Duration = Duration::from_millis(25);

/// A command and where it runs.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StepCommand<'a> {
    pub root: &'a Path,
    /// Folder relative to `root`.
    pub cwd: &'a str,
    pub run: &'a str,
    pub timeout: Duration,
    pub git_bash: Option<&'a str>,
}

/// How a step ended; `code` is none when it timed out or never started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StepEnd {
    Done {
        output: String,
    },
    Failed {
        code: Option<i32>,
        timed_out: bool,
        output: String,
    },
    Cancelled,
}

const fn not_run(output: String) -> StepEnd {
    StepEnd::Failed {
        code: None,
        timed_out: false,
        output,
    }
}

/// The folder of a step when it lies inside the worktree, or the text of a refused path.
fn folder_in(
    root: &Path,
    relative: &str,
    shares: &NetworkShares,
) -> Result<Option<PathBuf>, String> {
    // check the name first, resolving a share already sends the login of the user
    let (Some(root), Some(folder)) = (
        crate::git::resolve(root, shares)?,
        crate::git::resolve(&root.join(relative), shares)?,
    ) else {
        return Ok(None);
    };
    Ok((folder.starts_with(&root) && folder.is_dir()).then_some(folder))
}

/// The configured Git Bash; it must exist when one is configured.
#[cfg_attr(not(windows), allow(dead_code, reason = "only Windows runs Git Bash"))]
pub(crate) fn configured_bash(git_bash: Option<&str>) -> Result<Option<&str>, String> {
    match git_bash {
        Some(path) if !Path::new(path).exists() => {
            Err(format!("The configured Git Bash {path} does not exist."))
        }
        other => Ok(other),
    }
}

#[cfg(windows)]
fn shell(run: &str, git_bash: Option<&str>) -> Result<Command, String> {
    use std::os::windows::process::CommandExt;
    if let Some(bash) = configured_bash(git_bash)? {
        let mut command = Command::new(bash);
        command.arg("-c").arg(run);
        return Ok(command);
    }
    let mut command = Command::new("cmd");
    command
        .args(["/d", "/s", "/c"])
        .raw_arg(format!("\"{run}\""));
    Ok(command)
}

#[cfg(not(windows))]
#[allow(clippy::unnecessary_wraps, reason = "same shape as the Windows shell")]
fn shell(run: &str, _git_bash: Option<&str>) -> Result<Command, String> {
    let mut command = ProcessTree::command("/bin/sh");
    command.arg("-c").arg(run);
    Ok(command)
}

/// Reads a pipe to its end and keeps only the last `OUTPUT_KEPT` bytes.
fn drain(pipe: Option<impl Read + Send + 'static>) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut kept = Vec::new();
        if let Some(mut pipe) = pipe {
            let mut chunk = [0_u8; 8192];
            while let Ok(read) = pipe.read(&mut chunk) {
                if read == 0 {
                    break;
                }
                kept.extend_from_slice(&chunk[..read]);
                if kept.len() > OUTPUT_KEPT {
                    kept.drain(..kept.len() - OUTPUT_KEPT);
                }
            }
        }
        kept
    })
}

pub(crate) fn tail(bytes: &[u8]) -> String {
    // a cut in the middle of a character leaves continuation bytes first
    let start = bytes
        .iter()
        .position(|byte| byte & 0xC0 != 0x80)
        .unwrap_or(bytes.len());
    let text = String::from_utf8_lossy(&bytes[start..]);
    let count = text.chars().count();
    if count <= OUTPUT_KEPT {
        return text.into_owned();
    }
    text.chars().skip(count - OUTPUT_KEPT).collect()
}

/// Runs one step in its process tree; it blocks the calling thread.
pub(crate) fn run_step(
    step: StepCommand<'_>,
    cancel: &CancellationToken,
    shares: &NetworkShares,
) -> StepEnd {
    let folder = match folder_in(step.root, step.cwd, shares) {
        Ok(Some(folder)) => folder,
        Ok(None) => {
            return not_run(format!(
                "The folder {} does not exist in the worktree.",
                step.cwd
            ));
        }
        // a failed step blocks the ticket once, an error would start the attempts over
        Err(refused) => return not_run(network_path_refused(&refused).message().to_owned()),
    };
    let mut command = match shell(step.run, step.git_bash) {
        Ok(command) => command,
        Err(message) => return not_run(message),
    };
    // one pipe for both streams keeps the lines in the order the command printed them
    let (reader, writer) = match io::pipe() {
        Ok(pipe) => pipe,
        Err(error) => return not_run(error.to_string()),
    };
    let errors = match writer.try_clone() {
        Ok(errors) => errors,
        Err(error) => return not_run(error.to_string()),
    };
    command
        .current_dir(&folder)
        .stdin(Stdio::null())
        .stdout(writer)
        .stderr(errors);
    let spawned = ProcessTree::spawn(&mut command);
    // the command holds the writing ends; the reader ends only once they are closed
    drop(command);
    let mut tree = match spawned {
        Ok(tree) => tree,
        Err(error) => return not_run(error.to_string()),
    };
    let printed = drain(Some(reader));
    let started = Instant::now();
    let (code, timed_out) = loop {
        match tree.try_wait() {
            Ok(Some(status)) => break (status.code(), false),
            Ok(None) if cancel.is_cancelled() => {
                let _ = tree.kill();
                let _ = tree.wait();
                return StepEnd::Cancelled;
            }
            Ok(None) if started.elapsed() > step.timeout => {
                let _ = tree.kill();
                let _ = tree.wait();
                break (None, true);
            }
            Ok(None) => thread::sleep(POLL),
            Err(error) => return not_run(error.to_string()),
        }
    };
    let output = tail(&printed.join().unwrap_or_default());
    if code != Some(0) || timed_out {
        return StepEnd::Failed {
            code,
            timed_out,
            output,
        };
    }
    StepEnd::Done { output }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_configured_git_bash_that_is_missing_is_an_error() {
        let temp = tempfile::tempdir().unwrap();
        let gone = temp.path().join("no-bash.exe");
        let gone = gone.to_string_lossy().into_owned();
        let error = configured_bash(Some(&gone)).unwrap_err();
        assert!(error.contains("does not exist"), "{error}");
        assert_eq!(configured_bash(None), Ok(None));
        let present = temp.path().to_string_lossy().into_owned();
        assert_eq!(configured_bash(Some(&present)), Ok(Some(present.as_str())));
    }

    #[test]
    fn a_cut_in_the_middle_of_a_character_does_not_leave_a_replacement() {
        let mut bytes = "\u{e9}".as_bytes()[1..].to_vec();
        bytes.extend_from_slice(b"rest");
        assert_eq!(tail(&bytes), "rest");
    }

    #[test]
    fn a_missing_git_bash_error_names_the_path() {
        let error = configured_bash(Some("/no/such/bash")).unwrap_err();
        assert!(error.contains("/no/such/bash"), "{error}");
    }

    #[test]
    fn errors_and_output_stay_in_the_order_they_were_printed() {
        let temp = tempfile::tempdir().unwrap();
        let step = StepCommand {
            root: temp.path(),
            cwd: ".",
            run: "echo first 1>&2 && echo second && echo third 1>&2 && exit 1",
            timeout: Duration::from_secs(30),
            git_bash: None,
        };
        let StepEnd::Failed { output, .. } =
            run_step(step, &CancellationToken::new(), &NetworkShares::default())
        else {
            panic!("the step must fail");
        };
        let at = |word: &str| {
            output
                .find(word)
                .unwrap_or_else(|| panic!("{word}: {output}"))
        };
        assert!(at("first") < at("second"), "{output}");
        assert!(at("second") < at("third"), "{output}");
    }

    #[test]
    fn a_passing_step_keeps_its_output() {
        let temp = tempfile::tempdir().unwrap();
        let step = StepCommand {
            root: temp.path(),
            cwd: ".",
            run: "echo all good",
            timeout: Duration::from_secs(30),
            git_bash: None,
        };
        let StepEnd::Done { output } =
            run_step(step, &CancellationToken::new(), &NetworkShares::default())
        else {
            panic!("the step must pass");
        };
        assert!(output.contains("all good"), "{output}");
    }
}
