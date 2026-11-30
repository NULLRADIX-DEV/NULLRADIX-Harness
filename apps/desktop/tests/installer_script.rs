//! The installer script against real processes; this program is also the stand-in it finds.

#![allow(clippy::unwrap_used, clippy::panic, reason = "tests fail loudly")]

use std::process::ExitCode;

#[cfg(not(windows))]
fn main() -> ExitCode {
    // NSIS installers exist on Windows only
    ExitCode::SUCCESS
}

#[cfg(windows)]
fn main() -> ExitCode {
    windows::main()
}

#[cfg(windows)]
mod windows {
    use std::env;
    use std::fs;
    use std::panic;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, ExitCode, Stdio};
    use std::thread;
    use std::time::Duration;

    const SCRIPT: &str = include_str!("../windows/nullradix-installer.ps1");
    /// Written beside the stand-in when the script asks it to stop.
    const STOP_ASKED: &str = "stop-asked";

    pub(super) fn main() -> ExitCode {
        let args: Vec<String> = env::args().skip(1).collect();
        match args.first().map(String::as_str) {
            Some("--stand-in") => {
                thread::sleep(Duration::from_secs(120));
                return ExitCode::SUCCESS;
            }
            // the polite stop the script tries before it ends a daemon; it notes the arguments
            Some("stop") => {
                let beside = env::current_exe().unwrap().with_file_name(STOP_ASKED);
                fs::write(beside, args.join(" ")).unwrap();
                return ExitCode::SUCCESS;
            }
            _ => {}
        }
        let cases: [(&str, fn()); 6] = [
            (
                "runs_are_counted_moved_aside_and_ended_on_uninstall",
                runs_are_counted_moved_aside_and_ended_on_uninstall,
            ),
            (
                "an_update_asks_its_daemon_to_stop_and_keeps_a_run",
                an_update_asks_its_daemon_to_stop_and_keeps_a_run,
            ),
            (
                "programs_that_are_not_ours_are_left_alone",
                programs_that_are_not_ours_are_left_alone,
            ),
            (
                "an_install_removes_only_the_web_build_of_an_earlier_install",
                an_install_removes_only_the_web_build_of_an_earlier_install,
            ),
            (
                "the_path_gets_the_folder_once_and_loses_it_again",
                the_path_gets_the_folder_once_and_loses_it_again,
            ),
            ("a_missing_folder_is_reported", a_missing_folder_is_reported),
        ];
        let mut failed = 0;
        for (name, case) in cases {
            if panic::catch_unwind(case).is_ok() {
                println!("test {name} ... ok");
            } else {
                println!("test {name} ... FAILED");
                failed += 1;
            }
        }
        if failed == 0 {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        }
    }

    struct Folder {
        root: tempfile::TempDir,
    }

    impl Folder {
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            fs::create_dir(root.path().join("install")).unwrap();
            Self { root }
        }

        fn install(&self) -> PathBuf {
            self.root.path().join("install")
        }

        fn script(&self, mode: &str) -> i32 {
            self.script_with(mode, Some(&self.install()), &[])
        }

        /// Runs the script with this folder, or none, and further arguments.
        fn script_with(&self, mode: &str, dir: Option<&Path>, extra: &[&str]) -> i32 {
            let file = self.root.path().join("installer.ps1");
            fs::write(&file, SCRIPT).unwrap();
            let mut command = Command::new("powershell.exe");
            command
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                ])
                .arg(&file)
                .args(["-Mode", mode])
                .args(extra)
                .env_remove("NULLRADIX_BIN_DIR");
            if let Some(dir) = dir {
                command.env("NULLRADIX_BIN_DIR", dir);
            }
            command.status().unwrap().code().unwrap()
        }

        /// This program under `name` below the install folder, waiting with these arguments.
        fn stand_in(&self, name: &str, role: &str) -> Child {
            let program = self.install().join(name);
            if let Some(dir) = program.parent() {
                fs::create_dir_all(dir).unwrap();
            }
            fs::copy(env::current_exe().unwrap(), &program).unwrap();
            self.again(name, role)
        }

        /// One more process of a stand-in already in place.
        fn again(&self, name: &str, role: &str) -> Child {
            Command::new(self.install().join(name))
                .args(["--stand-in", role])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap()
        }

        fn names(&self) -> Vec<String> {
            fs::read_dir(self.install())
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        }
    }

    fn still_runs(child: &mut Child) -> bool {
        child.try_wait().unwrap().is_none()
    }

    fn end(mut child: Child) {
        let _ = child.kill();
        let _ = child.wait();
    }

    fn runs_are_counted_moved_aside_and_ended_on_uninstall() {
        let folder = Folder::new();
        let mut run = folder.stand_in("nullradix.exe", "run-supervisor");
        assert_eq!(folder.script("runs"), 1);
        assert_eq!(folder.script("servers"), 0);
        assert_eq!(folder.script("update"), 0);
        assert!(still_runs(&mut run), "an update keeps runs going");
        let names = folder.names();
        assert!(!names.contains(&String::from("nullradix.exe")), "{names:?}");
        assert!(
            names
                .iter()
                .any(|name| name.starts_with("nullradix.exe.nullradix-old-")),
            "{names:?}"
        );
        // the run keeps counting from its renamed program
        assert_eq!(folder.script("runs"), 1);
        assert_eq!(folder.script("uninstall"), 0);
        assert!(run.wait().is_ok());
        assert_eq!(folder.names(), Vec::<String>::new());
    }

    fn an_update_asks_its_daemon_to_stop_and_keeps_a_run() {
        let folder = Folder::new();
        let mut daemon = folder.stand_in("nullradix.exe", "serve");
        let mut run = folder.again("nullradix.exe", "run-supervisor");
        let mut app = folder.stand_in("nullradix-desktop.exe", "--hidden");
        assert_eq!(folder.script("servers"), 2);
        assert_eq!(folder.script("runs"), 1);
        assert_eq!(folder.script("update"), 0);
        // the stop names the daemon of this folder; one of another install is never asked
        let asked = fs::read_to_string(folder.install().join(STOP_ASKED)).unwrap();
        assert_eq!(asked, format!("stop --pid {}", daemon.id()));
        assert!(daemon.wait().is_ok());
        assert!(app.wait().is_ok());
        assert!(still_runs(&mut run), "an update keeps runs going");
        assert_eq!(folder.script("servers"), 0);
        assert_eq!(folder.script("runs"), 1);
        end(run);
    }

    fn programs_that_are_not_ours_are_left_alone() {
        let folder = Folder::new();
        let mut other = folder.stand_in("other.exe", "serve");
        let mut nested = folder.stand_in(r"tools\nullradix.exe", "run-supervisor");
        assert_eq!(folder.script("servers"), 0);
        assert_eq!(folder.script("runs"), 0);
        assert_eq!(folder.script("uninstall"), 0);
        assert!(
            still_runs(&mut other),
            "a program of someone else keeps running"
        );
        assert!(
            still_runs(&mut nested),
            "a program in a subfolder keeps running"
        );
        let mut names = folder.names();
        names.sort();
        assert_eq!(names, ["other.exe", "tools"]);
        assert!(folder.install().join(r"tools\nullradix.exe").is_file());
        end(other);
        end(nested);
    }

    fn an_install_removes_only_the_web_build_of_an_earlier_install() {
        let folder = Folder::new();
        let web = folder.install().join("web");
        fs::create_dir(&web).unwrap();
        fs::write(web.join("index.html"), "<html></html>").unwrap();
        // a folder named web without our app next to it is not ours
        assert_eq!(folder.script("install"), 0);
        assert!(web.join("index.html").is_file());
        fs::write(folder.install().join("nullradix-desktop.exe"), "").unwrap();
        assert_eq!(folder.script("install"), 0);
        assert!(!web.exists());
    }

    fn registry(script: &str) -> String {
        let output = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    fn the_path_gets_the_folder_once_and_loses_it_again() {
        let folder = Folder::new();
        let key = format!(r"Software\NullradixInstallerTest{}", std::process::id());
        let start = r"C:\tools;%USERPROFILE%\bin";
        registry(&format!(
            r"$k = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('{key}'); $k.SetValue('Path', '{start}', 'ExpandString'); $k.Close()"
        ));
        let read = || {
            registry(&format!(
                r"$k = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('{key}'); $k.GetValue('Path', '', 'DoNotExpandEnvironmentNames'); $k.GetValueKind('Path'); $k.Close()"
            ))
        };
        let install = folder.install();
        let on_key = ["-PathKey", key.as_str()];
        let added = format!("{start};{}\r\nExpandString", install.display());
        assert_eq!(folder.script_with("path-add", Some(&install), &on_key), 0);
        assert_eq!(read(), added);
        // a second install adds nothing, also when the folder is spelled with a trailing slash
        let slashed = PathBuf::from(format!("{}\\", install.display()));
        assert_eq!(folder.script_with("path-add", Some(&slashed), &on_key), 0);
        assert_eq!(read(), added);
        assert_eq!(
            folder.script_with("path-remove", Some(&install), &on_key),
            0
        );
        assert_eq!(read(), format!("{start}\r\nExpandString"));
        assert_eq!(
            folder.script_with("path-remove", Some(&install), &on_key),
            0
        );
        registry(&format!(
            r"[Microsoft.Win32.Registry]::CurrentUser.DeleteSubKeyTree('{key}')"
        ));
        assert!(Path::new(&install).is_dir());
    }

    fn a_missing_folder_is_reported() {
        let folder = Folder::new();
        // below zero: a count of 1 would read as one running session
        assert_eq!(folder.script_with("update", None, &[]), -1);
        assert_eq!(folder.script_with("runs", None, &[]), -1);
    }
}
