//! Brings the plugin we installed up to this program after an update.

use std::path::{Path, PathBuf};
use std::thread;

use anyhow::Context;
use nullradix_api::{AccountDto, CustomizationDto};
use nullradix_app::AppError;
use nullradix_app::accounts::AccountService;
use nullradix_app::customizations::CustomizationService;
use nullradix_app::dispatcher_config::DispatcherConfigService;
use nullradix_os::Paths;

use crate::claude::{ClaudeCli, SystemClaude};
use crate::claude_slots::default_claude_dir;
use crate::config::{Config, Profile};
use crate::install::{self, Outcome, Plan, Target, TargetReport};
use crate::plugin::{self, Custom, OWN_VERSION, Staged, StagedAge};

/// Cap on a problem text in the log.
const PROBLEM_LOG_BYTES: usize = 4096;

/// Why the plugin stayed as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Left {
    /// We never staged a plugin here.
    NotOurs,
    /// A newer program staged it.
    Newer(String),
    /// The recorded version does not parse.
    Unreadable(String),
    /// Claude Code did not answer `--version`; the text is what it said.
    NoClaude(String),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refresh {
    Left(Left),
    Ran {
        plugin: Staged,
        targets: Vec<TargetReport>,
        /// Folders with a plugin after the staged one; they stay as they are.
        newer: Vec<String>,
    },
}

/// Whether a folder holds a plugin of ours behind `staged`, not ahead of it.
fn lags(found: &[Target], id: &str, staged: &str) -> bool {
    found.iter().any(|target| {
        install::installed_version(&target.dir, id)
            .is_some_and(|version| version != staged && !plugin::is_after(&version, staged))
    })
}

/// Stages an older plugin again, then updates the folders with it.
pub(crate) fn refresh(
    claude: &dyn ClaudeCli,
    found: &[Target],
    plan: &Plan<'_>,
    own: &str,
    now_seconds: u64,
) -> anyhow::Result<Refresh> {
    let root = plugin::marketplace_dir(&plan.paths.data);
    let Some(state) = plugin::staged_by_us(&root, plan.profile) else {
        return Ok(Refresh::Left(Left::NotOurs));
    };
    let id = plan.profile.plugin_id();
    let age = plugin::compare_copy(own, state.binary.as_deref());
    match age {
        StagedAge::Newer => {
            return Ok(Refresh::Left(Left::Newer(state.binary.unwrap_or_default())));
        }
        StagedAge::Unreadable => {
            return Ok(Refresh::Left(Left::Unreadable(
                state.binary.unwrap_or_default(),
            )));
        }
        StagedAge::Older | StagedAge::Current => {}
    }
    if age == StagedAge::Older || lags(found, &id, &state.version) {
        let probe = claude.run(None, &["--version"]);
        if !probe.ok {
            return Ok(Refresh::Left(Left::NoClaude(probe.text)));
        }
    }
    let staged = if age == StagedAge::Older {
        plugin::stage(
            &root,
            plan.profile,
            plan.binary,
            plan.home,
            plan.customs,
            now_seconds,
            false,
        )?
    } else {
        // folders may still lag behind a copy an earlier refresh could not hand on
        Staged {
            version: state.version,
            written: 0,
            removed: 0,
            binary_copied: false,
        }
    };
    // Claude copies the whole folder; leftovers go first
    plugin::sweep_staged(&root, plan.profile);
    let mut targets = Vec::new();
    let mut newer = Vec::new();
    for target in found {
        // a folder without the plugin never asked for it
        let Some(installed) = install::installed_version(&target.dir, &id) else {
            continue;
        };
        if plugin::is_after(&installed, &staged.version) {
            newer.push(target.label.clone());
            continue;
        }
        targets.push(install::install_into(
            claude,
            target,
            plan.profile,
            &root,
            &staged,
            false,
        ));
    }
    Ok(Refresh::Ran {
        plugin: staged,
        targets,
        newer,
    })
}

/// What the daemon reads from its services for a refresh.
pub(crate) struct Inputs {
    pub(crate) accounts: Vec<AccountDto>,
    pub(crate) customs: Vec<Custom>,
    /// The `claude.command` of the dispatcher configuration.
    pub(crate) claude_command: String,
}

