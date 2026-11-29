//! The dispatcher's own log: what it decided and why, kept in the database.

use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::{Id, QuestionKey, Run, TicketKey, Timestamp};
use strum::{EnumString, IntoStaticStr};
use uuid::Uuid;

use crate::{AppError, Clock, FieldProblem, IdGenerator};

/// How long a line stays in the log.
pub const LOG_KEPT: std::time::Duration = std::time::Duration::from_hours(30 * 24);

/// Longest log message kept, in characters.
pub const MESSAGE_MAX: usize = 2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, IntoStaticStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

impl LogLevel {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    pub id: Uuid,
    pub at: Timestamp,
    pub level: LogLevel,
    pub message: String,
    pub run: Option<Id<Run>>,
    /// Ticket or question key the line is about.
    pub subject: Option<String>,
}

/// Most lines kept whatever their age; the oldest go first.
pub const LOG_MAX_LINES: u32 = 50_000;
/// Lines a page holds at most and by default.
pub const PAGE_MAX: u32 = 200;
pub const PAGE_DEFAULT: u32 = 100;
/// Longest subject a filter takes, as long as a stored subject may be.
pub const SUBJECT_MAX: usize = 100;

impl LogLevel {
    /// This level and every more severe one.
    #[must_use]
    pub fn and_above(self) -> Vec<Self> {
        [Self::Debug, Self::Info, Self::Warn, Self::Error]
            .into_iter()
            .filter(|level| *level >= self)
            .collect()
    }
}

/// Where a page ends: the oldest line it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogCursor {
    pub at: Timestamp,
    pub id: Uuid,
}

impl LogCursor {
    /// Written as `<unix millis>.<id>`.
    #[must_use]
    pub fn text(&self) -> String {
        format!("{}.{}", self.at.as_millis(), self.id.simple())
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let (at, id) = text.split_once('.')?;
        Some(Self {
            at: Timestamp::from_millis(at.parse().ok()?),
            id: Uuid::try_parse(id).ok()?,
        })
    }
}

/// Which lines a page holds; every filter is optional.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogFilter {
    /// Lines older than this one.
    pub before: Option<LogCursor>,
    pub levels: Vec<LogLevel>,
    pub subject: Option<String>,
    pub run: Option<Id<Run>>,
}

/// What a client asks for, as it came in.
#[derive(Debug, Clone, Default)]
pub struct LogRequest {
    pub before: Option<String>,
    pub level: Option<String>,
    pub subject: Option<String>,
    pub run: Option<Uuid>,
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogPage {
    /// Newest first.
    pub lines: Vec<LogLine>,
    /// Older lines exist and start after this cursor.
    pub next: Option<LogCursor>,
}

/// A ticket or question key as the dispatcher writes it: `ARC-1` becomes `ARC-0001`.
fn subject_key(text: &str) -> String {
    if let Ok(key) = TicketKey::parse(text) {
        return key.to_string();
    }
    QuestionKey::parse(text).map_or_else(|_| text.to_owned(), |key| key.to_string())
}

fn query_problem(field: &str, message: &str) -> AppError {
    AppError::invalid("dispatcher-log-query-invalid", "the log query is invalid").with_fields(vec![
        FieldProblem {
            field: field.to_owned(),
            message: message.to_owned(),
        },
    ])
}

impl LogRequest {
    /// The filter and the page size; a bad part names its field.
    pub fn checked(&self) -> Result<(LogFilter, u32), AppError> {
        let before = match &self.before {
            Some(text) => Some(
                LogCursor::parse(text)
                    .ok_or_else(|| query_problem("before", "is not a cursor of this log"))?,
            ),
            None => None,
        };
        let levels = match self.level.as_deref() {
            Some(text) => text
                .parse::<LogLevel>()
                .map_err(|_| query_problem("level", "is not debug, info, warn or error"))?
                .and_above(),
            None => LogLevel::Debug.and_above(),
        };
        let subject = match self.subject.as_deref().map(str::trim) {
            Some("") | None => None,
            Some(text) if text.chars().count() > SUBJECT_MAX => {
                return Err(query_problem(
                    "subject",
                    &format!("has more than {SUBJECT_MAX} characters"),
                ));
            }
            Some(text) => Some(subject_key(text)),
        };
        let limit = match self.limit {
            None => PAGE_DEFAULT,
            Some(limit @ 1..=PAGE_MAX) => limit,
            Some(_) => {
                return Err(query_problem(
                    "limit",
                    &format!("must lie between 1 and {PAGE_MAX}"),
                ));
            }
        };
        Ok((
            LogFilter {
                before,
                levels,
                subject,
                run: self.run.map(Id::from_uuid),
            },
            limit,
        ))
    }
}

#[async_trait]
pub trait DispatcherLogRepository: Send + Sync {
    async fn append(&self, line: &LogLine) -> Result<(), AppError>;
    /// Newest first.
    async fn recent(&self, limit: u32) -> Result<Vec<LogLine>, AppError>;
    /// Lines matching the filter, newest first, at most `limit`.
    async fn page(&self, filter: &LogFilter, limit: u32) -> Result<Vec<LogLine>, AppError>;
    /// Removes the lines older than `before`.
    async fn prune_before(&self, before: Timestamp) -> Result<u64, AppError>;
    /// Removes the oldest lines beyond the newest `keep`.
    async fn prune_beyond(&self, keep: u32) -> Result<u64, AppError>;
}

/// Writes lines; a line failing to write is reported to the process log and dropped.
pub struct DispatchLog {
    repository: Arc<dyn DispatcherLogRepository>,
    clock: Arc<dyn Clock>,
    ids: Arc<dyn IdGenerator>,
}

impl std::fmt::Debug for DispatchLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DispatchLog").finish_non_exhaustive()
    }
}

