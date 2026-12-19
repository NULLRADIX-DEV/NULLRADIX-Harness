//! Settling the builders that ended and blocking a team whose part failed for good.

use nullradix_domain::{
    AbortCategory, DispatchOutcome, Id, Run, TeamPartState, TeamState, TicketRecord, TicketStatus,
    Timestamp, part_label,
};

use super::build::BUILDER_ATTEMPTS;
use super::records::{TeamMemberRecord, TeamPartRecord, TeamRecord};
use super::report::{BuildStatus, build_report_of};
use super::step::TeamStep;
use crate::AppError;
use crate::dispatch::pass::PassContext;
use crate::dispatch::pause::PauseKind;
use crate::notifier::{Notice, NoticeKind};
use crate::tickets::{TicketPatch, WriteOptions};

/// Longest reason a team holds, in characters.
const HOLD_REASON_MAX: usize = 500;
/// Starts the mark that ends the hold reason while the ticket of the team is not held yet.
const HOLD_PENDING: &str = " [the ticket is not held yet";
/// Characters the text gives up for the mark: its start, ` @`, a 13 digit time and `]`.
const HOLD_MARK_ROOM: usize = 50;
/// Longest summary a status message quotes, in characters.
const QUOTE_MAX: usize = 300;

/// What a builder that ended comes to.
enum Ended {
    Built {
        summary: String,
    },
    /// The usage limit or a missing agent: no attempt is counted.
    Paused(PauseKind),
    /// A question of the builder is open on the ticket: the part goes on once it is answered.
    Asked(Vec<String>),
    Failed {
        reason: String,
        blocked: bool,
    },
}

/// The hold reason as people read it, without the mark of a hold that is not made yet.
#[must_use]
pub fn shown_hold_reason(text: &str) -> &str {
    pending_mark(text).map_or(text, |(reason, _)| reason)
}

/// The reason and the time of the block when the text ends in the mark of an open hold.
fn pending_mark(text: &str) -> Option<(&str, Timestamp)> {
    let body = text.strip_suffix(']')?;
    let at = body.rfind(HOLD_PENDING)?;
    let since = body[at + HOLD_PENDING.len()..].strip_prefix(" @")?;
    Some((&text[..at], Timestamp::from_millis(since.parse().ok()?)))
}

/// The text without any copy of the mark, as an agent may have written one into it.
fn without_mark(text: &str) -> String {
    let mut clean = text.to_owned();
    // a removal can join the rest to a new mark
    while clean.contains(HOLD_PENDING) {
        clean = clean.replace(HOLD_PENDING, "");
    }
    clean
}

fn cut(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = flat.chars().take(max).collect();
    if short.len() < flat.len() {
        format!("{short}...")
    } else {
        short
    }
}

/// The pause a run that ended on the usage limit or a start failure asks for.
pub(super) fn paused_kind(run: &Run) -> Option<PauseKind> {
    match run.result()?.abort.as_ref()?.category {
        AbortCategory::UsageLimit => Some(PauseKind::UsageLimit),
        AbortCategory::StartFailed => Some(PauseKind::ClaudeMissing),
        _ => None,
    }
}

