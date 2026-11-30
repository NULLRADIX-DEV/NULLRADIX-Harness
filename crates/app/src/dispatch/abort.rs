//! Aborted attempts: the counting comment, then the ticket goes back or blocks.

use std::fmt::Write;
use std::sync::Arc;

use nullradix_domain::{
    ABORT_PREFIX, Actor, CommentRecord, DispatcherConfig, Run, SystemMarker, TicketKey,
    TicketRecord, TicketStatus, Version, failed_attempts, is_abort_of,
};

use super::log::{DispatchLog, LogLevel};
use crate::comments::CommentService;
use crate::notifier::{NoNotifier, Notice, Notifier};
use crate::tickets::{TicketPatch, TicketService, WriteOptions};
use crate::{AppError, ErrorKind};

/// Where the ticket stands when the attempt is counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// In progress with the agent; the abort gives it back.
    Claimed,
    /// A failed start already gave it back to planned.
    GivenBack,
    /// Done by the agent, but a required check failed; the abort reopens it.
    Finished,
}

/// One aborted attempt to count.
#[derive(Debug, Clone, Copy)]
pub struct AbortRequest<'a> {
    pub key: &'a TicketKey,
    /// The ended run; an existing comment of it is not written again.
    pub run: Option<&'a Run>,
    pub agent: &'a str,
    pub reason: &'a str,
    /// More lines below the comment, such as the end of a check's output.
    pub detail: Option<&'a str>,
    pub standing: Standing,
    /// The version the ticket must still have; a changed ticket is not counted.
    pub expected: Option<Version>,
    /// A newer run of the ticket exists: the attempt counts, but the ticket is left alone.
    pub superseded: bool,
}

/// What counting an attempt came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Aborted {
    Counted {
        attempt: i64,
        last: bool,
    },
    /// The ticket is not as the dispatcher left it; look again on the next pass.
    Postponed,
}

pub struct AbortAttempts {
    tickets: Arc<TicketService>,
    comments: Arc<CommentService>,
    log: Arc<DispatchLog>,
    notifier: Arc<dyn Notifier>,
}

impl std::fmt::Debug for AbortAttempts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AbortAttempts").finish_non_exhaustive()
    }
}

fn standing(record: &TicketRecord, agent: &str, standing: Standing) -> bool {
    match standing {
        Standing::Claimed => {
            record.status == TicketStatus::InProgress && record.assignee.as_deref() == Some(agent)
        }
        Standing::GivenBack => record.status == TicketStatus::Planned && record.assignee.is_none(),
        Standing::Finished => {
            record.status == TicketStatus::Done
                && record.assignee.as_deref().is_none_or(|name| name == agent)
        }
    }
}

fn body_of(
    attempt: i64,
    max: i64,
    reason: &str,
    last: bool,
    run: Option<&Run>,
    detail: Option<&str>,
) -> String {
    let closing = if last {
        "That was the last automatic attempt - the ticket goes to blocked."
    } else {
        "The ticket goes back to planned."
    };
    let reason = reason.trim().trim_end_matches('.');
    let mut body = format!("{ABORT_PREFIX}: attempt {attempt}/{max}: {reason}.\n{closing}");
    if let Some(run) = run {
        let _ = write!(body, "\nRun: {}", run.id());
    }
    if let Some(detail) = detail.map(str::trim).filter(|detail| !detail.is_empty()) {
        body.push_str("\n\n");
        body.push_str(detail);
    }
    body
}

impl AbortAttempts {
    #[must_use]
    pub fn new(
        tickets: Arc<TicketService>,
        comments: Arc<CommentService>,
        log: Arc<DispatchLog>,
    ) -> Self {
        Self {
            tickets,
            comments,
            log,
            notifier: Arc::new(NoNotifier),
        }
    }

    /// Shows a notice when the last attempt blocks a ticket.
    #[must_use]
    pub fn with_notifier(mut self, notifier: Arc<dyn Notifier>) -> Self {
        self.notifier = notifier;
        self
    }

    async fn toast_blocked(&self, key: &str, title: &str, attempt: i64) {
        let reason =
            format!("Automatic implementation aborted {attempt} times - please look at it");
        let notice = Notice::blocked(false, key, title, &reason);
        if let Err(error) = self.notifier.notify(&notice).await {
            self.log
                .error(
                    &format!("cannot show a notice: {}", error.message()),
                    Some(key),
                )
                .await;
        }
    }