impl Inputs {
    /// Reads the lists from the services; staging without the customizations would drop them.
    pub(crate) async fn read(
        accounts: &AccountService,
        customizations: &CustomizationService,
        dispatcher: &DispatcherConfigService,
    ) -> Result<Self, AppError> {
        let (accounts, lines, configuration) =
            tokio::try_join!(accounts.list(), customizations.list(), dispatcher.get())?;
        Ok(Self {
            accounts: accounts.into_iter().map(AccountDto::from).collect(),
            customs: lines
                .iter()
                .filter_map(|line| Custom::of(&CustomizationDto::from(line)))
                .collect(),
            claude_command: configuration.config.claude.command,
        })
    }
}

/// What the background job owns; it outlives the caller.
struct Job {
    profile: Profile,
    paths: Paths,
    home: Option<PathBuf>,
    inputs: Inputs,
}

impl Job {
    fn run(&self, claude: &dyn ClaudeCli, binary: &Path) -> anyhow::Result<Refresh> {
        let home = self.home.as_deref();
        let base = install::claude_base(home, &self.paths);
        let default_dir = default_claude_dir(base);
        let home_dir = base.map(Path::to_path_buf).or_else(nullradix_os::home_dir);
        let found = install::targets(
            &self.inputs.accounts,
            default_dir.as_deref(),
            home_dir.as_deref(),
        );
        warn_rejected(&found.rejected);
        let plan = Plan {
            profile: self.profile,
            paths: &self.paths,
            binary,
            home,
            customs: &self.inputs.customs,
            dry_run: false,
        };
        let _lock = plugin::lock(&self.paths.data, || {})?;
        refresh(
            claude,
            &found.found,
            &plan,
            OWN_VERSION,
            install::now_seconds(),
        )
    }
}

