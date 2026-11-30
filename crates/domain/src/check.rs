//! Results of the project checks run in a worktree after a work run, before its review.

use strum::{EnumString, IntoStaticStr};

use crate::{Id, Run, SystemMarker};

/// Characters of the output a check keeps, from the end.
pub const CHECK_OUTPUT_MAX: usize = 20_000;
/// Characters of the output the agent and the abort comment get, from the end.
pub const CHECK_FEEDBACK_MAX: usize = 4000;
/// Characters of the step named in an abort reason.
const STEP_IN_REASON_MAX: usize = 200;

/// How one check ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum CheckStatus {
    Passed,
    /// Ended with another exit code, or could not start.
    Failed,
    TimedOut,
    /// Not run because a required check before it failed.
    Skipped,
}

impl CheckStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// One check as it ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckResult {
    pub cwd: String,
    pub run: String,
    pub required: bool,
    pub status: CheckStatus,
    /// Exit code; none when it timed out, was skipped or never started.
    pub code: Option<i32>,
    /// The end of what it printed, at most `CHECK_OUTPUT_MAX` characters.
    pub output: String,
    pub duration_ms: i64,
}

impl CheckResult {
    /// The step as it reads in comments: folder, then the command.
    #[must_use]
    pub fn step(&self) -> String {
        format!("{}$ {}", self.cwd, self.run)
    }

    #[must_use]
    pub const fn failed(&self) -> bool {
        matches!(self.status, CheckStatus::Failed | CheckStatus::TimedOut)
    }

    /// What happened in a few words.
    #[must_use]
    pub fn cause(&self) -> String {
        match (self.status, self.code) {
            (CheckStatus::Passed, _) => String::from("passed"),
            (CheckStatus::Skipped, _) => String::from("skipped"),
            (CheckStatus::TimedOut, _) => String::from("timed out"),
            (CheckStatus::Failed, Some(code)) => format!("exit code {code}"),
            (CheckStatus::Failed, None) => String::from("could not run"),
        }
    }
}

/// Every check of one work run, in the configured order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CheckReport {
    pub results: Vec<CheckResult>,
}

impl CheckReport {
    /// The required check sending the ticket back; later required checks were skipped.
    #[must_use]
    pub fn required_failure(&self) -> Option<&CheckResult> {
        self.results
            .iter()
            .find(|result| result.required && result.failed())
    }

    /// Failed advisory checks; the reviewer sees them.
    pub fn advisory_failures(&self) -> impl Iterator<Item = &CheckResult> {
        self.results
            .iter()
            .filter(|result| !result.required && result.failed())
    }

    /// The checks in one line, for the review comment and the log.
    #[must_use]
    pub fn summary(&self) -> String {
        let passed = self
            .results
            .iter()
            .filter(|result| result.status == CheckStatus::Passed)
            .count();
        let mut parts = vec![format!("{passed}/{} passed", self.results.len())];
        if let Some(failure) = self.required_failure() {
            parts.push(format!(
                "required {} failed ({})",
                failure.step(),
                failure.cause()
            ));
        }
        let advisory: Vec<String> = self
            .advisory_failures()
            .map(|result| format!("{} ({})", result.step(), result.cause()))
            .collect();
        if !advisory.is_empty() {
            parts.push(format!("advisory failed: {}", advisory.join(", ")));
        }
        parts.join(", ")
    }
}