    /// The comment counting the attempt, and its line in the log.
    async fn write_attempt(
        &self,
        request: &AbortRequest<'_>,
        (attempt, max, last): (i64, i64, bool),
        actor: &Actor,
    ) -> Result<(), AppError> {
        let body = body_of(
            attempt,
            max,
            request.reason,
            last,
            request.run,
            request.detail,
        );
        self.comments
            .add_system(
                request.key,
                &body,
                Some(SystemMarker::Abort),
                request.run.map(Run::id),
                actor,
            )
            .await?;
        let text = request.key.to_string();
        self.log
            .write(
                LogLevel::Info,
                &format!("abort {text} ({attempt}/{max}): {}", request.reason),
                Some(&text),
                request.run.map(Run::id),
            )
            .await;
        Ok(())
    }

    /// Counts the attempt with its comment, then gives the ticket back or blocks it.
    pub async fn abort(
        &self,
        request: &AbortRequest<'_>,
        config: &DispatcherConfig,
        actor: &Actor,
    ) -> Result<Aborted, AppError> {
        let text = request.key.to_string();
        let detail = self.tickets.get(&text).await?;
        let records: Vec<&CommentRecord> = detail
            .comments
            .iter()
            .map(|line| line.comment.record())
            .collect();
        // a comment of this run is an attempt counted before a crash
        let before = request.run.and_then(|run| {
            records
                .iter()
                .position(|record| is_abort_of(record, actor.id(), run.id()))
        });
        let max = config.max_attempts;
        let counted = |records: &[&CommentRecord]| {
            i64::try_from(failed_attempts(records.iter().copied(), actor.id())).unwrap_or(i64::MAX)
        };
        let attempt = before.map_or_else(
            || counted(&records).saturating_add(1),
            |at| counted(&records[..=at]),
        );
        let last = attempt >= max;
        if before.is_none() {
            let moved = request
                .expected
                .is_some_and(|version| version != detail.view.ticket.record().version);
            if moved || !standing(detail.view.ticket.record(), request.agent, request.standing) {
                return Ok(Aborted::Postponed);
            }
            self.write_attempt(request, (attempt, max, last), actor)
                .await?;
        }
        let counted = Aborted::Counted { attempt, last };
        if request.superseded {
            return Ok(counted);
        }
        // the comment moved the ticket on; only a ticket still as left is changed
        let fresh = self.tickets.get(&text).await?;
        let record = fresh.view.ticket.record();
        if !standing(record, request.agent, request.standing) {
            return Ok(if before.is_some() {
                counted
            } else {
                Aborted::Postponed
            });
        }
        // only the final abort forces its way past the locks
        let options = WriteOptions {
            force: last,
            ..WriteOptions::default()
        };
        let changed = if last {
            let patch = TicketPatch {
                status: Some(String::from("blocked")),
                blocked_reason: Some(Some(format!(
                    "Automatic implementation aborted {attempt} times - please look at it"
                ))),
                assignee: Some(None),
                ..TicketPatch::default()
            };
            self.tickets
                .update(&text, &patch, actor, record.version, options)
                .await
                .map(|_| ())
        } else if matches!(request.standing, Standing::Claimed | Standing::Finished) {
            self.tickets
                .release(&text, Some("planned"), actor, Some(record.version), options)
                .await
                .map(|_| ())
        } else {
            Ok(())
        };
        match changed {
            Ok(()) => {
                if last {
                    self.toast_blocked(&text, record.title.as_str(), attempt)
                        .await;
                }
                Ok(counted)
            }
            // a person changed the ticket first: look again on the next pass
            Err(error) if error.kind() == ErrorKind::Conflict => Ok(Aborted::Postponed),
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_comment_names_attempt_reason_and_what_follows() {
        let body = body_of(
            1,
            3,
            "time limit of 90 min reached, run stopped.",
            false,
            None,
            None,
        );
        assert_eq!(
            body,
            "[dispatch] abort: attempt 1/3: time limit of 90 min reached, run stopped.\nThe ticket goes back to planned."
        );
        let last = body_of(2, 2, "claude exited with code 2", true, None, Some("  "));
        assert!(last.starts_with("[dispatch] abort: attempt 2/2: claude exited with code 2.\n"));
        assert!(last.ends_with("the ticket goes to blocked."));
    }

    #[test]
    fn the_detail_follows_the_comment_after_a_blank_line() {
        let body = body_of(
            1,
            2,
            "required check .$ cargo test failed (exit code 101)",
            false,
            None,
            Some("\ntest a ... FAILED\n"),
        );
        assert_eq!(
            body,
            "[dispatch] abort: attempt 1/2: required check .$ cargo test failed (exit code 101).\nThe ticket goes back to planned.\n\ntest a ... FAILED"
        );
    }
}
