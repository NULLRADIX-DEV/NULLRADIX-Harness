use std::fmt;

use crate::{Id, TextError, Timestamp, Version, required_text};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProjectError {
    #[error("a project key has 2 to 6 characters, starts with A-Z and uses only A-Z and 0-9")]
    InvalidKey,
    #[error("the project name {0}")]
    Name(TextError),
}

/// Prefix of the project's human keys, such as `ARC` in `ARC-0042`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProjectKey(String);

impl ProjectKey {
    pub fn parse(text: &str) -> Result<Self, ProjectError> {
        let valid = (2..=6).contains(&text.len())
            && text.starts_with(|c: char| c.is_ascii_uppercase())
            && text
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
        valid
            .then(|| Self(text.to_owned()))
            .ok_or(ProjectError::InvalidKey)
    }

    /// Legacy leniency: uppercases and drops anything but letters and digits; `Inc-1` is `INC1`.
    pub fn normalize(text: &str) -> Result<Self, ProjectError> {
        let key: String = text
            .to_uppercase()
            .chars()
            .filter(|letter| letter.is_ascii_uppercase() || letter.is_ascii_digit())
            .collect();
        Self::parse(&key)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ProjectKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectName(String);

impl ProjectName {
    pub fn parse(text: &str) -> Result<Self, ProjectError> {
        required_text(text, 200)
            .map(|name| Self(name.to_owned()))
            .map_err(ProjectError::Name)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    id: Id<Project>,
    key: ProjectKey,
    name: ProjectName,
    created_at: Timestamp,
    updated_at: Timestamp,
    version: Version,
    remote_url: Option<String>,
    estimate_confirm: bool,
}

impl Project {
    #[must_use]
    pub fn new(id: Id<Self>, key: ProjectKey, name: ProjectName, now: Timestamp) -> Self {
        Self {
            id,
            key,
            name,
            created_at: now,
            updated_at: now,
            version: Version::INITIAL,
            remote_url: None,
            estimate_confirm: true,
        }
    }

    /// Rebuilds a stored project; only persistence adapters call this.
    #[must_use]
    pub fn restore(
        id: Id<Self>,
        key: ProjectKey,
        name: ProjectName,
        created_at: Timestamp,
        updated_at: Timestamp,
        version: Version,
    ) -> Self {
        Self {
            id,
            key,
            name,
            created_at,
            updated_at,
            version,
            remote_url: None,
            estimate_confirm: true,
        }
    }

    /// The project with the normalized git remote its checkout has; persistence adapters call this.
    #[must_use]
    pub fn with_remote_url(mut self, remote_url: Option<String>) -> Self {
        self.remote_url = remote_url;
        self
    }

    /// The project with the stored switch for confirming estimates; persistence adapters call this.
    #[must_use]
    pub fn with_estimate_confirm(mut self, estimate_confirm: bool) -> Self {
        self.estimate_confirm = estimate_confirm;
        self
    }

    /// The project with the switch changed, or `None` when it stays.
    #[must_use]
    pub fn estimate_confirm_set(&self, estimate_confirm: bool, now: Timestamp) -> Option<Self> {
        (estimate_confirm != self.estimate_confirm).then(|| Self {
            estimate_confirm,
            updated_at: now.max(self.updated_at),
            version: self.version.next(),
            ..self.clone()
        })
    }

    /// The renamed project, or `None` when the name does not change.
    #[must_use]
    pub fn renamed(&self, name: ProjectName, now: Timestamp) -> Option<Self> {
        (name != self.name).then(|| Self {
            name,
            updated_at: now.max(self.updated_at),
            version: self.version.next(),
            ..self.clone()
        })
    }

    /// The project with the new name and switch, one version up; `None` when nothing changes.
    #[must_use]
    pub fn changed(
        &self,
        name: Option<ProjectName>,
        estimate_confirm: Option<bool>,
        now: Timestamp,
    ) -> Option<Self> {
        let renamed = name.and_then(|name| self.renamed(name, now));
        let base = renamed.as_ref().unwrap_or(self);
        let switched = estimate_confirm.and_then(|flag| base.estimate_confirm_set(flag, now));
        let mut next = switched.or(renamed)?;
        next.version = self.version.next();
        Some(next)
    }

    #[must_use]
    pub const fn id(&self) -> Id<Self> {
        self.id
    }

    #[must_use]
    pub const fn key(&self) -> &ProjectKey {
        &self.key
    }

    #[must_use]
    pub const fn name(&self) -> &ProjectName {
        &self.name
    }

    #[must_use]
    pub const fn created_at(&self) -> Timestamp {
        self.created_at
    }

    #[must_use]
    pub const fn updated_at(&self) -> Timestamp {
        self.updated_at
    }

    #[must_use]
    pub const fn version(&self) -> Version {
        self.version
    }

    /// Whether a person confirms the estimate of a ticket before its build starts.
    #[must_use]
    pub const fn estimate_confirm(&self) -> bool {
        self.estimate_confirm
    }

    /// `host/owner/repo` of the project's git remote, when a checkout of it was seen.
    #[must_use]
    pub fn remote_url(&self) -> Option<&str> {
        self.remote_url.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_valid_keys() {
        for key in ["AR", "ARC", "A1", "NULLR6"] {
            assert_eq!(ProjectKey::parse(key).unwrap().as_str(), key);
        }
    }

    #[test]
    fn rejects_invalid_keys() {
        for key in ["", "A", "1AB", "arc", "AR-C", "TOOLONG", "AB C"] {
            assert_eq!(
                ProjectKey::parse(key),
                Err(ProjectError::InvalidKey),
                "{key}"
            );
        }
    }

    #[test]
    fn names_are_trimmed_and_bounded() {
        assert_eq!(ProjectName::parse("  Arches ").unwrap().as_str(), "Arches");
        assert_eq!(
            ProjectName::parse("   "),
            Err(ProjectError::Name(TextError::Empty))
        );
        assert!(ProjectName::parse(&"x".repeat(200)).is_ok());
        assert_eq!(
            ProjectName::parse(&"x".repeat(201)),
            Err(ProjectError::Name(TextError::TooLong(200)))
        );
    }

    fn project(now: Timestamp) -> Project {
        Project::new(
            Id::from_uuid(uuid::Uuid::from_u128(1)),
            ProjectKey::parse("ARC").unwrap(),
            ProjectName::parse("Arches").unwrap(),
            now,
        )
    }

    #[test]
    fn new_projects_start_at_the_initial_version() {
        let now = Timestamp::from_millis(5);
        let project = project(now);
        assert_eq!(project.version(), Version::INITIAL);
        assert_eq!(project.created_at(), now);
        assert_eq!(project.updated_at(), now);
    }

    #[test]
    fn estimates_are_confirmed_until_the_switch_is_turned_off() {
        let original = project(Timestamp::from_millis(5));
        assert!(original.estimate_confirm());
        assert_eq!(
            original.estimate_confirm_set(true, Timestamp::from_millis(9)),
            None
        );
        let off = original
            .estimate_confirm_set(false, Timestamp::from_millis(9))
            .unwrap();
        assert!(!off.estimate_confirm());
        assert_eq!(off.version(), original.version().next());
        assert_eq!(off.updated_at(), Timestamp::from_millis(9));
    }

    #[test]
    fn a_name_and_the_switch_change_together_in_one_version() {
        let original = project(Timestamp::from_millis(5));
        let at = Timestamp::from_millis(9);
        let name = || Some(ProjectName::parse("Arches 2").unwrap());
        assert_eq!(original.changed(None, None, at), None);
        assert_eq!(original.changed(None, Some(true), at), None);
        let both = original.changed(name(), Some(false), at).unwrap();
        assert_eq!(both.name().as_str(), "Arches 2");
        assert!(!both.estimate_confirm());
        assert_eq!(both.version(), original.version().next());
        let only_switch = original.changed(None, Some(false), at).unwrap();
        assert_eq!(only_switch.name(), original.name());
        assert_eq!(only_switch.version(), original.version().next());
    }

    #[test]
    fn renaming_bumps_version_and_time_but_keeps_identity() {
        let original = project(Timestamp::from_millis(5));
        let later = Timestamp::from_millis(9);
        let renamed = original
            .renamed(ProjectName::parse("Arches 2").unwrap(), later)
            .unwrap();
        assert_eq!(renamed.name().as_str(), "Arches 2");
        assert_eq!(renamed.version(), original.version().next());
        assert_eq!(renamed.updated_at(), later);
        assert_eq!(renamed.created_at(), original.created_at());
        assert_eq!(
            (renamed.id(), renamed.key()),
            (original.id(), original.key())
        );
    }

    #[test]
    fn renaming_to_the_same_name_changes_nothing() {
        let original = project(Timestamp::from_millis(5));
        let same = ProjectName::parse(" Arches ").unwrap();
        assert_eq!(original.renamed(same, Timestamp::from_millis(9)), None);
    }

    #[test]
    fn the_clock_never_moves_updated_at_backwards() {
        let original = project(Timestamp::from_millis(5));
        let renamed = original
            .renamed(
                ProjectName::parse("Other").unwrap(),
                Timestamp::from_millis(1),
            )
            .unwrap();
        assert_eq!(renamed.updated_at(), Timestamp::from_millis(5));
    }
}
