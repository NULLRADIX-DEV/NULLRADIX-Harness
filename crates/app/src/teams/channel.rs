//! The channel of a ticket's team: people and member runs read and post its messages.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::{
    Actor, Board, Id, MemberStep, MessageAuthor, MessageKind, ReviewFocus, ReviewReport, Run,
    SLOTS_MAX, Spend, Team, TeamMessage, TeamPart, TeamRole, TeamState, TeamTemplate, Ticket,
    TicketKey, Timestamp, required_text,
};

use super::records::{
    AppendError, AppendLimits, NewTeamMessage, TeamCardRecord, TeamMemberRecord, TeamMessageRecord,
    TeamPartRecord, TeamRecord, TeamRoundRecord, Written,
};
use super::report::{BuildReport, build_report_json, check_build};
use super::review::{FindingInput, check_review, finding_line, review_report_json};
use super::snapshot::template_of;
use super::split::{PartInput, check_split, split_invalid, split_report};
use super::writes::{MemberReport, Recorded};
use crate::runs::RunRepository;
use crate::tickets;
use crate::{AppError, ChangeSignal, Clock, IdGenerator};

/// Most characters in a message.
pub const BODY_MAX: usize = 8000;
/// Messages one run may post; the next one is refused.
pub const RUN_POSTS_MAX: u32 = 200;
/// Messages the channel of a ticket holds; the oldest status messages make room.
pub const CHANNEL_MAX: u32 = 5000;
/// Messages a page holds when the caller names no limit.
pub const PAGE_DEFAULT: u32 = 50;
/// Most messages a page holds.
pub const PAGE_MAX: u32 = 200;
/// Pages of messages read from the end to find the reason of a failed part.
const FAILURE_PAGES: usize = 3;

/// The kinds a person posts.
pub const PERSON_KINDS: &[MessageKind] = &[MessageKind::Chat];

/// The kinds a member of `role` posts; findings and reports have their own tools later.
#[must_use]
pub const fn member_kinds(role: TeamRole) -> &'static [MessageKind] {
    match role {
        TeamRole::Orchestrator | TeamRole::Builder | TeamRole::Reviewer => &[MessageKind::Chat],
    }
}

/// Who a message is for: a role, or one seat of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recipient {
    pub role: TeamRole,
    pub slot: Option<u32>,
}

impl Recipient {
    /// Reads `builder` or `builder:2`.
    pub fn parse(text: &str) -> Result<Self, AppError> {
        let refused = || {
            AppError::invalid(
                "team-recipient-invalid",
                "name a role such as `builder`, with a slot such as `builder:1` if needed",
            )
        };
        let (role, slot) = match text.trim().split_once(':') {
            Some((role, slot)) => (role, Some(slot)),
            None => (text.trim(), None),
        };
        let role = role.trim().parse::<TeamRole>().map_err(|_| refused())?;
        let slot = match slot {
            None => None,
            Some(slot) => {
                let slot = slot.trim().parse::<u32>().ok();
                let in_range = |slot: &u32| usize::try_from(*slot).is_ok_and(|s| s < SLOTS_MAX);
                Some(slot.filter(in_range).ok_or_else(refused)?)
            }
        };
        Ok(Self { role, slot })
    }
}

/// A message to post; the kind is checked against who posts.
#[derive(Debug, Clone, Copy)]
pub struct Post<'a> {
    pub kind: MessageKind,
    pub body: &'a str,
    /// The recipient as written; read once the poster is let in.
    pub to: Option<&'a str>,
}

impl<'a> Post<'a> {
    #[must_use]
    pub const fn chat(body: &'a str, to: Option<&'a str>) -> Self {
        Self {
            kind: MessageKind::Chat,
            body,
            to,
        }
    }
}

/// Who posts.
#[derive(Debug, Clone, Copy)]
pub enum Poster<'a> {
    Person(&'a Actor),
    Run(Id<Run>),
}

