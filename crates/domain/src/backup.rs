//! Database backups: their names, settings, schedule and retention.

use std::fmt;
use std::path::Path;

use strum::{EnumString, IntoStaticStr};

use crate::Timestamp;
use crate::timestamp::{civil_date, days_from_civil};

/// Hours between scheduled backups when nothing else is set.
pub const DEFAULT_INTERVAL_HOURS: u32 = 24;
/// Longest gap between scheduled backups.
pub const MAX_INTERVAL_HOURS: u32 = 168;
/// Backups kept when nothing else is set.
pub const DEFAULT_KEEP: u32 = 7;
/// Most backups the folder may keep.
pub const MAX_KEEP: u32 = 100;
/// Longest folder path accepted.
pub const FOLDER_MAX: usize = 1024;

const PREFIX: &str = "nullradix-";
const SUFFIX: &str = ".db";
const MILLIS_PER_HOUR: i64 = 3_600_000;

/// Why a backup was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum BackupReason {
    /// The daily beat or whatever interval the settings name.
    Scheduled,
    /// Asked for in the app or the CLI.
    Manual,
    /// Taken at start before migrations change the schema.
    PreMigration,
    /// The database a restore replaced.
    PreRestore,
}

impl BackupReason {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }

    /// A copy taken before an update or a restore changed the database; kept on its own count.
    #[must_use]
    pub const fn is_safety_copy(self) -> bool {
        matches!(self, Self::PreMigration | Self::PreRestore)
    }
}

/// The file name of a backup, `nullradix-20261129-101500-123-manual.db` in UTC.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BackupName {
    at: Timestamp,
    reason: BackupReason,
}

impl BackupName {
    #[must_use]
    pub const fn new(at: Timestamp, reason: BackupReason) -> Self {
        Self { at, reason }
    }

    /// Accepts only names this module writes; no name walks out of the folder.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let rest = text.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
        let (stamp, reason) = rest.split_at_checked(19)?;
        let reason = reason.strip_prefix('-')?.parse().ok()?;
        let bytes = stamp.as_bytes();
        if bytes.get(8) != Some(&b'-') || bytes.get(15) != Some(&b'-') {
            return None;
        }
        let digits = |range: std::ops::Range<usize>| -> Option<i64> {
            let part = stamp.get(range)?;
            part.bytes()
                .all(|byte| byte.is_ascii_digit())
                .then(|| part.parse().ok())
                .flatten()
        };
        let (year, month, day) = (digits(0..4)?, digits(4..6)?, digits(6..8)?);
        let (hour, minute, second) = (digits(9..11)?, digits(11..13)?, digits(13..15)?);
        let millis = digits(16..19)?;
        let days = days_from_civil(year, month, day);
        let at = ((days * 24 + hour) * 60 + minute) * 60_000 + second * 1000 + millis;
        let name = Self::new(Timestamp::from_millis(at), reason);
        // a round trip rules out impossible dates and every second spelling of a name
        (name.to_string() == text).then_some(name)
    }

    #[must_use]
    pub const fn at(&self) -> Timestamp {
        self.at
    }

    #[must_use]
    pub const fn reason(&self) -> BackupReason {
        self.reason
    }
}

impl fmt::Display for BackupName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let millis = self.at.as_millis();
        let days = millis.div_euclid(86_400_000);
        let of_day = millis.rem_euclid(86_400_000);
        let (year, month, day) = civil_date(days);
        let (hour, minute) = (of_day / MILLIS_PER_HOUR, of_day / 60_000 % 60);
        let (second, milli) = (of_day / 1000 % 60, of_day % 1000);
        write!(
            f,
            "{PREFIX}{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}-{milli:03}-{}{SUFFIX}",
            self.reason.as_str()
        )
    }
}

/// Why backup settings were refused, naming the field.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BackupSettingsError {
    #[error("the interval is between 1 and {MAX_INTERVAL_HOURS} hours")]
    Interval,
    #[error("between 1 and {MAX_KEEP} backups can be kept")]
    Keep,
    #[error("between 1 and {MAX_KEEP} safety backups can be kept")]
    KeepSafety,
    #[error("the folder is an absolute path")]
    FolderRelative,
    #[error("the folder path is longer than {FOLDER_MAX} characters")]
    FolderLong,
}

