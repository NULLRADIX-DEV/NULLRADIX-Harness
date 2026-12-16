use strum::{EnumString, IntoStaticStr};

use super::problem::FieldProblem;
use crate::{AREA_MAX, optional_text, required_text};

/// Most findings one review holds.
pub const FINDINGS_MAX: usize = 50;
pub const FINDING_TEXT_MAX: usize = 2000;
pub const FINDING_PATH_MAX: usize = AREA_MAX;

/// How much a finding weighs; `must` and `should` block, `nit` is only recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum FindingSeverity {
    Must,
    Should,
    Nit,
}

impl FindingSeverity {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }

    #[must_use]
    pub const fn blocks(self) -> bool {
        matches!(self, Self::Must | Self::Should)
    }
}

/// The call of one reviewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum ReviewVerdict {
    Pass,
    Changes,
}

impl ReviewVerdict {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// One finding as the reviewer typed it; none is a missing field.
#[derive(Debug, Clone, Default)]
pub struct FindingFields<'a> {
    pub severity: Option<&'a str>,
    pub path: Option<&'a str>,
    pub line: Option<i64>,
    pub text: Option<&'a str>,
}

/// The fields of a review as the reviewer typed them.
#[derive(Debug, Clone, Default)]
pub struct VerdictFields<'a> {
    pub verdict: Option<&'a str>,
    pub findings: Vec<FindingFields<'a>>,
}

/// One checked finding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewFinding {
    pub severity: FindingSeverity,
    pub path: Option<String>,
    pub line: Option<u32>,
    pub text: String,
}

/// A checked review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewReport {
    pub verdict: ReviewVerdict,
    pub findings: Vec<ReviewFinding>,
}

impl ReviewReport {
    /// The findings that send the work back.
    pub fn blocking(&self) -> impl Iterator<Item = &ReviewFinding> {
        self.findings
            .iter()
            .filter(|finding| finding.severity.blocks())
    }
}

/// Why a review is refused whole; the reviewer may send a better one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ReviewError {
    #[error("the verdict is not pass or changes")]
    Verdict,
    #[error("the review has {0} findings, at most {FINDINGS_MAX}")]
    TooManyFindings(usize),
    /// `position` counts from 0.
    #[error("finding {}: the {field} {problem}", .position + 1)]
    Finding {
        position: usize,
        field: &'static str,
        problem: FieldProblem,
    },
    #[error("a pass cannot carry a must or should finding")]
    PassWithBlocking,
    #[error("changes needs at least one must or should finding")]
    ChangesWithoutBlocking,
}

