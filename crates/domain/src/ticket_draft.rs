//! Tickets from text: the prompt, the rules for the drafts of a model answer, and their order.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet};

use crate::cycles::{Link, break_cycles};
use crate::{
    LABEL_MAX, STEP_MAX, TITLE_MAX, TextError, normalize_labels, required_text, utf16_len,
};

/// Drafts kept from one answer.
pub const DRAFTS_MAX: usize = 15;
pub const DRAFT_STEPS_MAX: usize = 30;
/// The description of a person, in UTF-16 units after trimming.
pub const DRAFT_TEXT_MAX: usize = 32768;
/// The answer of the model, in bytes.
pub const DRAFT_ANSWER_MAX: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DraftError {
    #[error("the text {0}")]
    Text(TextError),
    #[error("the answer has more than {DRAFT_ANSWER_MAX} bytes")]
    AnswerTooLarge,
    #[error("the answer holds no list of tickets")]
    AnswerNotArray,
    #[error("the dependencies of the drafts run in a circle")]
    Cycle,
    #[error("draft {} depends on draft {}, which does not exist", .draft + 1, .depends_on + 1)]
    UnknownDependency { draft: usize, depends_on: usize },
}

/// One ticket the model suggested; `depends_on` holds 0-based positions in the draft list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketDraft {
    pub title: String,
    pub description: Option<String>,
    pub acceptance: Option<String>,
    pub steps: Vec<String>,
    pub labels: Vec<String>,
    pub depends_on: Vec<usize>,
}

/// Something left out of an answer; numbers in the reason count from 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DroppedDraft {
    /// 0-based position in the answer, also for a note on a kept draft.
    pub index: usize,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftSet {
    pub drafts: Vec<TicketDraft>,
    pub dropped: Vec<DroppedDraft>,
}

/// The prompt of a draft run; the person's text sits between the fences.
#[must_use]
pub fn prompt(board: &str, project_key: &str, text: &str) -> String {
    format!(
        r#"You turn a rough description into tickets for the board "{board}" of project {project_key}.
- Split the work into small tickets that can each be built and reviewed on their own; prefer a few good tickets over many thin ones.
- Cover everything the description asks for and invent nothing it does not ask for.
- At most {DRAFTS_MAX} tickets.
- Each ticket is a JSON object: "title" (short, imperative, at most 120 characters), "description" (what and why, Markdown), "acceptance" (acceptance criteria as a Markdown list of checkable statements), "steps" (optional list of short work steps), "labels" (optional list of short labels), "dependsOn" (0-based indexes of tickets in this answer that must be done first; no cycles).
- Write the tickets in the language of the description.
- Use no tools. Answer with the JSON array only, nothing before or after it.

Description:
<<<
{text}
>>>"#
    )
}

/// The description of a person without surrounding whitespace; empty or too long text is refused.
pub fn draft_text(text: &str) -> Result<String, DraftError> {
    required_text(text, DRAFT_TEXT_MAX)
        .map(str::to_owned)
        .map_err(DraftError::Text)
}

/// The fields of one item of the answer, typed by the caller; none is a missing or null field.
#[derive(Debug, Clone, Default)]
pub struct DraftFields<'a> {
    pub title: Option<&'a str>,
    pub description: Option<&'a str>,
    pub acceptance: Option<&'a str>,
    pub steps: Vec<&'a str>,
    pub labels: Vec<&'a str>,
    /// Positions in the answer; none for an entry that is no position.
    pub depends_on: Vec<Option<usize>>,
}

/// One item of the answer that passed its field rules; its dependencies are not resolved yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadDraft {
    draft: TicketDraft,
    depends_on: Vec<Option<usize>>,
    notes: Vec<String>,
}

/// Applies the field rules to one item; the error is the reason the item is dropped.
pub fn read_draft(fields: &DraftFields<'_>) -> Result<ReadDraft, String> {
    let title = fields
        .title
        .ok_or_else(|| String::from("the title is missing"))
        .and_then(|title| {
            required_text(title, TITLE_MAX)
                .map(str::to_owned)
                .map_err(|error| match error {
                    TextError::Empty => String::from("the title is missing"),
                    TextError::TooLong(max) => format!("the title has more than {max} characters"),
                })
        })?;
    let (steps, long_steps, extra_steps) = read_steps(&fields.steps);
    let (labels, bad_labels) = read_labels(&fields.labels);
    let notes = [
        count_note(&format!("steps over {STEP_MAX} characters"), long_steps),
        count_note(&format!("steps beyond {DRAFT_STEPS_MAX}"), extra_steps),
        count_note(&format!("labels over {LABEL_MAX} characters"), bad_labels),
    ]
    .into_iter()
    .flatten()
    .collect();
    Ok(ReadDraft {
        draft: TicketDraft {
            title,
            description: filled(fields.description),
            acceptance: filled(fields.acceptance),
            steps,
            labels,
            depends_on: Vec::new(),
        },
        depends_on: fields.depends_on.clone(),
        notes,
    })
}