/// A running member run with its team.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seat {
    pub team: TeamRecord,
    pub member: TeamMemberRecord,
}

/// A team with everything the ticket panel shows of it.
#[derive(Debug, Clone, PartialEq)]
pub struct TeamDetail {
    pub key: TicketKey,
    pub team: TeamRecord,
    /// The parts of the current round.
    pub parts: Vec<TeamPartRecord>,
    pub members: Vec<TeamMemberRecord>,
    pub rounds: Vec<TeamRoundRecord>,
    /// What the member runs cost so far.
    pub spend: Spend,
}

/// The seat of a team member run as the run lists show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunSeat {
    pub member: TeamMemberRecord,
    /// What a reviewer looks at; none for other roles or when the template is unreadable.
    pub focus: Option<ReviewFocus>,
}

/// Messages after a number, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessagePage {
    pub items: Vec<TeamMessageRecord>,
    /// More messages follow the last one.
    pub more: bool,
}

/// What a member run reads of the channel: its own and addressed messages in its lifetime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunView {
    pub ticket: Id<Ticket>,
    pub team: Id<Team>,
    pub run: Id<Run>,
    pub role: TeamRole,
    pub slot: u32,
    pub from: Timestamp,
    pub until: Timestamp,
}

#[async_trait]
pub trait TeamChannelRepository: Send + Sync {
    async fn ticket(&self, key: &TicketKey) -> Result<Option<Id<Ticket>>, AppError>;
    /// The newest team of the ticket, over or not.
    async fn latest_team(&self, ticket: Id<Ticket>) -> Result<Option<TeamRecord>, AppError>;
    async fn team(&self, id: Id<Team>) -> Result<Option<TeamRecord>, AppError>;
    async fn parts(&self, team: Id<Team>, round: u32) -> Result<Vec<TeamPartRecord>, AppError>;
    async fn members(&self, team: Id<Team>) -> Result<Vec<TeamMemberRecord>, AppError>;
    async fn rounds(&self, team: Id<Team>) -> Result<Vec<TeamRoundRecord>, AppError>;
    async fn member(&self, run: Id<Run>) -> Result<Option<TeamMemberRecord>, AppError>;
    /// What the member runs of the team cost, over all rounds.
    async fn spend(&self, team: Id<Team>) -> Result<Spend, AppError>;
    /// The member rows of the runs that belong to a team, each with the template of its team.
    async fn seats(&self, runs: &[Id<Run>]) -> Result<Vec<(TeamMemberRecord, String)>, AppError>;
    /// The newest team of each ticket of the board, over or not.
    async fn board_teams(&self, board: Id<Board>) -> Result<Vec<TeamCardRecord>, AppError>;
    /// Messages of the ticket after `after_seq` in order, at most `limit`.
    async fn messages(
        &self,
        ticket: Id<Ticket>,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<TeamMessageRecord>, AppError>;
    /// Messages of the ticket before `before_seq`, the newest `limit` of them, oldest first.
    async fn messages_before(
        &self,
        ticket: Id<Ticket>,
        before_seq: i64,
        limit: u32,
    ) -> Result<Vec<TeamMessageRecord>, AppError>;
    /// Messages of the run's view after `after_seq` in order, at most `limit`.
    async fn run_messages(
        &self,
        view: &RunView,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<TeamMessageRecord>, AppError>;
    /// Stores the report of a member that is not settled; says why nothing was stored.
    async fn report_member(
        &self,
        run: Id<Run>,
        report: &str,
        at: Timestamp,
    ) -> Result<Recorded<MemberReport>, AppError>;
    /// Appends the message unless the limits, an over team or a settled member forbid it.
    async fn append(
        &self,
        message: &NewTeamMessage,
        limits: AppendLimits,
    ) -> Result<Written, AppendError>;
}

#[must_use]
pub fn team_not_found() -> AppError {
    AppError::not_found("team-not-found", "the ticket has no team")
}

/// The caller is no running member of the team of the ticket.
#[must_use]
pub fn not_member() -> AppError {
    AppError::forbidden(
        "team-not-member",
        "only running members of the team of this ticket take part in its channel",
    )
}

fn team_over() -> AppError {
    AppError::conflict("team-not-active", "the team of this ticket is over")
}

/// The error of an append that was refused.
#[must_use]
pub fn append_refusal(error: AppendError) -> AppError {
    match error {
        AppendError::Capped => AppError::invalid(
            "team-post-limit",
            format!("a run posts at most {RUN_POSTS_MAX} messages"),
        ),
        AppendError::Full => AppError::invalid(
            "team-channel-full",
            format!("the channel holds {CHANNEL_MAX} messages and none of them can go"),
        ),
        AppendError::Settled => run_settled(),
        AppendError::Over => team_over(),
        AppendError::Store(error) => error,
    }
}

fn run_settled() -> AppError {
    AppError::conflict(
        "team-run-settled",
        "the run of this member is settled and posts no more",
    )
}

fn kind_refused(kind: MessageKind) -> AppError {
    AppError::forbidden(
        "team-kind-refused",
        format!(
            "this poster may not post messages of kind {}",
            kind.as_str()
        ),
    )
}

fn body_invalid(error: nullradix_domain::TextError) -> AppError {
    AppError::text(
        error,
        "team-message-empty",
        format!("a message {error}, and has at most {BODY_MAX} characters"),
    )
}

/// What the reviewer of a member row looks at, as its team template says.
#[must_use]
pub fn focus_of(template: &TeamTemplate, member: &TeamMemberRecord) -> Option<ReviewFocus> {
    if member.role != TeamRole::Reviewer {
        return None;
    }
    let slot = usize::try_from(member.slot).ok()?;
    template
        .members
        .iter()
        .find(|seat| seat.role == member.role && seat.slot == slot)
        .and_then(|seat| seat.focus)
}

/// Why a run has no seat.
enum Refusal {
    NotMember,
    Settled,
}

pub struct TeamChannel {
    repository: Arc<dyn TeamChannelRepository>,
    runs: Arc<dyn RunRepository>,
    clock: Arc<dyn Clock>,
    ids: Arc<dyn IdGenerator>,
    signal: ChangeSignal,
}

impl std::fmt::Debug for TeamChannel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TeamChannel").finish_non_exhaustive()
    }
}

