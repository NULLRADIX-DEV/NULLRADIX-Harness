use std::collections::HashSet;

use super::review::ReviewFinding;
use super::split::SPLIT_PARTS_MAX;
use crate::areas_overlap;

/// Most fix parts of a round: one per part and one general fix, so positions 0-8.
pub const FIX_PARTS_MAX: usize = SPLIT_PARTS_MAX + 1;

/// A part of the team as routing sees it.
#[derive(Debug, Clone, Copy)]
pub struct RoutePart<'a> {
    pub position: usize,
    pub touches: &'a [String],
}

/// Findings for the builder that fixes one part; indexes into the findings given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartFixes {
    pub position: usize,
    pub findings: Vec<usize>,
}

/// What the one fix part gets: findings no part owns and failed checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneralFix {
    pub findings: Vec<usize>,
    pub checks_failed: bool,
    /// The whole union of the touches of all parts, so the part clashes with every part fix.
    pub touches: Vec<String>,
}

/// Who fixes what in the next round.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FixRouting {
    pub parts: Vec<PartFixes>,
    pub general: Option<GeneralFix>,
}

/// The part whose touches meet the path, the earliest one.
fn owner(parts: &[RoutePart<'_>], path: &str) -> Option<usize> {
    parts
        .iter()
        .filter(|part| areas_overlap(&[path], part.touches))
        .map(|part| part.position)
        .min()
}

fn union_of(parts: &[RoutePart<'_>]) -> Vec<String> {
    let mut seen = HashSet::new();
    parts
        .iter()
        .flat_map(|part| part.touches)
        .filter(|path| seen.insert(path.as_str()))
        .cloned()
        .collect()
}

/// Sends each blocking finding to the part that owns its path, the rest to one fix part.
#[must_use]
pub fn route_findings(
    parts: &[RoutePart<'_>],
    findings: &[ReviewFinding],
    checks_failed: bool,
) -> FixRouting {
    let mut routing = FixRouting::default();
    let mut general = Vec::new();
    for (index, finding) in findings.iter().enumerate() {
        if !finding.severity.blocks() {
            continue;
        }
        let Some(position) = finding.path.as_deref().and_then(|path| owner(parts, path)) else {
            general.push(index);
            continue;
        };
        match routing
            .parts
            .iter_mut()
            .find(|fixes| fixes.position == position)
        {
            Some(fixes) => fixes.findings.push(index),
            None => routing.parts.push(PartFixes {
                position,
                findings: vec![index],
            }),
        }
    }
    routing.parts.sort_by_key(|fixes| fixes.position);
    if checks_failed || !general.is_empty() {
        routing.general = Some(GeneralFix {
            findings: general,
            checks_failed,
            touches: union_of(parts),
        });
    }
    routing
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::team::FindingSeverity;

    fn finding(severity: FindingSeverity, path: Option<&str>) -> ReviewFinding {
        ReviewFinding {
            severity,
            path: path.map(str::to_owned),
            line: None,
            text: String::from("text"),
        }
    }

    fn paths(touches: &[&str]) -> Vec<String> {
        touches.iter().map(|path| (*path).to_owned()).collect()
    }

    struct Team {
        touches: Vec<Vec<String>>,
    }

    impl Team {
        fn new(touches: &[&[&str]]) -> Self {
            Self {
                touches: touches.iter().map(|one| paths(one)).collect(),
            }
        }

        fn route(&self, findings: &[ReviewFinding], checks_failed: bool) -> FixRouting {
            let parts: Vec<RoutePart<'_>> = self
                .touches
                .iter()
                .enumerate()
                .map(|(position, touches)| RoutePart { position, touches })
                .collect();
            route_findings(&parts, findings, checks_failed)
        }
    }

    #[test]
    fn a_finding_goes_to_the_part_whose_touches_hold_its_path() {
        let team = Team::new(&[&["src/api"], &["web/src"], &["docs"]]);
        let findings = [
            finding(FindingSeverity::Must, Some("web/src/App.tsx")),
            finding(FindingSeverity::Should, Some("src\\api\\route.rs")),
            finding(FindingSeverity::Must, Some("web/src/Other.tsx")),
        ];
        let routing = team.route(&findings, false);
        assert_eq!(
            routing.parts,
            [
                PartFixes {
                    position: 0,
                    findings: vec![1]
                },
                PartFixes {
                    position: 1,
                    findings: vec![0, 2]
                },
            ]
        );
        assert_eq!(routing.general, None);
    }

    #[test]
    fn findings_without_an_owner_and_failed_checks_go_to_one_fix_part() {
        let team = Team::new(&[&["src/api"], &["web/src", "src/api"]]);
        let findings = [
            finding(FindingSeverity::Must, None),
            finding(FindingSeverity::Must, Some("Cargo.toml")),
            finding(FindingSeverity::Should, Some("src/api/a.rs")),
        ];
        let routing = team.route(&findings, true);
        let general = routing.general.unwrap();
        assert_eq!(general.findings, [0, 1]);
        assert!(general.checks_failed);
        assert_eq!(general.touches, ["src/api", "web/src"]);
        assert_eq!(
            routing.parts,
            [PartFixes {
                position: 0,
                findings: vec![2]
            }]
        );
    }

    #[test]
    fn failed_checks_alone_make_a_fix_part_and_nits_never_route() {
        let team = Team::new(&[&["src"]]);
        let nits = [finding(FindingSeverity::Nit, Some("src/a.rs"))];
        assert_eq!(team.route(&nits, false), FixRouting::default());
        let routing = team.route(&nits, true);
        assert_eq!(routing.parts, []);
        let general = routing.general.unwrap();
        assert_eq!((general.findings.len(), general.checks_failed), (0, true));
    }

    #[test]
    fn a_path_in_two_parts_goes_to_the_earlier_one() {
        let team = Team::new(&[&["web"], &["src"], &["src/a"]]);
        let routing = team.route(&[finding(FindingSeverity::Must, Some("src/a/x.rs"))], false);
        assert_eq!(
            routing.parts,
            [PartFixes {
                position: 1,
                findings: vec![0]
            }]
        );
    }

    #[test]
    fn the_general_fix_keeps_the_whole_union_and_never_runs_beside_a_part_fix() {
        use crate::team::{SchedulePart, TeamPartState, parts_to_start};
        let one: Vec<String> = (0..50).map(|n| format!("a/{n}")).collect();
        let two: Vec<String> = (0..50).map(|n| format!("b/{n}")).collect();
        let team = Team {
            touches: vec![one.clone(), two],
        };
        let findings = [
            finding(FindingSeverity::Must, Some("a/7/x.rs")),
            finding(FindingSeverity::Must, None),
        ];
        let routing = team.route(&findings, false);
        let general = routing.general.unwrap();
        assert_eq!(general.touches.len(), 100);
        let fix = [
            SchedulePart {
                position: 0,
                state: TeamPartState::Waiting,
                touches: &one,
            },
            SchedulePart {
                position: 1,
                state: TeamPartState::Waiting,
                touches: &general.touches,
            },
        ];
        assert_eq!(parts_to_start(&fix, 4), [0]);
    }

    #[test]
    fn a_round_has_at_most_one_fix_part_per_part_plus_the_general_one() {
        let touches: Vec<Vec<String>> = (0..8).map(|n| paths(&[&format!("p{n}")])).collect();
        let team = Team { touches };
        let mut findings: Vec<ReviewFinding> = (0..8)
            .map(|n| finding(FindingSeverity::Must, Some(&format!("p{n}/f.rs"))))
            .collect();
        findings.push(finding(FindingSeverity::Should, None));
        let routing = team.route(&findings, true);
        assert_eq!(routing.parts.len() + 1, FIX_PARTS_MAX);
        assert_eq!(FIX_PARTS_MAX, 9);
    }
}