impl TeamStep {
    /// Settles an ended builder with its part in one write; false when the team is over.
    pub(super) async fn settle_builder(
        &self,
        team: &TeamRecord,
        member: &TeamMemberRecord,
        run: Option<Run>,
        key: &str,
        context: &PassContext,
    ) -> Result<bool, AppError> {
        let teams = &self.service.parts.teams;
        let now = context.now;
        // the team is read just before the write, as an earlier builder may have moved it
        let Some(team) = teams
            .team(team.id)
            .await?
            .filter(|team| team.state.is_active())
        else {
            return Ok(false);
        };
        let team = &team;
        let part = match member.part {
            Some(position) => teams
                .parts(team.id, member.round)
                .await?
                .into_iter()
                .find(|part| part.position == position),
            None => None,
        };
        // a member without a building part has nothing to settle but itself
        let Some(part) = part.filter(|part| part.state == TeamPartState::Building) else {
            let settled = teams.settle_member(member.run, now).await?;
            if let Some(change) = &settled.change {
                self.service.parts.signal.notify(change);
            }
            return Ok(true);
        };
        let detail = self.service.parts.tickets.get(key).await?;
        let record = detail.view.ticket.record();
        let questions: Vec<String> = detail
            .view
            .open_questions
            .iter()
            .map(|question| question.key.to_string())
            .collect();
        let ended = Self::ended(member, run.as_ref(), questions);
        if let (Ended::Paused(kind), Some(run)) = (&ended, &run) {
            // the account is paused first: a retry after a crash only pauses it once more
            self.pause_hook()
                .paused_member(run, record, *kind, &context.config)
                .await?;
        }
        let label = part_label(part.position, member.round);
        let mut next = part.clone();
        let mut team_next = None;
        let note = match &ended {
            Ended::Built { summary } => {
                next.state = TeamPartState::Built;
                next.tip = self.tip_of(record, &part).await;
                format!("Part {label} is built: {}", cut(summary, QUOTE_MAX))
            }
            Ended::Paused(_) => {
                next.state = TeamPartState::Waiting;
                format!("Part {label} waits for a free account; no attempt is counted.")
            }
            Ended::Asked(questions) => {
                next.state = TeamPartState::Waiting;
                // a blocked team stays blocked; a building one waits and resumes as building
                if team.state == TeamState::Building {
                    let mut waiting = team.clone();
                    waiting.state = TeamState::Waiting;
                    team_next = Some(waiting);
                }
                format!(
                    "Part {label} waits for an answer to {}.",
                    questions.join(", ")
                )
            }
            Ended::Failed { reason, .. } => {
                next.attempts = part.attempts.saturating_add(1);
                if next.attempts >= BUILDER_ATTEMPTS {
                    next.state = TeamPartState::Failed;
                } else {
                    // a new attempt starts in a fresh worktree
                    next.state = TeamPartState::Waiting;
                    next.branch = None;
                }
                format!(
                    "Part {label} failed, attempt {} of {BUILDER_ATTEMPTS}: {}",
                    next.attempts,
                    cut(reason, QUOTE_MAX)
                )
            }
        };
        let settled = teams
            .settle_member_with(member.run, now, Some(&next), team_next.as_ref())
            .await?;
        if let Some(change) = &settled.change {
            self.service.parts.signal.notify(change);
        }
        if !settled.value {
            return Ok(true);
        }
        if let Some(run) = &run {
            self.close_run(run, &ended).await;
        }
        self.post_settle(team, &ended, &note, part.position).await?;
        Ok(true)
    }

    /// Says in the channel what the settle came to; a failed attempt keeps its reason in it.
    async fn post_settle(
        &self,
        team: &TeamRecord,
        ended: &Ended,
        note: &str,
        position: u32,
    ) -> Result<(), AppError> {
        let Some(fresh) = self.service.parts.teams.team(team.id).await? else {
            return Ok(());
        };
        let channel = &self.service.parts.channel;
        let posted = match ended {
            Ended::Failed { reason, .. } => channel.failure(&fresh, note, position, reason).await,
            _ => channel.status(&fresh, note).await,
        };
        if let Err(error) = posted {
            tracing::warn!(team = %team.id, error = %error.message(), "cannot post the settle");
        }
        Ok(())
    }

    /// What the report and the end of the run say of the builder.
    fn ended(member: &TeamMemberRecord, run: Option<&Run>, questions: Vec<String>) -> Ended {
        let report = member.report.as_deref().and_then(build_report_of);
        if let Some(report) = &report {
            return match report.status {
                BuildStatus::Done => Ended::Built {
                    summary: report.summary.clone(),
                },
                BuildStatus::Blocked => Ended::Failed {
                    reason: report
                        .reason
                        .clone()
                        .unwrap_or_else(|| report.summary.clone()),
                    blocked: true,
                },
            };
        }
        let abort = run
            .and_then(Run::result)
            .and_then(|result| result.abort.as_ref());
        if let Some(kind) = run.and_then(paused_kind) {
            return Ended::Paused(kind);
        }
        if !questions.is_empty() {
            return Ended::Asked(questions);
        }
        let reason = match (abort, run) {
            (Some(abort), _) if !abort.reason.trim().is_empty() => abort.reason.clone(),
            (None, None) => String::from("the run is gone"),
            _ => String::from("the builder ended without a report"),
        };
        Ended::Failed {
            reason,
            blocked: false,
        }
    }