impl TeamChannel {
    #[must_use]
    pub fn new(
        repository: Arc<dyn TeamChannelRepository>,
        runs: Arc<dyn RunRepository>,
        clock: Arc<dyn Clock>,
        ids: Arc<dyn IdGenerator>,
        signal: ChangeSignal,
    ) -> Self {
        Self {
            repository,
            runs,
            clock,
            ids,
            signal,
        }
    }

    async fn ticket(&self, key: &str) -> Result<(TicketKey, Id<Ticket>), AppError> {
        let key = TicketKey::parse(key).map_err(|error| tickets::invalid(&error))?;
        match self.repository.ticket(&key).await? {
            Some(ticket) => Ok((key, ticket)),
            None => Err(tickets::not_found(&key)),
        }
    }

    /// The newest team of the ticket with its parts, members and rounds.
    pub async fn team(&self, key: &str) -> Result<TeamDetail, AppError> {
        let (key, ticket) = self.ticket(key).await?;
        let team = self
            .repository
            .latest_team(ticket)
            .await?
            .ok_or_else(team_not_found)?;
        Ok(TeamDetail {
            key,
            parts: self.repository.parts(team.id, team.round).await?,
            members: self.repository.members(team.id).await?,
            rounds: self.repository.rounds(team.id).await?,
            spend: self.repository.spend(team.id).await?,
            team,
        })
    }

