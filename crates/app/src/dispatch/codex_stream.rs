//! Reads the events of `codex exec --json` into the output of a Claude run.

use nullradix_domain::{ModelUsage, RunUsage};
use serde_json::{Map, Value};

use super::stream::{
    AgentStream, ClaudeOutput, DROPPED_LINE, MAX_JOINED_BYTES, Pipe, StrayTail, count, event, tail,
};

/// Token counts summed over the turns of a run.
#[derive(Debug, Default)]
struct Tokens {
    input: Option<i64>,
    cache_read: Option<i64>,
    cache_write: Option<i64>,
    output: Option<i64>,
}

fn add(slot: &mut Option<i64>, value: Option<i64>) {
    if let Some(value) = value {
        *slot = Some(slot.unwrap_or(0).saturating_add(value));
    }
}

impl Tokens {
    fn add(&mut self, usage: Option<&Value>) {
        let token = |name: &str| count(usage.and_then(|usage| usage.get(name)));
        let cached = token("cached_input_tokens").map(|cached| cached.max(0));
        // OpenAI input counts include the cached part; Claude's do not
        let input =
            token("input_tokens").map(|input| input.saturating_sub(cached.unwrap_or(0)).max(0));
        add(&mut self.input, input);
        add(&mut self.cache_read, cached);
        add(&mut self.cache_write, token("cache_write_input_tokens"));
        add(&mut self.output, token("output_tokens"));
    }
}

fn text<'a>(object: &'a Map<String, Value>, name: &str) -> Option<&'a str> {
    object
        .get(name)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
}

/// The message of a `turn.failed` or `error` event.
fn message(object: &Map<String, Value>) -> Option<&str> {
    let error = object.get("error");
    error
        .and_then(Value::as_str)
        .or_else(|| {
            error
                .and_then(Value::as_object)
                .and_then(|error| text(error, "message"))
        })
        .or_else(|| text(object, "message"))
}

/// Takes the lines of a `codex exec --json` run one by one.
#[derive(Debug, Default)]
pub struct CodexStream {
    thread_id: Option<String>,
    turns: i64,
    tokens: Tokens,
    model: Option<String>,
    // the last agent message of the turn running now
    pending: Option<String>,
    // the last agent message of the latest completed turn
    answer: Option<String>,
    // the kind of the failure the latest turn ended with
    failure: Option<&'static str>,
    stray: StrayTail,
}

impl CodexStream {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Names the model the run was asked for; the stream itself never learns it.
    #[must_use]
    pub fn with_model(mut self, model: Option<&str>) -> Self {
        self.model = model
            .filter(|model| !model.is_empty() && *model != "default")
            .map(str::to_owned);
        self
    }

    pub fn feed(&mut self, pipe: Pipe, line: &str) {
        if line.len() > MAX_JOINED_BYTES {
            self.stray.push(DROPPED_LINE);
            return;
        }
        let wants_event = pipe == Pipe::Stdout && line.trim_start().starts_with('{');
        match wants_event.then(|| event(line)).flatten() {
            Some(object) => self.event(&object),
            None => self.stray.push(line),
        }
    }

    fn event(&mut self, object: &Map<String, Value>) {
        match text(object, "type") {
            Some("thread.started") => {
                if self.thread_id.is_none() {
                    self.thread_id = text(object, "thread_id").map(str::to_owned);
                }
            }
            Some("turn.started") => self.pending = None,
            Some("item.completed") => self.item(object.get("item")),
            Some("turn.completed") => {
                self.turns += 1;
                self.failure = None;
                self.answer = self.pending.take();
                self.tokens.add(object.get("usage"));
            }
            Some("turn.failed") => self.fail("turn_failed", message(object)),
            Some("error") => self.fail("error", message(object)),
            _ => {}
        }
    }

    fn item(&mut self, item: Option<&Value>) {
        let Some(item) = item.and_then(Value::as_object) else {
            return;
        };
        if text(item, "type") == Some("agent_message") {
            self.pending = text(item, "text").map(str::to_owned);
        }
    }

    fn fail(&mut self, kind: &'static str, message: Option<&str>) {
        self.failure = Some(kind);
        if let Some(message) = message {
            self.stray.push(message);
        }
    }

    /// The last agent message of the latest completed turn; none after a failure.
    #[must_use]
    pub fn answer(&self) -> Option<String> {
        if self.failure.is_some() {
            return None;
        }
        self.answer.clone()
    }

    fn usage(&self) -> RunUsage {
        let tokens = &self.tokens;
        RunUsage {
            cost_usd: None,
            input_tokens: tokens.input,
            output_tokens: tokens.output,
            cache_read_tokens: tokens.cache_read,
            cache_write_tokens: tokens.cache_write,
            num_turns: Some(self.turns),
            model: self.model.clone(),
            models: self
                .model
                .iter()
                .map(|model| ModelUsage {
                    model: model.clone(),
                    input_tokens: tokens.input,
                    output_tokens: tokens.output,
                    cache_read_tokens: tokens.cache_read,
                    cache_write_tokens: tokens.cache_write,
                    cost_usd: None,
                })
                .collect(),
        }
    }

