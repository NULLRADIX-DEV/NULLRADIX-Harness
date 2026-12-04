//! Events from Claude Code hooks: kept as an inbox later features read.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use nullradix_domain::{HookError, HookEvent, HookKind, Timestamp};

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

/// Words a starting session is told about what the daemon can do for the folder it works in.
#[async_trait]
pub trait SessionHints: Send + Sync {
    /// The text for a session starting in `cwd`; none when there is nothing to tell.
    async fn hint(&self, cwd: &str) -> Option<String>;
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
        }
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
        if event.kind() == HookKind::SessionStart {
            reply.env = self.session_env(event).await;
            if let Some(hints) = &self.hints {
                reply.additional_context = hints.hint(event.cwd()).await;
            }
        }
        Ok(reply)
    }

    /// The session id and its first ticket for the session's environment.
    async fn session_env(&self, event: &HookEvent) -> BTreeMap<String, String> {
        let id = event.session().as_str();
        let mut env = BTreeMap::from([(SESSION_VAR.to_owned(), id.to_owned())]);
        let Some(sessions) = &self.sessions else {
            return env;
        };
        // the hook answer must not fail on a lookup of what was just stored
        match sessions.get(id).await {
            Ok(session) => {
                if let Some(ticket) = session.tickets.first() {
                    env.insert(TICKET_VAR.to_owned(), ticket.key.to_string());
                }
            }
            Err(error) => tracing::warn!(%error, session = id, "cannot read the session"),
        }
        env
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

    struct Events;

    #[async_trait]
    impl HookRepository for Events {
        async fn record(&self, _: &HookEvent, _: Timestamp) -> Result<bool, AppError> {
            Ok(true)
        }

        async fn recent(&self, _: u32) -> Result<Vec<HookEvent>, AppError> {
            Ok(Vec::new())
        }

        async fn prune_before(&self, _: Timestamp) -> Result<u64, AppError> {
            Ok(0)
        }
    }

    /// Tells every folder the same, and keeps the folders it was asked about.
    struct Told(std::sync::Mutex<Vec<String>>);

    #[async_trait]
    impl SessionHints for Told {
        async fn hint(&self, cwd: &str) -> Option<String> {
            self.0.lock().unwrap().push(cwd.to_owned());
            Some(String::from("the code is mapped"))
        }
    }

    fn event(kind: HookKind) -> HookEvent {
        let cwd = if cfg!(windows) { "C:/repo" } else { "/repo" };
        HookEvent::new(
            nullradix_domain::Id::from_uuid(uuid::Uuid::from_u128(1)),
            kind,
            nullradix_domain::SessionRef::parse("s-1").unwrap(),
            cwd,
            Timestamp::from_millis(1),
            nullradix_domain::HookDetails::default(),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn a_starting_session_is_told_what_the_hints_have_for_its_folder_and_no_other_event() {
        let told = Arc::new(Told(std::sync::Mutex::new(Vec::new())));
        let hooks = HookService::new(Arc::new(Events), Arc::new(crate::SystemClock))
            .with_hints(told.clone());
        let start = hooks.receive(&event(HookKind::SessionStart)).await.unwrap();
        assert_eq!(
            start.additional_context.as_deref(),
            Some("the code is mapped")
        );
        assert_eq!(told.0.lock().unwrap().len(), 1);
        for kind in [HookKind::UserPrompt, HookKind::Stop, HookKind::SessionEnd] {
            let reply = hooks.receive(&event(kind)).await.unwrap();
            assert_eq!(reply.additional_context, None, "{kind:?}");
        }
        assert_eq!(told.0.lock().unwrap().len(), 1, "only a start asks");
    }

    #[tokio::test]
    async fn a_session_start_without_hints_carries_no_context() {
        let hooks = HookService::new(Arc::new(Events), Arc::new(crate::SystemClock));
        let start = hooks.receive(&event(HookKind::SessionStart)).await.unwrap();
        assert_eq!(start.additional_context, None);
    }
}
