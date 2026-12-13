//! The plugin install behind the settings page; the steps are the ones `nullradix install` takes.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use nullradix_app::accounts::AccountService;
use nullradix_app::customizations::CustomizationService;
use nullradix_app::dispatcher_config::DispatcherConfigService;
use nullradix_app::plugin::{
    AccountInstall, AccountPlugin, AccountState, InstallOutcome, PluginError, PluginInstall,
    PluginInstaller, PluginStatus,
};
use nullradix_os::Paths;

use crate::claude::{ClaudeCli, NOT_FOUND, SystemClaude};
use crate::claude_slots::default_claude_dir;
use crate::config::{Config, Profile};
use crate::install::{self, Outcome, Plan, TargetReport, Targets};
use crate::plugin::{self, OWN_VERSION};
use crate::refresh::Inputs;

/// Where this daemon keeps its plugin; the lists it needs are read again for every call.
pub(crate) struct DaemonPlugin {
    profile: Profile,
    paths: Paths,
    home: Option<PathBuf>,
    accounts: Arc<AccountService>,
    customizations: Arc<CustomizationService>,
    dispatcher: Arc<DispatcherConfigService>,
}

impl DaemonPlugin {
    pub(crate) fn new(
        config: &Config,
        accounts: Arc<AccountService>,
        customizations: Arc<CustomizationService>,
        dispatcher: Arc<DispatcherConfigService>,
    ) -> Self {
        Self {
            profile: config.profile,
            paths: config.paths.clone(),
            home: config.home().map(Path::to_path_buf),
            accounts,
            customizations,
            dispatcher,
        }
    }

    async fn inputs(&self) -> Result<Inputs, PluginError> {
        Inputs::read(&self.accounts, &self.customizations, &self.dispatcher)
            .await
            .map_err(|error| PluginError::Failed(error.to_string()))
    }

    fn setup(&self) -> Setup {
        Setup {
            profile: self.profile,
            paths: self.paths.clone(),
            home: self.home.clone(),
        }
    }
}

/// What the blocking steps need of the daemon.
#[derive(Clone)]
struct Setup {
    profile: Profile,
    paths: Paths,
    home: Option<PathBuf>,
}

impl Setup {
    fn targets(&self, inputs: &Inputs) -> Targets {
        let home = self.home.as_deref();
        let base = install::claude_base(home, &self.paths);
        let default_dir = default_claude_dir(base);
        let home_dir = base.map(Path::to_path_buf).or_else(nullradix_os::home_dir);
        install::targets(
            &inputs.accounts,
            default_dir.as_deref(),
            home_dir.as_deref(),
        )
    }
}

fn failed(error: &anyhow::Error) -> PluginError {
    PluginError::Failed(format!("{error:#}"))
}

fn account_state(report: &TargetReport) -> AccountState {
    match report.outcome {
        Outcome::UpToDate => AccountState::Current,
        Outcome::WouldUpdate => AccountState::Outdated,
        Outcome::WouldInstall => AccountState::NotInstalled,
        Outcome::Failed | Outcome::Installed | Outcome::Updated => AccountState::Failed,
    }
}

/// Reads what is installed and what an install would do; changes nothing.
fn read_status(setup: &Setup, inputs: &Inputs, binary: &Path) -> Result<PluginStatus, PluginError> {
    let root = plugin::marketplace_dir(&setup.paths.data);
    let staged_version = plugin::staged_by_us(&root, setup.profile).map(|state| state.version);
    let staged = plugin::stage(
        &root,
        setup.profile,
        binary,
        setup.home.as_deref(),
        &inputs.customs,
        install::now_seconds(),
        true,
    )
    .map_err(|error| failed(&error))?;
    let found = setup.targets(inputs);
    let id = setup.profile.plugin_id();
    let mut accounts: Vec<AccountPlugin> = found
        .rejected
        .into_iter()
        .map(|report| AccountPlugin {
            name: report.name,
            folder: report.dir,
            installed_version: None,
            state: AccountState::Failed,
            problem: report.problem,
        })
        .collect();
    accounts.extend(found.found.iter().map(|target| {
        let report = install::preview(target, setup.profile, &staged);
        AccountPlugin {
            name: target.label.clone(),
            folder: target.dir.display().to_string(),
            installed_version: install::installed_version(&target.dir, &id)
                .filter(|version| !version.is_empty()),
            state: account_state(&report),
            problem: None,
        }
    }));
    Ok(PluginStatus {
        daemon_version: String::from(OWN_VERSION),
        staged_version,
        accounts,
    })
}

