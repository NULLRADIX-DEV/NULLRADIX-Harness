//! Agent teams: the channel, the templates and the rows the store keeps.

pub mod catalog;
pub mod channel;
pub mod records;

pub use catalog::TeamCatalog;
pub use channel::{
    BODY_MAX, CHANNEL_MAX, MessagePage, PAGE_DEFAULT, PAGE_MAX, PERSON_KINDS, Post, Poster,
    RUN_POSTS_MAX, Recipient, Seat, TeamChannel, TeamChannelRepository, TeamDetail, append_refusal,
    member_kinds, not_member, team_not_found,
};
pub use records::{
    AppendError, AppendLimits, NewTeamMessage, TeamMemberRecord, TeamMessageRecord, TeamPartRecord,
    TeamRecord, TeamRoundRecord, Written,
};
