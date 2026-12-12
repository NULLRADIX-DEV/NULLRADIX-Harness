use std::ffi::{OsStr, OsString};
use std::io;
use std::path::Path;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
#[cfg(unix)]
use std::process::Stdio;
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, ExitStatus};

/// Whether a process with this id currently exists.
#[must_use]
pub fn process_alive(pid: u32) -> bool {
    #[cfg(windows)]
    {
        crate::windows::process_alive(pid)
    }
    #[cfg(unix)]
    {
        use nix::errno::Errno;
        use nix::sys::signal::kill;
        let Ok(raw) = i32::try_from(pid) else {
            return false;
        };
        if raw == 0 {
            return false;
        }
        // signal 0 only checks; a process owned by someone else still exists
        matches!(
            kill(nix::unistd::Pid::from_raw(raw), None),
            Ok(()) | Err(Errno::EPERM)
        )
    }
}

/// Starts an outliving process with null stdio and no inherited handles, returning its id.
pub fn spawn_detached(program: &Path, args: &[OsString], cwd: &Path) -> io::Result<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let mut child = Command::new(program)
            .args(args)
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()?;
        let pid = child.id();
        // reap it so it does not linger as a zombie while the caller lives
        std::thread::spawn(move || child.wait());
        Ok(pid)
    }
    #[cfg(windows)]
    {
        crate::windows::spawn_detached(program, args, cwd)
    }
}

/// The first argument making the program act as the run reaper; see `use_own_reaper`.
pub const REAPER_COMMAND: &str = "run-reaper";

/// Runs commands made by `ProcessTree::command` under this program as the run reaper; Linux only.
pub fn use_own_reaper() {
    #[cfg(target_os = "linux")]
    crate::linux::use_reaper(
        PathBuf::from("/proc/self/exe"),
        vec![OsString::from(REAPER_COMMAND)],
    );
}

/// Serves `run-reaper -- <command>`; a command dying of a signal ends this process alike.
#[must_use]
pub fn run_reaper(args: &[OsString]) -> i32 {
    #[cfg(target_os = "linux")]
    {
        crate::linux::run_reaper(args)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = args;
        eprintln!("error: the run reaper exists on Linux only");
        2
    }
}

/// A process with all it starts, ended with it and, on Windows and Linux, with its holder.
#[derive(Debug)]
pub struct ProcessTree {
    child: Child,
    // once reaped, the id of the main process may belong to an unrelated process
    reaped: bool,
    #[cfg(target_os = "linux")]
    guard: crate::linux::Guard,
    #[cfg(windows)]
    job: crate::windows::Job,
}

impl ProcessTree {
    /// The command for `program` in a tree; on Linux under the run reaper once one is in use.
    pub fn command(program: impl AsRef<OsStr>) -> Command {
        #[cfg(target_os = "linux")]
        if let Some(command) = crate::linux::reaped(program.as_ref()) {
            return command;
        }
        Command::new(program)
    }