impl DispatchLog {
    #[must_use]
    pub fn new(
        repository: Arc<dyn DispatcherLogRepository>,
        clock: Arc<dyn Clock>,
        ids: Arc<dyn IdGenerator>,
    ) -> Self {
        Self {
            repository,
            clock,
            ids,
        }
    }

    pub async fn write(
        &self,
        level: LogLevel,
        message: &str,
        subject: Option<&str>,
        run: Option<Id<Run>>,
    ) {
        let line = LogLine {
            id: self.ids.next_uuid(),
            at: self.clock.now(),
            level,
            message: message.chars().take(MESSAGE_MAX).collect(),
            run,
            subject: subject.map(str::to_owned),
        };
        if let Err(error) = self.repository.append(&line).await {
            tracing::warn!(%error, "cannot write the dispatcher log");
        }
    }

    pub async fn info(&self, message: &str, subject: Option<&str>) {
        self.write(LogLevel::Info, message, subject, None).await;
    }

    pub async fn error(&self, message: &str, subject: Option<&str>) {
        self.write(LogLevel::Error, message, subject, None).await;
    }

    pub async fn recent(&self, limit: u32) -> Result<Vec<LogLine>, AppError> {
        self.repository.recent(limit).await
    }

    /// One page of the log, newest first.
    pub async fn page(&self, request: &LogRequest) -> Result<LogPage, AppError> {
        let (filter, limit) = request.checked()?;
        let mut lines = self.repository.page(&filter, limit + 1).await?;
        let more = lines.len() > limit as usize;
        lines.truncate(limit as usize);
        let next = more.then(|| lines.last()).flatten().map(|line| LogCursor {
            at: line.at,
            id: line.id,
        });
        Ok(LogPage { lines, next })
    }