fn outcome_of(report: TargetReport) -> AccountInstall {
    let (outcome, problem) = match report.outcome {
        Outcome::Installed => (InstallOutcome::Installed, report.problem),
        Outcome::Updated => (InstallOutcome::Updated, report.problem),
        Outcome::UpToDate => (InstallOutcome::UpToDate, report.problem),
        Outcome::Failed | Outcome::WouldInstall | Outcome::WouldUpdate => (
            InstallOutcome::Failed,
            Some(
                report
                    .problem
                    .unwrap_or_else(|| String::from("the install did not run")),
            ),
        ),
    };
    AccountInstall {
        name: report.name,
        folder: report.dir,
        outcome,
        problem,
    }
}

/// Stages the plugin and installs it into every account, under the staging lock.
fn run_install(
    claude: &dyn ClaudeCli,
    setup: &Setup,
    inputs: &Inputs,
    binary: &Path,
) -> Result<PluginInstall, PluginError> {
    let probe = claude.run(None, &["--version"]);
    if !probe.ok {
        let text = probe.text.trim().to_owned();
        return Err(if text == NOT_FOUND {
            PluginError::NoClaude(text)
        } else {
            PluginError::ClaudeFailed(text)
        });
    }
    let plan = Plan {
        profile: setup.profile,
        paths: &setup.paths,
        binary,
        home: setup.home.as_deref(),
        customs: &inputs.customs,
        dry_run: false,
    };
    let summary = install::locked_install(claude, setup.targets(inputs), None, &plan, || {
        tracing::info!("waiting for another plugin install");
    })
    .map_err(|error| failed(&error))?;
    Ok(PluginInstall {
        version: summary.plugin.version,
        accounts: summary.targets.into_iter().map(outcome_of).collect(),
    })
}

fn binary() -> Result<PathBuf, PluginError> {
    std::env::current_exe()
        .map_err(|error| PluginError::Failed(format!("cannot find the running program: {error}")))
}

fn stopped(error: &tokio::task::JoinError) -> PluginError {
    PluginError::Failed(format!("the install stopped unexpectedly: {error}"))
}

#[async_trait]
impl PluginInstaller for DaemonPlugin {
    async fn status(&self) -> Result<PluginStatus, PluginError> {
        let inputs = self.inputs().await?;
        let setup = self.setup();
        let binary = binary()?;
        tokio::task::spawn_blocking(move || read_status(&setup, &inputs, &binary))
            .await
            .map_err(|error| stopped(&error))?
    }