impl BackupSettingsError {
    /// The field of the settings the problem belongs to.
    #[must_use]
    pub const fn field(&self) -> &'static str {
        match self {
            Self::Interval => "intervalHours",
            Self::Keep => "keep",
            Self::KeepSafety => "keepSafety",
            Self::FolderRelative | Self::FolderLong => "folder",
        }
    }
}

/// When backups are made, how many stay and where they go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupSettings {
    enabled: bool,
    interval_hours: u32,
    keep: u32,
    /// Copies taken before an update or a restore to keep; other backups never remove them.
    keep_safety: u32,
    folder: Option<String>,
}

impl Default for BackupSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            interval_hours: DEFAULT_INTERVAL_HOURS,
            keep: DEFAULT_KEEP,
            keep_safety: DEFAULT_KEEP,
            folder: None,
        }
    }
}

impl BackupSettings {
    /// A blank folder means the default folder below the data folder; safety copies keep `keep`.
    pub fn new(
        enabled: bool,
        interval_hours: u32,
        keep: u32,
        folder: Option<&str>,
    ) -> Result<Self, BackupSettingsError> {
        if !(1..=MAX_INTERVAL_HOURS).contains(&interval_hours) {
            return Err(BackupSettingsError::Interval);
        }
        if !(1..=MAX_KEEP).contains(&keep) {
            return Err(BackupSettingsError::Keep);
        }
        let folder = folder.map(str::trim).filter(|folder| !folder.is_empty());
        if let Some(folder) = folder {
            if folder.chars().count() > FOLDER_MAX {
                return Err(BackupSettingsError::FolderLong);
            }
            if !Path::new(folder).is_absolute() {
                return Err(BackupSettingsError::FolderRelative);
            }
        }
        Ok(Self {
            enabled,
            interval_hours,
            keep,
            keep_safety: keep,
            folder: folder.map(str::to_owned),
        })
    }

    /// The same settings keeping `keep` copies taken before an update or a restore.
    pub fn with_keep_safety(self, keep: u32) -> Result<Self, BackupSettingsError> {
        if !(1..=MAX_KEEP).contains(&keep) {
            return Err(BackupSettingsError::KeepSafety);
        }
        Ok(Self {
            keep_safety: keep,
            ..self
        })
    }

    #[must_use]
    pub const fn keep_safety(&self) -> u32 {
        self.keep_safety
    }

    #[must_use]
    pub const fn enabled(&self) -> bool {
        self.enabled
    }

    #[must_use]
    pub const fn interval_hours(&self) -> u32 {
        self.interval_hours
    }

    #[must_use]
    pub const fn keep(&self) -> u32 {
        self.keep
    }

    #[must_use]
    pub fn folder(&self) -> Option<&str> {
        self.folder.as_deref()
    }

    /// The same settings with the default folder.
    #[must_use]
    pub fn in_default_folder(&self) -> Self {
        Self {
            folder: None,
            ..self.clone()
        }
    }

    /// When the next scheduled backup is due, counted from the newest backup of any kind.
    #[must_use]
    pub fn next_due(&self, newest: Option<Timestamp>, now: Timestamp) -> Option<Timestamp> {
        if !self.enabled {
            return None;
        }
        let Some(newest) = newest else {
            return Some(now);
        };
        let gap = i64::from(self.interval_hours) * MILLIS_PER_HOUR;
        // a backup dated in the future must not stop the schedule
        let from = newest.as_millis().min(now.as_millis());
        Some(Timestamp::from_millis(from.saturating_add(gap)))
    }
}

/// The backups to delete: of the safety copies and of the others the newest of each count remain.
#[must_use]
pub fn expired(names: &[BackupName], settings: &BackupSettings, now: Timestamp) -> Vec<BackupName> {
    let (safety, others): (Vec<_>, Vec<_>) = names
        .iter()
        .cloned()
        .partition(|name| name.reason.is_safety_copy());
    let mut gone = oldest_beyond(others, settings.keep, now);
    gone.extend(oldest_beyond(safety, settings.keep_safety, now));
    gone
}

