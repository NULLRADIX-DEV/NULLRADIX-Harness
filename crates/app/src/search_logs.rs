//! Search in the output of runs, newest run first, within a budget of hits, bytes and time.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::{
    Board, Id, LogCursor, LogFilter, LogHit, LogRequest, LogResults, LogStop, Project, Run,
    RunKind, SearchQuery, Timestamp,
};

use crate::AppError;
use crate::search::{SearchService, search_invalid};

/// Runs read from the database at once.
const RUN_PAGE: u32 = 100;

/// A run whose output a log search reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogRun {
    pub id: Id<Run>,
    pub created_at: Timestamp,
    pub kind: Option<RunKind>,
    pub subject_key: Option<String>,
    pub label: String,
}

/// A line the search wants read from one run.
pub struct LogScan {
    pub run: Id<Run>,
    pub query: SearchQuery,
    /// Lines up to this sequence number are skipped.
    pub after: i64,
    /// Hits to stop at.
    pub hits: usize,
    /// Bytes to stop at once this many are read.
    pub bytes: u64,
    /// Asked every few lines; true when the time is up.
    pub stop: Arc<dyn Fn() -> bool + Send + Sync>,
}

/// A line of a run that holds every word, where it was written and what it says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineHit {
    pub seq: i64,
    pub at: Option<Timestamp>,
    pub snippet: String,
}

/// Why the read of a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogEnd {
    /// The last whole line was read.
    Finished,
    Hits,
    Bytes,
    /// The time ran out.
    Stopped,
    /// The folder or the output file is gone.
    Gone,
    /// The output cannot be read; the hits before the fault count.
    Unreadable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogRead {
    pub hits: Vec<LineHit>,
    /// Bytes of lines read after the cursor, the newline of each included, and of a torn
    /// or overlong record at the end.
    pub bytes: u64,
    /// The last line looked at, hit or not; where a read that stopped goes on. A read
    /// that did not finish its run must end past the incoming cursor, or paging stalls.
    pub last_seq: i64,
    pub end: LogEnd,
}

/// Reads the output of runs where the runs live.
#[async_trait]
pub trait RunLogReader: Send + Sync {
    /// Looks line by line for lines with every word of the query; never writes.
    async fn scan(&self, scan: LogScan) -> Result<LogRead, AppError>;
}

/// A log search as the request names it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LogInput<'a> {
    pub request: LogRequest<'a>,
    pub project: Option<Id<Project>>,
    pub board: Option<Id<Board>>,
}

/// A hit that is not yet named after its subject.
struct Found {
    run: LogRun,
    hit: LineHit,
}

/// What reading runs gave and why it ended.
struct Read {
    found: Vec<Found>,
    stopped_by: LogStop,
    before: Option<LogCursor>,
    skipped_runs: u32,
}

impl SearchService {
    /// Lines of run output with every word; a stopped search says where to go on.
    pub async fn search_logs(&self, input: &LogInput<'_>) -> Result<LogResults, AppError> {
        let mut filter = LogFilter::parse(&input.request).map_err(|e| search_invalid(&e))?;
        self.check_scope(input.project, input.board).await?;
        filter.search.project = input.project;
        filter.search.board = input.board;
        if filter.search.kinds_in_play().is_empty() {
            return Ok(LogResults {
                items: Vec::new(),
                stopped_by: LogStop::Done,
                before: None,
                skipped_runs: 0,
            });
        }
        let read = self.read_runs(&filter).await?;
        Ok(LogResults {
            items: self.named(read.found).await?,
            stopped_by: read.stopped_by,
            before: read.before,
            skipped_runs: read.skipped_runs,
        })
    }

    /// Reads runs newest first until the filter has none left or the budget ends.
    async fn read_runs(&self, filter: &LogFilter) -> Result<Read, AppError> {
        let limit = filter.hits as usize;
        let span = i64::try_from(self.budget.time.as_millis()).unwrap_or(i64::MAX);
        let deadline = self.clock.now().as_millis().saturating_add(span);
        let clock = Arc::clone(&self.clock);
        let stop: Arc<dyn Fn() -> bool + Send + Sync> =
            Arc::new(move || clock.now().as_millis() >= deadline);
        let mut read = Read {
            found: Vec::new(),
            stopped_by: LogStop::Done,
            before: None,
            skipped_runs: 0,
        };
        let mut bytes_left = self.budget.bytes;
        // where a search that stops now goes on: after the last run read to its end
        let mut resume = filter.before;
        // the first run is always read, so every answer that is not the last moves on
        let mut scanned_any = false;
        loop {
            let runs = self
                .repository
                .log_runs(&filter.search, resume.as_ref(), RUN_PAGE)
                .await?;
            let full = runs.len() == RUN_PAGE as usize;
            for run in runs {
                let out_of = if !scanned_any {
                    None
                } else if stop() {
                    Some(LogStop::Time)
                } else if bytes_left == 0 {
                    Some(LogStop::Bytes)
                } else {
                    None
                };
                if let Some(by) = out_of {
                    read.stopped_by = by;
                    read.before = resume;
                    return Ok(read);
                }
                let after = filter
                    .before
                    .filter(|cursor| cursor.run() == run.id)
                    .and_then(|cursor| cursor.after())
                    .unwrap_or(0);
                let scanned = self
                    .logs
                    .scan(LogScan {
                        run: run.id,
                        query: filter.search.query.clone(),
                        after,
                        hits: limit.saturating_sub(read.found.len()),
                        bytes: bytes_left,
                        stop: Arc::clone(&stop),
                    })
                    .await?;
                scanned_any = true;
                bytes_left = bytes_left.saturating_sub(scanned.bytes);
                let cut = match scanned.end {
                    LogEnd::Finished => None,
                    LogEnd::Gone | LogEnd::Unreadable => {
                        read.skipped_runs += 1;
                        None
                    }
                    LogEnd::Hits => Some(LogStop::Hits),
                    LogEnd::Bytes => Some(LogStop::Bytes),
                    LogEnd::Stopped => Some(LogStop::Time),
                };
                let cursor = LogCursor::new(run.created_at, run.id, Some(scanned.last_seq));
                read.found.extend(scanned.hits.into_iter().map(|hit| Found {
                    run: run.clone(),
                    hit,
                }));
                if let Some(by) = cut {
                    read.stopped_by = by;
                    read.before = Some(cursor);
                    return Ok(read);
                }
                resume = Some(LogCursor::new(run.created_at, run.id, None));
            }
            if !full {
                return Ok(read);
            }
        }
    }

    /// The hits with the title of their ticket or question, else the label of their run.
    async fn named(&self, found: Vec<Found>) -> Result<Vec<LogHit>, AppError> {
        let mut keys: Vec<String> = found
            .iter()
            .filter_map(|found| found.run.subject_key.clone())
            .collect();
        keys.sort_unstable();
        keys.dedup();
        let titles: HashMap<String, String> = if keys.is_empty() {
            HashMap::new()
        } else {
            self.repository.subject_titles(&keys).await?
        };
        Ok(found
            .into_iter()
            .map(|found| {
                let title = found
                    .run
                    .subject_key
                    .as_ref()
                    .and_then(|key| titles.get(key))
                    .cloned()
                    .unwrap_or(found.run.label);
                LogHit {
                    run: found.run.id,
                    run_kind: found.run.kind,
                    subject_key: found.run.subject_key,
                    title,
                    seq: found.hit.seq,
                    at: found.hit.at,
                    snippet: found.hit.snippet,
                }
            })
            .collect())
    }
}