    async fn install(&self) -> Result<PluginInstall, PluginError> {
        let inputs = self.inputs().await?;
        let setup = self.setup();
        let binary = binary()?;
        tokio::task::spawn_blocking(move || {
            let claude = SystemClaude::for_command(&inputs.claude_command);
            run_install(&claude, &setup, &inputs, &binary)
        })
        .await
        .map_err(|error| stopped(&error))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::testing::{FakeClaude, mark_installed, setup as machine};

    struct Fixture {
        temp: nullradix_testkit::TestDir,
        setup: Setup,
        binary: PathBuf,
    }

    fn fixture() -> Fixture {
        let (temp, paths, binary) = machine();
        let setup = Setup {
            profile: Profile::Release,
            paths,
            home: Some(temp.path().to_path_buf()),
        };
        Fixture {
            temp,
            setup,
            binary,
        }
    }

    fn inputs(folders: &[(&str, &Path)]) -> Inputs {
        let accounts = folders
            .iter()
            .map(|(name, dir)| {
                serde_json::from_value(serde_json::json!({
                    "id": uuid::Uuid::now_v7(),
                    "slug": name.to_lowercase(),
                    "name": name,
                    "configDir": dir.display().to_string(),
                    "enabled": true,
                    "fallback": false,
                    "limitFiveHour": null,
                    "limitWeek": null,
                    "kind": "claude",
                    "hasRunToken": false,
                    "pausedUntil": null,
                    "pauseReason": null,
                    "createdAt": 0,
                    "updatedAt": 0,
                    "version": 1,
                }))
                .unwrap()
            })
            .collect();
        Inputs {
            accounts,
            customs: Vec::new(),
            claude_command: String::from("claude"),
        }
    }

    #[test]
    fn the_status_follows_an_install_from_not_installed_to_current() {
        let fixture = fixture();
        let work = fixture.temp.path().join("work");
        let inputs = inputs(&[("Work", &work)]);
        let before = read_status(&fixture.setup, &inputs, &fixture.binary).unwrap();
        assert_eq!(before.staged_version, None);
        assert_eq!(before.accounts[0].state, AccountState::NotInstalled);
        assert_eq!(before.accounts[0].installed_version, None);

        let claude = FakeClaude::default();
        let done = run_install(&claude, &fixture.setup, &inputs, &fixture.binary).unwrap();
        assert_eq!(done.accounts[0].outcome, InstallOutcome::Installed);

        let after = read_status(&fixture.setup, &inputs, &fixture.binary).unwrap();
        assert_eq!(after.staged_version.as_deref(), Some(done.version.as_str()));
        assert_eq!(after.accounts[0].state, AccountState::Current);
        assert_eq!(
            after.accounts[0].installed_version.as_deref(),
            Some(done.version.as_str())
        );
        let again = run_install(&claude, &fixture.setup, &inputs, &fixture.binary).unwrap();
        assert_eq!(again.accounts[0].outcome, InstallOutcome::UpToDate);
    }

    #[test]
    fn a_status_read_changes_nothing_on_disk() {
        let fixture = fixture();
        let work = fixture.temp.path().join("work");
        read_status(&fixture.setup, &inputs(&[("Work", &work)]), &fixture.binary).unwrap();
        assert!(!plugin::marketplace_dir(&fixture.setup.paths.data).exists());
    }

    #[test]
    fn an_older_install_reads_as_outdated_and_an_install_updates_it() {
        let fixture = fixture();
        let work = fixture.temp.path().join("work");
        let inputs = inputs(&[("Work", &work)]);
        let claude = FakeClaude::default();
        run_install(&claude, &fixture.setup, &inputs, &fixture.binary).unwrap();
        mark_installed(&work, "0.0.1");
        let status = read_status(&fixture.setup, &inputs, &fixture.binary).unwrap();
        assert_eq!(status.accounts[0].state, AccountState::Outdated);
        assert_eq!(
            status.accounts[0].installed_version.as_deref(),
            Some("0.0.1")
        );
        let done = run_install(&claude, &fixture.setup, &inputs, &fixture.binary).unwrap();
        assert_eq!(done.accounts[0].outcome, InstallOutcome::Updated);
    }

    #[test]
    fn a_missing_claude_stops_the_install_before_anything_is_staged() {
        let fixture = fixture();
        let work = fixture.temp.path().join("work");
        let claude = FakeClaude {
            broken: vec!["--version"],
            says: vec![("--version", NOT_FOUND)],
            ..FakeClaude::default()
        };
        let error = run_install(
            &claude,
            &fixture.setup,
            &inputs(&[("Work", &work)]),
            &fixture.binary,
        )
        .unwrap_err();
        assert_eq!(error, PluginError::NoClaude(String::from(NOT_FOUND)));
        assert!(!plugin::marketplace_dir(&fixture.setup.paths.data).exists());
    }

    #[test]
    fn a_claude_that_fails_its_version_is_not_reported_as_missing() {
        let fixture = fixture();
        let work = fixture.temp.path().join("work");
        let claude = FakeClaude {
            broken: vec!["--version"],
            says: vec![("--version", "claude did not answer within 120 s")],
            ..FakeClaude::default()
        };
        let folders = inputs(&[("Work", &work)]);
        let error = run_install(&claude, &fixture.setup, &folders, &fixture.binary).unwrap_err();
        assert!(matches!(error, PluginError::ClaudeFailed(_)), "{error:?}");
    }

    #[test]
    fn an_account_already_off_at_user_scope_installs_and_a_broken_one_fails_alone() {
        let fixture = fixture();
        let first = fixture.temp.path().join("first");
        let inputs = inputs(&[("Private", &first)]);
        let claude = FakeClaude {
            broken: vec!["plugin disable"],
            says: vec![(
                "plugin disable",
                "Plugin \"nullradix@nullradix-local\" is already disabled at user scope",
            )],
            ..FakeClaude::default()
        };
        let done = run_install(&claude, &fixture.setup, &inputs, &fixture.binary).unwrap();
        assert_eq!(done.accounts[0].outcome, InstallOutcome::Installed);
        assert_eq!(done.accounts[0].problem, None);

        let second = fixture.temp.path().join("second");
        let inputs = self::inputs(&[("Company", &second)]);
        let broken = FakeClaude {
            broken: vec!["plugin install"],
            says: vec![("plugin install", "no network")],
            ..FakeClaude::default()
        };
        let done = run_install(&broken, &fixture.setup, &inputs, &fixture.binary).unwrap();
        assert_eq!(done.accounts[0].outcome, InstallOutcome::Failed);
        assert!(
            done.accounts[0]
                .problem
                .as_deref()
                .unwrap()
                .contains("no network")
        );
    }

    #[test]
    fn a_relative_account_folder_is_a_failed_account_in_both_reads() {
        let fixture = fixture();
        let inputs = inputs(&[("Odd", Path::new("relative/dir"))]);
        let status = read_status(&fixture.setup, &inputs, &fixture.binary).unwrap();
        assert_eq!(status.accounts[0].state, AccountState::Failed);
        assert!(
            status.accounts[0]
                .problem
                .as_deref()
                .unwrap()
                .contains("absolute")
        );
        let done = run_install(
            &FakeClaude::default(),
            &fixture.setup,
            &inputs,
            &fixture.binary,
        )
        .unwrap();
        assert_eq!(done.accounts[0].outcome, InstallOutcome::Failed);
    }
}
