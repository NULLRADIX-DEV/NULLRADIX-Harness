use std::io::{self, BufRead, Write};
use std::path::Path;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, bail};
use clap::Subcommand;
use nullradix_api::{
    BackupReasonDto, BackupsDto, LastRestoreDto, RestoreBackup, RestoreOutcomeDto,
};
use nullradix_app::backups::{LastRestore, RestoreOutcome};
use nullradix_client::ClientError;
use nullradix_domain::backup::BackupName;

use crate::config::{Config, Overrides, Profile};
use crate::connect::{connect, daemon_running};
use crate::database_backups;

const POLL: Duration = Duration::from_millis(500);
/// How often the CLI says it still waits for a restore of a large database.
const PROGRESS_EVERY: Duration = Duration::from_secs(30);

#[derive(Subcommand)]
pub(crate) enum BackupCommand {
    /// Write a backup of the database now
    Create,
    /// List the backups, newest first, with the schedule
    List {
        /// Print JSON instead of a table
        #[arg(long)]
        json: bool,
    },
    /// Replace the database with a backup; works also while the daemon cannot start
    Restore {
        /// A backup name of the list or a database file; `./name` for a file named like a backup
        file: String,
        /// Skip typing the name to confirm
        #[arg(long)]
        yes: bool,
    },
}

pub(crate) fn run(
    command: BackupCommand,
    profile: Profile,
    home: Option<&Path>,
) -> anyhow::Result<ExitCode> {
    match command {
        BackupCommand::Create => {
            let backup = connect(profile, home)?.create_backup()?;
            println!("{} ({})", backup.name, size_text(backup.size));
            Ok(ExitCode::SUCCESS)
        }
        BackupCommand::List { json } => {
            let backups = connect(profile, home)?.list_backups()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&backups)?);
            } else {
                print!("{}", table(&backups));
            }
            Ok(ExitCode::SUCCESS)
        }
        BackupCommand::Restore { file, yes } => {
            let (file, name) = source(&file)?;
            let confirm = if yes {
                name.clone()
            } else {
                typed_confirmation(&name)?
            };
            if confirm != name {
                bail!("the typed name does not match {name}; nothing was restored");
            }
            if daemon_running(profile, home)? {
                restore(profile, home, file, confirm)
            } else {
                restore_offline(profile, home, &file, &confirm)
            }
        }
    }
}

const fn reason_text(reason: BackupReasonDto) -> &'static str {
    match reason {
        BackupReasonDto::Scheduled => "scheduled",
        BackupReasonDto::Manual => "manual",
        BackupReasonDto::PreMigration => "pre-migration",
        BackupReasonDto::PreRestore => "pre-restore",
    }
}

#[allow(clippy::cast_precision_loss, reason = "a rounded size for people")]
fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn schedule_text(backups: &BackupsDto) -> String {
    let settings = &backups.settings;
    let kept = format!(
        "keeping {} and {} before updates or restores",
        settings.keep, settings.keep_safety
    );
    if settings.enabled {
        format!("every {} h, {kept}", settings.interval_hours)
    } else {
        format!("schedule off, {kept}")
    }
}

fn table(backups: &BackupsDto) -> String {
    let mut lines = vec![format!("{} ({})", backups.folder, schedule_text(backups))];
    if let Some(problem) = &backups.folder_problem {
        lines.push(format!("folder not used: {problem}"));
    } else if backups.items.is_empty() {
        lines.push(String::from("no backups yet"));
    }
    lines.extend(backups.items.iter().map(|backup| {
        format!(
            "{}  {:<13}  {}",
            backup.name,
            reason_text(backup.reason),
            size_text(backup.size)
        )
    }));
    if let Some(failure) = &backups.last_failure {
        lines.push(format!("last scheduled backup failed: {}", failure.detail));
    }
    if let Some(last) = &backups.last_restore {
        lines.push(format!(
            "last restore: {}",
            outcome_line(last.outcome, &last.source, &last.detail)
        ));
        lines.extend(key_note(last).map(str::to_owned));
    }
    lines.join("\n") + "\n"
}

/// Says what to do when the restored database holds tokens whose data key is not on this machine.
fn key_note(last: &LastRestoreDto) -> Option<&'static str> {
    (last.vault_key_present == Some(false)).then_some(
        "the data key of this database is not on this machine, so stored tokens cannot be read: run `nullradix confirm`, then reset the secrets in Settings > Accounts and enter the tokens again",
    )
}

/// The data key never travels in a backup; said after a restore that cannot tell.
const KEY_NOT_IN_BACKUPS: &str = "the data key is not part of a backup: if Settings > Accounts says the secrets are locked, run `nullradix confirm`, then reset the secrets there and enter the tokens again; an account restored without a sealed token needs its token entered again too";

