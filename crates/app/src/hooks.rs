//! Events from Claude Code hooks: kept as an inbox later features read.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use nullradix_domain::{HookError, HookEvent, HookKind, Id, Repository, Timestamp};

use crate::session_context::{SessionContext, alone, assemble};
use crate::sessions::SessionService;
use crate::{AppError, Clock};

#[async_trait]
pub trait HookRepository: Send + Sync {
    /// Keeps the event unless one with its id exists; true when it was new.
    async fn record(&self, event: &HookEvent, received_at: Timestamp) -> Result<bool, AppError>;
    /// Newest first by when they happened.
    async fn recent(&self, limit: u32) -> Result<Vec<HookEvent>, AppError>;
    /// Deletes events received before `before` and returns how many.
    async fn prune_before(&self, before: Timestamp) -> Result<u64, AppError>;
}

/// Words a starting session is told about what the daemon can do for its repository.
#[async_trait]
pub trait SessionHints: Send + Sync {
    /// The text for a session in `repository`, none if nothing to tell; the hook waits 1 s.
    async fn hint(&self, repository: Id<Repository>) -> Option<String>;
}

/// What the hook hands back to Claude Code.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HookReply {
    /// Text Claude Code adds to the conversation.
    pub additional_context: Option<String>,
    /// Variables for the environment of the session.
    pub env: BTreeMap<String, String>,
    /// Name Claude Code shows for the session, such as `SE-001: Fix the login`.
    pub session_title: Option<String>,
}

/// Names the session's later CLI calls read, as legacy exported them at session start.
pub const SESSION_VAR: &str = "NULLRADIX_SESSION";
pub const TICKET_VAR: &str = "NULLRADIX_TICKET";

#[must_use]
pub fn invalid(error: &HookError) -> AppError {
    let code = match error {
        HookError::InvalidSession => "hook-session-invalid",
        HookError::InvalidCwd => "hook-cwd-invalid",
    };
    AppError::invalid(code, error.to_string())
}

pub struct HookService {
    repository: Arc<dyn HookRepository>,
    clock: Arc<dyn Clock>,
    sessions: Option<Arc<SessionService>>,
    hints: Option<Arc<dyn SessionHints>>,
    context: Option<Arc<SessionContext>>,
}

impl std::fmt::Debug for HookService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HookService").finish_non_exhaustive()
    }
}

impl HookService {
    #[must_use]
    pub fn new(repository: Arc<dyn HookRepository>, clock: Arc<dyn Clock>) -> Self {
        Self {
            repository,
            clock,
            sessions: None,
            hints: None,
            context: None,
        }
    }

    /// Also hands each interactive session the memory of its folder.
    #[must_use]
    pub fn with_context(mut self, context: Arc<SessionContext>) -> Self {
        self.context = Some(context);
        self
    }

    /// Also tells each starting session what `hints` has for its folder.
    #[must_use]
    pub fn with_hints(mut self, hints: Arc<dyn SessionHints>) -> Self {
        self.hints = Some(hints);
        self
    }

    /// Also keeps the session of each event, in the write recording it.
    #[must_use]
    pub fn with_sessions(mut self, sessions: Arc<SessionService>) -> Self {
        self.sessions = Some(sessions);
        self
    }

    /// Records the event; a resend of the same event changes nothing.
    pub async fn receive(&self, event: &HookEvent) -> Result<HookReply, AppError> {
        self.take(event, true).await
    }

    /// Records an event kept while the daemon was away; nobody waits for its answer.
    pub async fn replay(&self, event: &HookEvent) -> Result<HookReply, AppError> {
        self.take(event, false).await
    }

    async fn take(&self, event: &HookEvent, answer: bool) -> Result<HookReply, AppError> {
        let (new, session_title) = match &self.sessions {
            Some(sessions) => {
                let received = sessions.receive(event).await?;
                (received.new, received.title)
            }
            None => (self.repository.record(event, self.clock.now()).await?, None),
        };
        if new {
            tracing::debug!(
                kind = event.kind().as_str(),
                session = event.session().as_str(),
                "hook event"
            );
        }
        let mut reply = HookReply {
            session_title,
            ..HookReply::default()
        };
        if answer && event.kind() == HookKind::SessionStart {
            // both lookups run at once, so the start waits for the slower one only
            let ((env, hint), memory) =
                tokio::join!(self.session_env_and_hint(event), self.session_memory(event));
            reply.env = env;
            reply.additional_context = match memory {
                Some(section) => Some(assemble(hint.as_deref(), section.as_deref())),
                None => hint.as_deref().map(alone),
            };
        }
        Ok(reply)
    }

    /// The environment of the session and the code map hint for the repository it is placed in.
    async fn session_env_and_hint(
        &self,
        event: &HookEvent,
    ) -> (BTreeMap<String, String>, Option<String>) {
        let (env, repository) = self.session_env(event).await;
        // no folder lookup here: a session not placed in its repository yet hears nothing
        let hint = match (&self.hints, repository) {
            (Some(hints), Some(repository)) => hints.hint(repository).await,
            _ => None,
        };
        (env, hint)
    }

    /// The memory section of a session; `Some(None)` for none, no answer for a run.
    async fn session_memory(&self, event: &HookEvent) -> Option<Option<String>> {
        let context = self.context.as_ref()?;
        if event.details().run.is_some() {
            return None;
        }
        // a slow or failing lookup leaves the session without it, never without its start
        match context.section(event.cwd()).await {
            Ok(section) => Some(section),
            Err(error) => {
                tracing::warn!(%error, "cannot build the memory of a session");
                Some(None)
            }
        }
    }

    /// The session id and its first ticket for the session's environment, and its repository.
    async fn session_env(
        &self,
        event: &HookEvent,
    ) -> (BTreeMap<String, String>, Option<Id<Repository>>) {
        let id = event.session().as_str();
        let mut env = BTreeMap::from([(SESSION_VAR.to_owned(), id.to_owned())]);
        let Some(sessions) = &self.sessions else {
            return (env, None);
        };
        let mut repository = None;
        // the hook answer must not fail on a lookup of what was just stored
        match sessions.get(id).await {
            Ok(session) => {
                repository = session.session.record().repository;
                if let Some(ticket) = session.tickets.first() {
                    env.insert(TICKET_VAR.to_owned(), ticket.key.to_string());
                }
            }
            Err(error) => tracing::warn!(%error, session = id, "cannot read the session"),
        }
        (env, repository)
    }

    pub async fn recent(&self, limit: u32) -> Result<Vec<HookEvent>, AppError> {
        self.repository.recent(limit).await
    }

    /// Forgets events older than `keep` and sessions a week after their end.
    pub async fn prune(&self, keep: Duration) -> Result<u64, AppError> {
        let keep = i64::try_from(keep.as_millis()).unwrap_or(i64::MAX);
        let before = Timestamp::from_millis(self.clock.now().as_millis().saturating_sub(keep));
        let pruned = self.repository.prune_before(before).await?;
        if let Some(sessions) = &self.sessions {
            let sessions = sessions.prune().await?;
            tracing::debug!(sessions, "old sessions removed");
        }
        Ok(pruned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_domain_errors_to_stable_codes() {
        assert_eq!(
            invalid(&HookError::InvalidSession).code(),
            "hook-session-invalid"
        );
        assert_eq!(invalid(&HookError::InvalidCwd).code(), "hook-cwd-invalid");
    }
}
