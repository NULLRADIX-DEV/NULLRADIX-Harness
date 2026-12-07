//! Search in the output of runs: the request, the budget, the cursor and the hits.

use std::fmt;
use std::time::Duration;

use uuid::Uuid;

use crate::{Id, Run, RunKind, SearchError, SearchFilter, SearchRequest, Timestamp};

/// Hits a log search returns at most.
pub const LOG_HITS_MAX: u32 = 50;
/// Bytes of output a log search reads at most.
pub const LOG_BYTES_MAX: u64 = 64 * 1024 * 1024;
/// How long a log search runs at most.
pub const LOG_TIME_MAX: Duration = Duration::from_secs(3);
/// Characters of a cursor; the longest one has about seventy.
const CURSOR_MAX: usize = 100;

/// What a log search may use up before it stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogBudget {
    pub bytes: u64,
    pub time: Duration,
}

impl Default for LogBudget {
    fn default() -> Self {
        Self {
            bytes: LOG_BYTES_MAX,
            time: LOG_TIME_MAX,
        }
    }
}

/// Where a log search goes on: in the order newest run first, then line by line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogCursor {
    created_at: Timestamp,
    run: Id<Run>,
    /// The run was cut after this line; none when it was read to its end.
    after: Option<i64>,
}

impl LogCursor {
    #[must_use]
    pub const fn new(created_at: Timestamp, run: Id<Run>, after: Option<i64>) -> Self {
        Self {
            created_at,
            run,
            after,
        }
    }

    #[must_use]
    pub const fn created_at(&self) -> Timestamp {
        self.created_at
    }

    #[must_use]
    pub const fn run(&self) -> Id<Run> {
        self.run
    }

    /// The line the run was cut after; none when the next page starts at the run after it.
    #[must_use]
    pub const fn after(&self) -> Option<i64> {
        self.after
    }

    pub fn parse(text: &str) -> Result<Self, SearchError> {
        let invalid = || SearchError::InvalidCursor;
        if text.len() > CURSOR_MAX {
            return Err(invalid());
        }
        let mut parts = text.split('.');
        let created_at = parts.next().and_then(|part| part.parse::<i64>().ok());
        let run = parts.next().and_then(|part| Uuid::parse_str(part).ok());
        let after = match parts.next() {
            None => None,
            Some(part) => Some(part.parse::<i64>().map_err(|_| invalid())?),
        };
        if parts.next().is_some() {
            return Err(invalid());
        }
        let (Some(created_at), Some(run)) = (created_at, run) else {
            return Err(invalid());
        };
        let cursor = Self::new(
            Timestamp::from_millis(created_at),
            Id::from_uuid(run),
            after,
        );
        // only the spelling this type writes, no signs, spaces or other uuid forms
        if created_at < 0 || after.is_some_and(|after| after < 0) || cursor.to_string() != text {
            return Err(invalid());
        }
        Ok(cursor)
    }
}

impl fmt::Display for LogCursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.created_at.as_millis(), self.run)?;
        match self.after {
            Some(after) => write!(f, ".{after}"),
            None => Ok(()),
        }
    }
}

/// A log search as typed: the search filters, a hit limit and where to go on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LogRequest<'a> {
    pub q: &'a str,
    pub status: Option<&'a str>,
    pub label: Option<&'a str>,
    pub from: Option<i64>,
    pub to: Option<i64>,
    pub limit: Option<i64>,
    pub before: Option<&'a str>,
}

/// A checked log search; the project and the board are set once the use case has looked them up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogFilter {
    /// Selects the runs; its kinds are the runs only.
    pub search: SearchFilter,
    pub hits: u32,
    pub before: Option<LogCursor>,
}

