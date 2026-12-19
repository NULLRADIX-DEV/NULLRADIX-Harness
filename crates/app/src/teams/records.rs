//! Rows of the team tables as the app and the store both read them.

use nullradix_domain::{
    Actor, Id, MemberStep, MessageAuthor, MessageKind, RoundVerdict, Run, Team, TeamMessage,
    TeamOrigin, TeamPartState, TeamRole, TeamState, Ticket, TicketKey, Timestamp, Version,
};
use uuid::Uuid;

use crate::{AppError, Change};

/// A team as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamRecord {
    pub id: Id<Team>,
    pub ticket: Id<Ticket>,
    pub template_id: Option<Uuid>,
    /// The template as it was when the team started, as JSON.
    pub template: String,
    pub origin: TeamOrigin,
    pub state: TeamState,
    pub round: u32,
    pub max_rounds: u32,
    pub base_commit: Option<String>,
    pub hold_reason: Option<String>,
    pub budget_cents: Option<i64>,
    pub budget_tokens: Option<i64>,
    pub budget_warned_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub finished_at: Option<Timestamp>,
    pub version: Version,
}

/// One part of the work of a team in a round.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamPartRecord {
    pub team: Id<Team>,
    pub round: u32,
    pub position: u32,
    pub title: String,
    pub brief: String,
    pub touches: Vec<String>,
    pub state: TeamPartState,
    pub branch: Option<String>,
    pub tip: Option<String>,
    pub attempts: u32,
    pub version: Version,
}

/// A member run of a team.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamMemberRecord {
    pub run: Id<Run>,
    pub team: Id<Team>,
    pub role: TeamRole,
    pub slot: u32,
    pub part: Option<u32>,
    pub round: u32,
    pub step: MemberStep,
    /// What the member reported, as JSON.
    pub report: Option<String>,
    pub reported_at: Option<Timestamp>,
    pub settled_at: Option<Timestamp>,
}

/// What one round of a team stands at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamRoundRecord {
    pub team: Id<Team>,
    pub round: u32,
    pub tip: Option<String>,
    /// The run the checks of the round are filed under.
    pub anchor_run: Option<Id<Run>>,
    pub verdict: Option<RoundVerdict>,
}

/// What the board card of a ticket shows of its newest team.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamCardRecord {
    pub key: TicketKey,
    pub state: TeamState,
    pub round: u32,
    pub max_rounds: u32,
    /// Parts of the current round.
    pub parts_total: u32,
    /// Parts of the current round that are built or merged.
    pub parts_built: u32,
    pub hold_reason: Option<String>,
}

/// A message to append; the store gives it the next number of its ticket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTeamMessage {
    pub id: Id<TeamMessage>,
    pub ticket: Id<Ticket>,
    pub team: Option<Id<Team>>,
    pub author: MessageAuthor,
    pub run: Option<Id<Run>>,
    pub actor: Option<Id<Actor>>,
    pub role: Option<TeamRole>,
    pub to_role: Option<TeamRole>,
    pub to_slot: Option<u32>,
    pub kind: MessageKind,
    pub body: String,
    /// Structured content of the message, as JSON.
    pub data: Option<String>,
    pub at: Timestamp,
}

/// A message of the channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamMessageRecord {
    pub id: Id<TeamMessage>,
    pub ticket: Id<Ticket>,
    pub team: Option<Id<Team>>,
    /// Counts from 1 per ticket in the order of the writes; dropped status messages leave gaps.
    pub seq: i64,
    pub author: MessageAuthor,
    pub run: Option<Id<Run>>,
    pub actor: Option<Id<Actor>>,
    pub role: Option<TeamRole>,
    pub to_role: Option<TeamRole>,
    pub to_slot: Option<u32>,
    pub kind: MessageKind,
    pub body: String,
    pub data: Option<String>,
    pub created_at: Timestamp,
}

/// An appended message with the change that announces it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub message: TeamMessageRecord,
    pub change: Change,
}

/// What an append is checked against inside its transaction.
#[derive(Debug, Clone, Copy)]
pub struct AppendLimits {
    /// Messages one member run may post; none for a person.
    pub run: Option<u32>,
    /// Messages the channel of a ticket holds.
    pub channel: u32,
}

/// Why a message was not appended.
#[derive(Debug, thiserror::Error)]
pub enum AppendError {
    /// The run posted its share already.
    #[error("the run has posted its limit")]
    Capped,
    /// The channel of the ticket holds all it may, with no status message left to drop.
    #[error("the channel is full")]
    Full,
    /// The member row is settled or there is none, or its run is over.
    #[error("the member run is settled")]
    Settled,
    /// The team is over.
    #[error("the team is over")]
    Over,
    #[error(transparent)]
    Store(#[from] AppError),
}