/// The last `PROBLEM_LOG_BYTES` of a text, cut at a character.
fn tail(text: &str) -> &str {
    let mut start = text.len().saturating_sub(PROBLEM_LOG_BYTES);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

fn warn_rejected(rejected: &[TargetReport]) {
    for account in rejected {
        tracing::warn!(
            account = %account.name,
            dir = %account.dir,
            problem = tail(account.problem.as_deref().unwrap_or_default()),
            "the plugin refresh skips this account"
        );
    }
}

fn report(result: &anyhow::Result<Refresh>) {
    match result {
        Err(error) => tracing::warn!(error = %format!("{error:#}"), "cannot refresh the plugin"),
        Ok(Refresh::Left(Left::NotOurs)) => tracing::debug!("no plugin of ours to refresh"),
        Ok(Refresh::Left(Left::Newer(version))) => {
            tracing::info!(%version, "the plugin comes from a newer program, left as it is");
        }
        Ok(Refresh::Left(Left::Unreadable(version))) => {
            tracing::warn!(%version, "the plugin records an unreadable version, left as it is");
        }
        Ok(Refresh::Left(Left::NoClaude(text))) => {
            tracing::warn!(
                answer = tail(text),
                "claude does not run, so the plugin refresh is skipped"
            );
        }
        Ok(Refresh::Ran {
            plugin,
            targets,
            newer,
        }) => {
            if plugin.changed() {
                tracing::info!(
                    version = %plugin.version,
                    binary_copied = plugin.binary_copied,
                    "plugin staged"
                );
            }
            for target in targets {
                match target.outcome {
                    Outcome::Failed => tracing::warn!(
                        account = %target.name,
                        problem = tail(target.problem.as_deref().unwrap_or_default()),
                        "cannot refresh the plugin of this account"
                    ),
                    Outcome::Updated => {
                        tracing::info!(account = %target.name, "plugin updated");
                    }
                    _ => {}
                }
            }
            for name in newer {
                tracing::info!(account = %name, "the installed plugin is newer, left as it is");
            }
        }
    }
}

/// Refreshes the plugin in the background; the daemon never waits for `claude`.
pub(crate) fn start(config: &Config, inputs: Inputs) {
    let job = Job {
        profile: config.profile,
        paths: config.paths.clone(),
        home: config.home().map(Path::to_path_buf),
        inputs,
    };
    // a plain thread dies with the process, a blocking task would delay the stop
    let started = thread::Builder::new()
        .name(String::from("plugin-refresh"))
        .spawn(move || {
            let result = std::env::current_exe()
                .context("cannot find the running program")
                .and_then(|binary| {
                    let claude = SystemClaude::for_command(&job.inputs.claude_command);
                    job.run(&claude, &binary)
                });
            report(&result);
        });
    if let Err(error) = started {
        tracing::warn!(%error, "cannot start the plugin refresh");
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io;
    use std::sync::{Arc, Mutex, mpsc};

    use serde_json::{Value, json};

    use super::*;
    use crate::claude::Answer;
    use crate::install::testing::{FakeClaude, Gate, mark_installed, setup, target};

    const STATE: &str = ".nullradix-stage.json";

    struct Machine {
        temp: nullradix_testkit::TestDir,
        paths: Paths,
        binary: PathBuf,
    }

    impl Machine {
        fn new() -> Self {
            let (temp, paths, binary) = setup();
            Self {
                temp,
                paths,
                binary,
            }
        }

        fn root(&self) -> PathBuf {
            plugin::marketplace_dir(&self.paths.data)
        }

        fn placed(&self) -> PathBuf {
            self.root().join("nullradix/bin").join(if cfg!(windows) {
                "nullradix.exe"
            } else {
                "nullradix"
            })
        }

        /// The plugin as an install left it, staged by a program of version `recorded`.
        fn staged_by(&self, recorded: Option<&str>) -> Staged {
            let staged = plugin::stage(
                &self.root(),
                Profile::Release,
                &self.binary,
                None,
                &[],
                1000,
                false,
            )
            .unwrap();
            let path = self.root().join(STATE);
            let mut state: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            match recorded {
                Some(version) => state["binary"] = json!(version),
                None => {
                    state.as_object_mut().unwrap().remove("binary");
                }
            }
            fs::write(&path, serde_json::to_vec(&state).unwrap()).unwrap();
            staged
        }

        fn refresh(
            &self,
            claude: &FakeClaude,
            found: &[Target],
            customs: &[Custom],
        ) -> anyhow::Result<Refresh> {
            let plan = Plan {
                profile: Profile::Release,
                paths: &self.paths,
                binary: &self.binary,
                home: None,
                customs,
                dry_run: false,
            };
            refresh(claude, found, &plan, OWN_VERSION, 5000)
        }
    }

    #[test]
    fn a_plugin_we_never_staged_is_left_alone() {
        let machine = Machine::new();
        let folder = machine.root().join("nullradix/.claude-plugin");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("plugin.json"), "{}").unwrap();
        let claude = FakeClaude::default();
        let work = target("Work", machine.temp.path().join("work"));
        mark_installed(&work.dir, "0.0.1");

        let result = machine.refresh(&claude, &[work], &[]).unwrap();

        assert_eq!(result, Refresh::Left(Left::NotOurs));
        assert!(!machine.placed().exists());
        assert_eq!(claude.calls(), Vec::<String>::new());
    }

    #[test]
    fn an_older_copy_is_staged_again_and_handed_to_the_folders_that_have_it() {
        let machine = Machine::new();
        let first = machine.staged_by(Some("0.0.1"));
        fs::write(&machine.binary, b"binary two").unwrap();
        let work = target("Work", machine.temp.path().join("work"));
        let bare = target("Bare", machine.temp.path().join("bare"));
        mark_installed(&work.dir, &first.version);
        let claude = FakeClaude::default();

        let result = machine
            .refresh(&claude, &[work.clone(), bare.clone()], &[])
            .unwrap();

        let Refresh::Ran {
            plugin: staged,
            targets,
            newer,
        } = result
        else {
            panic!("{result:?}");
        };
        assert!(staged.binary_copied);
        assert_ne!(staged.version, first.version);
        assert_eq!(fs::read(machine.placed()).unwrap(), b"binary two");
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].outcome, Outcome::Updated, "{targets:?}");
        assert_eq!(newer, Vec::<String>::new());
        let calls = claude.calls();
        let prefix = work.dir.display().to_string();
        assert!(
            calls
                .iter()
                .any(|c| c.starts_with(&prefix) && c.contains("plugin update"))
        );
        let untouched = bare.dir.display().to_string();
        assert!(!calls.iter().any(|c| c.contains(&untouched)));
        let state = plugin::read_state(&machine.root()).unwrap();
        assert_eq!(state.binary.as_deref(), Some(OWN_VERSION));
    }

    #[test]
    fn a_copy_without_a_recorded_version_counts_as_older() {
        let machine = Machine::new();
        machine.staged_by(None);
        fs::write(&machine.binary, b"binary two").unwrap();

        let result = machine.refresh(&FakeClaude::default(), &[], &[]).unwrap();

        assert!(matches!(result, Refresh::Ran { .. }), "{result:?}");
        assert_eq!(fs::read(machine.placed()).unwrap(), b"binary two");
    }

    #[test]
    fn a_copy_from_a_newer_program_is_never_replaced() {
        let machine = Machine::new();
        machine.staged_by(Some("99.0.0"));
        fs::write(&machine.binary, b"binary two").unwrap();
        let claude = FakeClaude::default();
        let work = target("Work", machine.temp.path().join("work"));
        mark_installed(&work.dir, "0.0.1");

        let result = machine.refresh(&claude, &[work], &[]).unwrap();

        assert_eq!(result, Refresh::Left(Left::Newer(String::from("99.0.0"))));
        assert_eq!(fs::read(machine.placed()).unwrap(), b"binary");
        assert_eq!(claude.calls(), Vec::<String>::new());
    }

    #[test]
    fn a_recorded_version_that_does_not_parse_is_left_alone() {
        let machine = Machine::new();
        machine.staged_by(Some("banana"));
        fs::write(&machine.binary, b"binary two").unwrap();

        let result = machine.refresh(&FakeClaude::default(), &[], &[]).unwrap();

        assert_eq!(
            result,
            Refresh::Left(Left::Unreadable(String::from("banana")))
        );
        assert_eq!(fs::read(machine.placed()).unwrap(), b"binary");
    }

    #[test]
    fn a_current_copy_stays_but_a_folder_that_lags_gets_it() {
        let machine = Machine::new();
        let staged = machine.staged_by(Some(OWN_VERSION));
        fs::write(&machine.binary, b"binary two").unwrap();
        let lagging = target("Lagging", machine.temp.path().join("lagging"));
        let current = target("Current", machine.temp.path().join("current"));
        mark_installed(&lagging.dir, "0.0.1");
        mark_installed(&current.dir, &staged.version);
        let claude = FakeClaude::default();

        let result = machine
            .refresh(&claude, &[lagging.clone(), current], &[])
            .unwrap();

        let Refresh::Ran {
            plugin: after,
            targets,
            ..
        } = result
        else {
            panic!("{result:?}");
        };
        assert!(!after.changed());
        assert_eq!(after.version, staged.version);
        assert_eq!(fs::read(machine.placed()).unwrap(), b"binary");
        assert_eq!(targets[0].outcome, Outcome::Updated, "{targets:?}");
        assert_eq!(targets[1].outcome, Outcome::UpToDate, "{targets:?}");
        let only = lagging.dir.display().to_string();
        let calls = claude.calls();
        let probes = calls.iter().filter(|c| c.as_str() == "|--version");
        assert_eq!(probes.count(), 1);
        assert!(
            calls
                .iter()
                .all(|c| c.starts_with(&only) || c == "|--version")
        );
    }

    #[test]
    fn a_folder_with_a_newer_plugin_is_left_alone() {
        let machine = Machine::new();
        machine.staged_by(Some(OWN_VERSION));
        let ahead = target("Ahead", machine.temp.path().join("ahead"));
        mark_installed(&ahead.dir, "99.0.0");
        let claude = FakeClaude::default();

        let result = machine.refresh(&claude, &[ahead], &[]).unwrap();

        let Refresh::Ran { targets, newer, .. } = result else {
            panic!("{result:?}");
        };
        assert_eq!(targets, Vec::<TargetReport>::new());
        assert_eq!(newer, ["Ahead"]);
        assert_eq!(claude.calls(), Vec::<String>::new());
    }

    #[test]
    fn a_failing_update_keeps_the_staged_copy_and_the_next_refresh_retries_it() {
        let machine = Machine::new();
        let first = machine.staged_by(Some("0.0.1"));
        fs::write(&machine.binary, b"binary two").unwrap();
        let work = target("Work", machine.temp.path().join("work"));
        mark_installed(&work.dir, &first.version);
        let broken = FakeClaude {
            broken: vec!["plugin update"],
            ..FakeClaude::default()
        };

        let result = machine
            .refresh(&broken, std::slice::from_ref(&work), &[])
            .unwrap();

        let Refresh::Ran { targets, .. } = result else {
            panic!("{result:?}");
        };
        assert_eq!(targets[0].outcome, Outcome::Failed, "{targets:?}");
        assert_eq!(fs::read(machine.placed()).unwrap(), b"binary two");

        let retried = machine
            .refresh(&FakeClaude::default(), std::slice::from_ref(&work), &[])
            .unwrap();
        let Refresh::Ran { targets, .. } = retried else {
            panic!("{retried:?}");
        };
        assert_eq!(targets[0].outcome, Outcome::Updated, "{targets:?}");
    }

    #[test]
    fn customizations_stay_on_the_plugin_when_it_is_staged_again() {
        let machine = Machine::new();
        machine.staged_by(Some("0.0.1"));
        let line: nullradix_api::CustomizationDto = serde_json::from_value(json!({
            "point": "skill", "name": "mine", "kind": "new", "state": "active", "content": "own",
            "enabled": true, "base": "none", "standard": false, "problems": [],
            "warnings": [], "createdAt": 0, "updatedAt": 0, "version": 1,
        }))
        .unwrap();
        let customs = [Custom::of(&line).unwrap()];

        machine
            .refresh(&FakeClaude::default(), &[], &customs)
            .unwrap();

        let skill = machine.root().join("nullradix/skills/mine/SKILL.md");
        assert_eq!(fs::read_to_string(skill).unwrap(), "own");
    }

    #[test]
    fn a_claude_that_does_not_run_skips_the_whole_refresh() {
        let machine = Machine::new();
        machine.staged_by(Some("0.0.1"));
        fs::write(&machine.binary, b"binary two").unwrap();
        let claude = FakeClaude {
            broken: vec!["--version"],
            ..FakeClaude::default()
        };

        let result = machine.refresh(&claude, &[], &[]).unwrap();

        assert!(
            matches!(result, Refresh::Left(Left::NoClaude(_))),
            "{result:?}"
        );
        assert_eq!(fs::read(machine.placed()).unwrap(), b"binary");
        assert_eq!(claude.calls(), ["|--version"]);
    }

    /// Notes whether the program left aside still exists at each call.
    struct Seen {
        leftover: PathBuf,
        exists: std::cell::RefCell<Vec<bool>>,
    }

    impl ClaudeCli for Seen {
        fn run(&self, _config_dir: Option<&Path>, args: &[&str]) -> Answer {
            // the probe comes before the sweep and copies nothing
            if args != ["--version"] {
                self.exists.borrow_mut().push(self.leftover.exists());
            }
            Answer {
                ok: true,
                text: String::new(),
            }
        }
    }

    #[test]
    fn leftovers_next_to_the_staged_program_go_before_claude_copies_the_folder() {
        let machine = Machine::new();
        machine.staged_by(Some(OWN_VERSION));
        let placed = machine.placed();
        let name = placed.file_name().unwrap().to_string_lossy().into_owned();
        let leftover = placed.with_file_name(format!("{name}.old0"));
        fs::write(&leftover, b"old").unwrap();
        let lagging = target("Lagging", machine.temp.path().join("lagging"));
        mark_installed(&lagging.dir, "0.0.1");
        let seen = Seen {
            leftover,
            exists: std::cell::RefCell::new(Vec::new()),
        };
        let plan = Plan {
            profile: Profile::Release,
            paths: &machine.paths,
            binary: &machine.binary,
            home: None,
            customs: &[],
            dry_run: false,
        };

        refresh(&seen, &[lagging], &plan, OWN_VERSION, 5000).unwrap();

        let exists = seen.exists.borrow();
        assert!(exists.len() > 1, "{exists:?}");
        assert!(exists.iter().all(|found| !found), "{exists:?}");
    }

    #[derive(Clone, Default)]
    struct Buf(Arc<Mutex<Vec<u8>>>);

    impl io::Write for Buf {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl tracing_subscriber::fmt::MakeWriter<'_> for Buf {
        type Writer = Self;

        fn make_writer(&self) -> Self {
            self.clone()
        }
    }

    fn logged(run: impl FnOnce()) -> String {
        let buf = Buf::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(buf.clone())
            .with_ansi(false)
            .finish();
        tracing::subscriber::with_default(subscriber, run);
        let bytes = buf.0.lock().unwrap().clone();
        String::from_utf8(bytes).unwrap()
    }

    fn ran(changed: bool, targets: Vec<TargetReport>) -> Refresh {
        Refresh::Ran {
            plugin: Staged {
                version: String::from("0.3.1"),
                written: usize::from(changed),
                removed: 0,
                binary_copied: false,
            },
            targets,
            newer: Vec::new(),
        }
    }

    fn report_of(name: &str, outcome: Outcome, problem: Option<String>) -> TargetReport {
        TargetReport {
            name: name.to_owned(),
            dir: String::from("/claude"),
            outcome,
            problem,
        }
    }

    #[test]
    fn the_log_says_plugin_staged_only_when_something_changed() {
        let updated = || vec![report_of("Work", Outcome::Updated, None)];

        let quiet = logged(|| report(&Ok(ran(false, updated()))));
        let busy = logged(|| report(&Ok(ran(true, updated()))));

        assert!(!quiet.contains("plugin staged"), "{quiet}");
        assert!(quiet.contains("plugin updated"), "{quiet}");
        assert!(busy.contains("plugin staged"), "{busy}");
    }

    #[test]
    fn a_long_problem_is_logged_by_its_last_4096_bytes() {
        let long = format!("{}END", "x".repeat(10_000));
        let failed = vec![report_of("Work", Outcome::Failed, Some(long))];

        let text = logged(|| report(&Ok(ran(false, failed))));

        assert!(text.contains("END"), "{text}");
        assert!(!text.contains(&"x".repeat(PROBLEM_LOG_BYTES + 1)));
        let wide = "\u{e9}".repeat(PROBLEM_LOG_BYTES);
        let cut = tail(&wide);
        assert!(cut.len() <= PROBLEM_LOG_BYTES && cut.starts_with('\u{e9}'));
        assert_eq!(tail("short"), "short");
    }

    fn account(name: &str, dir: &str) -> AccountDto {
        serde_json::from_value(json!({
            "id": uuid::Uuid::now_v7(), "slug": name.to_lowercase(), "name": name,
            "configDir": dir, "enabled": true, "fallback": false, "limitFiveHour": null,
            "kind": "claude", "limitWeek": null, "hasRunToken": false, "pausedUntil": null, "pauseReason": null,
            "createdAt": 0, "updatedAt": 0, "version": 1,
        }))
        .unwrap()
    }

    fn codex_account(name: &str, dir: &str) -> AccountDto {
        AccountDto {
            kind: nullradix_api::AccountKindDto::Codex,
            ..account(name, dir)
        }
    }

    fn job(machine: &Machine, accounts: Vec<AccountDto>) -> Job {
        Job {
            profile: Profile::Release,
            paths: machine.paths.clone(),
            home: None,
            inputs: Inputs {
                accounts,
                customs: Vec::new(),
                claude_command: String::from("claude"),
            },
        }
    }

    #[test]
    fn an_account_with_an_unusable_folder_is_named_once_in_the_log() {
        let machine = Machine::new();
        let job = job(&machine, vec![account("Odd", "relative/dir")]);

        let text = logged(|| {
            job.run(&FakeClaude::default(), &machine.binary).unwrap();
        });

        assert_eq!(text.matches("Odd").count(), 1, "{text}");
        assert!(text.contains("not an absolute path"), "{text}");
    }

    #[test]
    fn a_codex_home_never_gets_a_claude_plugin_call() {
        let machine = Machine::new();
        let first = machine.staged_by(Some("0.0.1"));
        fs::write(&machine.binary, b"binary two").unwrap();
        let work = machine.temp.path().join("work");
        let home = machine.temp.path().join("codex-home");
        mark_installed(&work, &first.version);
        mark_installed(&home, &first.version);
        let accounts = vec![
            account("Work", work.to_str().unwrap()),
            codex_account("Gpt", home.to_str().unwrap()),
        ];
        let claude = FakeClaude::default();

        job(&machine, accounts)
            .run(&claude, &machine.binary)
            .unwrap();

        let calls = claude.calls();
        let work_dir = work.display().to_string();
        let home_dir = home.display().to_string();
        assert!(
            calls.iter().any(|call| call.starts_with(&work_dir)),
            "{calls:?}"
        );
        assert!(
            calls.iter().all(|call| !call.contains(&home_dir)),
            "{calls:?}"
        );
    }

    #[test]
    fn a_refresh_holds_the_staging_lock_across_its_claude_calls() {
        let machine = Machine::new();
        machine.staged_by(Some("0.0.1"));
        let data = machine.paths.data.clone();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let seen = std::thread::scope(|scope| {
            let worker = scope.spawn(|| {
                let claude = Gate::new(entered_tx, release_rx);
                job(&machine, Vec::new())
                    .run(&claude, &machine.binary)
                    .unwrap();
            });
            entered_rx.recv().unwrap();
            let other = fs::File::options()
                .create(true)
                .truncate(false)
                .write(true)
                .open(data.join("plugin.lock"))
                .unwrap();
            let busy = matches!(other.try_lock(), Err(fs::TryLockError::WouldBlock));
            release_tx.send(()).unwrap();
            worker.join().unwrap();
            (busy, other.try_lock().is_ok())
        });

        assert_eq!(seen, (true, true));
    }
}
