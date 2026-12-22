//! Runs that answer one prompt: started under a label, read from the final result, cancelled.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use nullradix_domain::{
    AgentKind, CodexModel, DispatcherConfig, Id, Profile, Run, RunStatus, run_agent,
};
use parking_lot::Mutex;
use serde_json::Value;

use super::accounts::{AccountPick, AccountPicker, AccountRequest, PickMode};
use super::codex_invocation::{self, CodexDraftInput};
use super::codex_stream::CodexStream;
use super::invocation::{self, DraftInvocationInput, Invocation, resolved_profile};
use super::runs::{codex_models, profile_unknown};
use super::stream::{Joined, LineJoiner, Pipe};
use crate::AppError;
use crate::accounts::AccountService;
use crate::dispatcher_config::DispatcherConfigService;
use crate::runs::{OutputStream, RunService, RunSpec};
use crate::usage::CodexAccounts;

/// Output lines read per page.
const PAGE_LINES: u32 = 1000;
/// Longest output line kept whole.
const LINE_MAX: usize = 1024 * 1024;

/// What a run that answers one prompt needs.
pub struct AnswerParts {
    pub runs: Arc<RunService>,
    pub config: Arc<DispatcherConfigService>,
    pub accounts: Arc<AccountService>,
    pub picker: Arc<AccountPicker>,
    /// Where the models of a Codex home are read.
    pub codex: Option<Arc<dyn CodexAccounts>>,
    /// The plugin serving the memory tools, whose tools the run is denied.
    pub memory_plugin: String,
    /// The empty folder the runs work in.
    pub folder: PathBuf,
}

/// The agent, model and limit a run uses in place of the planning profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnswerModel {
    pub agent: AgentKind,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub timeout: Duration,
}

/// What a failure says when Claude ended the run with an error result.
pub const ERROR_RESULT: &str = "the run ended with an error result";

/// Why a run gave no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnswerFailureKind {
    /// The run failed, timed out or was lost.
    Run,
    /// The run ended without a usable result.
    Answer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnswerFailure {
    pub kind: AnswerFailureKind,
    pub message: String,
}

impl AnswerFailure {
    fn answer(message: impl Into<String>) -> Self {
        Self {
            kind: AnswerFailureKind::Answer,
            message: message.into(),
        }
    }
}

/// How far a run has come and, once it succeeded, what it answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnswerState {
    Running,
    /// The text of the final result event.
    Answer(String),
    Failed(AnswerFailure),
    Cancelled,
}

/// A random marker for the text blocks of one prompt; nothing a person wrote can guess it.
pub fn new_marker() -> Result<String, AppError> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).map_err(|error| {
        AppError::internal(std::io::Error::other(format!(
            "no system randomness: {error}"
        )))
    })?;
    Ok(crate::auth::hex(&bytes))
}

pub struct AnswerRuns {
    parts: AnswerParts,
    /// Labels whose run is being started; a second start under one fails.
    starting: Mutex<HashSet<String>>,
}

impl std::fmt::Debug for AnswerRuns {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnswerRuns").finish_non_exhaustive()
    }
}

/// Gives the place of a start back, also when the start fails or stops early.
struct Starting<'a> {
    set: &'a Mutex<HashSet<String>>,
    label: String,
}

impl Drop for Starting<'_> {
    fn drop(&mut self) {
        self.set.lock().remove(&self.label);
    }
}

impl AnswerRuns {
    #[must_use]
    pub fn new(parts: AnswerParts) -> Arc<Self> {
        Arc::new(Self {
            parts,
            starting: Mutex::default(),
        })
    }

    /// Starts a plain run under `label` that answers `prompt`; a second start gets `running`.
    pub async fn start(
        &self,
        label: &str,
        prompt: String,
        running: AppError,
    ) -> Result<Run, AppError> {
        self.start_guarded(label, label, false, prompt, running, None)
            .await
    }

    /// Like `start`, with the agent, model and time limit of `model`.
    pub async fn start_with(
        &self,
        label: &str,
        prompt: String,
        running: AppError,
        model: &AnswerModel,
    ) -> Result<Run, AppError> {
        self.start_guarded(label, label, false, prompt, running, Some(model))
            .await
    }

    /// Like `start`, but any running run whose label starts with `prefix` also gets `running`.
    pub async fn start_under(
        &self,
        prefix: &str,
        label: &str,
        prompt: String,
        running: AppError,
    ) -> Result<Run, AppError> {
        self.start_guarded(prefix, label, true, prompt, running, None)
            .await
    }