fn outcome_line(outcome: RestoreOutcomeDto, source: &str, detail: &str) -> String {
    match outcome {
        RestoreOutcomeDto::Restored => format!("restored {source}; {detail}"),
        RestoreOutcomeDto::Refused => format!("{source} was not restored: {detail}"),
        RestoreOutcomeDto::Failed => format!("restoring {source} failed: {detail}"),
    }
}

/// A backup name stays as it is; a path becomes absolute for the daemon.
fn source(file: &str) -> anyhow::Result<(String, String)> {
    if BackupName::parse(file).is_some() {
        return Ok((file.to_owned(), file.to_owned()));
    }
    let path = std::path::absolute(file).with_context(|| format!("cannot resolve {file}"))?;
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .with_context(|| format!("{file} names no file"))?;
    Ok((path.to_string_lossy().into_owned(), name))
}

fn typed_confirmation(name: &str) -> anyhow::Result<String> {
    println!(
        "This replaces the whole database with {name}: boards, tickets, settings and browser sessions go back to that moment, and what changed since then is gone."
    );
    println!(
        "Stored tokens come back encrypted; the data key is not part of a backup, and an account restored without a sealed token needs its token entered again."
    );
    println!("Runs must have ended. A backup of the current database is taken first.");
    print!("Type {name} to restore: ");
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin()
        .lock()
        .read_line(&mut line)
        .context("cannot read the confirmation")?;
    Ok(line.trim().to_owned())
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}