    pub fn spawn(command: &mut Command) -> io::Result<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // macOS has no subreaper or parent-death signal; only the group ends a tree there
            #[cfg(target_os = "linux")]
            let mut guard = crate::linux::Guard::start()?;
            #[cfg(target_os = "linux")]
            let report = crate::linux::prepare(command)?;
            #[cfg(target_os = "linux")]
            let reaped = report.is_some();
            let spawned = command.process_group(0).spawn();
            #[cfg(target_os = "linux")]
            let spawned = spawned.map_err(|error| {
                if reaped {
                    crate::linux::reaper_failed(&error)
                } else {
                    error
                }
            });
            #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
            let mut child = spawned?;
            #[cfg(target_os = "linux")]
            {
                // the flag marks the reaper itself having reported, and ending by itself
                let started = match guard.watch(child.id()) {
                    Err(error) => Err((error, false)),
                    Ok(()) => report.map_or(Ok(()), |report| {
                        report.outcome().map_err(|error| (error, true))
                    }),
                };
                if let Err((error, reaper_ended)) = started {
                    if reaper_ended {
                        // a kill now could cut off what the reaper writes at its exit
                        let _ =
                            crate::linux::end_failed(&mut child, crate::linux::FAILED_REAPER_GRACE);
                    } else {
                        let _ = child.kill();
                        let _ = child.wait();
                    }
                    return Err(error);
                }
            }
            Ok(Self {
                child,
                reaped: false,
                #[cfg(target_os = "linux")]
                guard,
            })
        }
        #[cfg(windows)]
        {
            let (child, job) = crate::windows::Job::spawn(command)?;
            Ok(Self {
                child,
                reaped: false,
                job,
            })
        }
    }

    #[must_use]
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    pub fn take_stdin(&mut self) -> Option<ChildStdin> {
        self.child.stdin.take()
    }

    pub fn take_stdout(&mut self) -> Option<ChildStdout> {
        self.child.stdout.take()
    }

    pub fn take_stderr(&mut self) -> Option<ChildStderr> {
        self.child.stderr.take()
    }

    /// The exit status once the main process ended, after killing what it left running.
    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        if self.main_exited(false)? {
            self.finish().map(Some)
        } else {
            Ok(None)
        }
    }

    /// Waits for the main process, then kills what it left running.
    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        self.main_exited(true)?;
        self.finish()
    }

    /// Kills the whole tree without waiting; an already finished tree is not an error.
    pub fn kill(&mut self) -> io::Result<()> {
        if self.reaped {
            return Ok(());
        }
        self.kill_rest()?;
        match self.child.kill() {
            Err(error) if error.kind() != io::ErrorKind::InvalidInput => Err(error),
            _ => Ok(()),
        }
    }

    fn finish(&mut self) -> io::Result<ExitStatus> {
        if !self.reaped {
            // stragglers die first; a group with live members keeps its id
            let _ = self.kill_rest();
            #[cfg(target_os = "linux")]
            self.guard.release();
        }
        let status = self.child.wait()?;
        self.reaped = true;
        Ok(status)
    }

    /// Whether the main process exited, without reaping it.
    #[cfg(target_os = "linux")]
    fn main_exited(&mut self, block: bool) -> io::Result<bool> {
        use nix::errno::Errno;
        use nix::sys::wait::{Id, WaitPidFlag, WaitStatus, waitid};
        if self.reaped {
            return Ok(true);
        }
        let mut flags = WaitPidFlag::WEXITED | WaitPidFlag::WNOWAIT;
        if !block {
            flags |= WaitPidFlag::WNOHANG;
        }
        loop {
            match waitid(Id::Pid(self.pid()?), flags) {
                Ok(WaitStatus::StillAlive) => return Ok(false),
                Ok(_) => return Ok(true),
                Err(Errno::EINTR) => {}
                Err(error) => return Err(io::Error::from(error)),
            }
        }
    }

    /// Whether the main process exited, reaping it here for lack of waitid.
    #[cfg(not(target_os = "linux"))]
    fn main_exited(&mut self, block: bool) -> io::Result<bool> {
        if block {
            self.child.wait()?;
            Ok(true)
        } else {
            Ok(self.child.try_wait()?.is_some())
        }
    }

    #[cfg(unix)]
    fn pid(&self) -> io::Result<nix::unistd::Pid> {
        let raw = i32::try_from(self.child.id())
            .map_err(|_| io::Error::other("process id out of range"))?;
        Ok(nix::unistd::Pid::from_raw(raw))
    }

    #[cfg(unix)]
    fn kill_rest(&self) -> io::Result<()> {
        use nix::errno::Errno;
        use nix::sys::signal::{Signal, killpg};
        #[cfg(target_os = "linux")]
        crate::linux::kill_tree(self.child.id());
        match killpg(self.pid()?, Signal::SIGKILL) {
            Ok(()) | Err(Errno::ESRCH) => Ok(()),
            Err(error) => Err(io::Error::from(error)),
        }
    }

    #[cfg(windows)]
    fn kill_rest(&self) -> io::Result<()> {
        self.job.terminate()
    }
}

