//! Agent teams: the channel, the templates and the rows the store keeps.

pub mod catalog;
pub mod channel;
pub mod records;
pub mod repository;
pub mod snapshot;
pub mod source;
pub mod split;
pub mod start;
pub mod step;
pub mod writes;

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
pub use repository::TeamRepository;
pub use source::{CodeTemplates, TeamStartPolicy, TeamTemplateSource};
pub use split::{PartInput, check_split, parts_of_report, split_invalid, split_report};
pub use start::{TeamAccount, TeamParts, TeamRequest, TeamService, TeamStarted};
pub use step::TeamStep;
pub use writes::{
    MemberReport, MemberStarted, NewMember, NewTeam, Recorded, Seating, TeamInsertError,
};