    /// The seats of the runs that are team members; other runs are not in the map.
    pub async fn run_seats(&self, runs: &[Id<Run>]) -> Result<HashMap<Id<Run>, RunSeat>, AppError> {
        let mut templates: HashMap<Id<Team>, Option<TeamTemplate>> = HashMap::new();
        let mut seats = HashMap::new();
        for (member, stored) in self.repository.seats(runs).await? {
            // a template that does not read leaves the focus out, never the run list
            let template = templates
                .entry(member.team)
                .or_insert_with(|| template_of(&stored).ok());
            let focus = template
                .as_ref()
                .and_then(|template| focus_of(template, &member));
            seats.insert(member.run, RunSeat { member, focus });
        }
        Ok(seats)
    }

    /// The newest team of each ticket of the board, over or not, for the cards.
    pub async fn board_teams(&self, board: Id<Board>) -> Result<Vec<TeamCardRecord>, AppError> {
        self.repository.board_teams(board).await
    }

    /// Messages of the ticket after number `after`; an empty channel is no error.
    pub async fn messages(
        &self,
        key: &str,
        after: i64,
        limit: Option<u32>,
    ) -> Result<MessagePage, AppError> {
        let (_, ticket) = self.ticket(key).await?;
        self.page(ticket, after, limit).await
    }

    async fn page(
        &self,
        ticket: Id<Ticket>,
        after: i64,
        limit: Option<u32>,
    ) -> Result<MessagePage, AppError> {
        let limit = limit.unwrap_or(PAGE_DEFAULT).clamp(1, PAGE_MAX);
        let mut items = self
            .repository
            .messages(ticket, after.max(0), limit + 1)
            .await?;
        let cap = usize::try_from(limit).unwrap_or(usize::MAX);
        let more = items.len() > cap;
        items.truncate(cap);
        Ok(MessagePage { items, more })
    }

    /// Messages a run wrote or got in its lifetime after number `after`; none outside a team.
    pub async fn run_messages(
        &self,
        run: Id<Run>,
        after: i64,
        limit: Option<u32>,
    ) -> Result<MessagePage, AppError> {
        let Some(found) = self.runs.get(run).await? else {
            return Err(crate::runs::not_found(run));
        };
        let empty = MessagePage {
            items: Vec::new(),
            more: false,
        };
        let Some(member) = self.repository.member(run).await? else {
            return Ok(empty);
        };
        let Some(team) = self.repository.team(member.team).await? else {
            return Ok(empty);
        };
        let from = found.started_at().unwrap_or_else(|| found.created_at());
        let until = found.finished_at().unwrap_or_else(|| self.clock.now());
        let view = RunView {
            ticket: team.ticket,
            team: team.id,
            run,
            role: member.role,
            slot: member.slot,
            from,
            until,
        };
        let limit = limit.unwrap_or(PAGE_DEFAULT).clamp(1, PAGE_MAX);
        let mut items = self
            .repository
            .run_messages(&view, after.max(0), limit + 1)
            .await?;
        let cap = usize::try_from(limit).unwrap_or(usize::MAX);
        let more = items.len() > cap;
        items.truncate(cap);
        Ok(MessagePage { items, more })
    }

    async fn find_seat(
        &self,
        run: Id<Run>,
        ticket: Option<Id<Ticket>>,
    ) -> Result<Result<Seat, Refusal>, AppError> {
        let Some(member) = self.repository.member(run).await? else {
            return Ok(Err(Refusal::NotMember));
        };
        let Some(team) = self.repository.team(member.team).await? else {
            return Ok(Err(Refusal::NotMember));
        };
        if ticket.is_some_and(|ticket| ticket != team.ticket) {
            return Ok(Err(Refusal::NotMember));
        }
        if member.settled_at.is_some() {
            return Ok(Err(Refusal::Settled));
        }
        if !team.state.is_active() {
            return Ok(Err(Refusal::NotMember));
        }
        let running = self.runs.get(run).await?;
        if running.is_some_and(|run| run.status().is_active()) {
            Ok(Ok(Seat { team, member }))
        } else {
            Ok(Err(Refusal::NotMember))
        }
    }