/// Applies the field rules and checks that verdict and findings agree.
pub fn read_verdict(fields: &VerdictFields<'_>) -> Result<ReviewReport, ReviewError> {
    let verdict = fields
        .verdict
        .and_then(|word| word.trim().to_ascii_lowercase().parse().ok())
        .ok_or(ReviewError::Verdict)?;
    if fields.findings.len() > FINDINGS_MAX {
        return Err(ReviewError::TooManyFindings(fields.findings.len()));
    }
    let findings = fields
        .findings
        .iter()
        .enumerate()
        .map(|(position, finding)| {
            read_finding(finding).map_err(|(field, problem)| ReviewError::Finding {
                position,
                field,
                problem,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let report = ReviewReport { verdict, findings };
    match (verdict, report.blocking().count()) {
        (ReviewVerdict::Pass, 1..) => Err(ReviewError::PassWithBlocking),
        (ReviewVerdict::Changes, 0) => Err(ReviewError::ChangesWithoutBlocking),
        _ => Ok(report),
    }
}

type FindingError = (&'static str, FieldProblem);

fn read_finding(fields: &FindingFields<'_>) -> Result<ReviewFinding, FindingError> {
    let severity = fields
        .severity
        .and_then(|word| word.trim().to_ascii_lowercase().parse().ok())
        .ok_or((
            "severity",
            FieldProblem::Invalid("is not must, should or nit"),
        ))?;
    let text = required_text(fields.text.unwrap_or_default(), FINDING_TEXT_MAX)
        .map_err(|error| ("text", error.into()))?;
    let path = optional_text(fields.path.unwrap_or_default(), FINDING_PATH_MAX)
        .map_err(|error| ("path", error.into()))?;
    let line = fields
        .line
        .map(|line| {
            u32::try_from(line).ok().filter(|line| *line >= 1).ok_or((
                "line",
                FieldProblem::Invalid("is not a positive whole number"),
            ))
        })
        .transpose()?;
    Ok(ReviewFinding {
        severity,
        path: path.map(str::to_owned),
        line,
        text: text.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding<'a>(severity: &'a str, text: &'a str) -> FindingFields<'a> {
        FindingFields {
            severity: Some(severity),
            text: Some(text),
            ..FindingFields::default()
        }
    }

    fn review<'a>(verdict: &'a str, findings: Vec<FindingFields<'a>>) -> VerdictFields<'a> {
        VerdictFields {
            verdict: Some(verdict),
            findings,
        }
    }

    #[test]
    fn a_pass_with_nits_records_them_and_does_not_block() {
        let report = read_verdict(&review("pass", vec![finding("nit", "Rename x")])).unwrap();
        assert_eq!(report.verdict, ReviewVerdict::Pass);
        assert_eq!(report.findings.len(), 1);
        assert_eq!(report.blocking().count(), 0);
        assert!(!FindingSeverity::Nit.blocks());
        assert!(FindingSeverity::Should.blocks() && FindingSeverity::Must.blocks());
    }

    #[test]
    fn changes_carry_blocking_findings_with_path_and_line() {
        let mut one = finding(" MUST ", " Leaks a handle ");
        one.path = Some(" src/a.rs ");
        one.line = Some(12);
        let report = read_verdict(&review(" Changes", vec![one, finding("nit", "x")])).unwrap();
        assert_eq!(report.verdict, ReviewVerdict::Changes);
        assert_eq!(report.findings[0].path.as_deref(), Some("src/a.rs"));
        assert_eq!(report.findings[0].line, Some(12));
        assert_eq!(report.findings[0].text, "Leaks a handle");
        assert_eq!(report.blocking().count(), 1);
    }

    #[test]
    fn verdict_and_findings_must_agree() {
        assert_eq!(
            read_verdict(&review("pass", vec![finding("should", "x")])),
            Err(ReviewError::PassWithBlocking)
        );
        assert_eq!(
            read_verdict(&review("changes", vec![finding("nit", "x")])),
            Err(ReviewError::ChangesWithoutBlocking)
        );
        assert_eq!(
            read_verdict(&review("changes", vec![])),
            Err(ReviewError::ChangesWithoutBlocking)
        );
        assert_eq!(read_verdict(&review("pass", vec![])).unwrap().findings, []);
        assert_eq!(
            read_verdict(&review("maybe", vec![])),
            Err(ReviewError::Verdict)
        );
        assert_eq!(
            read_verdict(&VerdictFields::default()),
            Err(ReviewError::Verdict)
        );
    }

    #[test]
    fn fifty_findings_are_read_and_fifty_one_refused() {
        let many = |count| (0..count).map(|_| finding("nit", "x")).collect::<Vec<_>>();
        assert_eq!(
            read_verdict(&review("pass", many(50)))
                .unwrap()
                .findings
                .len(),
            50
        );
        assert_eq!(
            read_verdict(&review("pass", many(51))),
            Err(ReviewError::TooManyFindings(51))
        );
    }

    #[test]
    fn a_finding_text_has_at_most_two_thousand_characters() {
        let long = "t".repeat(FINDING_TEXT_MAX + 1);
        let at = |text: &str| read_verdict(&review("pass", vec![finding("nit", text)]));
        assert!(at(&long[..FINDING_TEXT_MAX]).is_ok());
        assert_eq!(
            at(&long),
            Err(ReviewError::Finding {
                position: 0,
                field: "text",
                problem: FieldProblem::TooLong(FINDING_TEXT_MAX)
            })
        );
        assert!(matches!(
            at(" "),
            Err(ReviewError::Finding { field: "text", .. })
        ));
    }

    #[test]
    fn severity_path_and_line_are_checked() {
        let bad = |one: FindingFields<'_>| read_verdict(&review("pass", vec![one])).unwrap_err();
        assert!(matches!(
            bad(finding("blocker", "x")),
            ReviewError::Finding {
                field: "severity",
                ..
            }
        ));
        let mut line = finding("nit", "x");
        line.line = Some(0);
        assert!(matches!(
            bad(line),
            ReviewError::Finding { field: "line", .. }
        ));
        let mut path = finding("nit", "x");
        let long = "p".repeat(FINDING_PATH_MAX + 1);
        path.path = Some(&long);
        assert!(matches!(
            bad(path),
            ReviewError::Finding { field: "path", .. }
        ));
        let blank = FindingFields {
            path: Some("  "),
            ..finding("nit", "x")
        };
        let report = read_verdict(&review("pass", vec![blank])).unwrap();
        assert_eq!(report.findings[0].path, None);
    }
}
