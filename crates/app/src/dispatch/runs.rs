//! Claude runs of the dispatcher: starting one from the configuration and reading what it left.

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::{
    Account, AgentKind, CheckReport, CodexModel, DeniedTool, DispatchRun, DispatcherConfig, Id,
    LabelOverrides, Profile, QuestionKey, Run, RunAgent, RunKind, RunProfile, RunTrigger,
    TicketKey, run_agent,
};
use tokio::sync::Semaphore;
use uuid::Uuid;

use super::codex_invocation::{self, CodexInvocationInput};
use super::codex_rules;
use super::invocation::{
    Invocation, InvocationInput, TeamSeat, agent_effort, agent_model, build, resolved_profile,
};
use super::stream::{DROPPED_LINE, Joined, LineJoiner, MAX_JOINED_BYTES, Pipe};
use super::transcript::{LineKind, TranscriptFormatter, TranscriptLine};
use crate::AppError;
use crate::accounts::AccountService;
use crate::dispatcher_config::DispatcherConfigService;
use crate::dispatcher_prompts::for_agent;
use crate::questions::{self, QuestionRepository};
use crate::runs::{OutputLine, OutputStream, RunArtifact, RunFilter, RunLink, RunService, RunSpec};
use crate::session_context;
use crate::teams::Seating;
use crate::tickets::{self, TicketRepository};
use crate::usage::CodexAccounts;

/// Output lines read per transcript page at most.
pub const MAX_TRANSCRIPT_LINES: u32 = 50_000;

/// Transcript pages formatted at once; each can hold a joined line of megabytes.
const FORMAT_PERMITS: usize = 4;
static FORMATTING: Semaphore = Semaphore::const_new(FORMAT_PERMITS);

/// What the scheduler, or a person, asks for when a Claude run should start.
#[derive(Debug, Clone)]
pub struct StartDispatchRun {
    pub kind: RunKind,
    pub trigger: RunTrigger,
    /// Ticket key, or question key for research.
    pub subject: String,
    pub prompt: String,
    pub cwd: PathBuf,
    /// A profile by name; none takes the one of the kind, else the default.
    pub profile: Option<String>,
    pub account: Option<Id<nullradix_domain::Account>>,
    pub extra_tools: Vec<String>,
    /// The agent name the run works under, when it is one of a ticket.
    pub agent: Option<String>,
    /// Model and effort from the ticket labels; they override the profile.
    pub overrides: LabelOverrides,
    /// The agent the labels chose with the model and effort that fit it; none takes the profile's.
    pub resolved: Option<RunAgent>,
    /// The profile this run replaced because every account of its agent was out.
    pub fallback_from: Option<String>,
}

/// Bytes of files a run left on its runner.
#[async_trait]
pub trait RunFilesPort: Send + Sync {
    /// The file of a screenshot; `None` once it is gone.
    async fn read_screenshot(&self, run: Id<Run>, file: &str) -> Result<Option<Vec<u8>>, AppError>;
    /// The checks run after the run; `None` while none finished.
    async fn read_checks(&self, run: Id<Run>) -> Result<Option<CheckReport>, AppError>;
    /// Keeps the checks of the run; written whole, never half.
    async fn write_checks(&self, run: Id<Run>, report: &CheckReport) -> Result<(), AppError>;
}

/// A run with its rows.
#[derive(Debug, Clone, PartialEq)]
pub struct RunDetail {
    pub run: Run,
    pub denied: Vec<DeniedTool>,
    pub artifacts: Vec<RunArtifact>,
    /// The project checks run after it; none for runs without them.
    pub checks: Option<CheckReport>,
}