    /// Drops the lines older than `LOG_KEPT` and the oldest beyond `LOG_MAX_LINES`.
    pub async fn prune(&self) {
        let kept = i64::try_from(LOG_KEPT.as_millis()).unwrap_or(i64::MAX);
        let before = Timestamp::from_millis(self.clock.now().as_millis().saturating_sub(kept));
        if let Err(error) = self.repository.prune_before(before).await {
            tracing::warn!(%error, "cannot prune the dispatcher log");
        }
        if let Err(error) = self.repository.prune_beyond(LOG_MAX_LINES).await {
            tracing::warn!(%error, "cannot cap the dispatcher log");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Records what the log asks of its store.
    #[derive(Default)]
    struct Recorded(parking_lot::Mutex<Vec<String>>);

    #[async_trait]
    impl DispatcherLogRepository for Recorded {
        async fn append(&self, _line: &LogLine) -> Result<(), AppError> {
            Ok(())
        }

        async fn recent(&self, _limit: u32) -> Result<Vec<LogLine>, AppError> {
            Ok(Vec::new())
        }

        async fn page(&self, _filter: &LogFilter, _limit: u32) -> Result<Vec<LogLine>, AppError> {
            Ok(Vec::new())
        }

        async fn prune_before(&self, before: Timestamp) -> Result<u64, AppError> {
            self.0.lock().push(format!("before {}", before.as_millis()));
            Ok(0)
        }

        async fn prune_beyond(&self, keep: u32) -> Result<u64, AppError> {
            self.0.lock().push(format!("beyond {keep}"));
            Ok(0)
        }
    }

    struct At(i64);

    impl Clock for At {
        fn now(&self) -> Timestamp {
            Timestamp::from_millis(self.0)
        }
    }

    #[tokio::test]
    async fn pruning_drops_old_lines_and_caps_the_count() {
        let recorded = Arc::new(Recorded::default());
        let day = 86_400_000;
        let log = DispatchLog::new(
            recorded.clone(),
            Arc::new(At(40 * day)),
            Arc::new(crate::UuidV7Generator),
        );
        log.prune().await;
        assert_eq!(
            *recorded.0.lock(),
            [
                format!("before {}", 10 * day),
                format!("beyond {LOG_MAX_LINES}")
            ]
        );
    }

    fn field(error: &AppError) -> String {
        error
            .fields()
            .first()
            .map_or_else(String::new, |f| f.field.clone())
    }

    #[test]
    fn a_query_takes_defaults_and_a_level_takes_the_more_severe_ones() {
        let (filter, limit) = LogRequest::default().checked().unwrap();
        assert_eq!(limit, PAGE_DEFAULT);
        assert_eq!(filter.levels.len(), 4);
        assert_eq!(filter.subject, None);
        let request = LogRequest {
            level: Some(String::from("warn")),
            subject: Some(String::from("  ARC-1 ")),
            limit: Some(PAGE_MAX),
            ..LogRequest::default()
        };
        let (filter, limit) = request.checked().unwrap();
        assert_eq!(filter.levels, [LogLevel::Warn, LogLevel::Error]);
        assert_eq!(filter.subject.as_deref(), Some("ARC-0001"));
        assert_eq!(limit, PAGE_MAX);
    }

    #[test]
    fn a_bad_part_of_the_query_names_its_field() {
        let cases = [
            (
                LogRequest {
                    limit: Some(0),
                    ..LogRequest::default()
                },
                "limit",
            ),
            (
                LogRequest {
                    limit: Some(PAGE_MAX + 1),
                    ..LogRequest::default()
                },
                "limit",
            ),
            (
                LogRequest {
                    level: Some(String::from("loud")),
                    ..LogRequest::default()
                },
                "level",
            ),
            (
                LogRequest {
                    before: Some(String::from("12x")),
                    ..LogRequest::default()
                },
                "before",
            ),
            (
                LogRequest {
                    subject: Some("x".repeat(SUBJECT_MAX + 1)),
                    ..LogRequest::default()
                },
                "subject",
            ),
        ];
        for (request, name) in cases {
            let error = request.checked().unwrap_err();
            assert_eq!(error.code(), "dispatcher-log-query-invalid");
            assert_eq!(field(&error), name);
        }
        let at_cap = LogRequest {
            subject: Some("x".repeat(SUBJECT_MAX)),
            ..LogRequest::default()
        };
        assert!(at_cap.checked().is_ok());
    }

    #[test]
    fn subjects_are_keyed_as_the_dispatcher_writes_them() {
        assert_eq!(subject_key("ARC-1"), "ARC-0001");
        assert_eq!(
            subject_key("arc-0042"),
            TicketKey::parse("ARC-42").unwrap().to_string()
        );
        assert_eq!(subject_key("ARC-Q7"), "ARC-Q0007");
        assert_eq!(subject_key("not a key"), "not a key");
    }

    #[test]
    fn a_cursor_reads_back_what_it_wrote() {
        let cursor = LogCursor {
            at: Timestamp::from_millis(1_700_000_000_123),
            id: Uuid::from_u128(0xabc),
        };
        assert_eq!(LogCursor::parse(&cursor.text()), Some(cursor));
        assert_eq!(LogCursor::parse("1.not-a-uuid"), None);
        assert_eq!(LogCursor::parse("nope"), None);
    }

    #[test]
    fn levels_use_their_stored_names() {
        for level in [
            LogLevel::Debug,
            LogLevel::Info,
            LogLevel::Warn,
            LogLevel::Error,
        ] {
            assert_eq!(level.as_str().parse::<LogLevel>(), Ok(level));
        }
    }
}