    /// The tip of the part branch; none when the branch cannot be read.
    async fn tip_of(&self, record: &TicketRecord, part: &TeamPartRecord) -> Option<String> {
        let branch = part.branch.as_deref()?;
        let Ok(Some(root)) = self.service.root_of(record).await else {
            return None;
        };
        self.service
            .parts
            .git
            .branch_tip(&root, branch)
            .await
            .unwrap_or_else(|error| {
                tracing::warn!(error = %error.message(), "the tip of a part branch was not read");
                None
            })
    }

    /// The outcome of the settled run and the usage at its end, for the lists of runs.
    async fn close_run(&self, run: &Run, ended: &Ended) {
        let outcome = match ended {
            Ended::Built { .. } => DispatchOutcome::Done,
            Ended::Paused(PauseKind::UsageLimit) => DispatchOutcome::PauseLimit,
            Ended::Paused(PauseKind::ClaudeMissing) => DispatchOutcome::PauseClaudeMissing,
            Ended::Asked(_) => DispatchOutcome::Question,
            Ended::Failed { blocked: true, .. } => DispatchOutcome::Blocked,
            Ended::Failed { .. } => DispatchOutcome::Abort,
        };
        if let Err(error) = self.runs.settle_outcome(run.id(), outcome).await
            && error.kind() != crate::ErrorKind::Conflict
        {
            tracing::warn!(run = %run.id(), error = %error.message(), "outcome of a builder");
        }
        let account = run.dispatch().and_then(|dispatch| dispatch.account);
        if let Some(account) = account {
            self.service
                .parts
                .accounts
                .record_end(run.id(), Id::from_uuid(account))
                .await;
        }
    }

    /// What the last failed run of the exhausted part gave as its reason.
    async fn failure_of(&self, team: &TeamRecord) -> Result<Option<String>, AppError> {
        let teams = &self.service.parts.teams;
        let parts = teams.parts(team.id, team.round).await?;
        let Some(failed) = parts
            .iter()
            .find(|part| part.state == TeamPartState::Failed && part.attempts >= BUILDER_ATTEMPTS)
        else {
            return Ok(None);
        };
        if let Some(reason) = self
            .service
            .parts
            .channel
            .last_failure(team.ticket, failed.position)
            .await?
        {
            return Ok(Some(reason));
        }
        let members = teams.members(team.id).await?;
        let last = members
            .iter()
            .rev()
            .find(|member| member.part == Some(failed.position) && member.round == team.round);
        let reason = last
            .and_then(|member| member.report.as_deref())
            .and_then(build_report_of)
            .map_or_else(
                || String::from("the builder ended without a report"),
                |report| report.reason.unwrap_or(report.summary),
            );
        Ok(Some(reason))
    }

    /// Blocks the team with the reason and the ticket with it.
    pub(super) async fn block(
        &self,
        team: &TeamRecord,
        reason: &str,
        key: &str,
        context: &PassContext,
    ) -> Result<(), AppError> {
        let text = match self.failure_of(team).await? {
            Some(detail) => format!("{reason}: {}", cut(&detail, QUOTE_MAX)),
            None => reason.to_owned(),
        };
        self.stand_down(team, TeamState::Blocked, &text, key, context)
            .await
    }

    /// Holds the team at its budget and the ticket with it; the warning counts as given.
    pub(super) async fn hold_budget(
        &self,
        team: &TeamRecord,
        reason: &str,
        key: &str,
        context: &PassContext,
    ) -> Result<(), AppError> {
        self.stand_down(team, TeamState::Held, reason, key, context)
            .await
    }