/// The ticket or question a run list is narrowed to, as the caller spelled its key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunSubject<'a> {
    Ticket(&'a str),
    Question(&'a str),
}

/// A readable line and the output line it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptEntry {
    pub seq: i64,
    pub line: TranscriptLine,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptPage {
    pub entries: Vec<TranscriptEntry>,
    /// The last output line read; ask for lines after it.
    pub last_seq: i64,
    /// The run ended and no output is left.
    pub finished: bool,
    /// The read stopped at its limit; ask again at once.
    pub more: bool,
}

#[must_use]
pub fn profile_unknown(name: &str) -> AppError {
    AppError::invalid(
        "dispatch-profile-unknown",
        format!("there is no profile named \"{name}\""),
    )
}

fn artifact_not_found(run: Id<Run>) -> AppError {
    AppError::not_found(
        "run-artifact-not-found",
        format!("run {run} has no such screenshot"),
    )
}

pub struct DispatchRuns {
    runs: Arc<RunService>,
    config: Arc<DispatcherConfigService>,
    accounts: Arc<AccountService>,
    tickets: Arc<dyn TicketRepository>,
    questions: Arc<dyn QuestionRepository>,
    files: Arc<dyn RunFilesPort>,
    /// The plugin serving the memory tools; runs get those of their kind by name.
    memory_plugin: String,
    /// How a Codex run starts the memory server; a Claude run has its plugin.
    mcp: McpServer,
    /// Where the rules file of a Codex work or merge run is kept.
    codex: Option<Arc<dyn CodexAccounts>>,
}

/// What the call of one run is made from.
#[derive(Clone, Copy)]
struct Call<'a> {
    config: &'a DispatcherConfig,
    profile: &'a Profile,
    subject: &'a str,
    run_id: &'a str,
    config_dir: Option<&'a str>,
    /// The models of the Codex home of the run; empty for other agents.
    codex_models: &'a [CodexModel],
    team: Option<TeamSeat<'a>>,
}

/// The program that serves the NULLRADIX tools to a Codex run, and the daemon it talks to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McpServer {
    /// The program to start; the running binary, looked up for each run, when left out.
    pub program: Option<String>,
    pub home: Option<String>,
    pub profile: Option<String>,
}

/// The models listed in the Codex home of a Codex run; none for any other run.
pub(super) async fn codex_models(
    codex: Option<&dyn CodexAccounts>,
    agent: AgentKind,
    account: Option<&Account>,
) -> Vec<CodexModel> {
    match (agent, codex) {
        (AgentKind::Codex, Some(codex)) => codex
            .models(account.and_then(Account::config_dir))
            .await
            .map_or_else(Vec::new, |read| read.models),
        _ => Vec::new(),
    }
}

impl std::fmt::Debug for DispatchRuns {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DispatchRuns").finish_non_exhaustive()
    }
}

/// The profile a run of `kind` uses: the one asked for, else that of its kind, else the default.
pub(super) fn profile_name<'a>(
    config: &'a DispatcherConfig,
    asked: Option<&'a str>,
    kind: RunKind,
) -> &'a str {
    asked
        .or(match kind {
            RunKind::Research => config.research.profile.as_deref(),
            RunKind::Plan => config.planning.profile.as_deref(),
            RunKind::Work
            | RunKind::Merge
            | RunKind::Orchestrate
            | RunKind::Review
            | RunKind::Manage => None,
        })
        .unwrap_or(&config.default_profile)
}

fn profile_of<'a>(
    config: &'a DispatcherConfig,
    request: &'a StartDispatchRun,
) -> Result<&'a Profile, AppError> {
    let name = profile_name(config, request.profile.as_deref(), request.kind);
    config.profile(name).ok_or_else(|| profile_unknown(name))
}

fn run_profile(
    config: &DispatcherConfig,
    profile: &Profile,
    fallback_from: Option<&str>,
) -> RunProfile {
    RunProfile {
        id: profile.id,
        name: profile.name.clone(),
        agent: profile.agent,
        fallback_from: fallback_from.map(str::to_owned),
        model: agent_model(config, profile),
        effort: agent_effort(config, profile),
        max_turns: u32::try_from(profile.max_turns).unwrap_or(u32::MAX),
        timeout_minutes: u32::try_from(profile.timeout_minutes).unwrap_or(u32::MAX),
    }
}

impl DispatchRuns {
    /// The plugin serving the memory tools.
    #[must_use]
    pub fn memory_plugin(&self) -> &str {
        &self.memory_plugin
    }