/// The last `max` characters of `text`, trimmed.
#[must_use]
pub fn output_tail(text: &str, max: usize) -> String {
    let count = text.chars().count();
    text.chars()
        .skip(count.saturating_sub(max))
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Why the attempt is counted, in one line.
#[must_use]
pub fn check_abort_reason(failure: &CheckResult) -> String {
    let step: String = failure.step().chars().take(STEP_IN_REASON_MAX).collect();
    format!("required check {step} failed ({})", failure.cause())
}

/// What the next work run is told about a failed required check.
#[must_use]
pub fn check_feedback(failure: &CheckResult) -> String {
    let mut text = format!(
        "The required check `{}` failed ({}).",
        failure.step(),
        failure.cause()
    );
    let tail = output_tail(&failure.output, CHECK_FEEDBACK_MAX);
    if !tail.is_empty() {
        text.push_str(" The end of its output:\n");
        text.push_str(&tail);
    }
    text
}

/// Runs whose abort comment came after the last start; their checks may hold feedback.
#[must_use]
pub fn runs_aborted_since_start(
    comments: impl IntoIterator<Item = (Option<SystemMarker>, Option<Id<Run>>)>,
) -> Vec<Id<Run>> {
    let mut runs = Vec::new();
    for (marker, run) in comments {
        match (marker, run) {
            (Some(SystemMarker::Start), _) => runs.clear(),
            (Some(SystemMarker::Abort), Some(run)) if !runs.contains(&run) => runs.push(run),
            _ => {}
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    fn result(required: bool, status: CheckStatus, code: Option<i32>) -> CheckResult {
        CheckResult {
            cwd: String::from("web"),
            run: String::from("npm test"),
            required,
            status,
            code,
            output: String::new(),
            duration_ms: 5,
        }
    }

    #[test]
    fn a_result_names_its_step_and_cause() {
        assert_eq!(
            result(true, CheckStatus::Passed, Some(0)).step(),
            "web$ npm test"
        );
        let causes: Vec<String> = [
            result(true, CheckStatus::Passed, Some(0)),
            result(true, CheckStatus::Failed, Some(2)),
            result(true, CheckStatus::Failed, None),
            result(true, CheckStatus::TimedOut, None),
            result(true, CheckStatus::Skipped, None),
        ]
        .iter()
        .map(CheckResult::cause)
        .collect();
        assert_eq!(
            causes,
            [
                "passed",
                "exit code 2",
                "could not run",
                "timed out",
                "skipped"
            ]
        );
    }

    #[test]
    fn only_a_failed_required_check_sends_the_ticket_back() {
        let advisory = CheckReport {
            results: vec![
                result(true, CheckStatus::Passed, Some(0)),
                result(false, CheckStatus::Failed, Some(1)),
                result(false, CheckStatus::TimedOut, None),
            ],
        };
        assert_eq!(advisory.required_failure(), None);
        assert_eq!(advisory.advisory_failures().count(), 2);
        let required = CheckReport {
            results: vec![
                result(true, CheckStatus::TimedOut, None),
                result(true, CheckStatus::Skipped, None),
            ],
        };
        assert_eq!(
            required.required_failure().map(|found| found.status),
            Some(CheckStatus::TimedOut)
        );
        assert_eq!(required.advisory_failures().count(), 0);
    }

    #[test]
    fn the_summary_counts_passes_and_names_failures() {
        let report = CheckReport {
            results: vec![
                result(true, CheckStatus::Failed, Some(1)),
                result(false, CheckStatus::Failed, Some(3)),
                result(true, CheckStatus::Skipped, None),
            ],
        };
        assert_eq!(
            report.summary(),
            "0/3 passed, required web$ npm test failed (exit code 1), advisory failed: web$ npm test (exit code 3)"
        );
        let clean = CheckReport {
            results: vec![result(true, CheckStatus::Passed, Some(0))],
        };
        assert_eq!(clean.summary(), "1/1 passed");
    }

    #[test]
    fn feedback_keeps_the_end_of_the_output() {
        let mut failure = result(true, CheckStatus::Failed, Some(1));
        failure.output = format!("start{}end of it\n", "x".repeat(CHECK_FEEDBACK_MAX));
        let feedback = check_feedback(&failure);
        assert!(feedback.starts_with("The required check `web$ npm test` failed (exit code 1)."));
        assert!(feedback.ends_with("end of it"));
        assert!(!feedback.contains("start"));
        failure.output = String::from("  \n");
        assert_eq!(
            check_feedback(&failure),
            "The required check `web$ npm test` failed (exit code 1)."
        );
    }

    #[test]
    fn the_abort_reason_cuts_a_long_step() {
        let mut failure = result(true, CheckStatus::TimedOut, None);
        failure.run = "y".repeat(500);
        let reason = check_abort_reason(&failure);
        assert!(reason.starts_with("required check web$ yyy"));
        assert!(reason.ends_with(" failed (timed out)"));
        assert!(reason.chars().count() < 260);
    }

    #[test]
    fn only_aborts_since_the_last_start_count_once_each() {
        let id = |value: u128| Id::<Run>::from_uuid(Uuid::from_u128(value));
        let comments = [
            (Some(SystemMarker::Abort), Some(id(1))),
            (Some(SystemMarker::Start), Some(id(2))),
            (Some(SystemMarker::Abort), Some(id(2))),
            (Some(SystemMarker::Abort), Some(id(2))),
            (Some(SystemMarker::Review), Some(id(3))),
            (Some(SystemMarker::Abort), None),
            (None, Some(id(4))),
        ];
        assert_eq!(runs_aborted_since_start(comments), [id(2)]);
        assert_eq!(
            runs_aborted_since_start([(Some(SystemMarker::Start), None)]),
            Vec::<Id<Run>>::new()
        );
    }
}
