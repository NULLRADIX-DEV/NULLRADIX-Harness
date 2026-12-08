//! Ticket templates of a project: prefilled description, acceptance, labels and priority.

use std::collections::HashSet;

use crate::memory::hidden;
use crate::theme::FieldError;
use crate::{Priority, normalize_labels, utf16_len};

/// Most templates one project keeps.
pub const TEMPLATES_MAX: usize = 20;
pub const TEMPLATE_NAME_MAX: usize = 60;
pub const TEMPLATE_DESCRIPTION_MAX: usize = 8000;
pub const TEMPLATE_ACCEPTANCE_MAX: usize = 4000;
pub const TEMPLATE_LABELS_MAX: usize = 20;

/// A template as a client or the stored row states it, not yet checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketTemplateDraft {
    pub name: String,
    pub description: String,
    pub acceptance: String,
    pub labels: Vec<String>,
    pub priority: Option<Priority>,
}

/// A checked template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketTemplate {
    name: String,
    description: String,
    acceptance: String,
    labels: Vec<String>,
    priority: Option<Priority>,
}

impl TicketTemplate {
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    #[must_use]
    pub fn description(&self) -> &str {
        &self.description
    }

    #[must_use]
    pub fn acceptance(&self) -> &str {
        &self.acceptance
    }

    #[must_use]
    pub fn labels(&self) -> &[String] {
        &self.labels
    }

    #[must_use]
    pub fn priority(&self) -> Option<Priority> {
        self.priority
    }
}

/// One project's templates in the order the person arranged them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TicketTemplates(Vec<TicketTemplate>);

/// What checking one draft found.
struct Examined {
    template: Option<TicketTemplate>,
    /// Field names relative to the template, with the message.
    problems: Vec<(&'static str, String)>,
    /// The folded name when the name itself is fine, so later drafts cannot repeat it.
    name_key: Option<String>,
}

fn too_long(length: usize, max: usize) -> String {
    format!("has {length} characters, at most {max}")
}

/// The two characters emoji names need: the emoji variation selector and the zero-width joiner.
fn joiner(letter: char) -> bool {
    matches!(letter, '\u{fe0f}' | '\u{200d}')
}

/// Names that differ only in case or in emoji joiners count as the same name.
fn folded_name(name: &str) -> String {
    name.chars()
        .filter(|letter| !joiner(*letter))
        .collect::<String>()
        .to_lowercase()
}

fn examine(draft: &TicketTemplateDraft, taken: &HashSet<String>) -> Examined {
    let mut problems = Vec::new();
    let name = draft.name.trim();
    let length = utf16_len(name);
    let name_key = if name.is_empty() {
        problems.push(("name", String::from("must not be blank")));
        None
    } else if length > TEMPLATE_NAME_MAX {
        problems.push(("name", too_long(length, TEMPLATE_NAME_MAX)));
        None
    } else if name.chars().all(joiner) {
        problems.push(("name", String::from("must not be blank")));
        None
    } else if name
        .chars()
        .any(|letter| letter.is_control() || (hidden(letter) && !joiner(letter)))
    {
        problems.push((
            "name",
            String::from("must not hold control or invisible characters"),
        ));
        None
    } else if taken.contains(&folded_name(name)) {
        problems.push((
            "name",
            String::from("is already used by an earlier template"),
        ));
        None
    } else {
        Some(folded_name(name))
    };
    for (field, text, max) in [
        ("description", &draft.description, TEMPLATE_DESCRIPTION_MAX),
        ("acceptance", &draft.acceptance, TEMPLATE_ACCEPTANCE_MAX),
    ] {
        let length = utf16_len(text);
        if length > max {
            problems.push((field, too_long(length, max)));
        }
    }
    let labels = match normalize_labels(&draft.labels) {
        Ok(labels) if labels.len() > TEMPLATE_LABELS_MAX => {
            problems.push((
                "labels",
                format!("has {} labels, at most {TEMPLATE_LABELS_MAX}", labels.len()),
            ));
            None
        }
        Ok(labels) => Some(labels),
        Err(error) => {
            problems.push(("labels", error.to_string()));
            None
        }
    };
    let template = match (problems.is_empty(), labels) {
        (true, Some(labels)) => Some(TicketTemplate {
            name: name.to_owned(),
            description: draft.description.clone(),
            acceptance: draft.acceptance.clone(),
            labels,
            priority: draft.priority,
        }),
        _ => None,
    };
    Examined {
        template,
        problems,
        name_key,
    }
}

impl TicketTemplates {
    /// Checks the drafts and answers every problem with its field path, such as `items[1].name`.
    pub fn parse(drafts: &[TicketTemplateDraft]) -> Result<Self, Vec<FieldError>> {
        let mut errors = Vec::new();
        if drafts.len() > TEMPLATES_MAX {
            errors.push(FieldError::new(
                "items",
                format!("has {} templates, at most {TEMPLATES_MAX}", drafts.len()),
            ));
        }
        let mut taken = HashSet::new();
        let mut items = Vec::new();
        for (index, draft) in drafts.iter().enumerate() {
            let examined = examine(draft, &taken);
            taken.extend(examined.name_key);
            errors.extend(examined.problems.into_iter().map(|(field, message)| {
                FieldError::new(format!("items[{index}].{field}"), message)
            }));
            items.extend(examined.template);
        }
        if errors.is_empty() {
            Ok(Self(items))
        } else {
            Err(errors)
        }
    }