    #[must_use]
    pub fn finish(self) -> ClaudeOutput {
        let completed = self.turns > 0;
        ClaudeOutput {
            session_id: self.thread_id.clone(),
            has_result: completed,
            subtype: self
                .failure
                .or(completed.then_some("success"))
                .map(str::to_owned),
            is_error: self.failure.is_some(),
            error_text: tail(self.stray.joined().trim()),
            usage: completed.then(|| self.usage()),
            denied: Vec::new(),
            denied_examples: Vec::new(),
        }
    }
}

impl AgentStream for CodexStream {
    fn feed(&mut self, pipe: Pipe, line: &str) {
        Self::feed(self, pipe, line);
    }

    fn finish(self: Box<Self>) -> ClaudeOutput {
        Self::finish(*self)
    }

    fn answer(&self) -> Option<String> {
        Self::answer(self)
    }
}

#[cfg(test)]
mod tests {
    use nullradix_domain::AbortCategory;
    use serde_json::json;

    use super::*;
    use crate::dispatch::stream::{ClaudeStream, Ending, classify, classify_agent};

    const MESSAGE: &str = include_str!("fixtures/codex/exec-message.jsonl");
    const COMMAND: &str = include_str!("fixtures/codex/exec-command.jsonl");
    const BLOCKED: &str = include_str!("fixtures/codex/exec-blocked.jsonl");
    const TWO_TURNS: &str = include_str!("fixtures/codex/two-turns.hand-made.jsonl");
    const TURN_FAILED: &str = include_str!("fixtures/codex/turn-failed.hand-made.jsonl");
    const ERROR: &str = include_str!("fixtures/codex/error.hand-made.jsonl");
    const ITEMS: &str = include_str!("fixtures/codex/items.hand-made.jsonl");

    fn run(fixture: &str) -> CodexStream {
        let mut stream = CodexStream::new();
        for line in fixture.lines() {
            stream.feed(Pipe::Stdout, line);
        }
        stream
    }

    fn ending(exit_code: Option<i32>) -> Ending {
        Ending {
            timed_out: false,
            exit_code,
            max_turns: 80,
            timeout_minutes: 90,
        }
    }

    #[test]
    fn the_thread_id_becomes_the_session_and_a_completed_turn_a_result() {
        let output = run(MESSAGE).finish();
        assert_eq!(
            output.session_id.as_deref(),
            Some("01a273a9-cecc-70b2-96eb-4a974c334c82")
        );
        assert!(output.has_result && !output.is_error);
        assert_eq!(output.subtype.as_deref(), Some("success"));
        assert_eq!(output.error_text, "");
        assert_eq!(output.denied_count(), Some(0));
        let usage = output.usage.unwrap();
        assert_eq!(
            (
                usage.input_tokens,
                usage.cache_read_tokens,
                usage.output_tokens
            ),
            (Some(3268), Some(11136), Some(5))
        );
        assert_eq!(usage.cache_write_tokens, Some(0));
        assert_eq!((usage.num_turns, usage.cost_usd), (Some(1), None));
        assert_eq!((usage.model, usage.models), (None, Vec::new()));
    }

    #[test]
    fn an_error_within_a_completed_turn_keeps_its_answer() {
        let mut stream = CodexStream::new();
        for line in [
            r#"{"type":"turn.started"}"#,
            r#"{"type":"item.completed","item":{"type":"agent_message","text":"kept"}}"#,
            r#"{"type":"error","message":"retrying"}"#,
            r#"{"type":"turn.completed","usage":{"input_tokens":5,"cached_input_tokens":-3}}"#,
        ] {
            stream.feed(Pipe::Stdout, line);
        }
        assert_eq!(stream.answer().as_deref(), Some("kept"));
        let usage = stream.finish().usage.unwrap();
        assert_eq!(
            (usage.input_tokens, usage.cache_read_tokens),
            (Some(5), Some(0))
        );
    }

    #[test]
    fn the_default_model_is_not_named_as_a_model() {
        let named = |model| run(MESSAGE).with_model(model).finish().usage.unwrap().model;
        assert_eq!(named(Some("default")), None);
        assert_eq!(named(Some("")), None);
        assert_eq!(named(Some("gpt-6.2-sol")).as_deref(), Some("gpt-6.2-sol"));
    }