impl Drop for ProcessTree {
    fn drop(&mut self) {
        if !self.reaped && self.kill().is_ok() {
            #[cfg(target_os = "linux")]
            self.guard.release();
            let _ = self.child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Read;
    use std::path::PathBuf;
    use std::process::Stdio;
    use std::thread;
    use std::time::{Duration, Instant};

    use super::*;

    // The helper test below runs as the parent or the grandchild, so no scripting host starts.
    const ROLE: &str = "NULLRADIX_PROCESS_TEST_ROLE";
    const PID_FILE: &str = "NULLRADIX_PROCESS_TEST_PID_FILE";
    const WAIT: &str = "NULLRADIX_PROCESS_TEST_WAIT";
    const HELPER_ARGS: [&str; 5] = [
        "--exact",
        "process::tests::tree_helper",
        "--ignored",
        "--nocapture",
        "--test-threads=1",
    ];
    // Only a failing run waits this long.
    const REPORT_DEADLINE: Duration = Duration::from_secs(90);

    fn quick_exit() -> Command {
        if cfg!(windows) {
            let mut command = Command::new("cmd");
            command.args(["/C", "exit 0"]);
            command
        } else {
            Command::new("true")
        }
    }

    fn wait_for_file(path: &std::path::Path) -> String {
        let deadline = Instant::now() + REPORT_DEADLINE;
        loop {
            if let Some(text) = reported(path) {
                return text;
            }
            assert!(
                Instant::now() < deadline,
                "{} did not appear",
                path.display()
            );
            thread::sleep(Duration::from_millis(50));
        }
    }

    fn reported(path: &std::path::Path) -> Option<String> {
        let text = fs::read_to_string(path).ok()?;
        (!text.trim().is_empty()).then(|| text.trim().to_owned())
    }

    /// The helper test as a child of this test binary, so no other program has to start.
    fn helper(role: &str) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(HELPER_ARGS)
            .env(ROLE, role)
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        command
    }

    /// A child starting a long-running grandchild, writing its pid and maybe waiting for it.
    fn parent_of_grandchild(pid_file: &std::path::Path, wait: bool) -> Command {
        let mut command = helper("parent");
        command.env(PID_FILE, pid_file).stderr(Stdio::piped());
        if wait {
            command.env(WAIT, "1");
        }
        command
    }

    #[test]
    #[ignore = "runs as the parent or the grandchild of the tree tests"]
    fn tree_helper() {
        let Some(role) = std::env::var_os(ROLE) else {
            return;
        };
        if role == "grandchild" {
            thread::sleep(Duration::from_secs(60));
            return;
        }
        let pid_file = PathBuf::from(std::env::var_os(PID_FILE).unwrap());
        let mut grandchild = helper("grandchild").stderr(Stdio::null()).spawn().unwrap();
        // renamed into place, so the test never reads half a pid
        let staging = pid_file.with_extension("part");
        fs::write(&staging, grandchild.id().to_string()).unwrap();
        fs::rename(&staging, &pid_file).unwrap();
        if std::env::var_os(WAIT).is_some() {
            grandchild.wait().unwrap();
        } else {
            // the grandchild outlives this parent on purpose
            drop(grandchild);
        }
    }

    fn stderr_of(tree: &mut ProcessTree) -> String {
        let mut text = String::new();
        if let Some(mut stderr) = tree.take_stderr() {
            let _ = stderr.read_to_string(&mut text);
        }
        text
    }

    /// The pid the grandchild reported; ends the test with the parent's stderr if it cannot.
    fn grandchild_of(tree: &mut ProcessTree, pid_file: &std::path::Path) -> u32 {
        let deadline = Instant::now() + REPORT_DEADLINE;
        loop {
            let exited = tree.try_wait().unwrap();
            if let Some(text) = reported(pid_file) {
                return text.parse().unwrap();
            }
            if let Some(status) = exited {
                // A grandchild started before the parent died holds its stderr open; end it first.
                let _ = tree.kill();
                let stderr = stderr_of(tree);
                panic!("the parent ended with {status} before the grandchild reported: {stderr}");
            }
            if Instant::now() >= deadline {
                tree.kill().unwrap();
                let stderr = stderr_of(tree);
                panic!("the parent ran {REPORT_DEADLINE:?} without a report: {stderr}");
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn assert_dies(pid: u32) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while process_alive(pid) {
            assert!(Instant::now() < deadline, "process {pid} survived");
            thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn the_current_process_is_alive() {
        assert!(process_alive(std::process::id()));
    }

    #[test]
    fn an_exited_process_is_not_alive() {
        let mut child = quick_exit().spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        assert!(!process_alive(pid));
    }

    #[test]
    fn detached_processes_run_in_their_directory_with_intact_arguments() {
        let dir = tempfile::tempdir().unwrap();
        let (program, args) = if cfg!(windows) {
            (
                "cmd",
                ["/C", "echo two words>out.txt"]
                    .map(OsString::from)
                    .to_vec(),
            )
        } else {
            let script = r#"printf '%s' "$1" > out.txt"#;
            let args = ["-c", script, "sh", "two words"].map(OsString::from);
            ("sh", args.to_vec())
        };
        spawn_detached(Path::new(program), &args, dir.path()).unwrap();
        assert_eq!(wait_for_file(&dir.path().join("out.txt")), "two words");
    }

    #[test]
    fn killing_a_tree_also_kills_the_grandchild() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("grandchild.pid");
        let mut tree = ProcessTree::spawn(&mut parent_of_grandchild(&pid_file, true)).unwrap();
        let grandchild = grandchild_of(&mut tree, &pid_file);
        assert!(process_alive(grandchild));
        tree.kill().unwrap();
        tree.wait().unwrap();
        assert_dies(grandchild);
    }

    #[test]
    fn waiting_ends_what_the_main_process_left_behind() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("grandchild.pid");
        let mut tree = ProcessTree::spawn(&mut parent_of_grandchild(&pid_file, false)).unwrap();
        let status = tree.wait().unwrap();
        assert!(
            status.success(),
            "the parent ended with {status}: {}",
            stderr_of(&mut tree)
        );
        assert_dies(wait_for_file(&pid_file).parse().unwrap());
        tree.kill().unwrap();
    }

    #[test]
    fn dropping_a_running_tree_kills_it() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("grandchild.pid");
        let mut tree = ProcessTree::spawn(&mut parent_of_grandchild(&pid_file, true)).unwrap();
        let grandchild = grandchild_of(&mut tree, &pid_file);
        let parent = tree.id();
        drop(tree);
        assert_dies(grandchild);
        assert_dies(parent);
    }

    #[test]
    fn killing_a_finished_tree_is_silent() {
        let mut tree = ProcessTree::spawn(&mut quick_exit()).unwrap();
        tree.wait().unwrap();
        tree.kill().unwrap();
    }
}