    async fn start_guarded(
        &self,
        guard: &str,
        label: &str,
        by_prefix: bool,
        prompt: String,
        running: AppError,
        model: Option<&AnswerModel>,
    ) -> Result<Run, AppError> {
        if !self.starting.lock().insert(guard.to_owned()) {
            return Err(running);
        }
        let _place = Starting {
            set: &self.starting,
            label: guard.to_owned(),
        };
        if self.parts.runs.active().await?.iter().any(|run| {
            let active = run.label().as_str();
            if by_prefix {
                active.starts_with(guard)
            } else {
                active == guard
            }
        }) {
            return Err(running);
        }
        let config = self.parts.config.get().await?.config;
        let name = config
            .planning
            .profile
            .as_deref()
            .unwrap_or(&config.default_profile);
        let profile = config.profile(name).ok_or_else(|| profile_unknown(name))?;
        let resolved = run_agent(&config, name, &[]);
        let planned = resolved_profile(profile, &resolved);
        // a run with its own model takes nothing of the planning profile but its limits
        let own = model.map(|model| Profile {
            agent: model.agent,
            model: model.model.clone(),
            effort: model.effort.clone(),
            ..planned.clone()
        });
        let profile = own.as_ref().unwrap_or(&planned);
        let request = match (&own, model) {
            (Some(own), Some(model)) => AccountRequest {
                agent: model.agent,
                model: invocation::agent_model(&config, own),
                effort: model.effort.clone(),
                ..AccountRequest::default()
            },
            _ => AccountRequest::for_profile(&config, name),
        };
        let chosen = match self
            .parts
            .picker
            .pick(&request, &config, PickMode::Start)
            .await?
        {
            AccountPick::Picked(chosen) => chosen,
            AccountPick::Waiting { reason, .. } => {
                return Err(super::control::no_account_free(reason));
            }
        };
        let account = self.parts.accounts.get(chosen.account).await?;
        let id = self.parts.runs.next_id();
        let run_id = id.to_string();
        let config_dir = account
            .config_dir()
            .map(nullradix_domain::ConfigDir::as_str);
        let models = codex_models(self.parts.codex.as_deref(), profile.agent, Some(&account)).await;
        let (invocation, stdin) =
            self.call(&config, profile, &run_id, (config_dir, &models), prompt);
        let spec = RunSpec {
            program: invocation.program,
            args: invocation.args,
            cwd: self.parts.folder.clone(),
            timeout: Some(model.map_or(invocation.timeout, |model| model.timeout)),
            env: invocation.env,
            stdin: Some(stdin),
            agent: Some(profile.agent),
        };
        let run = self
            .parts
            .runs
            .start_planned(id, label, &spec, None)
            .await?;
        self.parts.picker.record_start(run.id(), &chosen).await;
        Ok(run)
    }

    /// The program call and the input text of a run, for the agent of its profile.
    fn call(
        &self,
        config: &DispatcherConfig,
        profile: &Profile,
        run_id: &str,
        (config_dir, models): (Option<&str>, &[CodexModel]),
        prompt: String,
    ) -> (Invocation, String) {
        match profile.agent {
            AgentKind::Claude => (
                invocation::draft(&DraftInvocationInput {
                    claude: &config.claude,
                    profile,
                    memory_plugin: &self.parts.memory_plugin,
                    run_id,
                    config_dir,
                    git_bash: config.claude.git_bash_path.as_deref(),
                }),
                prompt,
            ),
            AgentKind::Codex => {
                let call = codex_invocation::draft(&CodexDraftInput {
                    codex: &config.codex,
                    profile,
                    run_id,
                    cwd: &self.parts.folder,
                    codex_home: config_dir,
                    codex_models: models,
                    prompt: &prompt,
                });
                (call.invocation, call.stdin)
            }
        }
    }

    /// Asks a running run to stop; a finished one is `run-finished`.
    pub async fn cancel(&self, run: Id<Run>) -> Result<(), AppError> {
        self.parts.runs.cancel(run).await?;
        Ok(())
    }