    /// The seat of a running member run; none for any other run.
    pub async fn seat(&self, run: Id<Run>) -> Result<Option<Seat>, AppError> {
        Ok(self.find_seat(run, None).await?.ok())
    }

    async fn run_seat(&self, run: Id<Run>, ticket: Option<Id<Ticket>>) -> Result<Seat, AppError> {
        self.find_seat(run, ticket)
            .await?
            .map_err(|refusal| match refusal {
                Refusal::NotMember => not_member(),
                Refusal::Settled => run_settled(),
            })
    }

    /// Messages of the channel a running member run sits in.
    pub async fn read_as(
        &self,
        run: Id<Run>,
        after: i64,
        limit: Option<u32>,
    ) -> Result<MessagePage, AppError> {
        let seat = self.run_seat(run, None).await?;
        self.page(seat.team.ticket, after, limit).await
    }

    /// Takes the split of the orchestrator run as the report of its seat; a key must match.
    pub async fn report_split(
        &self,
        run: Id<Run>,
        ticket: Option<&str>,
        parts: &[PartInput],
    ) -> Result<Vec<TeamPart>, AppError> {
        let ticket = match ticket {
            Some(key) => Some(self.ticket(key).await?.1),
            None => None,
        };
        let seat = self.run_seat(run, ticket).await?;
        if seat.member.role != TeamRole::Orchestrator || seat.member.step != MemberStep::Split {
            return Err(not_member());
        }
        if seat.team.state != TeamState::Splitting {
            return Err(AppError::conflict(
                "team-not-splitting",
                "the team of this ticket splits no more",
            ));
        }
        let checked = check_split(parts).map_err(|error| split_invalid(&error))?;
        let stored = self
            .repository
            .report_member(run, &split_report(&checked), self.clock.now())
            .await?;
        if let Some(change) = &stored.change {
            self.signal.notify(change);
        }
        match stored.value {
            MemberReport::Recorded => Ok(checked),
            MemberReport::Settled => Err(run_settled()),
            MemberReport::NotMember => Err(not_member()),
        }
    }

    /// Whether the run named by a request header sits in a team.
    pub async fn is_member(&self, run: Option<&str>) -> Result<bool, AppError> {
        let Some(run) = run.and_then(|text| text.trim().parse::<Id<Run>>().ok()) else {
            return Ok(false);
        };
        Ok(self.repository.member(run).await?.is_some())
    }

    /// The newest person and member messages meant for a seat, oldest first.
    pub async fn recent_for(
        &self,
        ticket: Id<Ticket>,
        role: TeamRole,
        slot: u32,
        limit: usize,
    ) -> Result<Vec<TeamMessageRecord>, AppError> {
        let mut kept: Vec<TeamMessageRecord> = Vec::new();
        let mut before = i64::MAX;
        loop {
            let page = self
                .repository
                .messages_before(ticket, before, PAGE_MAX)
                .await?;
            let Some(first) = page.first() else {
                break;
            };
            before = first.seq;
            let full = page.len() >= usize::try_from(PAGE_MAX).unwrap_or(usize::MAX);
            let mut older: Vec<TeamMessageRecord> = page
                .into_iter()
                .filter(|message| {
                    message.author != MessageAuthor::System
                        && message.kind == MessageKind::Chat
                        && message.to_role.is_none_or(|to| to == role)
                        && message.to_slot.is_none_or(|to| to == slot)
                })
                .collect();
            older.append(&mut kept);
            kept = older;
            if !full || kept.len() >= limit {
                break;
            }
        }
        let skip = kept.len().saturating_sub(limit);
        Ok(kept.split_off(skip))
    }

