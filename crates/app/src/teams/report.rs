//! The answer of a builder: done or blocked, checked on arrival and read again when it settles.

use serde::{Deserialize, Serialize};

use crate::AppError;

/// Longest summary of a builder, in characters.
pub const SUMMARY_MAX: usize = 4000;
/// Longest reason of a blocked builder, in characters.
pub const REASON_MAX: usize = 1000;

/// How the builder ended its part.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BuildStatus {
    Done,
    Blocked,
}

/// What a builder reports with `team_report`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildReport {
    pub status: BuildStatus,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The refusal of a report; the builder may send a better one.
fn invalid(text: &str) -> AppError {
    AppError::invalid("team-report-invalid", text)
}

/// Checks what a builder sent; a blocked report must say why.
pub fn check_build(
    status: Option<&str>,
    summary: Option<&str>,
    reason: Option<&str>,
) -> Result<BuildReport, AppError> {
    let status = match status.map(str::trim) {
        Some("done") => BuildStatus::Done,
        Some("blocked") => BuildStatus::Blocked,
        _ => return Err(invalid("the status is done or blocked")),
    };
    let summary = summary.map_or("", str::trim);
    if summary.is_empty() {
        return Err(invalid("the summary is empty"));
    }
    if summary.chars().count() > SUMMARY_MAX {
        return Err(invalid(&format!(
            "the summary is longer than {SUMMARY_MAX} characters"
        )));
    }
    let reason = reason.map(str::trim).filter(|text| !text.is_empty());
    if let Some(text) = reason
        && text.chars().count() > REASON_MAX
    {
        return Err(invalid(&format!(
            "the reason is longer than {REASON_MAX} characters"
        )));
    }
    if status == BuildStatus::Blocked && reason.is_none() {
        return Err(invalid("a blocked report names its reason"));
    }
    Ok(BuildReport {
        status,
        summary: summary.to_owned(),
        reason: reason.map(str::to_owned),
    })
}

/// The JSON a member row keeps of a checked report.
#[must_use]
pub fn build_report_json(report: &BuildReport) -> String {
    serde_json::to_string(report).unwrap_or_default()
}

/// The report a member row holds; none when it holds no valid one.
#[must_use]
pub fn build_report_of(stored: &str) -> Option<BuildReport> {
    let report: BuildReport = serde_json::from_str(stored).ok()?;
    check_build(
        Some(match report.status {
            BuildStatus::Done => "done",
            BuildStatus::Blocked => "blocked",
        }),
        Some(&report.summary),
        report.reason.as_deref(),
    )
    .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_checked_report_comes_back_from_its_json() {
        let report = check_build(Some("blocked"), Some(" Stuck "), Some("no API")).unwrap();
        assert_eq!(report.summary, "Stuck");
        assert_eq!(build_report_of(&build_report_json(&report)), Some(report));
        let done = check_build(Some("done"), Some("Built."), None).unwrap();
        assert_eq!(build_report_of(&build_report_json(&done)), Some(done));
    }

    #[test]
    fn a_report_needs_a_status_a_summary_and_for_blocked_a_reason() {
        for (status, summary, reason) in [
            (None, Some("x"), None),
            (Some("ok"), Some("x"), None),
            (Some("done"), Some("  "), None),
            (Some("done"), None, None),
            (Some("blocked"), Some("x"), None),
            (Some("blocked"), Some("x"), Some("  ")),
        ] {
            let error = check_build(status, summary, reason).unwrap_err();
            assert_eq!(error.code(), "team-report-invalid");
        }
        let long = "a".repeat(SUMMARY_MAX + 1);
        assert!(check_build(Some("done"), Some(&long), None).is_err());
        let reason = "a".repeat(REASON_MAX + 1);
        assert!(check_build(Some("blocked"), Some("x"), Some(&reason)).is_err());
    }

    #[test]
    fn a_stored_text_that_is_no_report_gives_none() {
        for stored in ["", "{}", "nope", r#"{"status":"done","summary":""}"#] {
            assert_eq!(build_report_of(stored), None, "{stored}");
        }
    }
}
