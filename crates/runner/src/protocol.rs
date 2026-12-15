//! Files a run directory holds; the supervisor writes them, the runner reads them.

use std::collections::BTreeMap;
use std::fs::{self, File, TryLockError};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use nullradix_app::dispatch::stream::ClaudeOutput;
use nullradix_app::runs::{ClaudeReport, OUTPUT_READ_BYTES, OutputLine, OutputStream, RunReport};
use nullradix_domain::{
    AgentKind, CheckReport, CheckResult, CheckStatus, DeniedTool, ModelUsage, RunEnd, RunOutcome,
    RunUsage, Screenshot, Timestamp,
};
use nullradix_os::{process_alive, write_atomic};
use serde::{Deserialize, Serialize};

/// Bytes per entry of the output index: the offset of one line as little-endian u64.
pub(crate) const INDEX_ENTRY: u64 = 8;
/// How long a supervisor may take to show up before its run counts as lost.
const START_GRACE: Duration = Duration::from_secs(30);

/// Paths inside the directory of one run.
#[derive(Debug, Clone)]
pub(crate) struct RunFiles {
    dir: PathBuf,
}

impl RunFiles {
    pub(crate) fn at(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
        }
    }

    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    pub(crate) fn spec(&self) -> PathBuf {
        self.dir.join("spec.json")
    }

    pub(crate) fn output(&self) -> PathBuf {
        self.dir.join("output.jsonl")
    }

    /// Offset of every output line; readers seek instead of scanning.
    pub(crate) fn index(&self) -> PathBuf {
        self.dir.join("output.idx")
    }

    pub(crate) fn result(&self) -> PathBuf {
        self.dir.join("result.json")
    }

    /// Screenshots of a Claude run.
    pub(crate) fn artifacts(&self) -> PathBuf {
        self.dir.join("artifacts")
    }

    pub(crate) fn cancel(&self) -> PathBuf {
        self.dir.join("cancel")
    }

    /// The project checks run after a work run; the daemon writes it.
    pub(crate) fn checks(&self) -> PathBuf {
        self.dir.join("checks.json")
    }

    pub(crate) fn supervisor(&self) -> PathBuf {
        self.dir.join("supervisor.pid")
    }

    /// Locked by the supervisor for its whole life; unlike a pid it cannot be reused.
    pub(crate) fn lock(&self) -> PathBuf {
        self.dir.join("supervisor.lock")
    }
}

/// Takes the supervisor lock; it only appears under its name once held.
pub(crate) fn hold_lock(files: &RunFiles) -> io::Result<File> {
    let staging = files.dir().join("supervisor.lock.tmp");
    let file = File::create(&staging)?;
    file.lock()?;
    fs::rename(&staging, files.lock())?;
    Ok(file)
}

/// Whether the supervisor of the run still runs.
pub(crate) fn supervisor_alive(files: &RunFiles) -> io::Result<bool> {
    match File::open(files.lock()) {
        Ok(file) => match file.try_lock_shared() {
            Ok(()) => Ok(false),
            Err(TryLockError::WouldBlock) => Ok(true),
            Err(TryLockError::Error(error)) => Err(error),
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => starting(files),
        Err(error) => Err(error),
    }
}

/// A supervisor without its lock yet is starting while its fresh pid lives, or briefly without one.
fn starting(files: &RunFiles) -> io::Result<bool> {
    match fs::read_to_string(files.supervisor()) {
        Ok(pid) => Ok(pid.trim().parse::<u32>().is_ok_and(process_alive)),
        // the daemon may have died between starting the supervisor and noting its pid
        Err(error) if error.kind() == io::ErrorKind::NotFound => match fs::metadata(files.spec()) {
            Ok(spec) => Ok(spec
                .modified()?
                .elapsed()
                .is_ok_and(|age| age < START_GRACE)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        },
        Err(error) => Err(error),
    }
}

/// Environment changes of a run, as `RunEnv` of the daemon.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct EnvFile {
    #[serde(default)]
    pub(crate) set: BTreeMap<String, String>,
    #[serde(default)]
    pub(crate) remove: Vec<String>,
    #[serde(default)]
    pub(crate) defaults: BTreeMap<String, String>,
}

/// The agent a run speaks for, named as `AgentKind` names it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum AgentFile {
    #[default]
    Claude,
    Codex,
}