    /// Takes the answer of the builder run as the report of its seat; a key must match.
    pub async fn report_builder(
        &self,
        run: Id<Run>,
        ticket: Option<&str>,
        status: Option<&str>,
        summary: Option<&str>,
        reason: Option<&str>,
    ) -> Result<BuildReport, AppError> {
        let ticket = match ticket {
            Some(key) => Some(self.ticket(key).await?.1),
            None => None,
        };
        let seat = self.run_seat(run, ticket).await?;
        let builds = matches!(seat.member.step, MemberStep::Build | MemberStep::Fix);
        if seat.member.role != TeamRole::Builder || !builds {
            return Err(not_member());
        }
        if !matches!(
            seat.team.state,
            TeamState::Building | TeamState::Waiting | TeamState::Blocked
        ) {
            return Err(AppError::conflict(
                "team-not-building",
                "the team of this ticket builds no more",
            ));
        }
        let checked = check_build(status, summary, reason)?;
        let stored = self
            .repository
            .report_member(run, &build_report_json(&checked), self.clock.now())
            .await?;
        if let Some(change) = &stored.change {
            self.signal.notify(change);
        }
        match stored.value {
            MemberReport::Recorded => Ok(checked),
            MemberReport::Settled => Err(run_settled()),
            MemberReport::NotMember => Err(not_member()),
        }
    }

    /// Takes the verdict of the reviewer run as the report of its seat; a key must match.
    pub async fn report_review(
        &self,
        run: Id<Run>,
        ticket: Option<&str>,
        verdict: Option<&str>,
        findings: &[FindingInput],
    ) -> Result<ReviewReport, AppError> {
        let ticket = match ticket {
            Some(key) => Some(self.ticket(key).await?.1),
            None => None,
        };
        let seat = self.run_seat(run, ticket).await?;
        if seat.member.role != TeamRole::Reviewer || seat.member.step != MemberStep::Review {
            return Err(not_member());
        }
        // the bounds first, so a reviewer learns what to fix whatever the team does
        let checked = check_review(verdict, findings)?;
        if seat.team.state != TeamState::Reviewing {
            return Err(AppError::conflict(
                "team-not-reviewing",
                "the team of this ticket reviews no more",
            ));
        }
        let json = review_report_json(&checked);
        // the same review again changes nothing and posts nothing
        let repeated = seat.member.report.as_deref() == Some(json.as_str());
        let stored = self
            .repository
            .report_member(run, &json, self.clock.now())
            .await?;
        if let Some(change) = &stored.change {
            self.signal.notify(change);
        }
        match stored.value {
            MemberReport::Recorded => {}
            MemberReport::Settled => return Err(run_settled()),
            MemberReport::NotMember => return Err(not_member()),
        }
        if !repeated {
            self.post_findings(&seat, &checked).await;
        }
        Ok(checked)
    }

    /// Posts the findings of a taken review as messages; a full channel never undoes the review.
    async fn post_findings(&self, seat: &Seat, report: &ReviewReport) {
        let limits = AppendLimits {
            run: None,
            channel: CHANNEL_MAX,
        };
        for finding in &report.findings {
            let data = serde_json::json!({
                "severity": finding.severity.as_str(),
                "path": finding.path,
                "line": finding.line,
            });
            let message = NewTeamMessage {
                id: self.ids.next::<TeamMessage>(),
                ticket: seat.team.ticket,
                team: Some(seat.team.id),
                author: MessageAuthor::Member,
                run: Some(seat.member.run),
                actor: None,
                role: Some(TeamRole::Reviewer),
                to_role: None,
                to_slot: None,
                kind: MessageKind::Finding,
                body: finding_line(finding),
                data: Some(data.to_string()),
                at: self.clock.now(),
            };
            match self.repository.append(&message, limits).await {
                Ok(written) => self.signal.notify(&written.change),
                Err(error) => {
                    tracing::warn!(team = %seat.team.id, "a finding was not posted: {error}");
                    break;
                }
            }
        }
    }

