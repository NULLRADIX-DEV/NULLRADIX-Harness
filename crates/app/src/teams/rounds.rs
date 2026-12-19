//! A new round: the findings of the last one go to fix parts, each built by its own builder.

use std::collections::HashSet;
use std::fmt::Write;

use nullradix_domain::{
    FIX_PARTS_MAX, MemberStep, ReviewFinding, RoundVerdict, RoutePart, TeamPartState, TeamRole,
    TeamState, Version, route_findings,
};

use super::records::{TeamMemberRecord, TeamPartRecord, TeamRecord};
use super::review::{finding_line, review_report_of};
use super::reviewing::Phase;
use super::step::TeamStep;
use crate::AppError;
use crate::dispatch::pass::PassContext;

/// Longest brief of a part, in characters.
const BRIEF_MAX: usize = 8000;
/// Longest title of a part, in characters.
const TITLE_MAX: usize = 200;
/// Most touches of a part.
const TOUCHES_MAX: usize = 400;

fn cut(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

/// The blocking and other findings of the reviewers of a round, newest valid review per seat.
pub(super) fn findings_of(members: &[TeamMemberRecord], round: u32) -> Vec<ReviewFinding> {
    let mut seen = HashSet::new();
    // two reviewers often say the same: a finding is sent back once
    let mut lines = HashSet::new();
    members
        .iter()
        .rev()
        .filter(|member| {
            member.role == TeamRole::Reviewer
                && member.step == MemberStep::Review
                && member.round == round
        })
        .filter_map(|member| {
            let report = member.report.as_deref().and_then(review_report_of)?;
            seen.insert(member.slot).then_some(report)
        })
        .flat_map(|report| report.findings)
        .filter(|finding| lines.insert(format!("{}:{:?}", finding_line(finding), finding.line)))
        .collect()
}

fn brief_of(head: &str, lines: &[String], note: Option<&str>) -> String {
    let mut brief = String::from(head);
    for line in lines {
        let _ = write!(brief, "\n- {line}");
    }
    if let Some(note) = note {
        let _ = write!(brief, "\n- The checks failed: {note}");
    }
    cut(&brief, BRIEF_MAX)
}

/// The fix parts of the next round, from the parts of the first one and the findings.
pub(super) fn fix_parts(
    team: &TeamRecord,
    first: &[TeamPartRecord],
    findings: &[ReviewFinding],
    checks_failed: bool,
    check_note: Option<&str>,
    round: u32,
) -> Vec<TeamPartRecord> {
    let route: Vec<RoutePart<'_>> = first
        .iter()
        .map(|part| RoutePart {
            position: part.position as usize,
            touches: &part.touches,
        })
        .collect();
    let routing = route_findings(&route, findings, checks_failed);
    let record =
        |position: u32, title: String, brief: String, touches: Vec<String>| TeamPartRecord {
            team: team.id,
            round,
            position,
            title: cut(&title, TITLE_MAX),
            brief,
            touches: touches.into_iter().take(TOUCHES_MAX).collect(),
            state: TeamPartState::Waiting,
            branch: None,
            tip: None,
            attempts: 0,
            version: Version::INITIAL,
        };
    let mut parts = Vec::new();
    for fixes in &routing.parts {
        let Some(original) = first
            .iter()
            .find(|part| part.position as usize == fixes.position)
        else {
            continue;
        };
        let lines: Vec<String> = fixes
            .findings
            .iter()
            .filter_map(|index| findings.get(*index))
            .map(finding_line)
            .collect();
        parts.push(record(
            original.position,
            format!("Fix: {}", original.title),
            brief_of(
                &format!(
                    "Fix the findings of the review for this part: {}",
                    original.title
                ),
                &lines,
                None,
            ),
            original.touches.clone(),
        ));
    }
    if let Some(general) = &routing.general {
        let lines: Vec<String> = general
            .findings
            .iter()
            .filter_map(|index| findings.get(*index))
            .map(finding_line)
            .collect();
        let note = check_note.filter(|_| general.checks_failed);
        let position = u32::try_from(first.len().min(FIX_PARTS_MAX - 1)).unwrap_or(0);
        parts.push(record(
            position,
            String::from("Fix: the findings no part owns"),
            brief_of(
                "Fix the findings of the review that belong to no part, and the failed checks.",
                &lines,
                note.or(general
                    .checks_failed
                    .then_some("see the checks of the ticket")),
            ),
            general.touches.clone(),
        ));
    }
    parts
}

impl TeamStep {
    /// Starts the next round: the findings go to fix parts and the team builds again.
    pub(super) async fn start_round(
        &self,
        team: &TeamRecord,
        next_round: u32,
        verdict: RoundVerdict,
        phase: &Phase,
        members: &[TeamMemberRecord],
        context: &PassContext,
    ) -> Result<(), AppError> {
        self.record_verdict(team, verdict, context).await?;
        let services = &self.service.parts;
        let first = services.teams.parts(team.id, 1).await?;
        let findings = findings_of(members, team.round);
        let parts = fix_parts(
            team,
            &first,
            &findings,
            verdict == RoundVerdict::FailedChecks,
            phase.check_note.as_deref(),
            next_round,
        );
        let mut next = team.clone();
        next.round = next_round;
        next.state = TeamState::Building;
        next.hold_reason = None;
        // a lost version race is redone by the next pass: nothing is written twice
        let Some(written) = services
            .teams
            .give_parts(team, &[], &parts, &next, context.now)
            .await?
        else {
            return Ok(());
        };
        if let Some(change) = &written.change {
            services.signal.notify(change);
        }
        let note = format!(
            "Round {} ended with {}; round {next_round} starts with {} fix part(s).",
            team.round,
            match verdict {
                RoundVerdict::Pass => "pass",
                RoundVerdict::Changes => "changes",
                RoundVerdict::FailedChecks => "failed checks",
            },
            parts.len()
        );
        if let Err(error) = services.channel.status(&written.value, &note).await {
            tracing::warn!(team = %team.id, error = %error.message(), "cannot post the round");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use nullradix_domain::{FindingSeverity, Id, TeamOrigin, Timestamp};
    use uuid::Uuid;

    use super::*;

    fn team() -> TeamRecord {
        TeamRecord {
            id: Id::from_uuid(Uuid::from_u128(1)),
            ticket: Id::from_uuid(Uuid::from_u128(2)),
            template_id: None,
            template: String::from("{}"),
            origin: TeamOrigin::Dispatcher,
            state: TeamState::Reviewing,
            round: 1,
            max_rounds: 3,
            base_commit: None,
            hold_reason: None,
            budget_cents: None,
            budget_tokens: None,
            budget_warned_at: None,
            created_at: Timestamp::from_millis(1),
            updated_at: Timestamp::from_millis(1),
            finished_at: None,
            version: Version::INITIAL,
        }
    }

    fn part(position: u32, touches: &[&str]) -> TeamPartRecord {
        TeamPartRecord {
            team: team().id,
            round: 1,
            position,
            title: format!("Part {position}"),
            brief: String::from("Build."),
            touches: touches.iter().map(|path| (*path).to_owned()).collect(),
            state: TeamPartState::Merged,
            branch: None,
            tip: None,
            attempts: 0,
            version: Version::INITIAL,
        }
    }

    fn finding(path: Option<&str>) -> ReviewFinding {
        ReviewFinding {
            severity: FindingSeverity::Must,
            path: path.map(str::to_owned),
            line: Some(3),
            text: String::from("Fix it"),
        }
    }

    #[test]
    fn a_finding_goes_to_the_fix_part_of_its_path() {
        let first = [part(0, &["src/a/"]), part(1, &["src/b/"])];
        let parts = fix_parts(
            &team(),
            &first,
            &[finding(Some("src/b/x.rs"))],
            false,
            None,
            2,
        );
        assert_eq!(parts.len(), 1);
        assert_eq!((parts[0].position, parts[0].round), (1, 2));
        assert!(parts[0].brief.contains("src/b/x.rs:3"));
        assert_eq!(parts[0].touches, ["src/b/"]);
    }

    #[test]
    fn the_same_finding_of_two_reviewers_is_sent_back_once() {
        let report =
            r#"{"verdict":"changes","findings":[{"severity":"must","path":"a","text":"x"}]}"#;
        let row = |n: u128, slot: u32| TeamMemberRecord {
            run: Id::from_uuid(Uuid::from_u128(n)),
            team: team().id,
            role: TeamRole::Reviewer,
            slot,
            part: None,
            round: 1,
            step: MemberStep::Review,
            report: Some(report.to_owned()),
            reported_at: None,
            settled_at: Some(Timestamp::from_millis(2)),
        };
        assert_eq!(findings_of(&[row(10, 0), row(11, 1)], 1).len(), 1);
        assert_eq!(findings_of(&[row(10, 0)], 2).len(), 0);
    }

    #[test]
    fn other_findings_and_failed_checks_go_to_one_general_part_with_all_touches() {
        let first = [part(0, &["src/a/"]), part(1, &["src/b/"])];
        let parts = fix_parts(
            &team(),
            &first,
            &[finding(Some("src/a/x.rs")), finding(None)],
            true,
            Some("lint failed"),
            2,
        );
        assert_eq!(parts.len(), 2);
        let general = &parts[1];
        assert_eq!(general.position, 2);
        assert_eq!(general.touches, ["src/a/", "src/b/"]);
        assert!(general.brief.contains("lint failed"));
    }
}