/// All but the newest `keep`; one dated after `now` counts as oldest.
fn oldest_beyond(mut names: Vec<BackupName>, keep: u32, now: Timestamp) -> Vec<BackupName> {
    // a clock set back must not keep a backup of the future first in line forever
    names.sort_by_key(|name| std::cmp::Reverse((name.at <= now, name.at, name.reason.as_str())));
    let keep = usize::try_from(keep).unwrap_or(usize::MAX);
    names.into_iter().skip(keep).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOV_29: i64 = 1_764_411_300_123;

    #[test]
    fn names_spell_the_utc_moment_and_the_reason() {
        let name = BackupName::new(Timestamp::from_millis(NOV_29), BackupReason::PreMigration);
        assert_eq!(
            name.to_string(),
            "nullradix-20251129-101500-123-pre-migration.db"
        );
        assert_eq!(BackupName::parse(&name.to_string()), Some(name));
    }

    #[test]
    fn every_day_of_four_centuries_survives_a_round_trip() {
        let mut day = days_from_civil(1999, 1, 1);
        let last = days_from_civil(2401, 3, 1);
        while day <= last {
            let at = Timestamp::from_millis(day * 86_400_000 + 86_399_999);
            let name = BackupName::new(at, BackupReason::Scheduled);
            assert_eq!(BackupName::parse(&name.to_string()), Some(name), "{day}");
            day += 1;
        }
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_date(0), (1970, 1, 1));
    }

    #[test]
    fn foreign_and_odd_names_are_refused() {
        for text in [
            "",
            "nullradix.db",
            "nullradix-20251129-101500-123-manual.db.partial",
            "nullradix-20251129-101500-123-other.db",
            "nullradix-20251129-101500-123-Manual.db",
            "nullradix-20251130-101500-123-manual",
            "nullradix-20251131-101500-123-manual.db",
            "nullradix-20250229-101500-123-manual.db",
            "nullradix-20251129-241500-123-manual.db",
            "nullradix-20251129-106000-123-manual.db",
            "nullradix-2025112a-101500-123-manual.db",
            "nullradix-+0251129-101500-123-manual.db",
            "nullradix-20251129_101500-123-manual.db",
            "../nullradix-20251129-101500-123-manual.db",
            "nullradix-20251129-101500-123-manual.db/..",
            "nullradix-20251129-101500-1234-manual.db",
            "nullradix-20251129-101500-x23-manual.db",
            "nullradix-20251129-101500-\u{e9}23-manual.db",
        ] {
            assert_eq!(BackupName::parse(text), None, "{text}");
        }
        assert!(BackupName::parse("nullradix-20240229-000000-000-pre-restore.db").is_some());
    }

    #[test]
    fn settings_check_their_bounds_and_name_the_field() {
        assert_eq!(
            BackupSettings::new(true, 0, 7, None).map_err(|error| error.field()),
            Err("intervalHours")
        );
        assert!(BackupSettings::new(true, MAX_INTERVAL_HOURS, 7, None).is_ok());
        assert!(BackupSettings::new(true, MAX_INTERVAL_HOURS + 1, 7, None).is_err());
        assert_eq!(
            BackupSettings::new(true, 24, 0, None).map_err(|error| error.field()),
            Err("keep")
        );
        assert!(BackupSettings::new(true, 24, MAX_KEEP, None).is_ok());
        assert!(BackupSettings::new(true, 24, MAX_KEEP + 1, None).is_err());
        assert_eq!(
            BackupSettings::new(true, 24, 7, Some("backups")),
            Err(BackupSettingsError::FolderRelative)
        );
        let long = format!("/{}", "a".repeat(FOLDER_MAX));
        assert_eq!(
            BackupSettings::new(true, 24, 7, Some(&long)),
            Err(BackupSettingsError::FolderLong)
        );
        let blank = BackupSettings::new(true, 24, 7, Some("  ")).unwrap();
        assert_eq!(blank.folder(), None);
        let absolute = std::env::temp_dir().join("backups");
        let elsewhere =
            BackupSettings::new(false, 6, 3, Some(&absolute.to_string_lossy())).unwrap();
        assert_eq!(
            elsewhere.in_default_folder(),
            BackupSettings::new(false, 6, 3, None).unwrap()
        );
        assert_eq!(BackupSettings::default().keep(), DEFAULT_KEEP);
        assert_eq!(
            BackupSettings::default().interval_hours(),
            DEFAULT_INTERVAL_HOURS
        );
    }

    #[test]
    fn the_schedule_counts_from_the_newest_backup() {
        let settings = BackupSettings::new(true, 2, 7, None).unwrap();
        let now = Timestamp::from_millis(10 * MILLIS_PER_HOUR);
        assert_eq!(settings.next_due(None, now), Some(now));
        let newest = Timestamp::from_millis(9 * MILLIS_PER_HOUR);
        assert_eq!(
            settings.next_due(Some(newest), now),
            Some(Timestamp::from_millis(11 * MILLIS_PER_HOUR))
        );
        let future = Timestamp::from_millis(50 * MILLIS_PER_HOUR);
        assert_eq!(
            settings.next_due(Some(future), now),
            Some(Timestamp::from_millis(12 * MILLIS_PER_HOUR))
        );
        let off = BackupSettings::new(false, 2, 7, None).unwrap();
        assert_eq!(off.next_due(None, now), None);
    }

    fn keeping(keep: u32, keep_safety: u32) -> BackupSettings {
        BackupSettings::new(true, 24, keep, None)
            .unwrap()
            .with_keep_safety(keep_safety)
            .unwrap()
    }

    #[test]
    fn safety_copies_and_other_backups_are_counted_apart() {
        let name = |at: i64, reason| BackupName::new(Timestamp::from_millis(at), reason);
        let names = vec![
            name(3, BackupReason::Manual),
            name(1, BackupReason::Scheduled),
            name(4, BackupReason::PreRestore),
            name(2, BackupReason::PreMigration),
        ];
        let now = Timestamp::from_millis(10);
        assert_eq!(
            expired(&names, &keeping(1, 1), now),
            vec![
                name(1, BackupReason::Scheduled),
                name(2, BackupReason::PreMigration)
            ]
        );
        assert_eq!(expired(&names, &keeping(2, 2), now), Vec::new());
        assert_eq!(
            expired(&names, &keeping(2, 1), now),
            vec![name(2, BackupReason::PreMigration)]
        );
    }

    #[test]
    fn seven_manual_backups_in_a_row_leave_the_safety_copies() {
        let name = |at: i64, reason| BackupName::new(Timestamp::from_millis(at), reason);
        let mut names = vec![
            name(1, BackupReason::PreMigration),
            name(2, BackupReason::PreRestore),
        ];
        names.extend((10..17).map(|at| name(at, BackupReason::Manual)));
        let now = Timestamp::from_millis(100);
        assert_eq!(expired(&names, &BackupSettings::default(), now), Vec::new());
        names.push(name(20, BackupReason::Manual));
        assert_eq!(
            expired(&names, &BackupSettings::default(), now),
            vec![name(10, BackupReason::Manual)]
        );
    }

    #[test]
    fn a_backup_from_the_future_goes_first() {
        let name = |at: i64| BackupName::new(Timestamp::from_millis(at), BackupReason::Manual);
        let names = vec![name(500), name(3), name(2)];
        let now = Timestamp::from_millis(10);
        assert_eq!(expired(&names, &keeping(2, 2), now), vec![name(500)]);
        assert_eq!(
            expired(&names, &keeping(1, 1), now),
            vec![name(2), name(500)]
        );
    }

    #[test]
    fn the_safety_count_has_its_bounds_and_defaults_to_keep() {
        let settings = BackupSettings::new(true, 24, 5, None).unwrap();
        assert_eq!(settings.keep_safety(), 5);
        assert_eq!(
            settings
                .clone()
                .with_keep_safety(0)
                .map_err(|error| error.field()),
            Err("keepSafety")
        );
        assert!(settings.clone().with_keep_safety(MAX_KEEP).is_ok());
        assert!(settings.with_keep_safety(MAX_KEEP + 1).is_err());
    }
}