    #[must_use]
    pub fn new(
        runs: Arc<RunService>,
        config: Arc<DispatcherConfigService>,
        accounts: Arc<AccountService>,
        tickets: Arc<dyn TicketRepository>,
        questions: Arc<dyn QuestionRepository>,
        files: Arc<dyn RunFilesPort>,
        memory_plugin: &str,
    ) -> Self {
        Self {
            runs,
            config,
            accounts,
            tickets,
            questions,
            files,
            memory_plugin: memory_plugin.to_owned(),
            mcp: McpServer::default(),
            codex: None,
        }
    }

    /// Lets Codex work and merge runs get their rules file before they start.
    #[must_use]
    pub fn with_codex_accounts(mut self, codex: Arc<dyn CodexAccounts>) -> Self {
        self.codex = Some(codex);
        self
    }

    /// The port to the Codex homes, for the other runs that read them.
    pub(super) fn codex_accounts(&self) -> Option<Arc<dyn CodexAccounts>> {
        self.codex.clone()
    }

    /// Names the program Codex runs start the memory server with.
    #[must_use]
    pub fn with_mcp_server(mut self, mcp: McpServer) -> Self {
        self.mcp = mcp;
        self
    }

    /// The key of the existing ticket or question a run is about.
    async fn subject(&self, kind: RunKind, text: &str) -> Result<String, AppError> {
        if kind.is_about_question() {
            let key = QuestionKey::parse(text).map_err(|error| questions::invalid(&error))?;
            if !self.questions.exists(&key).await? {
                return Err(questions::not_found(&key));
            }
            Ok(key.to_string())
        } else {
            let key = TicketKey::parse(text).map_err(|error| tickets::invalid(&error))?;
            if self.tickets.get(&key).await?.is_none() {
                return Err(tickets::not_found(&key));
            }
            Ok(key.to_string())
        }
    }

    /// Starts a run of its agent from the configuration in force; progress arrives as events.
    pub async fn start(&self, request: StartDispatchRun) -> Result<Run, AppError> {
        self.start_seated(request, None).await
    }

    /// Like `start`; a seating makes the run a member of a team, written with the run row.
    pub async fn start_seated(
        &self,
        request: StartDispatchRun,
        seating: Option<&Seating>,
    ) -> Result<Run, AppError> {
        if request.prompt.trim().is_empty() {
            return Err(AppError::invalid(
                "run-prompt-invalid",
                "the prompt is empty",
            ));
        }
        let subject = self.subject(request.kind, &request.subject).await?;
        self.config.sync_hash().await?;
        let view = self.config.get().await?;
        let found = profile_of(&view.config, &request)?;
        let resolved = request
            .resolved
            .clone()
            .unwrap_or_else(|| run_agent(&view.config, &found.name, &[]));
        let mut profile = resolved_profile(found, &resolved);
        if let Some(model) = &request.overrides.model {
            profile.model = Some(model.clone());
        }
        if let Some(effort) = &request.overrides.effort {
            profile.effort = Some(effort.clone());
        }
        let profile = &profile;
        let account = match request.account {
            Some(id) => Some(self.accounts.get(id).await?),
            None => None,
        };
        if let Some(account) = &account
            && account.kind() != profile.agent.account_kind()
        {
            return Err(AppError::invalid(
                "run-account-invalid",
                format!(
                    "account {} is a {} account, {} needs a {} account",
                    account.slug(),
                    account.kind().as_str(),
                    profile.agent,
                    profile.agent.account_kind().as_str()
                ),
            ));
        }
        if profile.agent == AgentKind::Codex {
            let Some(account) = &account else {
                return Err(super::control::no_account_free(String::from(
                    "no account of the run's agent is free",
                )));
            };
            if !request.kind.is_restricted() {
                self.ensure_rules(account.config_dir()).await?;
            }
        }
        let id = self.runs.next_id();
        let run_id = id.to_string();
        let config_dir = account
            .as_ref()
            .and_then(|account| account.config_dir())
            .map(nullradix_domain::ConfigDir::as_str);
        let codex_models =
            codex_models(self.codex.as_deref(), profile.agent, account.as_ref()).await;
        let (invocation, stdin) = self.call(
            &request,
            &Call {
                config: &view.config,
                profile,
                subject: &subject,
                run_id: &run_id,
                config_dir,
                codex_models: &codex_models,
                team: seating.map(|seating| TeamSeat {
                    role: seating.member.role,
                    part: seating.part.as_deref(),
                }),
            },
        );
        let spec = RunSpec {
            program: invocation.program,
            args: invocation.args.clone(),
            cwd: request.cwd.clone(),
            timeout: Some(invocation.timeout),
            env: invocation.env,
            stdin: Some(stdin.clone()),
            agent: Some(profile.agent),
        };
        let dispatch = DispatchRun {
            kind: request.kind,
            trigger: request.trigger,
            subject_key: Some(subject.clone()),
            profile: run_profile(&view.config, profile, request.fallback_from.as_deref()),
            account: account.as_ref().map(|account| account.id().as_uuid()),
            config_hash: view.hash,
            agent: request.agent.clone(),
            cwd: request.cwd.to_string_lossy().into_owned(),
            args: invocation.args,
            prompt: stdin,
        };
        let label = format!("{} {subject}", request.kind.as_str());
        self.runs
            .start_seated(id, &label, &spec, Some(dispatch), seating)
            .await
    }