    #[test]
    fn tokens_are_summed_over_the_turns_of_a_run() {
        let output = run(TWO_TURNS).finish();
        let usage = output.usage.unwrap();
        assert_eq!(
            (
                usage.input_tokens,
                usage.cache_read_tokens,
                usage.output_tokens
            ),
            (Some(900), Some(2100), Some(120))
        );
        assert_eq!(usage.num_turns, Some(2));
    }

    #[test]
    fn the_answer_is_the_last_agent_message_of_the_final_turn() {
        assert_eq!(run(MESSAGE).answer().as_deref(), Some("pong"));
        assert_eq!(
            run(COMMAND).answer().as_deref(),
            Some("done\n\nFirst line: none")
        );
        assert_eq!(run(TWO_TURNS).answer().as_deref(), Some("final answer"));
        let mut stream = run(TWO_TURNS);
        stream.feed(Pipe::Stdout, "{\"type\":\"turn.started\"}");
        let half = r#"{"type":"item.completed","item":{"type":"agent_message","text":"half"}}"#;
        stream.feed(Pipe::Stdout, half);
        assert_eq!(stream.answer().as_deref(), Some("final answer"));
        stream.feed(
            Pipe::Stdout,
            r#"{"type":"turn.failed","error":{"message":"x"}}"#,
        );
        assert_eq!(stream.answer(), None);
    }

    #[test]
    fn a_failed_turn_is_an_error_that_classifies_as_usage_limit() {
        assert_eq!(run(TURN_FAILED).answer(), None);
        let output = run(TURN_FAILED).finish();
        assert!(output.is_error && !output.has_result);
        assert_eq!(output.subtype.as_deref(), Some("turn_failed"));
        assert_eq!(output.usage, None);
        assert!(output.error_text.contains("hit your usage limit"));
        assert_eq!(
            classify_agent("codex", &ending(Some(1)), &output).map(|abort| abort.category),
            Some(AbortCategory::UsageLimit)
        );
        // the classifier reads Codex output as it reads Claude output
        assert_eq!(
            classify(&ending(Some(1)), &output).map(|abort| abort.category),
            Some(AbortCategory::UsageLimit)
        );
    }

    #[test]
    fn abort_texts_name_the_agent_they_were_asked_for() {
        let failed = run(ERROR).finish();
        let reason = |agent, exit_code| classify_agent(agent, &ending(exit_code), &failed);
        assert_eq!(
            reason("codex", Some(0)).unwrap().reason,
            "codex reported an error (error)"
        );
        assert_eq!(
            reason("codex", Some(3)).unwrap().reason,
            "codex exited with code 3"
        );
        let missing = reason("codex", Some(127)).unwrap();
        assert_eq!(missing.category, AbortCategory::StartFailed);
        assert!(
            missing
                .reason
                .starts_with("codex could not be started: stream disconnected")
        );
        assert_eq!(
            reason("claude", Some(3)).unwrap().reason,
            "claude exited with code 3"
        );
        assert_eq!(
            classify(&ending(Some(3)), &failed).unwrap().reason,
            "claude exited with code 3"
        );
    }

    #[test]
    fn an_error_event_alone_sets_is_error_and_a_later_turn_clears_it() {
        let output = run(ERROR).finish();
        assert!(output.is_error && !output.has_result);
        assert_eq!(output.error_text, "stream disconnected before completion");
        assert_eq!(run(ERROR).answer(), None);
        let mut stream = run(ERROR);
        for line in MESSAGE.lines() {
            stream.feed(Pipe::Stdout, line);
        }
        assert_eq!(stream.answer().as_deref(), Some("pong"));
        let output = stream.finish();
        assert!(output.has_result && !output.is_error);
        assert!(output.error_text.contains("stream disconnected"));
    }

    #[test]
    fn error_events_without_a_message_still_fail_the_run() {
        for line in [
            json!({ "type": "error" }),
            json!({ "type": "turn.failed", "error": {} }),
            json!({ "type": "error", "error": "plain text" }),
        ] {
            let mut stream = CodexStream::new();
            stream.feed(Pipe::Stdout, &line.to_string());
            assert!(stream.finish().is_error, "{line}");
        }
        let mut stream = CodexStream::new();
        stream.feed(
            Pipe::Stdout,
            "{\"type\":\"error\",\"error\":\"plain text\"}",
        );
        assert_eq!(stream.finish().error_text, "plain text");
    }

    #[test]
    fn a_line_over_the_cap_is_dropped_and_one_at_the_cap_is_read() {
        let line = |length: usize| {
            let head = "{\"type\":\"error\",\"message\":\"";
            let tail = "\"}";
            format!(
                "{head}{}{tail}",
                "x".repeat(length - head.len() - tail.len())
            )
        };
        let mut stream = CodexStream::new();
        stream.feed(Pipe::Stdout, &line(MAX_JOINED_BYTES + 1));
        let output = stream.finish();
        assert!(!output.is_error);
        assert_eq!(output.error_text, DROPPED_LINE);
        let mut stream = CodexStream::new();
        stream.feed(Pipe::Stdout, &line(MAX_JOINED_BYTES));
        assert!(stream.finish().is_error);
    }

