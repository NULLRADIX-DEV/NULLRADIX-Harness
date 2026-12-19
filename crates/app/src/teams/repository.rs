//! What the start and the step of a team read and write.

use std::collections::HashSet;

use async_trait::async_trait;
use nullradix_domain::{Id, Run, Spend, Team, Ticket, TicketKey, Timestamp};

use super::records::{TeamMemberRecord, TeamPartRecord, TeamRecord, TeamRoundRecord};
use super::writes::{MergedPart, NewTeam, PartMerged, Recorded, TeamInsertError};
use crate::AppError;

#[async_trait]
pub trait TeamRepository: Send + Sync {
    /// Inserts the team in its first round, refused while the ticket has another active team.
    async fn insert_team(&self, new: &NewTeam) -> Result<Recorded<TeamRecord>, TeamInsertError>;
    /// Writes the mutable fields at the version of `team`; stale conflicts, a gone team is none.
    async fn update_team(
        &self,
        team: &TeamRecord,
        at: Timestamp,
    ) -> Result<Option<Recorded<TeamRecord>>, AppError>;
    async fn team(&self, id: Id<Team>) -> Result<Option<TeamRecord>, AppError>;
    /// The team of the ticket that is not over.
    async fn active_team(&self, ticket: Id<Ticket>) -> Result<Option<TeamRecord>, AppError>;
    /// The newest team of the ticket, over or not.
    async fn latest_team(&self, ticket: Id<Ticket>) -> Result<Option<TeamRecord>, AppError>;
    /// What the member runs of the team cost, over all rounds.
    async fn spend(&self, team: Id<Team>) -> Result<Spend, AppError>;
    /// Every team that is not over, oldest first.
    async fn active_teams(&self) -> Result<Vec<TeamRecord>, AppError>;
    /// The newest team of each ticket that passed while its ticket was left in progress.
    async fn passed_teams(&self) -> Result<Vec<TeamRecord>, AppError>;
    /// The newest team of each ticket that passed, whose ticket is done and no merge was queued.
    async fn passed_teams_without_merge(&self) -> Result<Vec<TeamRecord>, AppError>;
    /// The key of a ticket; none when it is gone.
    async fn ticket_key(&self, ticket: Id<Ticket>) -> Result<Option<TicketKey>, AppError>;
    /// The keys of the tickets whose team is not over.
    async fn active_ticket_keys(&self) -> Result<HashSet<String>, AppError>;
    /// The keys of the tickets whose newest team passed.
    async fn passed_ticket_keys(&self) -> Result<HashSet<String>, AppError>;
    async fn parts(&self, team: Id<Team>, round: u32) -> Result<Vec<TeamPartRecord>, AppError>;
    async fn members(&self, team: Id<Team>) -> Result<Vec<TeamMemberRecord>, AppError>;
    /// The conflict resolvers of stopped teams that are not settled yet.
    async fn open_mergers(&self) -> Result<Vec<TeamMemberRecord>, AppError>;
    /// The member row of a run, if it belongs to a team.
    async fn member(&self, run: Id<Run>) -> Result<Option<TeamMemberRecord>, AppError>;
    /// Settles a member run; whether it was not settled before.
    async fn settle_member(&self, run: Id<Run>, at: Timestamp) -> Result<Recorded<bool>, AppError>;
    /// Settles a member run and writes the part and team it leads to, all or nothing.
    async fn settle_member_with(
        &self,
        run: Id<Run>,
        at: Timestamp,
        part: Option<&TeamPartRecord>,
        team: Option<&TeamRecord>,
    ) -> Result<Recorded<bool>, AppError>;
    /// Writes the state, branch, tip and attempts of `part` at its version.
    async fn update_part(
        &self,
        part: &TeamPartRecord,
        at: Timestamp,
    ) -> Result<Option<Recorded<TeamPartRecord>>, AppError>;
    /// Resets the parts, gives new ones and moves the team to `next` in one write at its version.
    async fn give_parts(
        &self,
        team: &TeamRecord,
        resets: &[TeamPartRecord],
        parts: &[TeamPartRecord],
        next: &TeamRecord,
        at: Timestamp,
    ) -> Result<Option<Recorded<TeamRecord>>, AppError>;
    /// Writes a merged part with its resolver and message in one write; none when stale or gone.
    async fn merge_part(&self, merged: &MergedPart<'_>) -> Result<Option<PartMerged>, AppError>;
    /// Opens a round; whether it was new, so a repeated step changes nothing.
    async fn insert_round(
        &self,
        round: &TeamRoundRecord,
        at: Timestamp,
    ) -> Result<Recorded<bool>, AppError>;
    /// Writes the tip, anchor run and verdict of a round; whether the round exists.
    async fn update_round(
        &self,
        round: &TeamRoundRecord,
        at: Timestamp,
    ) -> Result<Recorded<bool>, AppError>;
    /// The rounds of a team in order.
    async fn rounds(&self, team: Id<Team>) -> Result<Vec<TeamRoundRecord>, AppError>;
}
