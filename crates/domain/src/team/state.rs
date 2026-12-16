use strum::{EnumString, IntoStaticStr};

/// Where a team stands; `waiting`, `held` and `blocked` need a person or an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum TeamState {
    Splitting,
    Building,
    Integrating,
    Checking,
    Reviewing,
    /// An open question of a member.
    Waiting,
    /// A budget is reached.
    Held,
    /// A person is needed.
    Blocked,
    Passed,
    Stopped,
}

impl TeamState {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }

    /// A team that is not over; at most one per ticket.
    #[must_use]
    pub const fn is_active(self) -> bool {
        !matches!(self, Self::Passed | Self::Stopped)
    }

    /// The step drives these states; the others wait for a person or an answer.
    #[must_use]
    pub const fn is_driven(self) -> bool {
        matches!(
            self,
            Self::Splitting | Self::Building | Self::Integrating | Self::Checking | Self::Reviewing
        )
    }
}

/// How far one part of a split has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum TeamPartState {
    Waiting,
    Building,
    /// The builder is done; the part waits for its merge.
    Built,
    Merged,
    Failed,
}

impl TeamPartState {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// Who asked for the team.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum TeamOrigin {
    Dispatcher,
    Person,
    Goal,
}

impl TeamOrigin {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// The job of a member run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum MemberStep {
    Split,
    Build,
    Fix,
    Merge,
    Review,
}

impl MemberStep {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// What one round came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum RoundVerdict {
    Pass,
    Changes,
    FailedChecks,
}

impl RoundVerdict {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}