    /// A status message of the system in the channel of the team.
    pub async fn status(
        &self,
        team: &TeamRecord,
        body: &str,
    ) -> Result<TeamMessageRecord, AppError> {
        self.status_with(team, body, None).await
    }

    /// A status message unless the newest status of the team says the same already.
    pub async fn status_once(&self, team: &TeamRecord, body: &str) -> Result<(), AppError> {
        let recent = self
            .repository
            .messages_before(team.ticket, i64::MAX, PAGE_MAX)
            .await?;
        let newest = recent.iter().rev().find(|message| {
            message.kind == MessageKind::Status
                && message.author == MessageAuthor::System
                && message.team == Some(team.id)
        });
        if newest.is_some_and(|message| message.body == body) {
            return Ok(());
        }
        self.status(team, body).await?;
        Ok(())
    }

    /// Which of the bodies the newest status of the team that is one of them says: its index.
    pub async fn newest_status_of(
        &self,
        team: &TeamRecord,
        bodies: &[&str],
    ) -> Result<Option<usize>, AppError> {
        let recent = self
            .repository
            .messages_before(team.ticket, i64::MAX, PAGE_MAX)
            .await?;
        let found = recent.iter().rev().find_map(|message| {
            let ours = message.kind == MessageKind::Status
                && message.author == MessageAuthor::System
                && message.team == Some(team.id);
            ours.then(|| bodies.iter().position(|body| *body == message.body))
                .flatten()
        });
        Ok(found)
    }

    /// A status message that says a part failed, keeping the reason for the block of the team.
    pub async fn failure(
        &self,
        team: &TeamRecord,
        body: &str,
        position: u32,
        reason: &str,
    ) -> Result<TeamMessageRecord, AppError> {
        let data = serde_json::json!({ "failedPart": position, "reason": reason });
        self.status_with(team, body, Some(data.to_string())).await
    }

    /// The reason the newest failed attempt of a part gave, when its message is still there.
    pub async fn last_failure(
        &self,
        ticket: Id<Ticket>,
        position: u32,
    ) -> Result<Option<String>, AppError> {
        let mut before = i64::MAX;
        for _ in 0..FAILURE_PAGES {
            let page = self
                .repository
                .messages_before(ticket, before, PAGE_MAX)
                .await?;
            let Some(first) = page.first() else {
                break;
            };
            before = first.seq;
            let found = page.iter().rev().find_map(|message| {
                let data: serde_json::Value =
                    serde_json::from_str(message.data.as_deref()?).ok()?;
                (data["failedPart"].as_u64() == Some(u64::from(position)))
                    .then(|| data["reason"].as_str().map(str::to_owned))?
            });
            if found.is_some() {
                return Ok(found);
            }
            if page.len() < usize::try_from(PAGE_MAX).unwrap_or(usize::MAX) {
                break;
            }
        }
        Ok(None)
    }

    /// A status message of the system, to be written together with something else.
    #[must_use]
    pub fn status_message(&self, team: &TeamRecord, body: &str) -> NewTeamMessage {
        NewTeamMessage {
            id: self.ids.next::<TeamMessage>(),
            ticket: team.ticket,
            team: Some(team.id),
            author: MessageAuthor::System,
            run: None,
            actor: None,
            role: None,
            to_role: None,
            to_slot: None,
            kind: MessageKind::Status,
            body: body.to_owned(),
            data: None,
            at: self.clock.now(),
        }
    }

    async fn status_with(
        &self,
        team: &TeamRecord,
        body: &str,
        data: Option<String>,
    ) -> Result<TeamMessageRecord, AppError> {
        let message = NewTeamMessage {
            data,
            ..self.status_message(team, body)
        };
        let limits = AppendLimits {
            run: None,
            channel: CHANNEL_MAX,
        };
        let written = self
            .repository
            .append(&message, limits)
            .await
            .map_err(append_refusal)?;
        self.signal.notify(&written.change);
        Ok(written.message)
    }

