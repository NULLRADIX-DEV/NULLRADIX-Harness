//! Agent teams: the channel of a ticket's team and the rows the store keeps.

pub mod channel;
pub mod records;

pub use channel::{
    BODY_MAX, MessagePage, PAGE_DEFAULT, PAGE_MAX, PERSON_KINDS, Post, Poster, RUN_POSTS_MAX,
    Recipient, Seat, TeamChannel, TeamChannelRepository, TeamDetail, member_kinds, team_not_found,
};
pub use records::{
    AppendError, NewTeamMessage, TeamMemberRecord, TeamMessageRecord, TeamPartRecord, TeamRecord,
    TeamRoundRecord, Written,
};