    /// What starts the memory server of a Codex run: the binary running now, else its name.
    fn mcp_program(&self) -> String {
        self.mcp.program.clone().unwrap_or_else(|| {
            std::env::current_exe().map_or_else(
                |_| String::from("nullradix"),
                |exe| exe.to_string_lossy().into_owned(),
            )
        })
    }

    /// The rules file forbidding commands, in place before a work or merge run of Codex starts.
    async fn ensure_rules(
        &self,
        dir: Option<&nullradix_domain::ConfigDir>,
    ) -> Result<(), AppError> {
        // without a way to write the rules the run must not start unguarded
        let Some(codex) = &self.codex else {
            return Err(AppError::unavailable(
                "codex-rules-unwritable",
                "the rules of the Codex home cannot be written: no Codex files are served",
            ));
        };
        codex
            .ensure_rules(dir, &codex_rules::rules_file())
            .await
            .map_err(|reason| {
                AppError::unavailable(
                    "codex-rules-unwritable",
                    format!("the rules of the Codex home cannot be written: {reason}"),
                )
            })
    }

    /// The program call of the run and the text its input gets, for the agent of its profile.
    fn call(&self, request: &StartDispatchRun, call: &Call<'_>) -> (Invocation, String) {
        let Call {
            config,
            profile,
            subject,
            run_id,
            config_dir,
            codex_models,
            team,
        } = *call;
        let ticket_key = (!request.kind.is_about_question()).then_some(subject);
        match profile.agent {
            AgentKind::Claude => {
                let invocation = build(&InvocationInput {
                    kind: request.kind,
                    claude: &config.claude,
                    profile,
                    extra_tools: &request.extra_tools,
                    memory_plugin: &self.memory_plugin,
                    ticket_key,
                    run_id,
                    config_dir,
                    git_bash: config.claude.git_bash_path.as_deref(),
                    team,
                });
                (invocation, request.prompt.clone())
            }
            AgentKind::Codex => {
                let hint = session_context::run_hint(!request.kind.is_restricted());
                let call = codex_invocation::build(&CodexInvocationInput {
                    kind: request.kind,
                    codex: &config.codex,
                    profile,
                    mcp_program: &self.mcp_program(),
                    ticket_key,
                    daemon_home: self.mcp.home.as_deref(),
                    daemon_profile: self.mcp.profile.as_deref(),
                    run_id,
                    cwd: &request.cwd,
                    codex_home: config_dir,
                    codex_models,
                    session_context: Some(&hint),
                    team,
                    prompt: &for_agent(request.prompt.clone(), profile.agent, request.kind),
                });
                (call.invocation, call.stdin)
            }
        }
    }

    /// Runs newest first, narrowed to a ticket or question, a kind or a session.
    pub async fn list(
        &self,
        subject: Option<RunSubject<'_>>,
        kind: Option<RunKind>,
        link: Option<RunLink>,
        limit: u32,
    ) -> Result<Vec<Run>, AppError> {
        let subject_key = match subject {
            Some(subject) => Some(normalized_subject(subject)?),
            None => None,
        };
        let filter = RunFilter {
            subject_key,
            kind,
            without_team: false,
            link,
        };
        self.runs.find(&filter, limit).await
    }