    /// Posts into the channel of the member's team.
    pub async fn post_as(
        &self,
        run: Id<Run>,
        post: &Post<'_>,
    ) -> Result<TeamMessageRecord, AppError> {
        let seat = self.run_seat(run, None).await?;
        self.append(&seat.team, Poster::Run(run), Some(seat.member.role), post)
            .await
    }

    /// Posts into the channel of the ticket; a person posts chat, a member the kinds of its role.
    pub async fn post(
        &self,
        key: &str,
        poster: Poster<'_>,
        post: &Post<'_>,
    ) -> Result<TeamMessageRecord, AppError> {
        let (_, ticket) = self.ticket(key).await?;
        match poster {
            Poster::Run(run) => {
                let seat = self.run_seat(run, Some(ticket)).await?;
                self.append(&seat.team, poster, Some(seat.member.role), post)
                    .await
            }
            Poster::Person(_) => {
                let team = self
                    .repository
                    .latest_team(ticket)
                    .await?
                    .ok_or_else(team_not_found)?;
                if !team.state.is_active() {
                    return Err(team_over());
                }
                self.append(&team, poster, None, post).await
            }
        }
    }

    async fn append(
        &self,
        team: &TeamRecord,
        poster: Poster<'_>,
        role: Option<TeamRole>,
        post: &Post<'_>,
    ) -> Result<TeamMessageRecord, AppError> {
        let allowed = role.map_or(PERSON_KINDS, member_kinds);
        if !allowed.contains(&post.kind) {
            return Err(kind_refused(post.kind));
        }
        let body = required_text(post.body, BODY_MAX).map_err(body_invalid)?;
        let to = post.to.map(Recipient::parse).transpose()?;
        let (author, run, actor, run_limit) = match poster {
            Poster::Person(person) => (MessageAuthor::Person, None, Some(person.id()), None),
            Poster::Run(run) => (MessageAuthor::Member, Some(run), None, Some(RUN_POSTS_MAX)),
        };
        let limits = AppendLimits {
            run: run_limit,
            channel: CHANNEL_MAX,
        };
        let message = NewTeamMessage {
            id: self.ids.next::<TeamMessage>(),
            ticket: team.ticket,
            team: Some(team.id),
            author,
            run,
            actor,
            role,
            to_role: to.map(|to| to.role),
            to_slot: to.and_then(|to| to.slot),
            kind: post.kind,
            body: body.to_owned(),
            data: None,
            at: self.clock.now(),
        };
        match self.repository.append(&message, limits).await {
            Ok(written) => {
                self.signal.notify(&written.change);
                Ok(written.message)
            }
            Err(error) => Err(append_refusal(error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recipient_is_a_role_with_an_optional_slot() {
        let parsed = |text: &str| Recipient::parse(text).map(|to| (to.role, to.slot));
        assert_eq!(parsed("builder").unwrap(), (TeamRole::Builder, None));
        assert_eq!(parsed(" Reviewer ").ok(), None);
        assert_eq!(parsed("reviewer:3").unwrap(), (TeamRole::Reviewer, Some(3)));
        assert_eq!(
            parsed("orchestrator : 0").unwrap(),
            (TeamRole::Orchestrator, Some(0))
        );
        for bad in [
            "",
            "boss",
            "builder:",
            "builder:4",
            "builder:-1",
            ":1",
            "builder:x",
        ] {
            let error = parsed(bad).unwrap_err();
            assert_eq!(error.code(), "team-recipient-invalid", "{bad:?}");
        }
    }

    #[test]
    fn everyone_posts_chat_for_now() {
        assert_eq!(PERSON_KINDS, [MessageKind::Chat]);
        for role in [
            TeamRole::Orchestrator,
            TeamRole::Builder,
            TeamRole::Reviewer,
        ] {
            assert_eq!(member_kinds(role), [MessageKind::Chat]);
        }
    }
}