    /// The drafts that fit the rules, with the indexes of those dropped.
    #[must_use]
    pub fn keep_valid(drafts: &[TicketTemplateDraft]) -> (Self, Vec<usize>) {
        let mut taken = HashSet::new();
        let mut items = Vec::new();
        let mut dropped = Vec::new();
        for (index, draft) in drafts.iter().enumerate() {
            if items.len() == TEMPLATES_MAX {
                dropped.push(index);
                continue;
            }
            let examined = examine(draft, &taken);
            match examined.template {
                Some(template) => {
                    taken.extend(examined.name_key);
                    items.push(template);
                }
                None => dropped.push(index),
            }
        }
        (Self(items), dropped)
    }

    /// What a project shows until its first save.
    #[must_use]
    pub fn builtin() -> Self {
        let template =
            |name: &str, label: &str, description: &str, acceptance: &str| TicketTemplate {
                name: name.to_owned(),
                description: description.to_owned(),
                acceptance: acceptance.to_owned(),
                labels: vec![label.to_owned()],
                priority: None,
            };
        Self(vec![
            template(
                "Bug",
                "bug",
                "## What happens\n\n## Steps to reproduce\n\n1. \n\n## Expected\n\n## Where\n\nVersion, system, board:",
                "- The steps above no longer show the bug\n- A test fails without the fix",
            ),
            template(
                "Feature",
                "feature",
                "## Goal\n\n## Scope\n\n## Out of scope\n",
                "- \n- Tests cover the new behaviour",
            ),
            template(
                "Refactor",
                "refactor",
                "## Why\n\n## What changes\n\n## What stays the same\n",
                "- Behaviour is unchanged\n- All existing tests pass",
            ),
        ])
    }