    pub async fn detail(&self, id: Id<Run>) -> Result<RunDetail, AppError> {
        let run = self.runs.get(id).await?;
        Ok(RunDetail {
            denied: self.runs.denied_tools(id).await?,
            artifacts: self.runs.artifacts(id).await?,
            checks: self.files.read_checks(id).await?,
            run,
        })
    }

    /// The files the runs left on their runner.
    #[must_use]
    pub fn files(&self) -> Arc<dyn RunFilesPort> {
        self.files.clone()
    }

    /// The project checks run after a run; none while none finished.
    pub async fn checks(&self, id: Id<Run>) -> Result<Option<CheckReport>, AppError> {
        self.files.read_checks(id).await
    }

    /// Keeps the project checks of a run beside it.
    pub async fn save_checks(&self, id: Id<Run>, report: &CheckReport) -> Result<(), AppError> {
        self.files.write_checks(id, report).await
    }

    /// Readable log lines of the output after `after`, at most `limit` output lines.
    pub async fn transcript(
        &self,
        id: Id<Run>,
        after: i64,
        limit: u32,
    ) -> Result<TranscriptPage, AppError> {
        let limit = limit.clamp(1, MAX_TRANSCRIPT_LINES);
        // the permit covers the reads too, as they hold the most memory
        let permit = FORMATTING.acquire().await.map_err(AppError::internal)?;
        let (run, progress) = self.runs.output(id, after, limit).await?;
        let mut lines = progress.lines;
        let drained = read_whole_lines(&mut lines, progress.more, limit, |from| async move {
            let (_, next) = self.runs.output(id, from, limit).await?;
            Ok((next.lines, next.more))
        })
        .await?;
        let root = run.dispatch().map(|dispatch| dispatch.cwd.clone());
        // a lost run has no report but will not write more either
        let ended = progress.report.is_some() || !run.status().is_active();
        let finished = ended && drained;
        // the lines can be huge, and parsing them must not hold the async runtime
        let (entries, last_seq) = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            format_page(root.as_deref(), lines, after, finished, drained)
        })
        .await
        .map_err(AppError::internal)?;
        Ok(TranscriptPage {
            entries,
            last_seq,
            finished,
            more: !drained,
        })
    }

    /// The bytes of one screenshot and what is known about it.
    pub async fn screenshot(
        &self,
        id: Id<Run>,
        artifact: Uuid,
    ) -> Result<(RunArtifact, Vec<u8>), AppError> {
        self.runs.get(id).await?;
        let found = self
            .runs
            .artifacts(id)
            .await?
            .into_iter()
            .find(|candidate| candidate.id == artifact)
            .ok_or_else(|| artifact_not_found(id))?;
        let bytes = self
            .files
            .read_screenshot(id, &found.screenshot.file)
            .await?
            .ok_or_else(|| artifact_not_found(id))?;
        Ok((found, bytes))
    }
}

/// Whether pieces of two pipes leave a point where no line is half read.
fn has_line_end(lines: &[OutputLine]) -> bool {
    let mut open = [false; 2];
    lines.iter().any(|line| {
        open[usize::from(line.stream == OutputStream::Stderr)] = line.continues;
        !open[0] && !open[1]
    })
}

/// Reads on past the limit while the pieces hold no end of a line; true when the output is drained.
async fn read_whole_lines<F, Fut>(
    lines: &mut Vec<OutputLine>,
    more: bool,
    limit: u32,
    mut read: F,
) -> Result<bool, AppError>
where
    F: FnMut(i64) -> Fut,
    Fut: Future<Output = Result<(Vec<OutputLine>, bool), AppError>>,
{
    let full =
        |read: usize, more: bool| more || u32::try_from(read).is_ok_and(|read| read >= limit);
    let mut drained = !full(lines.len(), more);
    let mut open = [0_usize; 2];
    for line in lines.iter() {
        count_open(&mut open, line);
    }
    while !drained && !has_line_end(lines) {
        let Some(last) = lines.last() else { break };
        let (mut next, cut) = read(last.seq).await?;
        drained = !full(next.len(), cut);
        for line in &mut next {
            let pipe = usize::from(line.stream == OutputStream::Stderr);
            // past the cap the line is dropped anyway; its text need not be kept
            if open[pipe] > MAX_JOINED_BYTES {
                line.text.clear();
            }
            count_open(&mut open, line);
        }
        lines.extend(next);
    }
    Ok(drained)
}