fn exit_of(outcome: RestoreOutcomeDto) -> ExitCode {
    if outcome == RestoreOutcomeDto::Restored {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Asks the running daemon to restore, then follows it through its restart.
fn restore(
    profile: Profile,
    home: Option<&Path>,
    file: String,
    confirm: String,
) -> anyhow::Result<ExitCode> {
    let mut client = connect(profile, home)?;
    let asked = now_millis();
    let started = client.restore_backup(&RestoreBackup { file, confirm })?;
    println!("{} is checked; the daemon restarts with it", started.source);
    let begun = Instant::now();
    let mut said = begun;
    loop {
        thread::sleep(POLL);
        let backups = match client.list_backups() {
            Ok(backups) => Some(backups),
            // the daemon takes no connections for a moment while it swaps
            Err(ClientError::Unreachable { .. }) => None,
            // the restored database may hold another token; the daemon wrote its token file anew
            Err(ClientError::Refused { status: 401, .. }) => {
                client = connect(profile, home)?;
                None
            }
            Err(error) => {
                return Err(error).context(
                    "the restore went on, but its outcome cannot be read; see `nullradix backup list`",
                );
            }
        };
        if let Some(backups) = backups
            && !backups.restoring
            && let Some(last) = backups.last_restore
            && last.at >= asked
        {
            println!("{}", outcome_line(last.outcome, &last.source, &last.detail));
            if let Some(safety) = &last.safety {
                println!("the replaced database is kept as the backup {safety}");
            }
            if let Some(note) = key_note(&last) {
                println!("{note}");
            }
            return Ok(exit_of(last.outcome));
        }
        // a large database takes long to copy and migrate; only a daemon gone ends the wait
        if !daemon_running(profile, home)? {
            bail!(
                "the daemon stopped during the restore; `nullradix serve` settles it, then see `nullradix backup list`"
            );
        }
        if said.elapsed() >= PROGRESS_EVERY {
            said = Instant::now();
            println!(
                "still restoring after {} s; the daemon is copying and migrating the database",
                begun.elapsed().as_secs()
            );
        }
    }
}

const fn outcome_dto(outcome: RestoreOutcome) -> RestoreOutcomeDto {
    match outcome {
        RestoreOutcome::Restored => RestoreOutcomeDto::Restored,
        RestoreOutcome::Refused => RestoreOutcomeDto::Refused,
        RestoreOutcome::Failed => RestoreOutcomeDto::Failed,
    }
}

/// Restores while no daemon runs, holding the profile lock so none starts meanwhile.
fn restore_offline(
    profile: Profile,
    home: Option<&Path>,
    file: &str,
    confirm: &str,
) -> anyhow::Result<ExitCode> {
    let config = Config::load(profile, home, Overrides::default())?;
    // a profile that never ran has no folders yet, and the lock lives in the data folder
    crate::daemon::private_roots(&config.paths)?;
    let _lock = crate::daemon::lock_profile(&config.paths.data)?;
    println!("the daemon is not running; restoring directly into the data folder");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("cannot start the async runtime")?;
    let outcome: LastRestore =
        runtime.block_on(database_backups::restore_offline(&config, file, confirm))?;
    let dto = outcome_dto(outcome.outcome);
    println!("{}", outcome_line(dto, &outcome.source, &outcome.detail));
    if let Some(safety) = outcome.safety {
        println!("the replaced database is kept as the backup {safety}");
    }
    if dto == RestoreOutcomeDto::Restored {
        println!("{KEY_NOT_IN_BACKUPS}");
    }
    Ok(exit_of(dto))
}

#[cfg(test)]
mod tests {
    use nullradix_api::{BackupDto, BackupFailureDto, BackupSettingsDto};

    use std::path::Path;

    use super::*;

    #[test]
    fn a_profile_that_never_ran_is_restored_offline() {
        let home = tempfile::tempdir().unwrap();
        let config =
            Config::load(Profile::Release, Some(home.path()), Overrides::default()).unwrap();
        assert!(!config.paths.data.exists());
        let good = home.path().join("good.db");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            nullradix_store::Store::open(&good)
                .await
                .unwrap()
                .close()
                .await;
        });
        let file = good.to_string_lossy().into_owned();
        let code = restore_offline(Profile::Release, Some(home.path()), &file, "good.db").unwrap();
        assert_eq!(code, ExitCode::SUCCESS);
        assert!(database_backups::database_path(&config).is_file());
    }

    #[test]
    fn sizes_read_like_a_file_manager() {
        assert_eq!(size_text(512), "512 B");
        assert_eq!(size_text(2048), "2.0 KB");
        assert_eq!(size_text(5 * 1024 * 1024 + 1), "5.0 MB");
    }

    #[test]
    fn a_name_stays_and_a_path_becomes_absolute() {
        let name = "nullradix-20251129-101500-123-manual.db";
        assert_eq!(source(name).unwrap(), (name.to_owned(), name.to_owned()));
        let (file, shown) = source("old/nullradix.db").unwrap();
        assert!(Path::new(&file).is_absolute());
        assert_eq!(shown, "nullradix.db");
        assert!(BackupName::parse(&file).is_none());
    }

    #[test]
    fn the_table_lists_backups_the_schedule_and_the_last_restore() {
        let mut backups = BackupsDto {
            settings: BackupSettingsDto {
                enabled: true,
                interval_hours: 24,
                keep: 7,
                keep_safety: 3,
                folder: None,
                version: None,
            },
            folder: String::from("/data/backups"),
            folder_problem: None,
            items: Vec::new(),
            next_due: None,
            last_restore: None,
            last_failure: None,
            restoring: false,
        };
        assert_eq!(
            table(&backups),
            "/data/backups (every 24 h, keeping 7 and 3 before updates or restores)\nno backups yet\n"
        );
        backups.settings.enabled = false;
        backups.items.push(BackupDto {
            name: String::from("nullradix-20251129-101500-123-manual.db"),
            reason: BackupReasonDto::Manual,
            created_at: 1,
            size: 4096,
        });
        backups.last_restore = Some(LastRestoreDto {
            at: 1,
            source: String::from("old.db"),
            outcome: RestoreOutcomeDto::Refused,
            detail: String::from("1 run(s) started"),
            safety: None,
            vault_key_present: None,
        });
        assert_eq!(
            table(&backups),
            "/data/backups (schedule off, keeping 7 and 3 before updates or restores)\n\
             nullradix-20251129-101500-123-manual.db  manual         4.0 KB\n\
             last restore: old.db was not restored: 1 run(s) started\n"
        );
        backups.items.clear();
        backups.folder_problem = Some(String::from("//nas/backups is on another machine"));
        backups.last_failure = Some(BackupFailureDto {
            at: 2,
            detail: String::from("the disk is full"),
        });
        backups.last_restore = None;
        assert_eq!(
            table(&backups),
            "/data/backups (schedule off, keeping 7 and 3 before updates or restores)\n\
             folder not used: //nas/backups is on another machine\n\
             last scheduled backup failed: the disk is full\n"
        );
    }

    #[test]
    fn a_restore_without_its_data_key_says_how_to_go_on() {
        let mut last = LastRestoreDto {
            at: 1,
            source: String::from("old.db"),
            outcome: RestoreOutcomeDto::Restored,
            detail: String::from("done"),
            safety: None,
            vault_key_present: Some(true),
        };
        assert_eq!(key_note(&last), None);
        last.vault_key_present = None;
        assert_eq!(key_note(&last), None);
        last.vault_key_present = Some(false);
        let note = key_note(&last).unwrap();
        assert!(note.contains("not on this machine"), "{note}");
        assert!(note.contains("nullradix confirm"), "{note}");
        assert!(
            note.contains("reset the secrets in Settings > Accounts"),
            "{note}"
        );
        assert!(KEY_NOT_IN_BACKUPS.contains("not part of a backup"));
    }

    #[test]
    fn outcomes_read_as_sentences() {
        assert_eq!(
            outcome_line(
                RestoreOutcomeDto::Restored,
                "a.db",
                "the dispatcher stays off"
            ),
            "restored a.db; the dispatcher stays off"
        );
        assert_eq!(
            outcome_line(RestoreOutcomeDto::Failed, "a.db", "it did not open"),
            "restoring a.db failed: it did not open"
        );
    }
}
