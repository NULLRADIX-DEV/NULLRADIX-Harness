//! Settling the builders that ended and blocking a team whose part failed for good.

use nullradix_domain::{
    AbortCategory, DispatchOutcome, Id, Run, TeamPartState, TeamState, TicketRecord, TicketStatus,
    part_label,
};

use super::build::BUILDER_ATTEMPTS;
use super::records::{TeamMemberRecord, TeamPartRecord, TeamRecord};
use super::report::{BuildStatus, build_report_of};
use super::step::TeamStep;
use crate::AppError;
use crate::dispatch::pass::PassContext;
use crate::dispatch::pause::PauseKind;
use crate::notifier::Notice;
use crate::tickets::{TicketPatch, WriteOptions};

/// Longest reason a team holds, in characters.
const HOLD_REASON_MAX: usize = 500;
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

fn cut(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = flat.chars().take(max).collect();
    if short.len() < flat.len() {
        format!("{short}...")
    } else {
        short
    }
}

impl TeamStep {
    /// Settles an ended builder with the state its part comes to, all in one write.
    pub(super) async fn settle_builder(
        &self,
        team: &TeamRecord,
        member: &TeamMemberRecord,
        key: &str,
        context: &PassContext,
    ) -> Result<(), AppError> {
        let teams = &self.service.parts.teams;
        let now = context.now;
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
            return Ok(());
        };
        let run = self.runs.get(member.run).await.ok();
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
                let mut waiting = team.clone();
                waiting.state = TeamState::Waiting;
                team_next = Some(waiting);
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
            return Ok(());
        }
        if let Some(fresh) = teams.team(team.id).await? {
            self.service.parts.channel.status(&fresh, &note).await?;
        }
        if let Some(run) = &run {
            self.close_run(run, &ended).await;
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
        match abort.map(|abort| abort.category) {
            Some(AbortCategory::UsageLimit) => return Ended::Paused(PauseKind::UsageLimit),
            Some(AbortCategory::StartFailed) => return Ended::Paused(PauseKind::ClaudeMissing),
            _ => {}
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
        let text: String = text.chars().take(HOLD_REASON_MAX).collect();
        let mut next = team.clone();
        next.state = TeamState::Blocked;
        next.hold_reason = Some(text.clone());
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
        let note = format!("The team is blocked: {text}");
        self.service
            .parts
            .channel
            .status(&written.value, &note)
            .await?;
        self.hold_ticket(&written.value, key, context).await
    }

    /// Blocks the ticket of a blocked team with the reason of the team; once is enough.
    pub(super) async fn hold_ticket(
        &self,
        team: &TeamRecord,
        key: &str,
        context: &PassContext,
    ) -> Result<(), AppError> {
        let detail = self.service.parts.tickets.get(key).await?;
        let record = detail.view.ticket.record();
        let agent = context.config.team_agent(key);
        if record.status != TicketStatus::InProgress
            || record.assignee.as_deref() != Some(agent.as_str())
        {
            return Ok(());
        }
        let reason = team
            .hold_reason
            .clone()
            .unwrap_or_else(|| String::from("Team: blocked"));
        let patch = TicketPatch {
            status: Some(String::from("blocked")),
            blocked_reason: Some(Some(reason.clone())),
            ..TicketPatch::default()
        };
        let actor = self.service.actor().await?;
        self.service
            .parts
            .tickets
            .update(key, &patch, actor, record.version, WriteOptions::default())
            .await?;
        let notice = Notice::blocked(false, key, record.title.as_str(), &reason);
        if let Err(error) = self.notifier.notify(&notice).await {
            self.log
                .error(
                    &format!("cannot show a notice: {}", error.message()),
                    Some(key),
                )
                .await;
        }
        Ok(())
    }
}
