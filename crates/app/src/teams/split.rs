//! The split an orchestrator answers with: checked once on arrival, again when it is used.

use nullradix_domain::{PartFields, SplitError, TeamPart, read_split};
use serde::Deserialize;
use serde_json::json;

use crate::AppError;

/// One part as the orchestrator sent it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct PartInput {
    pub title: Option<String>,
    pub brief: Option<String>,
    pub touches: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Report {
    parts: Vec<PartInput>,
}

/// The refusal of a split; the orchestrator may send a better one.
#[must_use]
pub fn split_invalid(error: &SplitError) -> AppError {
    AppError::invalid("team-split-invalid", error.to_string())
}

/// The checked parts of a split: 1 to 8, each with a title, a brief and its touches.
pub fn check_split(parts: &[PartInput]) -> Result<Vec<TeamPart>, SplitError> {
    let fields: Vec<PartFields<'_>> = parts
        .iter()
        .map(|part| PartFields {
            title: part.title.as_deref(),
            brief: part.brief.as_deref(),
            touches: part.touches.iter().map(String::as_str).collect(),
        })
        .collect();
    read_split(&fields)
}

/// The JSON a member row keeps of a checked split.
#[must_use]
pub fn split_report(parts: &[TeamPart]) -> String {
    let parts: Vec<_> = parts
        .iter()
        .map(|part| json!({"title": part.title, "brief": part.brief, "touches": part.touches}))
        .collect();
    json!({ "parts": parts }).to_string()
}

/// The parts of a stored report; none when it holds no valid split.
#[must_use]
pub fn parts_of_report(report: &str) -> Option<Vec<TeamPart>> {
    let report: Report = serde_json::from_str(report).ok()?;
    check_split(&report.parts).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(title: &str, touches: &[&str]) -> PartInput {
        PartInput {
            title: Some(title.to_owned()),
            brief: Some(String::from("Build it")),
            touches: touches.iter().map(|path| (*path).to_owned()).collect(),
        }
    }

    #[test]
    fn a_checked_split_comes_back_from_its_report() {
        let parts = check_split(&[part("One", &["src/"]), part("Two", &["docs/"])]).unwrap();
        assert_eq!(parts_of_report(&split_report(&parts)), Some(parts));
    }

    #[test]
    fn a_report_without_a_valid_split_gives_none() {
        for report in [
            "",
            "{}",
            "{\"parts\":[]}",
            "{\"parts\":[{\"title\":\"x\"}]}",
            "nope",
        ] {
            assert_eq!(parts_of_report(report), None, "{report}");
        }
    }

    #[test]
    fn the_limits_of_the_split_are_the_domain_rules() {
        let nine: Vec<PartInput> = (0..9).map(|n| part(&format!("P{n}"), &["a/"])).collect();
        assert!(check_split(&nine).is_err());
        assert!(check_split(&[]).is_err());
        assert!(check_split(&[part("", &["a/"])]).is_err());
        assert!(check_split(&[part("x", &[])]).is_err());
    }
}
