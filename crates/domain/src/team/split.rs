use super::problem::FieldProblem;
use crate::{AREA_MAX, RuleError, normalize_areas, optional_text, required_text, utf16_prefix};

/// Most parts one split holds.
pub const SPLIT_PARTS_MAX: usize = 8;
pub const PART_TITLE_MAX: usize = 200;
pub const PART_BRIEF_MAX: usize = 8000;
/// Most paths one part names.
pub const PART_TOUCHES_MAX: usize = 50;

/// One part of the split as the orchestrator typed it; none is a missing field.
#[derive(Debug, Clone, Default)]
pub struct PartFields<'a> {
    pub title: Option<&'a str>,
    pub brief: Option<&'a str>,
    pub touches: Vec<&'a str>,
}

/// One checked part of the work of a team.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamPart {
    pub title: String,
    pub brief: String,
    pub touches: Vec<String>,
}

/// Why a split is refused whole; the orchestrator may send a better one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SplitError {
    #[error("the split has no parts")]
    NoParts,
    #[error("the split has {0} parts, at most {SPLIT_PARTS_MAX}")]
    TooManyParts(usize),
    /// `position` counts from 0.
    #[error("part {}: the {field} {problem}", .position + 1)]
    Part {
        position: usize,
        field: &'static str,
        problem: FieldProblem,
    },
}