/// Adds a piece to the bytes of the open line of its pipe; a line end starts over.
fn count_open(open: &mut [usize; 2], line: &OutputLine) {
    let pipe = usize::from(line.stream == OutputStream::Stderr);
    open[pipe] = if line.continues {
        open[pipe].saturating_add(line.text.len().max(1))
    } else {
        0
    };
}

fn emit(
    formatter: &mut TranscriptFormatter,
    entries: &mut Vec<TranscriptEntry>,
    seq: i64,
    pipe: Pipe,
    joined: Joined,
) {
    let found = match joined {
        Joined::Line(text) => formatter.format(pipe, &text),
        Joined::Dropped => vec![TranscriptLine::plain(LineKind::Raw, DROPPED_LINE)],
    };
    entries.extend(found.into_iter().map(|line| TranscriptEntry { seq, line }));
}

/// Joins the pieces of a page into lines and formats them; `last_seq` stops before a line cut off.
fn format_page(
    root: Option<&str>,
    lines: Vec<OutputLine>,
    after: i64,
    finished: bool,
    drained: bool,
) -> (Vec<TranscriptEntry>, i64) {
    let mut formatter = TranscriptFormatter::new(root);
    let mut joiners = [LineJoiner::default(), LineJoiner::default()];
    let mut entries = Vec::new();
    let mut last_seq = after;
    // the last point where no line was half read
    let mut safe = (after, 0);
    for line in lines {
        last_seq = line.seq;
        let (index, pipe) = match line.stream {
            OutputStream::Stdout => (0, Pipe::Stdout),
            OutputStream::Stderr => (1, Pipe::Stderr),
        };
        if let Some(joined) = joiners[index].push(&line.text, line.continues) {
            emit(&mut formatter, &mut entries, line.seq, pipe, joined);
        }
        if joiners.iter().all(LineJoiner::is_idle) {
            safe = (line.seq, entries.len());
        }
    }
    if joiners.iter().all(LineJoiner::is_idle) {
        return (entries, last_seq);
    }
    // more of a line may come on the next page, unless the output is over
    if !finished && (safe.0 != after || drained) {
        entries.truncate(safe.1);
        return (entries, safe.0);
    }
    for (index, pipe) in [(0, Pipe::Stdout), (1, Pipe::Stderr)] {
        if let Some(joined) = joiners[index].finish() {
            emit(&mut formatter, &mut entries, last_seq, pipe, joined);
        }
    }
    (entries, last_seq)
}