    #[must_use]
    pub fn items(&self) -> &[TicketTemplate] {
        &self.0
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(name: &str) -> TicketTemplateDraft {
        TicketTemplateDraft {
            name: name.to_owned(),
            description: String::new(),
            acceptance: String::new(),
            labels: Vec::new(),
            priority: None,
        }
    }

    fn fields(result: Result<TicketTemplates, Vec<FieldError>>) -> Vec<String> {
        result
            .unwrap_err()
            .into_iter()
            .map(|error| error.field)
            .collect()
    }

    #[test]
    fn the_name_is_trimmed_and_holds_at_most_sixty_characters() {
        let at_most = TicketTemplates::parse(&[draft(&format!("  {}  ", "n".repeat(60)))]).unwrap();
        assert_eq!(at_most.items()[0].name(), "n".repeat(60));
        assert_eq!(
            fields(TicketTemplates::parse(&[draft(&"n".repeat(61))])),
            ["items[0].name"]
        );
    }

    #[test]
    fn a_blank_name_or_one_with_a_control_or_invisible_character_is_refused() {
        for name in [
            "",
            "   ",
            "two\nlines",
            "tab\there",
            "nul\0",
            "flip\u{202e}ped",
            "isolate\u{2066}d",
            "zero\u{200b}width",
            "joined\u{2060}",
        ] {
            assert_eq!(
                fields(TicketTemplates::parse(&[draft(name)])),
                ["items[0].name"],
                "{name:?}"
            );
        }
    }

    #[test]
    fn emoji_joiners_are_allowed_but_not_alone() {
        for name in ["\u{1f41e}\u{fe0f} Bug", "\u{1f469}\u{200d}\u{1f4bb} Dev"] {
            let templates = TicketTemplates::parse(&[draft(name)]).unwrap();
            assert_eq!(templates.items()[0].name(), name);
        }
        for name in [
            "\u{200d}",
            "\u{fe0f}",
            " \u{200d}\u{fe0f} ",
            "bad\u{200b}\u{200d}",
        ] {
            assert_eq!(
                fields(TicketTemplates::parse(&[draft(name)])),
                ["items[0].name"],
                "{name:?}"
            );
        }
    }

    #[test]
    fn a_name_that_differs_only_in_emoji_joiners_is_taken() {
        let drafts = [draft("Bug"), draft("B\u{200d}ug\u{fe0f}")];
        assert_eq!(fields(TicketTemplates::parse(&drafts)), ["items[1].name"]);
    }

    #[test]
    fn a_name_equal_to_an_earlier_one_ignoring_case_is_refused_on_the_later_one() {
        let drafts = [draft("bug"), draft("Feature"), draft(" Bug ")];
        assert_eq!(fields(TicketTemplates::parse(&drafts)), ["items[2].name"]);
    }

    #[test]
    fn the_description_holds_at_most_8000_characters() {
        let mut at_most = draft("Bug");
        at_most.description = "d".repeat(TEMPLATE_DESCRIPTION_MAX);
        assert!(TicketTemplates::parse(std::slice::from_ref(&at_most)).is_ok());
        at_most.description.push('d');
        assert_eq!(
            fields(TicketTemplates::parse(&[at_most])),
            ["items[0].description"]
        );
    }

    #[test]
    fn the_acceptance_holds_at_most_4000_characters() {
        let mut at_most = draft("Bug");
        at_most.acceptance = "a".repeat(TEMPLATE_ACCEPTANCE_MAX);
        assert!(TicketTemplates::parse(std::slice::from_ref(&at_most)).is_ok());
        at_most.acceptance.push('a');
        assert_eq!(
            fields(TicketTemplates::parse(&[at_most])),
            ["items[0].acceptance"]
        );
    }

    #[test]
    fn lengths_count_utf16_units_like_the_other_text_limits() {
        let mut wide = draft("Bug");
        wide.acceptance = "\u{1f600}".repeat(TEMPLATE_ACCEPTANCE_MAX / 2);
        assert!(TicketTemplates::parse(std::slice::from_ref(&wide)).is_ok());
        wide.acceptance.push('\u{1f600}');
        assert_eq!(
            fields(TicketTemplates::parse(&[wide])),
            ["items[0].acceptance"]
        );
    }

    #[test]
    fn at_most_twenty_labels_after_they_are_normalized() {
        let labels = |count: usize| (0..count).map(|n| format!("l{n}")).collect::<Vec<_>>();
        let mut template = draft("Bug");
        template.labels = labels(TEMPLATE_LABELS_MAX);
        assert!(TicketTemplates::parse(std::slice::from_ref(&template)).is_ok());
        template.labels = labels(TEMPLATE_LABELS_MAX + 1);
        assert_eq!(
            fields(TicketTemplates::parse(std::slice::from_ref(&template))),
            ["items[0].labels"]
        );
        // repeated and blank entries do not count
        template.labels = vec![String::from("a, A, ,b"), String::from("B")];
        let parsed = TicketTemplates::parse(&[template]).unwrap();
        assert_eq!(parsed.items()[0].labels(), ["a", "b"]);
    }

    #[test]
    fn a_label_that_is_too_long_is_a_problem_of_the_labels() {
        let mut template = draft("Bug");
        template.labels = vec!["x".repeat(101)];
        assert_eq!(
            fields(TicketTemplates::parse(&[template])),
            ["items[0].labels"]
        );
    }

    #[test]
    fn at_most_twenty_templates() {
        let drafts = |count: usize| {
            (0..count)
                .map(|n| draft(&format!("t{n}")))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            TicketTemplates::parse(&drafts(TEMPLATES_MAX))
                .unwrap()
                .len(),
            TEMPLATES_MAX
        );
        assert_eq!(
            fields(TicketTemplates::parse(&drafts(TEMPLATES_MAX + 1))),
            ["items"]
        );
        assert!(TicketTemplates::parse(&[]).unwrap().is_empty());
    }

    #[test]
    fn several_problems_are_reported_together_with_their_paths() {
        let mut first = draft("");
        first.description = "d".repeat(TEMPLATE_DESCRIPTION_MAX + 1);
        first.acceptance = "a".repeat(TEMPLATE_ACCEPTANCE_MAX + 1);
        first.labels = vec!["x".repeat(101)];
        let second = draft("ok");
        let third = draft("OK");
        assert_eq!(
            fields(TicketTemplates::parse(&[first, second, third])),
            [
                "items[0].name",
                "items[0].description",
                "items[0].acceptance",
                "items[0].labels",
                "items[2].name",
            ]
        );
    }

    #[test]
    fn a_name_of_a_draft_with_another_problem_still_counts_as_taken() {
        let mut broken = draft("Bug");
        broken.description = "d".repeat(TEMPLATE_DESCRIPTION_MAX + 1);
        assert_eq!(
            fields(TicketTemplates::parse(&[broken, draft("bug")])),
            ["items[0].description", "items[1].name"]
        );
    }

    #[test]
    fn text_is_kept_as_written_and_the_priority_with_it() {
        let mut template = draft("Bug");
        template.description = String::from("  ## Why\n");
        template.priority = Some(Priority::High);
        let parsed = TicketTemplates::parse(&[template]).unwrap();
        assert_eq!(parsed.items()[0].description(), "  ## Why\n");
        assert_eq!(parsed.items()[0].priority(), Some(Priority::High));
    }

    #[test]
    fn keeping_valid_drafts_drops_the_others_and_names_their_indexes() {
        let mut broken = draft("Broken");
        broken.description = "d".repeat(TEMPLATE_DESCRIPTION_MAX + 1);
        let drafts = [draft("Bug"), broken, draft("Broken"), draft("bug")];
        let (kept, dropped) = TicketTemplates::keep_valid(&drafts);
        let names: Vec<_> = kept.items().iter().map(TicketTemplate::name).collect();
        assert_eq!(names, ["Bug", "Broken"]);
        assert_eq!(dropped, [1, 3]);
    }

    #[test]
    fn keeping_valid_drafts_stops_at_the_most_templates() {
        let drafts: Vec<_> = (0..=TEMPLATES_MAX)
            .map(|n| draft(&format!("t{n}")))
            .collect();
        let (kept, dropped) = TicketTemplates::keep_valid(&drafts);
        assert_eq!(kept.len(), TEMPLATES_MAX);
        assert_eq!(dropped, [TEMPLATES_MAX]);
    }

    #[test]
    fn the_built_in_templates_fit_the_rules() {
        let builtin = TicketTemplates::builtin();
        let drafts: Vec<_> = builtin
            .items()
            .iter()
            .map(|template| TicketTemplateDraft {
                name: template.name().to_owned(),
                description: template.description().to_owned(),
                acceptance: template.acceptance().to_owned(),
                labels: template.labels().to_vec(),
                priority: template.priority(),
            })
            .collect();
        assert_eq!(TicketTemplates::parse(&drafts).unwrap(), builtin);
        let names: Vec<_> = builtin.items().iter().map(TicketTemplate::name).collect();
        assert_eq!(names, ["Bug", "Feature", "Refactor"]);
        assert_eq!(builtin.items()[0].labels(), ["bug"]);
        assert_eq!(
            builtin.items()[0].acceptance(),
            "- The steps above no longer show the bug\n- A test fails without the fix"
        );
        assert_eq!(
            builtin.items()[1].description(),
            "## Goal\n\n## Scope\n\n## Out of scope\n"
        );
        assert_eq!(builtin.items()[2].priority(), None);
    }
}
