//! Brings the plugin we installed up to this program, so an update never leaves stale hooks.

use std::path::{Path, PathBuf};
use std::thread;

use anyhow::Context;
use nullradix_api::AccountDto;
use nullradix_os::Paths;

use crate::claude::{ClaudeCli, SystemClaude};
use crate::claude_slots::default_claude_dir;
use crate::config::{Config, Profile};
use crate::install::{self, Outcome, Plan, Target, TargetReport};
use crate::plugin::{self, Custom, OWN_VERSION, Staged, StagedAge};

/// Why the plugin stayed as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Left {
    /// We never staged a plugin here, so it is not ours to change.
    NotOurs,
    /// A newer program staged it; replacing it would downgrade.
    Newer(String),
    /// The recorded version does not parse, so nothing proves it is older.
    Unreadable(String),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refresh {
    Left(Left),
    Ran {
        plugin: Staged,
        targets: Vec<TargetReport>,
        /// Folders whose installed plugin is after the staged one; they are left alone.
        newer: Vec<String>,
    },
}

/// Stages an older plugin again, then updates the folders that have it.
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
    let staged = match plugin::compare_copy(own, state.binary.as_deref()) {
        StagedAge::Newer => {
            let newer = state.binary.unwrap_or_default();
            return Ok(Refresh::Left(Left::Newer(newer)));
        }
        StagedAge::Unreadable => {
            let text = state.binary.unwrap_or_default();
            return Ok(Refresh::Left(Left::Unreadable(text)));
        }
        StagedAge::Older => plugin::stage(
            &root,
            plan.profile,
            plan.binary,
            plan.home,
            plan.customs,
            now_seconds,
            false,
        )?,
        // folders may still lag behind a copy that an earlier refresh could not hand on
        StagedAge::Current => Staged {
            version: state.version,
            written: 0,
            removed: 0,
            binary_copied: false,
        },
    };
    let id = plan.profile.plugin_id();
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

/// What the background job needs; it owns everything because it outlives the caller.
struct Job {
    profile: Profile,
    paths: Paths,
    home: Option<PathBuf>,
    accounts: Vec<AccountDto>,
    customs: Vec<Custom>,
}

impl Job {
    fn run(&self) -> anyhow::Result<Refresh> {
        let binary = std::env::current_exe().context("cannot find the running program")?;
        let home = self.home.as_deref();
        let base = install::claude_base(home, &self.paths);
        let default_dir = default_claude_dir(base);
        let home_dir = base.map(Path::to_path_buf).or_else(nullradix_os::home_dir);
        let found = install::targets(&self.accounts, default_dir.as_deref(), home_dir.as_deref());
        let plan = Plan {
            profile: self.profile,
            paths: &self.paths,
            binary: &binary,
            home,
            customs: &self.customs,
            dry_run: false,
        };
        let _lock = plugin::lock(&self.paths.data)?;
        refresh(
            &SystemClaude::find(),
            &found.found,
            &plan,
            OWN_VERSION,
            install::now_seconds(),
        )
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
            tracing::warn!(%version, "the plugin records a version that does not parse, left as it is");
        }
        Ok(Refresh::Ran {
            plugin,
            targets,
            newer,
        }) => {
            tracing::info!(
                version = %plugin.version,
                binary_copied = plugin.binary_copied,
                "plugin staged"
            );
            for target in targets {
                match target.outcome {
                    Outcome::Failed => tracing::warn!(
                        account = %target.name,
                        problem = target.problem.as_deref().unwrap_or_default(),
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

/// Refreshes the plugin in the background; the daemon does not wait for `claude`.
pub(crate) fn start(config: &Config, accounts: Vec<AccountDto>, customs: Vec<Custom>) {
    let job = Job {
        profile: config.profile,
        paths: config.paths.clone(),
        home: config.home().map(Path::to_path_buf),
        accounts,
        customs,
    };
    // a plain thread, so a stop of the daemon never waits for a slow claude
    let started = thread::Builder::new()
        .name(String::from("plugin-refresh"))
        .spawn(move || report(&job.run()));
    if let Err(error) = started {
        tracing::warn!(%error, "cannot start the plugin refresh");
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::{Value, json};

    use super::*;
    use crate::install::testing::{FakeClaude, mark_installed, setup, target};

    const STATE: &str = ".nullradix-stage.json";

    struct Machine {
        temp: tempfile::TempDir,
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
        assert!(claude.calls().iter().all(|c| c.starts_with(&only)));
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
}