impl From<AgentKind> for AgentFile {
    fn from(agent: AgentKind) -> Self {
        match agent {
            AgentKind::Claude => Self::Claude,
            AgentKind::Codex => Self::Codex,
        }
    }
}

impl From<AgentFile> for AgentKind {
    fn from(agent: AgentFile) -> Self {
        match agent {
            AgentFile::Claude => Self::Claude,
            AgentFile::Codex => Self::Codex,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SpecFile {
    pub(crate) program: String,
    pub(crate) args: Vec<String>,
    pub(crate) cwd: PathBuf,
    pub(crate) timeout_ms: Option<u64>,
    #[serde(default)]
    pub(crate) env: EnvFile,
    #[serde(default)]
    pub(crate) stdin: Option<String>,
    /// Read from specs written before `agent`; never written.
    #[serde(default, skip_serializing)]
    pub(crate) claude: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) agent: Option<AgentFile>,
}

impl SpecFile {
    /// The agent of the run; an older spec with `claude: true` names Claude.
    pub(crate) fn agent(&self) -> Option<AgentKind> {
        self.agent
            .map(AgentKind::from)
            .or_else(|| self.claude.then_some(AgentKind::Claude))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ModelFile {
    pub(crate) model: String,
    pub(crate) input_tokens: Option<i64>,
    pub(crate) output_tokens: Option<i64>,
    pub(crate) cache_read_tokens: Option<i64>,
    pub(crate) cache_write_tokens: Option<i64>,
    pub(crate) cost_usd: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UsageFile {
    pub(crate) cost_usd: Option<f64>,
    pub(crate) input_tokens: Option<i64>,
    pub(crate) output_tokens: Option<i64>,
    pub(crate) cache_read_tokens: Option<i64>,
    pub(crate) cache_write_tokens: Option<i64>,
    pub(crate) num_turns: Option<i64>,
    pub(crate) models: Vec<ModelFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ScreenshotFile {
    pub(crate) tool_use_id: Option<String>,
    pub(crate) media_type: String,
    pub(crate) file: String,
    pub(crate) bytes: u64,
}

/// What the supervisor read from the output of a Claude run.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClaudeFile {
    /// Absent in results written before Codex; those are Claude runs.
    #[serde(default)]
    pub(crate) agent: AgentFile,
    pub(crate) session_id: Option<String>,
    pub(crate) has_result: bool,
    pub(crate) subtype: Option<String>,
    pub(crate) is_error: bool,
    pub(crate) error_text: String,
    pub(crate) usage: Option<UsageFile>,
    pub(crate) denied: Vec<(String, u32)>,
    pub(crate) denied_examples: Vec<String>,
    pub(crate) screenshots: Vec<ScreenshotFile>,
}

impl ClaudeFile {
    pub(crate) fn new(agent: AgentKind, output: ClaudeOutput, screenshots: &[Screenshot]) -> Self {
        Self {
            agent: agent.into(),
            session_id: output.session_id,
            has_result: output.has_result,
            subtype: output.subtype,
            is_error: output.is_error,
            error_text: output.error_text,
            usage: output.usage.map(|usage| UsageFile {
                cost_usd: usage.cost_usd,
                input_tokens: usage.input_tokens,
                output_tokens: usage.output_tokens,
                cache_read_tokens: usage.cache_read_tokens,
                cache_write_tokens: usage.cache_write_tokens,
                num_turns: usage.num_turns,
                models: usage
                    .models
                    .into_iter()
                    .map(|model| ModelFile {
                        model: model.model,
                        input_tokens: model.input_tokens,
                        output_tokens: model.output_tokens,
                        cache_read_tokens: model.cache_read_tokens,
                        cache_write_tokens: model.cache_write_tokens,
                        cost_usd: model.cost_usd,
                    })
                    .collect(),
            }),
            denied: output
                .denied
                .into_iter()
                .map(|tool| (tool.tool, tool.count))
                .collect(),
            denied_examples: output.denied_examples,
            screenshots: screenshots
                .iter()
                .map(|shot| ScreenshotFile {
                    tool_use_id: shot.tool_use_id.clone(),
                    media_type: shot.media_type.clone(),
                    file: shot.file.clone(),
                    bytes: shot.bytes,
                })
                .collect(),
        }
    }

    fn into_report(self) -> ClaudeReport {
        let usage = self.usage.map(|usage| {
            // the main model is the costliest one, first on a tie
            let mut main: Option<&ModelFile> = None;
            for model in &usage.models {
                if main.is_none_or(|best| {
                    model.cost_usd.unwrap_or(-1.0) > best.cost_usd.unwrap_or(-1.0)
                }) {
                    main = Some(model);
                }
            }
            RunUsage {
                model: main.map(|model| model.model.clone()),
                cost_usd: usage.cost_usd,
                input_tokens: usage.input_tokens,
                output_tokens: usage.output_tokens,
                cache_read_tokens: usage.cache_read_tokens,
                cache_write_tokens: usage.cache_write_tokens,
                num_turns: usage.num_turns,
                models: usage
                    .models
                    .into_iter()
                    .map(|model| ModelUsage {
                        model: model.model,
                        input_tokens: model.input_tokens,
                        output_tokens: model.output_tokens,
                        cache_read_tokens: model.cache_read_tokens,
                        cache_write_tokens: model.cache_write_tokens,
                        cost_usd: model.cost_usd,
                    })
                    .collect(),
            }
        });
        ClaudeReport {
            agent: self.agent.into(),
            output: ClaudeOutput {
                session_id: self.session_id,
                has_result: self.has_result,
                subtype: self.subtype,
                is_error: self.is_error,
                error_text: self.error_text,
                usage,
                denied: self
                    .denied
                    .into_iter()
                    .map(|(tool, count)| DeniedTool { tool, count })
                    .collect(),
                denied_examples: self.denied_examples,
            },
            screenshots: self
                .screenshots
                .into_iter()
                .map(|shot| Screenshot {
                    tool_use_id: shot.tool_use_id,
                    media_type: shot.media_type,
                    file: shot.file,
                    bytes: shot.bytes,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OutputRecord {
    pub(crate) seq: i64,
    pub(crate) stream: String,
    pub(crate) text: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) continues: bool,
    /// Unix milliseconds the supervisor read the piece; absent in older runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ResultFile {
    pub(crate) outcome: String,
    pub(crate) exit_code: Option<i32>,
    pub(crate) error: Option<String>,
    #[serde(default)]
    pub(crate) claude: Option<ClaudeFile>,
}

impl ResultFile {
    fn into_report(self) -> RunReport {
        match self.outcome.parse::<RunOutcome>() {
            Ok(outcome) => RunReport {
                outcome,
                end: RunEnd {
                    exit_code: self.exit_code,
                    error: self.error,
                },
                claude: self.claude.map(ClaudeFile::into_report),
            },
            Err(_) => unreadable(&format!("unknown outcome {}", self.outcome)),
        }
    }
}

/// A result not readable still ends the run, as a failure saying why.
fn unreadable(reason: &str) -> RunReport {
    RunReport {
        outcome: RunOutcome::Failed,
        end: RunEnd {
            exit_code: None,
            error: Some(format!("the run result is unreadable: {reason}")),
        },
        claude: None,
    }
}

/// The report of a finished run, or none while it runs.
pub(crate) fn read_report(files: &RunFiles) -> io::Result<Option<RunReport>> {
    match read_json::<ResultFile>(&files.result()) {
        Ok(file) => Ok(file.map(ResultFile::into_report)),
        Err(error) if error.kind() == io::ErrorKind::InvalidData => {
            Ok(Some(unreadable(&error.to_string())))
        }
        Err(error) => Err(error),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CheckResultFile {
    pub(crate) cwd: String,
    pub(crate) run: String,
    pub(crate) required: bool,
    pub(crate) status: String,
    pub(crate) code: Option<i32>,
    pub(crate) output: String,
    pub(crate) duration_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ChecksFile {
    pub(crate) results: Vec<CheckResultFile>,
}

impl ChecksFile {
    fn of(report: &CheckReport) -> Self {
        Self {
            results: report
                .results
                .iter()
                .map(|result| CheckResultFile {
                    cwd: result.cwd.clone(),
                    run: result.run.clone(),
                    required: result.required,
                    status: result.status.as_str().to_owned(),
                    code: result.code,
                    output: result.output.clone(),
                    duration_ms: result.duration_ms,
                })
                .collect(),
        }
    }

    fn into_report(self) -> io::Result<CheckReport> {
        let results = self
            .results
            .into_iter()
            .map(|file| {
                let status = file.status.parse::<CheckStatus>().map_err(|_| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("unknown check status {}", file.status),
                    )
                })?;
                Ok(CheckResult {
                    cwd: file.cwd,
                    run: file.run,
                    required: file.required,
                    status,
                    code: file.code,
                    output: file.output,
                    duration_ms: file.duration_ms,
                })
            })
            .collect::<io::Result<Vec<_>>>()?;
        Ok(CheckReport { results })
    }
}

/// The checks of a run; none while none finished.
pub(crate) fn read_checks(files: &RunFiles) -> io::Result<Option<CheckReport>> {
    read_json::<ChecksFile>(&files.checks())?
        .map(ChecksFile::into_report)
        .transpose()
}

/// Writes the checks whole; a reader sees the old file or the new one.
pub(crate) fn write_checks(files: &RunFiles, report: &CheckReport) -> io::Result<()> {
    let json = serde_json::to_vec(&ChecksFile::of(report)).map_err(io::Error::other)?;
    write_atomic(&files.checks(), &json)
}

/// Reads a JSON file another process may still be renaming into place.
pub(crate) fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> io::Result<Option<T>> {
    const ATTEMPTS: u32 = 5;
    let mut attempt = 1;
    loop {
        match fs::read(path) {
            Ok(bytes) => {
                return serde_json::from_slice(&bytes)
                    .map(Some)
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) if attempt < ATTEMPTS => {
                attempt += 1;
                drop(error);
                thread::sleep(Duration::from_millis(200));
            }
            Err(error) => return Err(error),
        }
    }
}

fn open_existing(path: &Path) -> io::Result<Option<File>> {
    match File::open(path) {
        Ok(file) => Ok(Some(file)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Lines read from the output, and whether more wait beyond the byte budget.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct OutputRead {
    pub(crate) lines: Vec<OutputLine>,
    pub(crate) more: bool,
}

/// Output lines after `after`, at most `limit` and about `OUTPUT_READ_BYTES`; torn lines wait.
pub(crate) fn read_output(files: &RunFiles, after: i64, limit: u32) -> io::Result<OutputRead> {
    let after = u64::try_from(after).unwrap_or(0);
    let Some(mut index) = open_existing(&files.index())? else {
        return Ok(OutputRead::default());
    };
    let position = after.saturating_mul(INDEX_ENTRY);
    // an entry still being written counts as missing
    if position.saturating_add(INDEX_ENTRY) > index.metadata()?.len() {
        return Ok(OutputRead::default());
    }
    index.seek(SeekFrom::Start(position))?;
    let mut entry = [0; 8];
    index.read_exact(&mut entry)?;
    let Some(output) = open_existing(&files.output())? else {
        return Ok(OutputRead::default());
    };
    let mut reader = BufReader::new(output);
    reader.seek(SeekFrom::Start(u64::from_le_bytes(entry)))?;
    let capacity = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut lines = Vec::new();
    let mut buffer = Vec::new();
    let mut read = 0_usize;
    let mut more = false;
    while lines.len() < capacity {
        buffer.clear();
        if read >= OUTPUT_READ_BYTES {
            // a line still being written is not more output yet
            more = reader.read_until(b'\n', &mut buffer)? > 0 && buffer.last() == Some(&b'\n');
            break;
        }
        if reader.read_until(b'\n', &mut buffer)? == 0 || buffer.last() != Some(&b'\n') {
            break;
        }
        read = read.saturating_add(buffer.len());
        lines.push(output_line(&buffer)?);
    }
    Ok(OutputRead { lines, more })
}

/// The output line a record of `output.jsonl` holds.
fn output_line(record: &[u8]) -> io::Result<OutputLine> {
    let record: OutputRecord = serde_json::from_slice(record)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let stream = record
        .stream
        .parse::<OutputStream>()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "unknown output stream"))?;
    Ok(OutputLine {
        seq: record.seq,
        stream,
        text: record.text,
        continues: record.continues,
        at: record.at.map(Timestamp::from_millis),
    })
}

/// The output file of a run opened at the line after `after`, or at its start without an index.
pub(crate) fn open_output_after(
    files: &RunFiles,
    after: i64,
) -> io::Result<Option<BufReader<File>>> {
    let Some(output) = open_existing(&files.output())? else {
        return Ok(None);
    };
    let mut reader = BufReader::new(output);
    let after = u64::try_from(after).unwrap_or(0);
    if after == 0 {
        return Ok(Some(reader));
    }
    let Some(mut index) = open_existing(&files.index())? else {
        // without an index the reader starts at the first line and the caller skips to `after`
        return Ok(Some(reader));
    };
    let position = after.saturating_mul(INDEX_ENTRY);
    // an entry still being written counts as missing: nothing follows the line
    if position.saturating_add(INDEX_ENTRY) > index.metadata()?.len() {
        reader.seek(SeekFrom::End(0))?;
        return Ok(Some(reader));
    }
    index.seek(SeekFrom::Start(position))?;
    let mut entry = [0; 8];
    index.read_exact(&mut entry)?;
    reader.seek(SeekFrom::Start(u64::from_le_bytes(entry)))?;
    Ok(Some(reader))
}

/// The next whole line with its newline; none at the end or a torn line, an error beyond `max`.
pub(crate) fn next_output_line(
    reader: &mut BufReader<File>,
    buffer: &mut Vec<u8>,
    max: u64,
) -> io::Result<Option<OutputLine>> {
    buffer.clear();
    let bytes = reader.by_ref().take(max).read_until(b'\n', buffer)?;
    if bytes == 0 || buffer.last() != Some(&b'\n') {
        if buffer.len() as u64 >= max {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "output line too long",
            ));
        }
        return Ok(None);
    }
    output_line(buffer).map(Some)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    /// Writes output the way the supervisor does, and the index entries of its lines.
    fn write_texts(files: &RunFiles, texts: impl Iterator<Item = String>) -> u64 {
        write_texts_at(files, texts, |_| None)
    }

    /// Like `write_texts`, with the read time `at` gives for each sequence number.
    fn write_texts_at(
        files: &RunFiles,
        texts: impl Iterator<Item = String>,
        at: impl Fn(i64) -> Option<i64>,
    ) -> u64 {
        let mut output = File::create(files.output()).unwrap();
        let mut index = File::create(files.index()).unwrap();
        let mut offset: u64 = 0;
        for (seq, text) in (1..).zip(texts) {
            let mut line = serde_json::to_vec(&OutputRecord {
                seq,
                stream: String::from("stdout"),
                text,
                continues: false,
                at: at(seq),
            })
            .unwrap();
            line.push(b'\n');
            output.write_all(&line).unwrap();
            index.write_all(&offset.to_le_bytes()).unwrap();
            offset += u64::try_from(line.len()).unwrap();
        }
        offset
    }

    /// Writes output the way the supervisor does, then a torn line without its index entry.
    fn write_lines(files: &RunFiles, count: i64) {
        let offset = write_texts(files, (1..=count).map(|seq| format!("line {seq}")));
        let mut output = File::options().append(true).open(files.output()).unwrap();
        let mut index = File::options().append(true).open(files.index()).unwrap();
        output.write_all(br#"{"seq":99,"str"#).unwrap();
        index.write_all(&offset.to_le_bytes()[..3]).unwrap();
    }

    #[test]
    fn reads_output_after_a_sequence_number_with_a_limit() {
        let dir = nullradix_testkit::tempdir();
        let files = RunFiles::at(dir.path());
        assert_eq!(read_output(&files, 0, 10).unwrap(), OutputRead::default());
        write_lines(&files, 4);
        let seqs = |after, limit| {
            read_output(&files, after, limit)
                .unwrap()
                .lines
                .iter()
                .map(|line| line.seq)
                .collect::<Vec<_>>()
        };
        assert_eq!(seqs(1, 2), vec![2, 3]);
        assert_eq!(seqs(0, 100), vec![1, 2, 3, 4]);
        assert_eq!(seqs(-5, 1), vec![1]);
        assert_eq!(seqs(4, 10), Vec::<i64>::new());
        assert_eq!(seqs(i64::MAX, 10), Vec::<i64>::new());
    }

    #[test]
    fn the_read_time_of_a_piece_is_returned_and_older_files_without_it_still_read() {
        let dir = nullradix_testkit::tempdir();
        let files = RunFiles::at(dir.path());
        let texts = ["a", "b"].map(String::from);
        write_texts_at(&files, texts.clone().into_iter(), |seq| {
            (seq == 1).then_some(1_764_000_000_789)
        });
        let times: Vec<_> = read_output(&files, 0, 10)
            .unwrap()
            .lines
            .iter()
            .map(|line| line.at)
            .collect();
        assert_eq!(
            times,
            vec![Some(Timestamp::from_millis(1_764_000_000_789)), None]
        );
        // a record written before the field existed holds no `at` key
        write_texts(&files, texts.into_iter());
        assert!(
            !fs::read_to_string(files.output())
                .unwrap()
                .contains("\"at\"")
        );
        assert!(
            read_output(&files, 0, 10)
                .unwrap()
                .lines
                .iter()
                .all(|line| line.at.is_none())
        );
    }

    #[test]
    fn a_torn_line_is_left_for_later() {
        let dir = nullradix_testkit::tempdir();
        let files = RunFiles::at(dir.path());
        write_lines(&files, 2);
        assert_eq!(read_output(&files, 2, 10).unwrap(), OutputRead::default());
        let mut index = File::options().append(true).open(files.index()).unwrap();
        index.write_all(&[0; 5]).unwrap();
        // now the index points at the torn line; it has no newline yet
        assert_eq!(read_output(&files, 2, 10).unwrap(), OutputRead::default());
        assert_eq!(read_output(&files, 0, 10).unwrap().lines.len(), 2);
    }

    #[test]
    fn a_read_stops_at_the_byte_budget_and_says_more_waits() {
        let dir = nullradix_testkit::tempdir();
        let files = RunFiles::at(dir.path());
        let piece = || "x".repeat(64 * 1024);
        // 128 pieces of 64 KiB reach the budget exactly, as their records are a little longer
        write_texts(&files, (0..128).map(|_| piece()));
        let whole = read_output(&files, 0, u32::MAX).unwrap();
        assert_eq!((whole.lines.len(), whole.more), (128, false));
        write_texts(&files, (0..131).map(|_| piece()));
        let first = read_output(&files, 0, u32::MAX).unwrap();
        assert_eq!((first.lines.len(), first.more), (128, true));
        let last = first.lines.last().unwrap().seq;
        assert_eq!(last, 128);
        let rest = read_output(&files, last, u32::MAX).unwrap();
        assert_eq!((rest.lines.len(), rest.more), (3, false));
        // the limit of lines stops a read first, without a claim of more
        let few = read_output(&files, 0, 5).unwrap();
        assert_eq!((few.lines.len(), few.more), (5, false));
    }

    #[test]
    fn a_half_written_line_after_the_budget_is_not_more_output() {
        let dir = nullradix_testkit::tempdir();
        let files = RunFiles::at(dir.path());
        write_texts(&files, (0..128).map(|_| "x".repeat(64 * 1024)));
        let mut output = File::options().append(true).open(files.output()).unwrap();
        output.write_all(br#"{"seq":129,"str"#).unwrap();
        let read = read_output(&files, 0, u32::MAX).unwrap();
        assert_eq!((read.lines.len(), read.more), (128, false));
    }

    #[test]
    fn a_read_holds_at_least_one_line_however_long() {
        let dir = nullradix_testkit::tempdir();
        let files = RunFiles::at(dir.path());
        write_texts(
            &files,
            ["x".repeat(OUTPUT_READ_BYTES + 1), String::from("next")].into_iter(),
        );
        let first = read_output(&files, 0, 10).unwrap();
        assert_eq!((first.lines.len(), first.more), (1, true));
        let rest = read_output(&files, 1, 10).unwrap();
        assert_eq!(rest.lines[0].text, "next");
    }

    #[test]
    fn unreadable_results_end_the_run_as_failed() {
        let dir = nullradix_testkit::tempdir();
        let files = RunFiles::at(dir.path());
        assert_eq!(read_report(&files).unwrap(), None);
        fs::write(files.result(), b"{not json").unwrap();
        let report = read_report(&files).unwrap().unwrap();
        assert_eq!(report.outcome, RunOutcome::Failed);
        fs::write(files.result(), br#"{"outcome":"exploded"}"#).unwrap();
        let report = read_report(&files).unwrap().unwrap();
        assert!(report.end.error.unwrap().contains("exploded"));
    }

    #[test]
    fn the_lock_tells_whether_the_supervisor_lives() {
        let dir = nullradix_testkit::tempdir();
        let files = RunFiles::at(dir.path());
        assert!(!supervisor_alive(&files).unwrap());
        fs::write(files.spec(), b"{}").unwrap();
        assert!(
            supervisor_alive(&files).unwrap(),
            "a fresh spec means starting"
        );
        fs::write(files.supervisor(), b"4294967295").unwrap();
        assert!(
            !supervisor_alive(&files).unwrap(),
            "a dead pid without lock is gone"
        );
        fs::write(files.supervisor(), std::process::id().to_string()).unwrap();
        assert!(supervisor_alive(&files).unwrap());
        let lock = hold_lock(&files).unwrap();
        assert!(supervisor_alive(&files).unwrap());
        drop(lock);
        assert!(!supervisor_alive(&files).unwrap());
    }

    #[test]
    fn missing_json_files_read_as_none() {
        let dir = nullradix_testkit::tempdir();
        let missing: Option<ResultFile> = read_json(&dir.path().join("result.json")).unwrap();
        assert_eq!(missing, None);
    }

    #[test]
    fn results_turn_into_reports() {
        let report = ResultFile {
            outcome: String::from("timed-out"),
            exit_code: None,
            error: Some(String::from("took too long")),
            claude: None,
        }
        .into_report();
        assert_eq!(report.outcome, RunOutcome::TimedOut);
        assert_eq!(report.end.error.as_deref(), Some("took too long"));
    }

    #[test]
    fn an_older_result_reads_as_the_report_of_a_claude_run() {
        let old = r#"{"outcome":"succeeded","exitCode":0,"error":null,"claude":{"sessionId":"s-1","hasResult":true,"subtype":"success","isError":false,"errorText":"","usage":null,"denied":[["Bash",2]],"deniedExamples":[],"screenshots":[]}}"#;
        let file: ResultFile = serde_json::from_str(old).unwrap();
        let report = file.into_report().claude.unwrap();
        assert_eq!(report.agent, AgentKind::Claude);
        assert_eq!(report.output.session_id.as_deref(), Some("s-1"));
        assert_eq!(report.output.denied[0].count, 2);
        let plain = r#"{"outcome":"succeeded","exitCode":0,"error":null}"#;
        let file: ResultFile = serde_json::from_str(plain).unwrap();
        assert!(file.into_report().claude.is_none());
    }

    #[test]
    fn the_agent_of_a_report_survives_the_result_file() {
        let output = ClaudeOutput {
            session_id: Some(String::from("thread-1")),
            has_result: true,
            ..ClaudeOutput::default()
        };
        let file = ResultFile {
            outcome: String::from("succeeded"),
            exit_code: Some(0),
            error: None,
            claude: Some(ClaudeFile::new(AgentKind::Codex, output, &[])),
        };
        let json = serde_json::to_string(&file).unwrap();
        assert!(json.contains(r#""agent":"codex""#));
        let back: ResultFile = serde_json::from_str(&json).unwrap();
        let report = back.into_report().claude.unwrap();
        assert_eq!(report.agent, AgentKind::Codex);
        assert_eq!(report.output.session_id.as_deref(), Some("thread-1"));
    }
}