/// The canonical key of a ticket or question, given in any case.
fn normalized_subject(subject: RunSubject<'_>) -> Result<String, AppError> {
    match subject {
        RunSubject::Ticket(text) => TicketKey::parse(text)
            .map(|key| key.to_string())
            .map_err(|error| tickets::invalid(&error)),
        RunSubject::Question(text) => QuestionKey::parse(text)
            .map(|key| key.to_string())
            .map_err(|error| questions::invalid(&error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_normalized_whatever_the_case() {
        assert_eq!(
            normalized_subject(RunSubject::Ticket("arc-7")).unwrap(),
            "ARC-0007"
        );
        assert_eq!(
            normalized_subject(RunSubject::Question("arc-q7")).unwrap(),
            "ARC-Q0007"
        );
        assert_eq!(
            normalized_subject(RunSubject::Ticket("../x"))
                .unwrap_err()
                .code(),
            "ticket-id-invalid"
        );
        assert_eq!(
            normalized_subject(RunSubject::Ticket("ARC-Q0007"))
                .unwrap_err()
                .code(),
            "ticket-id-invalid"
        );
        assert_eq!(
            normalized_subject(RunSubject::Question(""))
                .unwrap_err()
                .code(),
            "question-id-invalid"
        );
    }

    fn piece(seq: i64, stream: OutputStream, text: &str, continues: bool) -> OutputLine {
        OutputLine {
            seq,
            stream,
            text: text.to_owned(),
            continues,
            at: None,
        }
    }

    #[test]
    fn a_line_in_pieces_is_one_transcript_entry() {
        let json =
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Hello there"}]}}"#;
        let (head, tail) = json.split_at(30);
        let lines = vec![
            piece(1, OutputStream::Stdout, head, true),
            piece(2, OutputStream::Stderr, "boom", false),
            piece(3, OutputStream::Stdout, tail, false),
        ];
        let (entries, last) = format_page(None, lines, 0, true, true);
        let found: Vec<(i64, &str, &str)> = entries
            .iter()
            .map(|entry| {
                (
                    entry.seq,
                    entry.line.kind.as_str(),
                    entry.line.text.as_str(),
                )
            })
            .collect();
        assert_eq!(found, vec![(2, "raw", "boom"), (3, "say", "Hello there")]);
        assert_eq!(last, 3);
    }

    #[test]
    fn a_page_stops_before_a_line_that_goes_on_and_a_finished_one_flushes_it() {
        let lines = || {
            vec![
                piece(5, OutputStream::Stderr, "first", false),
                piece(6, OutputStream::Stdout, "{\"type\":", true),
            ]
        };
        let (entries, last) = format_page(None, lines(), 4, false, false);
        assert_eq!((entries.len(), last), (1, 5));
        let (entries, last) = format_page(None, lines(), 4, true, true);
        assert_eq!((entries.len(), last), (2, 6));
        // a page holding only the start of a line gives nothing and keeps the cursor
        let (entries, last) = format_page(None, lines()[1..].to_vec(), 5, false, true);
        assert_eq!((entries.len(), last), (0, 5));
    }

    #[tokio::test]
    async fn a_small_limit_reads_on_until_the_line_ends() {
        let all = vec![
            piece(1, OutputStream::Stdout, "a", true),
            piece(2, OutputStream::Stdout, "b", true),
            piece(3, OutputStream::Stdout, "c", false),
            piece(4, OutputStream::Stdout, "next", false),
        ];
        let source = all.clone();
        let mut lines = vec![all[0].clone()];
        let drained = read_whole_lines(&mut lines, false, 1, |from| {
            let page: Vec<OutputLine> = source
                .iter()
                .filter(|line| line.seq > from)
                .take(1)
                .cloned()
                .collect();
            async move { Ok((page, false)) }
        })
        .await
        .unwrap();
        assert_eq!(lines.len(), 3);
        assert!(!drained);
        let (entries, last) = format_page(None, lines, 0, false, drained);
        assert_eq!(
            (entries.len(), entries[0].line.text.as_str(), last),
            (1, "abc", 3)
        );
    }

    #[test]
    fn a_line_end_needs_both_pipes_closed() {
        let lines = [
            piece(1, OutputStream::Stdout, "a", true),
            piece(2, OutputStream::Stderr, "b", false),
            piece(3, OutputStream::Stdout, "c", false),
        ];
        assert!(!has_line_end(&lines[..2]));
        assert!(has_line_end(&lines));
    }

    #[tokio::test]
    async fn pieces_past_the_cap_keep_no_text() {
        let big = "x".repeat(MAX_JOINED_BYTES);
        let all = vec![
            piece(1, OutputStream::Stdout, &big, true),
            piece(2, OutputStream::Stdout, "y", true),
            piece(3, OutputStream::Stdout, "z", true),
            piece(4, OutputStream::Stdout, "end", false),
        ];
        let source = all.clone();
        let mut lines = vec![all[0].clone()];
        read_whole_lines(&mut lines, false, 1, |from| {
            let page: Vec<OutputLine> = source
                .iter()
                .filter(|line| line.seq > from)
                .take(1)
                .cloned()
                .collect();
            async move { Ok((page, false)) }
        })
        .await
        .unwrap();
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[1].text, "y");
        assert!(lines[2].text.is_empty() && lines[3].text.is_empty());
        let (entries, _) = format_page(None, lines, 0, true, true);
        assert_eq!(entries[0].line.text, DROPPED_LINE);
    }

    #[test]
    fn unknown_profiles_have_a_stable_error_code() {
        assert_eq!(profile_unknown("x").code(), "dispatch-profile-unknown");
    }
}
