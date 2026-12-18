//! What a write to the team tables takes and what it reports back.

use nullradix_domain::{
    Id, MemberStep, Run, Team, TeamOrigin, TeamRole, Ticket, Timestamp, Version,
};
use uuid::Uuid;

use super::records::{NewTeamMessage, TeamPartRecord, TeamRecord, Written};
use crate::{AppError, Change};

/// A team that starts in round 1 with its split.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTeam {
    pub id: Id<Team>,
    pub ticket: Id<Ticket>,
    pub template_id: Option<Uuid>,
    pub template: String,
    pub origin: TeamOrigin,
    pub max_rounds: u32,
    pub base_commit: Option<String>,
    pub budget_cents: Option<i64>,
    pub budget_tokens: Option<i64>,
    pub at: Timestamp,
}

/// Why a team was not inserted.
#[derive(Debug, thiserror::Error)]
pub enum TeamInsertError {
    /// The ticket has a team that is not over; at most one runs at a time.
    #[error("the ticket has an active team")]
    ActiveTeam(Id<Team>),
    #[error("the ticket does not exist")]
    TicketMissing,
    /// The team moved on after it was read, so the write made at its version is refused.
    #[error("the team changed meanwhile")]
    Stale(Id<Team>),
    #[error(transparent)]
    Store(#[from] AppError),
}

impl From<TeamInsertError> for AppError {
    fn from(error: TeamInsertError) -> Self {
        match error {
            TeamInsertError::ActiveTeam(team) => AppError::conflict(
                "team-active",
                format!("the ticket has an active team ({team}) already"),
            ),
            TeamInsertError::TicketMissing => {
                AppError::not_found("ticket-not-found", "the ticket does not exist")
            }
            TeamInsertError::Stale(team) => AppError::version_conflict("team", team),
            TeamInsertError::Store(error) => error,
        }
    }
}

/// A member run to record with its run row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewMember {
    pub team: Id<Team>,
    pub role: TeamRole,
    pub slot: u32,
    pub part: Option<u32>,
    pub round: u32,
    pub step: MemberStep,
}

/// What became of a report to a member row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberReport {
    Recorded,
    /// The member is settled, so its report stays as it was.
    Settled,
    /// The run belongs to no team.
    NotMember,
}

/// A written value with the team change the write recorded; none when it changed nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recorded<T> {
    pub value: T,
    pub change: Option<Change>,
}

/// The two changes of a started member: its run and its team.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberStarted {
    pub run: Change,
    pub team: Option<Change>,
    /// The team as the write left it, at its new version.
    pub team_record: Option<TeamRecord>,
}

/// Where a run sits in its team; the run and its member row are written together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seating {
    pub member: NewMember,
    /// The part as its branch names it, such as `2`; none for other roles.
    pub part: Option<String>,
    /// The team version the write is made at; a newer team refuses it.
    pub expected: Option<Version>,
    /// A team the same write inserts first, for the run that starts it.
    pub new_team: Option<NewTeam>,
    /// The part the run builds, as the write leaves it; written at the version it carries.
    pub part_state: Option<TeamPartRecord>,
}

/// A part that was merged into the ticket branch, with what is written beside it.
#[derive(Debug, Clone)]
pub struct MergedPart<'a> {
    /// The part as the write leaves it: state merged, the merged tip; at its read version.
    pub part: &'a TeamPartRecord,
    /// The conflict resolver run that ended the merge, settled in the same write.
    pub resolver: Option<Id<Run>>,
    /// The status message of the merge; a full channel skips it and keeps the write.
    pub message: Option<&'a NewTeamMessage>,
    pub at: Timestamp,
}

/// What a merged part write left behind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartMerged {
    pub part: TeamPartRecord,
    pub team: Option<Change>,
    pub message: Option<Written>,
}