    /// The state of a run and, when it succeeded, its answer; never writes.
    pub async fn answer(&self, run: &Run) -> Result<AnswerState, AppError> {
        Ok(match run.status() {
            RunStatus::Starting | RunStatus::Running => AnswerState::Running,
            RunStatus::Cancelled => AnswerState::Cancelled,
            RunStatus::Failed | RunStatus::TimedOut | RunStatus::Lost => {
                AnswerState::Failed(AnswerFailure {
                    kind: AnswerFailureKind::Run,
                    message: run.error().map_or_else(
                        || format!("the run ended {}", run.status().as_str()),
                        str::to_owned,
                    ),
                })
            }
            RunStatus::Succeeded => match self.result_text(run.id()).await? {
                Ok(text) => AnswerState::Answer(text),
                Err(failure) => AnswerState::Failed(failure),
            },
        })
    }

    /// The answer text of the final result event or the last Codex message, or why there is none.
    async fn result_text(&self, run: Id<Run>) -> Result<Result<String, AnswerFailure>, AppError> {
        final_text(&self.parts.runs, run, None).await
    }
}

/// The final text of a run; without `agent` the first line of the output tells who wrote it.
pub(crate) async fn final_text(
    runs: &RunService,
    run: Id<Run>,
    agent: Option<AgentKind>,
) -> Result<Result<String, AnswerFailure>, AppError> {
    let mut joiner = LineJoiner::with_cap(LINE_MAX);
    let mut agent = agent;
    let mut result: Option<Result<String, &'static str>> = None;
    let mut codex = CodexStream::new();
    let mut after = 0_i64;
    let mut dropped = false;
    loop {
        let (_, progress) = runs.output(run, after, PAGE_LINES).await?;
        let read = progress.lines.len();
        let mut texts: Vec<Joined> = Vec::new();
        for line in progress.lines {
            after = line.seq;
            if line.stream != OutputStream::Stdout {
                continue;
            }
            texts.extend(joiner.push(&line.text, line.continues));
        }
        for joined in texts {
            take(joined, &mut agent, &mut codex, &mut result, &mut dropped);
        }
        let full = progress.more || u32::try_from(read).is_ok_and(|read| read >= PAGE_LINES);
        if !full {
            break;
        }
    }
    if let Some(joined) = joiner.finish() {
        take(joined, &mut agent, &mut codex, &mut result, &mut dropped);
    }
    // a Codex run has no result event: its answer is the last message of its last turn
    let result = result.or_else(|| codex.answer().map(Ok));
    Ok(match result {
        Some(Ok(text)) => Ok(text),
        Some(Err(reason)) => Err(AnswerFailure::answer(reason)),
        // a line too large to hold only matters when no answer came from the rest
        None if dropped => Err(AnswerFailure::answer("a line of the output is too large")),
        None => Err(AnswerFailure::answer("the run ended without a result")),
    })
}

/// Feeds one joined line to the parser of the agent that wrote the output.
fn take(
    joined: Joined,
    agent: &mut Option<AgentKind>,
    codex: &mut CodexStream,
    result: &mut Option<Result<String, &'static str>>,
    dropped: &mut bool,
) {
    let Joined::Line(text) = joined else {
        *dropped = true;
        return;
    };
    // the first line that is a JSON event says who wrote the output
    let kind = if let Some(kind) = *agent {
        kind
    } else {
        let Some(event_type) = event_type(&text) else {
            return;
        };
        let kind = if event_type == "thread.started" {
            AgentKind::Codex
        } else {
            AgentKind::Claude
        };
        *agent = Some(kind);
        kind
    };
    match kind {
        AgentKind::Codex => codex.feed(Pipe::Stdout, &text),
        AgentKind::Claude => {
            if let Some(found) = result_event(&text) {
                *result = Some(found);
            }
        }
    }
}

/// The `type` of a line holding a JSON event.
fn event_type(line: &str) -> Option<String> {
    let event: Value = serde_json::from_str(line).ok()?;
    event.get("type")?.as_str().map(str::to_owned)
}

/// What a result event says: the answer text, or why it is no answer; other lines are `None`.
fn result_event(line: &str) -> Option<Result<String, &'static str>> {
    if !line.contains("\"result\"") {
        return None;
    }
    let event: Value = serde_json::from_str(line).ok()?;
    if event.get("type").and_then(Value::as_str) != Some("result") {
        return None;
    }
    let success = event.get("subtype").and_then(Value::as_str) == Some("success")
        && event.get("is_error").and_then(Value::as_bool) != Some(true);
    if !success {
        return Some(Err(ERROR_RESULT));
    }
    Some(
        event
            .get("result")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or("the result holds no text"),
    )
}