    /// Moves the team to `state` with the reason, then holds the ticket.
    async fn stand_down(
        &self,
        team: &TeamRecord,
        state: TeamState,
        text: &str,
        key: &str,
        context: &PassContext,
    ) -> Result<(), AppError> {
        let room = HOLD_REASON_MAX - HOLD_MARK_ROOM;
        let text: String = without_mark(text).chars().take(room).collect();
        let mut next = team.clone();
        next.state = state;
        if state == TeamState::Held {
            next.budget_warned_at.get_or_insert(context.now);
        }
        // the mark with the time of the block stays until the ticket is held
        let blocked_at = context.now.as_millis();
        next.hold_reason = Some(format!("{text}{HOLD_PENDING} @{blocked_at}]"));
        let Some(written) = self
            .service
            .parts
            .teams
            .update_team(&next, context.now)
            .await?
        else {
            return Ok(());
        };
        if let Some(change) = &written.change {
            self.service.parts.signal.notify(change);
        }
        let lead = if state == TeamState::Held {
            "The team is held"
        } else {
            "The team is blocked"
        };
        let note = format!("{lead}: {text}");
        if let Err(error) = self
            .service
            .parts
            .channel
            .status(&written.value, &note)
            .await
        {
            tracing::warn!(team = %team.id, error = %error.message(), "cannot post the block");
        }
        self.hold_pending(&written.value, key, context).await
    }

    /// Holds the ticket of a blocked team whose hold is still open, then drops the marker.
    pub(super) async fn hold_pending(
        &self,
        team: &TeamRecord,
        key: &str,
        context: &PassContext,
    ) -> Result<(), AppError> {
        let Some((text, since)) = team.hold_reason.as_deref().and_then(pending_mark) else {
            return Ok(());
        };
        let budget = team.state == TeamState::Held;
        self.hold_ticket_for(text, key, since, budget, context)
            .await?;
        let mut held = team.clone();
        held.hold_reason = Some(text.to_owned());
        if let Some(written) = self
            .service
            .parts
            .teams
            .update_team(&held, context.now)
            .await?
            && let Some(change) = &written.change
        {
            self.service.parts.signal.notify(change);
        }
        Ok(())
    }

    /// Blocks the ticket of a team that was blocked just now; a person's move later stays.
    pub(super) async fn hold_ticket(
        &self,
        reason: &str,
        key: &str,
        since: Timestamp,
        context: &PassContext,
    ) -> Result<(), AppError> {
        self.hold_ticket_for(reason, key, since, false, context)
            .await
    }

    /// The same; a budget hold tells its own notice.
    async fn hold_ticket_for(
        &self,
        reason: &str,
        key: &str,
        since: Timestamp,
        budget: bool,
        context: &PassContext,
    ) -> Result<(), AppError> {
        let agent = context.config.team_agent(key);
        let reason = reason.to_owned();
        for attempt in 0..2 {
            let detail = self.service.parts.tickets.get(key).await?;
            let record = detail.view.ticket.record();
            // a hold made since the block stays made, whatever happened to the ticket after it
            let held = detail.history.iter().any(|line| {
                line.field == "status" && line.to.as_deref() == Some("blocked") && line.at >= since
            });
            if held
                || record.status != TicketStatus::InProgress
                || record.assignee.as_deref() != Some(agent.as_str())
            {
                return Ok(());
            }
            let patch = TicketPatch {
                status: Some(String::from("blocked")),
                blocked_reason: Some(Some(reason.clone())),
                ..TicketPatch::default()
            };
            let actor = self.service.actor().await?;
            let written = self
                .service
                .parts
                .tickets
                .update(key, &patch, actor, record.version, WriteOptions::default())
                .await;
            match written {
                // the ticket moved meanwhile: it is read once more
                Err(error) if attempt == 0 && error.kind() == crate::ErrorKind::Conflict => {}
                Err(error) => return Err(error),
                Ok(_) => {
                    let title = record.title.as_str();
                    let notice = if budget {
                        Notice::team_budget(NoticeKind::BudgetReached, key, title, &reason)
                    } else {
                        Notice::blocked(false, key, title, &reason)
                    };
                    if let Err(error) = self.notifier.notify(&notice).await {
                        let text = format!("cannot show a notice: {}", error.message());
                        self.log.error(&text, Some(key)).await;
                    }
                    return Ok(());
                }
            }
        }
        Err(AppError::conflict(
            "team-hold-conflict",
            "the ticket kept changing; the hold is tried again",
        ))
    }
}