/// The drafts of an answer of `total` items: dependencies resolved, cycles closed.
#[must_use]
pub fn assemble(items: Vec<Result<ReadDraft, String>>, total: usize) -> DraftSet {
    let kept = items.len().min(DRAFTS_MAX);
    let mut drafts = Vec::new();
    let mut dependencies = Vec::new();
    let mut dropped = Vec::new();
    // the draft each answer position became, and the answer position of each draft
    let mut positions: Vec<Option<usize>> = vec![None; kept];
    let mut origins = Vec::new();
    for (index, item) in items.into_iter().take(kept).enumerate() {
        match item {
            Ok(read) => {
                positions[index] = Some(drafts.len());
                origins.push(index);
                dropped.extend(
                    read.notes
                        .into_iter()
                        .map(|reason| DroppedDraft { index, reason }),
                );
                drafts.push(read.draft);
                dependencies.push(read.depends_on);
            }
            Err(reason) => dropped.push(DroppedDraft { index, reason }),
        }
    }
    if total > kept {
        dropped.push(DroppedDraft {
            index: kept,
            reason: overflow_reason(kept, total),
        });
    }
    link(
        &mut drafts,
        &dependencies,
        &positions,
        &origins,
        &mut dropped,
    );
    close_cycles(&mut drafts, &origins, &mut dropped);
    DraftSet { drafts, dropped }
}

/// The drafts in the order they can be created: dependencies first, otherwise by position.
pub fn creation_order(drafts: &[TicketDraft]) -> Result<Vec<usize>, DraftError> {
    let mut waiting = vec![0_usize; drafts.len()];
    let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); drafts.len()];
    for (draft, entry) in drafts.iter().enumerate() {
        for &depends_on in &entry.depends_on {
            if depends_on >= drafts.len() {
                return Err(DraftError::UnknownDependency { draft, depends_on });
            }
            // a repeated entry counts and is released as often as it appears
            dependents[depends_on].push(draft);
            waiting[draft] += 1;
        }
    }
    let mut ready: BinaryHeap<Reverse<usize>> = waiting
        .iter()
        .enumerate()
        .filter(|(_, count)| **count == 0)
        .map(|(draft, _)| Reverse(draft))
        .collect();
    let mut order = Vec::with_capacity(drafts.len());
    while let Some(Reverse(draft)) = ready.pop() {
        order.push(draft);
        for &dependent in &dependents[draft] {
            waiting[dependent] -= 1;
            if waiting[dependent] == 0 {
                ready.push(Reverse(dependent));
            }
        }
    }
    if order.len() == drafts.len() {
        Ok(order)
    } else {
        Err(DraftError::Cycle)
    }
}

fn overflow_reason(kept: usize, total: usize) -> String {
    if total == kept + 1 {
        format!("ticket #{total} left out, at most {DRAFTS_MAX} are kept")
    } else {
        format!(
            "tickets #{} to #{total} left out, at most {DRAFTS_MAX} are kept",
            kept + 1
        )
    }
}

fn count_note(what: &str, count: usize) -> Option<String> {
    (count > 0).then(|| format!("{what} left out: {count}"))
}

