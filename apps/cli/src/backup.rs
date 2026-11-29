use std::io::{self, BufRead, Write};

use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, bail};
use clap::Subcommand;
use nullradix_api::{BackupReasonDto, BackupsDto, RestoreBackup, RestoreOutcomeDto};
use nullradix_client::{Client, ClientError};
use nullradix_domain::backup::BackupName;

const POLL: Duration = Duration::from_millis(500);
/// How long the CLI waits for the daemon to come back with the restored database.
const RESTORE_WAIT: Duration = Duration::from_mins(2);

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
    /// Replace the database with a backup; the daemon restarts with it
    Restore {
        /// A backup name from the list, or the path of a database file
        file: String,
        /// Skip typing the name to confirm
        #[arg(long)]
        yes: bool,
    },
}

pub(crate) fn run(command: BackupCommand, client: &Client) -> anyhow::Result<ExitCode> {
    match command {
        BackupCommand::Create => {
            let backup = client.create_backup()?;
            println!("{} ({})", backup.name, size_text(backup.size));
            Ok(ExitCode::SUCCESS)
        }
        BackupCommand::List { json } => {
            let backups = client.list_backups()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&backups)?);
            } else {
                print!("{}", table(&backups));
            }
            Ok(ExitCode::SUCCESS)
        }
        BackupCommand::Restore { file, yes } => restore(client, &file, yes),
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
    if settings.enabled {
        format!(
            "every {} h, keeping {}",
            settings.interval_hours, settings.keep
        )
    } else {
        format!("schedule off, keeping {}", settings.keep)
    }
}

fn table(backups: &BackupsDto) -> String {
    let mut lines = vec![format!("{} ({})", backups.folder, schedule_text(backups))];
    if backups.items.is_empty() {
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
    if let Some(last) = &backups.last_restore {
        lines.push(format!(
            "last restore: {} {}, {}",
            outcome_text(last.outcome),
            last.source,
            last.detail
        ));
    }
    lines.join("\n") + "\n"
}

const fn outcome_text(outcome: RestoreOutcomeDto) -> &'static str {
    match outcome {
        RestoreOutcomeDto::Restored => "restored",
        RestoreOutcomeDto::Refused => "refused",
        RestoreOutcomeDto::Failed => "failed",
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
    println!("This replaces the whole database with {name}; what changed since then is lost.");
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

fn restore(client: &Client, file: &str, yes: bool) -> anyhow::Result<ExitCode> {
    let (file, name) = source(file)?;
    let confirm = if yes {
        name.clone()
    } else {
        typed_confirmation(&name)?
    };
    if confirm != name {
        bail!("the typed name does not match {name}; nothing was restored");
    }
    let asked = now_millis();
    let started = client.restore_backup(&RestoreBackup { file, confirm })?;
    println!("{} is checked; the daemon restarts with it", started.source);
    let deadline = Instant::now() + RESTORE_WAIT;
    loop {
        thread::sleep(POLL);
        let backups = match client.list_backups() {
            Ok(backups) => Some(backups),
            // the daemon takes no connections for a moment while it swaps
            Err(ClientError::Unreachable { .. }) => None,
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
            println!("{}: {}", outcome_text(last.outcome), last.detail);
            if let Some(safety) = last.safety {
                println!("the replaced database is kept as {safety}");
            }
            return Ok(if last.outcome == RestoreOutcomeDto::Restored {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            });
        }
        if Instant::now() > deadline {
            bail!("the daemon did not report the restore in time; see `nullradix backup list`");
        }
    }
}

#[cfg(test)]
mod tests {
    use nullradix_api::{BackupDto, BackupSettingsDto, LastRestoreDto};

    use std::path::Path;

    use super::*;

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
                folder: None,
                version: None,
            },
            folder: String::from("/data/backups"),
            items: Vec::new(),
            next_due: None,
            last_restore: None,
            restoring: false,
        };
        assert_eq!(
            table(&backups),
            "/data/backups (every 24 h, keeping 7)\nno backups yet\n"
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
        });
        assert_eq!(
            table(&backups),
            "/data/backups (schedule off, keeping 7)\n\
             nullradix-20251129-101500-123-manual.db  manual         4.0 KB\n\
             last restore: refused old.db, 1 run(s) started\n"
        );
    }
}