    #[test]
    fn items_and_unknown_events_leave_the_output_alone() {
        let mut stream = run(ITEMS);
        stream.feed(Pipe::Stdout, "{\"type\":\"future.event\",\"x\":1}");
        stream.feed(Pipe::Stdout, "{\"type\":\"item.completed\",\"item\":7}");
        stream.feed(Pipe::Stdout, "{\"type\":\"item.completed\"}");
        assert_eq!(stream.answer().as_deref(), Some("all done"));
        let output = stream.finish();
        assert!(output.has_result && !output.is_error);
        assert_eq!(output.error_text, "");
        assert!(output.denied.is_empty() && output.denied_examples.is_empty());
        let usage = output.usage.unwrap();
        assert_eq!(
            (usage.input_tokens, usage.output_tokens),
            (Some(500), Some(20))
        );
    }

    #[test]
    fn commands_and_blocked_runs_finish_clean_with_stderr_in_the_tail() {
        let output = run(COMMAND).finish();
        assert!(output.has_result && !output.is_error);
        assert_eq!(output.error_text, "");
        let mut stream = run(BLOCKED);
        stream.feed(Pipe::Stderr, "ERROR codex_core: command blocked by policy");
        let output = stream.finish();
        assert!(output.has_result && !output.is_error);
        assert_eq!(
            output.error_text,
            "ERROR codex_core: command blocked by policy"
        );
    }

    #[test]
    fn non_json_lines_and_stderr_go_to_the_stray_tail() {
        let mut stream = CodexStream::new();
        stream.feed(Pipe::Stdout, "Reading prompt from stdin...");
        stream.feed(Pipe::Stdout, "{\"type\":\"turn.start");
        stream.feed(
            Pipe::Stderr,
            "{\"type\":\"error\",\"message\":\"on stderr\"}",
        );
        stream.feed(Pipe::Stdout, "{\"no\":\"type\"}");
        let output = stream.finish();
        assert!(!output.is_error && !output.has_result);
        assert_eq!(
            output.error_text,
            "Reading prompt from stdin...\n{\"type\":\"turn.start\n\
             {\"type\":\"error\",\"message\":\"on stderr\"}\n{\"no\":\"type\"}"
        );
    }

    #[test]
    fn only_the_end_of_a_long_error_text_is_kept() {
        let mut stream = CodexStream::new();
        for index in 0..500 {
            stream.feed(Pipe::Stderr, &format!("line {index:04} {}", "x".repeat(50)));
        }
        let text = stream.finish().error_text;
        assert!(text.chars().count() <= 4000);
        assert!(text.contains("line 0499") && !text.contains("line 0000"));
    }

    #[test]
    fn the_first_thread_wins_and_the_model_comes_from_the_spec() {
        let mut stream = CodexStream::new().with_model(Some("gpt-6.2-sol"));
        for line in MESSAGE.lines().chain(COMMAND.lines()) {
            stream.feed(Pipe::Stdout, line);
        }
        let output = stream.finish();
        assert_eq!(
            output.session_id.as_deref(),
            Some("01a273a9-cecc-70b2-96eb-4a974c334c82")
        );
        let usage = output.usage.unwrap();
        assert_eq!(usage.model.as_deref(), Some("gpt-6.2-sol"));
        assert_eq!(usage.models.len(), 1);
        assert_eq!(usage.models[0].input_tokens, Some(3268 + 10746));
    }

    #[test]
    fn both_agents_run_behind_the_same_trait() {
        let mut codex: Box<dyn AgentStream> = Box::new(CodexStream::new());
        for line in MESSAGE.lines() {
            codex.feed(Pipe::Stdout, line);
        }
        assert_eq!(codex.answer().as_deref(), Some("pong"));
        assert!(codex.finish().has_result);

        let result = json!({
            "type": "result", "subtype": "success", "is_error": false, "result": "done",
            "session_id": "s-1", "usage": { "input_tokens": 3 }
        });
        let mut claude: Box<dyn AgentStream> = Box::new(ClaudeStream::new());
        claude.feed(Pipe::Stdout, &result.to_string());
        assert_eq!(claude.answer().as_deref(), Some("done"));
        let output = claude.finish();
        assert_eq!(output.session_id.as_deref(), Some("s-1"));
        assert_eq!(output.usage.unwrap().input_tokens, Some(3));

        let mut failed: Box<dyn AgentStream> = Box::new(ClaudeStream::new());
        failed.feed(
            Pipe::Stdout,
            &json!({ "type": "result", "is_error": true, "result": "no" }).to_string(),
        );
        assert_eq!(failed.answer(), None);
    }
}
