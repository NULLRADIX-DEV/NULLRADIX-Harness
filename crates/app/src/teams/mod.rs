//! Agent teams: the channel, the templates and the rows the store keeps.

pub mod build;
pub mod catalog;
pub mod channel;
mod integrate;
pub mod member;
pub mod person;
pub mod records;
pub mod report;
pub mod repository;
pub mod review;
mod reviewing;
mod rounds;
mod settle;
pub mod snapshot;
pub mod source;
pub mod split;
pub mod start;
pub mod step;
pub mod writes;

pub use build::{BUILDER_ATTEMPTS, PartStart};
pub use catalog::TeamCatalog;
pub use channel::{
    BODY_MAX, CHANNEL_MAX, MessagePage, PAGE_DEFAULT, PAGE_MAX, PERSON_KINDS, Post, Poster,
    RUN_POSTS_MAX, Recipient, RunSeat, RunView, Seat, TeamChannel, TeamChannelRepository,
    TeamDetail, append_refusal, focus_of, member_kinds, not_member, team_not_found,
};
pub use member::as_member;
pub use person::{RESUME_ROUNDS_MAX, ResumeRequest, team_needs_person};
pub use records::{
    AppendError, AppendLimits, NewTeamMessage, TeamCardRecord, TeamMemberRecord, TeamMessageRecord,
    TeamPartRecord, TeamRecord, TeamRoundRecord, Written,
};
pub use report::{
    BuildReport, BuildStatus, REASON_MAX, SUMMARY_MAX, build_report_json, build_report_of,
    check_build,
};
pub use repository::TeamRepository;
pub use review::{
    FindingInput, check_review, finding_line, focus_text, review_invalid, review_report_json,
    review_report_of,
};
pub use settle::shown_hold_reason;
pub use source::{CodeTemplates, TeamStartPolicy, TeamTemplateSource};
pub use split::{PartInput, check_split, parts_of_report, split_invalid, split_report};
pub use start::{TeamAccount, TeamParts, TeamRequest, TeamService, TeamStarted};
pub use step::TeamStep;
pub use writes::{
    MemberReport, MemberStarted, MergedPart, NewMember, NewTeam, PartMerged, Recorded, Seating,
    TeamInsertError,
};