/// Blank text is none; the length is bounded by the answer.
fn filled(text: Option<&str>) -> Option<String> {
    text.map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// The steps kept, then how many were too long and how many came beyond the last one allowed.
fn read_steps(texts: &[&str]) -> (Vec<String>, usize, usize) {
    let mut steps = Vec::new();
    let (mut long, mut extra) = (0, 0);
    for step in texts
        .iter()
        .map(|text| text.trim())
        .filter(|text| !text.is_empty())
    {
        if utf16_len(step) > STEP_MAX {
            long += 1;
        } else if steps.len() == DRAFT_STEPS_MAX {
            extra += 1;
        } else {
            steps.push(step.to_owned());
        }
    }
    (steps, long, extra)
}

/// The labels kept, then how many were refused.
fn read_labels(texts: &[&str]) -> (Vec<String>, usize) {
    let mut labels = Vec::new();
    let mut seen = HashSet::new();
    let mut refused = 0;
    for text in texts
        .iter()
        .map(|text| text.trim())
        .filter(|text| !text.is_empty())
    {
        match normalize_labels(&[text]) {
            Ok(parts) => {
                for part in parts {
                    if seen.insert(part.to_lowercase()) {
                        labels.push(part);
                    }
                }
            }
            Err(_) => refused += 1,
        }
    }
    (labels, refused)
}

/// Turns positions in the answer into positions in the draft list; the rest is left out.
fn link(
    drafts: &mut [TicketDraft],
    dependencies: &[Vec<Option<usize>>],
    positions: &[Option<usize>],
    origins: &[usize],
    dropped: &mut Vec<DroppedDraft>,
) {
    for (at, (draft, entries)) in drafts.iter_mut().zip(dependencies).enumerate() {
        let mut seen = HashSet::new();
        let (mut unknown, mut itself, mut repeated) = (0, 0, 0);
        for entry in entries {
            let target = entry.and_then(|index| positions.get(index).copied().flatten());
            match target {
                None => unknown += 1,
                Some(target) if target == at => itself += 1,
                Some(target) if !seen.insert(target) => repeated += 1,
                Some(target) => draft.depends_on.push(target),
            }
        }
        let notes = [
            (unknown > 0).then(|| {
                format!("dependencies on a ticket left out or not in the answer: {unknown}")
            }),
            count_note("dependencies on the ticket itself", itself),
            count_note("repeated dependencies", repeated),
        ];
        dropped.extend(notes.into_iter().flatten().map(|reason| DroppedDraft {
            index: origins[at],
            reason,
        }));
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Edge {
    from: usize,
    to: usize,
}

impl Link for Edge {
    type Node = usize;

    fn source(&self) -> &usize {
        &self.from
    }

    fn target(&self) -> &usize {
        &self.to
    }
}

/// Removes the dependencies that close a cycle and says which.
fn close_cycles(drafts: &mut [TicketDraft], origins: &[usize], dropped: &mut Vec<DroppedDraft>) {
    let nodes: Vec<usize> = (0..drafts.len()).collect();
    let edges = drafts
        .iter()
        .enumerate()
        .flat_map(|(from, draft)| {
            draft
                .depends_on
                .iter()
                .map(move |to| Edge { from, to: *to })
        })
        .collect();
    let (_, cut) = break_cycles(&nodes, edges);
    for edge in cut {
        drafts[edge.from].depends_on.retain(|to| *to != edge.to);
        dropped.push(DroppedDraft {
            index: origins[edge.from],
            reason: format!("dependency on #{} closed a cycle", origins[edge.to] + 1),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LABEL_MAX;

    fn fields(title: &str) -> DraftFields<'_> {
        DraftFields {
            title: Some(title),
            ..DraftFields::default()
        }
    }

    fn depending<'a>(title: &'a str, depends_on: &[usize]) -> DraftFields<'a> {
        DraftFields {
            depends_on: depends_on.iter().map(|index| Some(*index)).collect(),
            ..fields(title)
        }
    }

    fn set(items: &[DraftFields<'_>]) -> DraftSet {
        assemble(items.iter().map(read_draft).collect(), items.len())
    }

    fn titles(set: &DraftSet) -> Vec<&str> {
        set.drafts
            .iter()
            .map(|draft| draft.title.as_str())
            .collect()
    }

    fn reasons(set: &DraftSet) -> Vec<(usize, &str)> {
        set.dropped
            .iter()
            .map(|dropped| (dropped.index, dropped.reason.as_str()))
            .collect()
    }

    fn draft(depends_on: &[usize]) -> TicketDraft {
        TicketDraft {
            title: String::from("t"),
            description: None,
            acceptance: None,
            steps: Vec::new(),
            labels: Vec::new(),
            depends_on: depends_on.to_vec(),
        }
    }

    #[test]
    fn the_prompt_is_the_fixed_text_with_board_project_and_description() {
        let expected = [
            "You turn a rough description into tickets for the board \"Main\" of project ARC.",
            "- Split the work into small tickets that can each be built and reviewed on their own; prefer a few good tickets over many thin ones.",
            "- Cover everything the description asks for and invent nothing it does not ask for.",
            "- At most 15 tickets.",
            "- Each ticket is a JSON object: \"title\" (short, imperative, at most 120 characters), \"description\" (what and why, Markdown), \"acceptance\" (acceptance criteria as a Markdown list of checkable statements), \"steps\" (optional list of short work steps), \"labels\" (optional list of short labels), \"dependsOn\" (0-based indexes of tickets in this answer that must be done first; no cycles).",
            "- Write the tickets in the language of the description.",
            "- Use no tools. Answer with the JSON array only, nothing before or after it.",
            "",
            "Description:",
            "<<<",
            "Build a {thing}",
            "with two lines",
            ">>>",
        ]
        .join("\n");
        assert_eq!(
            prompt("Main", "ARC", "Build a {thing}\nwith two lines"),
            expected
        );
    }

    #[test]
    fn the_text_is_trimmed_and_must_be_filled_and_short() {
        assert_eq!(draft_text("  build it \n").as_deref(), Ok("build it"));
        assert_eq!(draft_text(" \n\t"), Err(DraftError::Text(TextError::Empty)));
        assert!(draft_text(&"x".repeat(DRAFT_TEXT_MAX)).is_ok());
        assert_eq!(
            draft_text(&"x".repeat(DRAFT_TEXT_MAX + 1)),
            Err(DraftError::Text(TextError::TooLong(DRAFT_TEXT_MAX)))
        );
        // padding does not count
        let padded = format!("  {}  ", "x".repeat(DRAFT_TEXT_MAX));
        assert!(draft_text(&padded).is_ok());
    }

    #[test]
    fn a_title_is_required_trimmed_and_capped_in_utf16_units() {
        let missing = DraftFields::default();
        assert_eq!(read_draft(&missing).unwrap_err(), "the title is missing");
        assert_eq!(
            read_draft(&fields("  \n")).unwrap_err(),
            "the title is missing"
        );
        let over = "x".repeat(TITLE_MAX + 1);
        assert_eq!(
            read_draft(&fields(&over)).unwrap_err(),
            "the title has more than 400 characters"
        );
        let wide = "\u{1f600}".repeat(TITLE_MAX / 2 + 1);
        assert!(read_draft(&fields(&wide)).is_err());
        let at_cap = format!(" {} ", "x".repeat(TITLE_MAX));
        assert_eq!(set(&[fields(&at_cap)]).drafts[0].title.len(), TITLE_MAX);
    }

    #[test]
    fn text_fields_are_trimmed_and_blank_ones_are_none() {
        let set = set(&[
            DraftFields {
                description: Some("\n why \n"),
                acceptance: Some(" - ok "),
                steps: vec!["  one  ", "  ", ""],
                ..fields("  A  ")
            },
            DraftFields {
                description: Some("  "),
                ..fields("B")
            },
        ]);
        assert_eq!(set.dropped, Vec::new());
        let first = &set.drafts[0];
        assert_eq!(first.title, "A");
        assert_eq!(first.description.as_deref(), Some("why"));
        assert_eq!(first.acceptance.as_deref(), Some("- ok"));
        assert_eq!(first.steps, ["one"]);
        assert_eq!(set.drafts[1].description, None);
        assert_eq!(set.drafts[1].acceptance, None);
    }

    #[test]
    fn steps_beyond_thirty_are_cut_and_reported() {
        let texts: Vec<String> = (1..=DRAFT_STEPS_MAX + 2).map(|n| format!("S{n}")).collect();
        let steps = texts.iter().map(String::as_str).collect();
        let set = set(&[DraftFields {
            steps,
            ..fields("A")
        }]);
        assert_eq!(set.drafts[0].steps.len(), DRAFT_STEPS_MAX);
        assert_eq!(set.drafts[0].steps.last().map(String::as_str), Some("S30"));
        assert_eq!(reasons(&set), [(0, "steps beyond 30 left out: 2")]);

        let steps = texts[..DRAFT_STEPS_MAX]
            .iter()
            .map(String::as_str)
            .collect();
        let exact = self::set(&[DraftFields {
            steps,
            ..fields("A")
        }]);
        assert_eq!(exact.dropped, Vec::new());
    }

    #[test]
    fn a_step_over_the_cap_is_left_out_of_its_draft_only() {
        let long = "x".repeat(STEP_MAX + 1);
        let at_cap = "x".repeat(STEP_MAX);
        let set = set(&[DraftFields {
            steps: vec!["ok", &long, &at_cap],
            ..fields("A")
        }]);
        assert_eq!(set.drafts[0].steps.len(), 2);
        assert_eq!(set.drafts[0].steps[0], "ok");
        assert_eq!(
            reasons(&set),
            [(0, "steps over 1000 characters left out: 1")]
        );
    }

    #[test]
    fn an_invalid_label_is_dropped_and_the_others_are_normalized() {
        let long = "x".repeat(LABEL_MAX + 1);
        let at_cap = "x".repeat(LABEL_MAX);
        let set = set(&[DraftFields {
            labels: vec!["Backend", &long, "backend", "api, ui", &at_cap],
            ..fields("A")
        }]);
        assert_eq!(set.drafts[0].labels, ["Backend", "api", "ui", &at_cap]);
        assert_eq!(
            reasons(&set),
            [(0, "labels over 100 characters left out: 1")]
        );
    }

    #[test]
    fn only_the_first_fifteen_items_are_kept_and_the_rest_reported_once() {
        let names: Vec<String> = (1..=20).map(|n| format!("T{n}")).collect();
        let items: Vec<DraftFields<'_>> = names.iter().map(|name| fields(name)).collect();
        // the caller reads only the first fifteen
        let set = assemble(items[..15].iter().map(read_draft).collect(), 16);
        assert_eq!(set.drafts.len(), DRAFTS_MAX);
        assert_eq!(
            reasons(&set),
            [(15, "ticket #16 left out, at most 15 are kept")]
        );
        let set = assemble(items[..15].iter().map(read_draft).collect(), 20);
        assert_eq!(
            reasons(&set),
            [(15, "tickets #16 to #20 left out, at most 15 are kept")]
        );
        // items handed over beyond the cap are not kept either
        let set = assemble(items[..16].iter().map(read_draft).collect(), 16);
        assert_eq!(set.drafts.len(), DRAFTS_MAX);
        assert_eq!(
            reasons(&set),
            [(15, "ticket #16 left out, at most 15 are kept")]
        );
        assert_eq!(self::set(&items[..15]).dropped, Vec::new());
    }

    #[test]
    fn a_dropped_item_is_reported_at_its_position_in_the_answer() {
        let set = set(&[fields("A"), DraftFields::default(), fields("C")]);
        assert_eq!(titles(&set), ["A", "C"]);
        assert_eq!(reasons(&set), [(1, "the title is missing")]);
    }

    #[test]
    fn every_entry_is_reported_at_its_position_in_the_answer() {
        let texts: Vec<String> = (1..=DRAFT_STEPS_MAX + 1).map(|n| format!("S{n}")).collect();
        let set = set(&[
            DraftFields::default(),
            DraftFields {
                steps: texts.iter().map(String::as_str).collect(),
                ..fields("B")
            },
        ]);
        assert_eq!(titles(&set), ["B"]);
        assert_eq!(
            reasons(&set),
            [
                (0, "the title is missing"),
                (1, "steps beyond 30 left out: 1")
            ]
        );
    }

    #[test]
    fn dependency_notes_use_the_answer_position_after_a_dropped_item() {
        let set = set(&[
            DraftFields::default(),
            fields("B"),
            DraftFields {
                depends_on: vec![Some(2), Some(0), Some(1), Some(1)],
                ..fields("C")
            },
        ]);
        assert_eq!(set.drafts[1].depends_on, [0]);
        assert_eq!(
            reasons(&set),
            [
                (0, "the title is missing"),
                (
                    2,
                    "dependencies on a ticket left out or not in the answer: 1"
                ),
                (2, "dependencies on the ticket itself left out: 1"),
                (2, "repeated dependencies left out: 1"),
            ]
        );
    }

    #[test]
    fn dependencies_follow_their_tickets_when_an_item_is_dropped() {
        let set = set(&[
            fields("A"),
            DraftFields::default(),
            depending("C", &[0]),
            depending("D", &[2, 0]),
        ]);
        assert_eq!(titles(&set), ["A", "C", "D"]);
        assert_eq!(set.drafts[1].depends_on, [0]);
        assert_eq!(set.drafts[2].depends_on, [1, 0]);

        let set = self::set(&[DraftFields::default(), fields("B"), depending("C", &[0, 1])]);
        assert_eq!(set.drafts[1].depends_on, [0]);
        assert_eq!(
            reasons(&set),
            [
                (0, "the title is missing"),
                (
                    2,
                    "dependencies on a ticket left out or not in the answer: 1"
                ),
            ]
        );
    }

    #[test]
    fn self_unknown_and_repeated_dependencies_are_removed_and_counted() {
        let set = set(&[
            fields("A"),
            DraftFields {
                depends_on: vec![Some(1), Some(7), None, None, Some(0), Some(0), Some(0)],
                ..fields("B")
            },
        ]);
        assert_eq!(set.drafts[1].depends_on, [0]);
        assert_eq!(
            reasons(&set),
            [
                (
                    1,
                    "dependencies on a ticket left out or not in the answer: 3"
                ),
                (1, "dependencies on the ticket itself left out: 1"),
                (1, "repeated dependencies left out: 2"),
            ]
        );
    }

    #[test]
    fn a_dependency_on_an_item_beyond_the_cap_is_unknown() {
        let names: Vec<String> = (1..=16).map(|n| format!("T{n}")).collect();
        let mut items: Vec<DraftFields<'_>> = names.iter().map(|name| fields(name)).collect();
        items[0].depends_on = vec![Some(15)];
        let set = assemble(items[..15].iter().map(read_draft).collect(), 16);
        assert_eq!(set.drafts[0].depends_on, Vec::<usize>::new());
        assert!(reasons(&set).contains(&(
            0,
            "dependencies on a ticket left out or not in the answer: 1"
        )));
    }

    #[test]
    fn a_two_cycle_loses_the_edge_that_closes_it() {
        let set = set(&[depending("A", &[1]), depending("B", &[0])]);
        assert_eq!(set.drafts[0].depends_on, [1]);
        assert_eq!(set.drafts[1].depends_on, Vec::<usize>::new());
        assert_eq!(reasons(&set), [(1, "dependency on #1 closed a cycle")]);
        assert!(creation_order(&set.drafts).is_ok());
    }

    #[test]
    fn a_cycle_is_reported_at_answer_positions_after_a_dropped_item() {
        let set = set(&[
            DraftFields::default(),
            depending("A", &[2]),
            depending("B", &[1]),
        ]);
        assert_eq!(set.drafts[0].depends_on, [1]);
        assert_eq!(set.drafts[1].depends_on, Vec::<usize>::new());
        assert_eq!(
            reasons(&set),
            [
                (0, "the title is missing"),
                (2, "dependency on #2 closed a cycle")
            ]
        );
    }

    #[test]
    fn a_three_cycle_loses_one_edge_and_keeps_the_others() {
        let set = set(&[
            depending("A", &[1]),
            depending("B", &[2]),
            depending("C", &[0]),
        ]);
        assert_eq!(set.drafts[0].depends_on, [1]);
        assert_eq!(set.drafts[1].depends_on, [2]);
        assert_eq!(set.drafts[2].depends_on, Vec::<usize>::new());
        assert_eq!(reasons(&set), [(2, "dependency on #1 closed a cycle")]);
        assert_eq!(creation_order(&set.drafts), Ok(vec![2, 1, 0]));
    }

    #[test]
    fn the_same_items_always_give_the_same_result() {
        let items = [
            depending("A", &[2, 1]),
            depending("B", &[2]),
            depending("C", &[0]),
        ];
        assert_eq!(set(&items), set(&items));
    }

    #[test]
    fn the_order_puts_dependencies_first_and_keeps_positions_otherwise() {
        assert_eq!(creation_order(&[]), Ok(vec![]));
        assert_eq!(
            creation_order(&[draft(&[]), draft(&[]), draft(&[])]),
            Ok(vec![0, 1, 2])
        );
        assert_eq!(
            creation_order(&[draft(&[2]), draft(&[]), draft(&[1])]),
            Ok(vec![1, 2, 0])
        );
        assert_eq!(
            creation_order(&[draft(&[3]), draft(&[]), draft(&[]), draft(&[1, 1])]),
            Ok(vec![1, 2, 3, 0])
        );
    }

    #[test]
    fn the_order_refuses_a_cycle_and_a_missing_draft() {
        assert_eq!(
            creation_order(&[draft(&[1]), draft(&[0])]),
            Err(DraftError::Cycle)
        );
        assert_eq!(creation_order(&[draft(&[0])]), Err(DraftError::Cycle));
        let missing = creation_order(&[draft(&[]), draft(&[2])]);
        assert_eq!(
            missing,
            Err(DraftError::UnknownDependency {
                draft: 1,
                depends_on: 2
            })
        );
        assert_eq!(
            missing.unwrap_err().to_string(),
            "draft 2 depends on draft 3, which does not exist"
        );
    }
}