/// The checked parts; one broken part refuses the whole split.
pub fn read_split(parts: &[PartFields<'_>]) -> Result<Vec<TeamPart>, SplitError> {
    if parts.is_empty() {
        return Err(SplitError::NoParts);
    }
    if parts.len() > SPLIT_PARTS_MAX {
        return Err(SplitError::TooManyParts(parts.len()));
    }
    parts
        .iter()
        .enumerate()
        .map(|(position, part)| {
            read_part(part).map_err(|(field, problem)| SplitError::Part {
                position,
                field,
                problem,
            })
        })
        .collect()
}

type PartError = (&'static str, FieldProblem);

fn read_part(part: &PartFields<'_>) -> Result<TeamPart, PartError> {
    let title = required_text(part.title.unwrap_or_default(), PART_TITLE_MAX)
        .map_err(|error| ("title", error.into()))?;
    let brief = optional_text(part.brief.unwrap_or_default(), PART_BRIEF_MAX)
        .map_err(|error| ("brief", error.into()))?;
    Ok(TeamPart {
        title: title.to_owned(),
        brief: brief.unwrap_or_default().to_owned(),
        touches: read_touches(&part.touches)?,
    })
}

/// Trimmed paths without blanks or repeats, one to `PART_TOUCHES_MAX`.
fn read_touches(touches: &[&str]) -> Result<Vec<String>, PartError> {
    let too_many = ("touches", FieldProblem::TooMany(PART_TOUCHES_MAX));
    // the list is cut before any work on it
    if touches.len() > PART_TOUCHES_MAX * 2 {
        return Err(too_many);
    }
    let paths = normalize_areas("touches", touches).map_err(|error| match error {
        RuleError::AreaTooLong { .. } => ("touches", FieldProblem::TooLong(AREA_MAX)),
        _ => too_many,
    })?;
    let mut unique: Vec<String> = Vec::new();
    for path in paths {
        let path = clean_touch(&path).map_err(|problem| ("touches", problem))?;
        if !unique.contains(&path) {
            unique.push(path);
        }
    }
    match unique.len() {
        0 => Err(("touches", FieldProblem::Empty)),
        count if count > PART_TOUCHES_MAX => Err(too_many),
        _ => Ok(unique),
    }
}

/// A relative path in the form the overlap check reads; anything it cannot compare is refused.
fn clean_touch(path: &str) -> Result<String, FieldProblem> {
    let slashed = path.replace('\\', "/");
    let plain = slashed.strip_prefix("./").unwrap_or(&slashed);
    let plain = plain.trim_end_matches('/');
    if plain.is_empty() || plain == "." {
        return Err(FieldProblem::Invalid("names the whole repository"));
    }
    let drive = plain.as_bytes().get(1) == Some(&b':');
    if plain.starts_with('/') || drive {
        return Err(FieldProblem::Invalid("has an absolute path"));
    }
    if plain.contains(['*', '?', '[']) {
        return Err(FieldProblem::Invalid("has glob characters"));
    }
    if plain.split('/').any(|part| matches!(part, "" | "." | "..")) {
        return Err(FieldProblem::Invalid("has an empty, . or .. segment"));
    }
    Ok(plain.to_owned())
}

/// The one part a team falls back on: the ticket's own touches, cut to the limits.
#[must_use]
pub fn fallback_part(title: &str, brief: &str, touches: &[String]) -> TeamPart {
    TeamPart {
        title: utf16_prefix(title.trim(), PART_TITLE_MAX),
        brief: utf16_prefix(brief.trim(), PART_BRIEF_MAX),
        touches: touches.iter().take(PART_TOUCHES_MAX).cloned().collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part<'a>(title: &'a str, touches: &[&'a str]) -> PartFields<'a> {
        PartFields {
            title: Some(title),
            brief: Some("Do it."),
            touches: touches.to_vec(),
        }
    }

    fn parts(count: usize) -> Vec<PartFields<'static>> {
        (0..count).map(|_| part("Part", &["src/a"])).collect()
    }

    #[test]
    fn a_split_keeps_one_to_eight_parts_in_order() {
        let one = read_split(&[part(" First ", &[" src/a ", "src/a", "", "src/b"])]).unwrap();
        assert_eq!(one[0].title, "First");
        assert_eq!(one[0].touches, ["src/a", "src/b"]);
        assert_eq!(one[0].brief, "Do it.");
        assert_eq!(read_split(&parts(8)).unwrap().len(), 8);
        assert_eq!(read_split(&[]), Err(SplitError::NoParts));
        assert_eq!(read_split(&parts(9)), Err(SplitError::TooManyParts(9)));
    }

    #[test]
    fn an_untitled_part_refuses_the_whole_split() {
        let mut split = parts(3);
        split[1].title = Some("  ");
        let error = read_split(&split).unwrap_err();
        assert_eq!(
            error,
            SplitError::Part {
                position: 1,
                field: "title",
                problem: FieldProblem::Empty
            }
        );
        assert_eq!(error.to_string(), "part 2: the title is empty");
        split[1].title = None;
        assert!(read_split(&split).is_err());
    }

    #[test]
    fn title_brief_and_touches_have_bounds() {
        let long = "x".repeat(PART_TITLE_MAX + 1);
        assert!(read_split(&[part(&long, &["a"])]).is_err());
        assert!(read_split(&[part(&long[..PART_TITLE_MAX], &["a"])]).is_ok());
        let brief = "b".repeat(PART_BRIEF_MAX + 1);
        let mut over = part("T", &["a"]);
        over.brief = Some(&brief);
        assert!(read_split(&[over.clone()]).is_err());
        over.brief = Some(&brief[..PART_BRIEF_MAX]);
        assert!(read_split(&[over]).is_ok());
        let paths: Vec<String> = (0..=PART_TOUCHES_MAX).map(|n| format!("src/{n}")).collect();
        let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
        assert!(read_split(&[part("T", &refs[..PART_TOUCHES_MAX])]).is_ok());
        assert_eq!(
            read_split(&[part("T", &refs)]),
            Err(SplitError::Part {
                position: 0,
                field: "touches",
                problem: FieldProblem::TooMany(PART_TOUCHES_MAX)
            })
        );
    }

    #[test]
    fn touches_are_required_and_huge_lists_are_refused_early() {
        assert_eq!(
            read_split(&[part("T", &[" ", ""])]),
            Err(SplitError::Part {
                position: 0,
                field: "touches",
                problem: FieldProblem::Empty
            })
        );
        let many = vec!["a"; 5000];
        assert!(read_split(&[part("T", &many)]).is_err());
        let long = "p".repeat(AREA_MAX + 1);
        assert!(read_split(&[part("T", &[&long])]).is_err());
    }

    #[test]
    fn touches_that_defeat_the_overlap_check_are_refused() {
        let refused = |touch: &str| {
            let split = read_split(&[part("T", &["src/a", touch])]);
            matches!(
                split,
                Err(SplitError::Part {
                    field: "touches",
                    problem: FieldProblem::Invalid(_),
                    ..
                })
            )
        };
        for whole in ["/", "./", ".", "./.", ".\\", "//"] {
            assert!(refused(whole), "{whole}");
        }
        for glob in ["src/*", "src/a?.rs", "src/[ab]", "**/x"] {
            assert!(refused(glob), "{glob}");
        }
        for dots in ["..", "../x", "src/../x", "src\\..\\x", "src/./a", "src//a"] {
            assert!(refused(dots), "{dots}");
        }
        for absolute in ["/etc/x", "C:/x", "C:\\x"] {
            assert!(refused(absolute), "{absolute}");
        }
    }

    #[test]
    fn touches_are_kept_in_the_form_the_overlap_check_reads() {
        let split = read_split(&[part("T", &["./src/", "src\\a", "docs/a.md", "src"])]).unwrap();
        assert_eq!(split[0].touches, ["src", "src/a", "docs/a.md"]);
    }

    #[test]
    fn the_fallback_part_carries_the_ticket_touches_within_the_limits() {
        let touches: Vec<String> = (0..60).map(|n| format!("src/{n}")).collect();
        let part = fallback_part(&"t".repeat(300), "  brief ", &touches);
        assert_eq!(part.title.len(), PART_TITLE_MAX);
        assert_eq!(part.brief, "brief");
        assert_eq!(part.touches.len(), PART_TOUCHES_MAX);
        assert_eq!(fallback_part("T", "", &[]).touches, Vec::<String>::new());
    }
}
