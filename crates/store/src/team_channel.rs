//! The store side of the team channel service.

use async_trait::async_trait;
use nullradix_app::AppError;
use nullradix_app::teams::{
    AppendError, AppendLimits, MemberReport, NewTeamMessage, Recorded, RunView, TeamCardRecord,
    TeamChannelRepository, TeamMemberRecord, TeamMessageRecord, TeamPartRecord, TeamRecord,
    TeamRoundRecord, Written,
};
use nullradix_domain::{Board, Id, Run, Spend, Team, Ticket, TicketKey, Timestamp};

use crate::Store;
use crate::error::database;
use crate::tickets::ticket_id;

#[async_trait]
impl TeamChannelRepository for Store {
    async fn ticket(&self, key: &TicketKey) -> Result<Option<Id<Ticket>>, AppError> {
        let mut read = self.reader.acquire().await.map_err(database)?;
        Ok(ticket_id(&mut read, key).await?.map(Id::from_uuid))
    }

    async fn latest_team(&self, ticket: Id<Ticket>) -> Result<Option<TeamRecord>, AppError> {
        Store::latest_team(self, ticket).await
    }

    async fn team(&self, id: Id<Team>) -> Result<Option<TeamRecord>, AppError> {
        Store::team(self, id).await
    }

    async fn parts(&self, team: Id<Team>, round: u32) -> Result<Vec<TeamPartRecord>, AppError> {
        Store::parts(self, team, round).await
    }

    async fn members(&self, team: Id<Team>) -> Result<Vec<TeamMemberRecord>, AppError> {
        Store::members(self, team).await
    }

    async fn rounds(&self, team: Id<Team>) -> Result<Vec<TeamRoundRecord>, AppError> {
        Store::rounds(self, team).await
    }

    async fn member(&self, run: Id<Run>) -> Result<Option<TeamMemberRecord>, AppError> {
        Store::member(self, run).await
    }

    async fn spend(&self, team: Id<Team>) -> Result<Spend, AppError> {
        self.team_spend(team).await
    }

    async fn seats(&self, runs: &[Id<Run>]) -> Result<Vec<(TeamMemberRecord, String)>, AppError> {
        Store::seats(self, runs).await
    }

    async fn board_teams(&self, board: Id<Board>) -> Result<Vec<TeamCardRecord>, AppError> {
        Store::board_teams(self, board).await
    }

    async fn messages(
        &self,
        ticket: Id<Ticket>,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<TeamMessageRecord>, AppError> {
        self.team_messages(ticket, after_seq, limit).await
    }

    async fn messages_before(
        &self,
        ticket: Id<Ticket>,
        before_seq: i64,
        limit: u32,
    ) -> Result<Vec<TeamMessageRecord>, AppError> {
        self.team_messages_before(ticket, before_seq, limit).await
    }

    async fn run_messages(
        &self,
        view: &RunView,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<TeamMessageRecord>, AppError> {
        self.team_run_messages(view, after_seq, limit).await
    }

    async fn report_member(
        &self,
        run: Id<Run>,
        report: &str,
        at: Timestamp,
    ) -> Result<Recorded<MemberReport>, AppError> {
        Store::report_member(self, run, report, at).await
    }

    async fn append(
        &self,
        message: &NewTeamMessage,
        limits: AppendLimits,
    ) -> Result<Written, AppendError> {
        self.append_message(message, limits).await
    }
}