impl LogFilter {
    pub fn parse(request: &LogRequest<'_>) -> Result<Self, SearchError> {
        let search = SearchFilter::parse(&SearchRequest {
            q: request.q,
            kinds: Some("run"),
            status: request.status,
            label: request.label,
            from: request.from,
            to: request.to,
            limit: None,
        })?;
        let hits = match request.limit {
            None => LOG_HITS_MAX,
            Some(limit) => u32::try_from(limit)
                .ok()
                .filter(|limit| (1..=LOG_HITS_MAX).contains(limit))
                .ok_or(SearchError::InvalidLogLimit(limit))?,
        };
        let before = request.before.map(LogCursor::parse).transpose()?;
        Ok(Self {
            search,
            hits,
            before,
        })
    }
}

/// What ended a log search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogStop {
    Hits,
    Bytes,
    Time,
    /// Every run the filters pick was read.
    Done,
}

/// A line of a run output that holds every word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogHit {
    pub run: Id<Run>,
    pub run_kind: Option<RunKind>,
    pub subject_key: Option<String>,
    /// The title of the ticket or question, else the label of the run.
    pub title: String,
    pub seq: i64,
    /// When the runner read the line; none in runs written before it noted that.
    pub at: Option<Timestamp>,
    /// Text around the first match, matches between the match marks.
    pub snippet: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogResults {
    pub items: Vec<LogHit>,
    pub stopped_by: LogStop,
    /// Where the next page goes on; none when the search is done.
    pub before: Option<LogCursor>,
    /// Runs whose folder or output file is gone or cannot be read.
    pub skipped_runs: u32,
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests fail loudly")]

    use super::*;

    fn run(n: u128) -> Id<Run> {
        Id::from_uuid(Uuid::from_u128(n))
    }

    #[test]
    fn a_cursor_survives_its_text() {
        for after in [None, Some(0), Some(41)] {
            let cursor = LogCursor::new(Timestamp::from_millis(1_764_000_000_123), run(7), after);
            assert_eq!(LogCursor::parse(&cursor.to_string()), Ok(cursor));
        }
        assert_eq!(
            LogCursor::new(Timestamp::from_millis(5), run(1), Some(3)).to_string(),
            "5.00000000-0000-0000-0000-000000000001.3"
        );
    }

    #[test]
    fn a_cursor_in_any_other_shape_is_refused() {
        let id = run(0xab).to_string();
        let garbage = [
            String::new(),
            String::from("."),
            String::from("5"),
            format!("5.{id}.3.4"),
            format!("-5.{id}"),
            format!("+5.{id}"),
            format!("05.{id}"),
            format!("5.{id}.-1"),
            format!("5.{id}."),
            format!("5.{id}.x"),
            format!("5. {id}"),
            format!("5.{}", id.to_uppercase()),
            format!("5.{}", id.replace('-', "")),
            String::from("5.not-a-uuid"),
            format!("99999999999999999999.{id}"),
            "x".repeat(101),
        ];
        for text in garbage {
            assert_eq!(
                LogCursor::parse(&text),
                Err(SearchError::InvalidCursor),
                "{text:?}"
            );
        }
    }

    #[test]
    fn a_log_search_checks_its_limit_and_cursor() {
        let parse = |limit: Option<i64>, before: Option<&str>| {
            LogFilter::parse(&LogRequest {
                q: "wal",
                limit,
                before,
                ..LogRequest::default()
            })
        };
        assert_eq!(parse(None, None).unwrap().hits, LOG_HITS_MAX);
        assert_eq!(parse(Some(1), None).unwrap().hits, 1);
        let most = i64::from(LOG_HITS_MAX);
        assert_eq!(parse(Some(most), None).unwrap().hits, LOG_HITS_MAX);
        for limit in [0, -1, most + 1] {
            assert_eq!(
                parse(Some(limit), None),
                Err(SearchError::InvalidLogLimit(limit))
            );
        }
        for before in ["garbage", ""] {
            assert_eq!(parse(None, Some(before)), Err(SearchError::InvalidCursor));
        }
        let cursor = LogCursor::new(Timestamp::from_millis(9), run(2), None).to_string();
        assert!(parse(None, Some(&cursor)).unwrap().before.is_some());
        let empty = LogFilter::parse(&LogRequest {
            q: " ",
            ..LogRequest::default()
        });
        assert_eq!(empty, Err(SearchError::QueryEmpty));
    }
}
