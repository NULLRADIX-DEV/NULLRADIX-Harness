use super::config::DispatcherConfig;
use super::prompt_check::unknown_role_placeholders;
use super::prompt_defaults::{
    ACCEPTANCE_RULE, LINK_RULE, OUTCOMES, OUTCOMES_AUTOPILOT, TOOL_RULE, default_template,
    role_placeholders, role_template,
};
use super::prompt_template::{PromptValues, UnknownPlaceholders, render_template};
use super::values::{PromptKind, RolePrompt};

/// A decided question of the ticket the next run must know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnsweredQuestion {
    pub key: String,
    pub title: String,
    /// The decision in words, with its reason.
    pub decision: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkRun {
    pub ticket: String,
    pub title: String,
    pub agent: String,
    pub branch: String,
    pub answers: Vec<AnsweredQuestion>,
    /// Review feedback since the last start.
    pub feedback: Vec<String>,
    /// Failed required checks since the last start, with the end of their output.
    pub check_failures: Vec<String>,
    /// No person accepts the result; the run has no Human Interaction outcome.
    pub autopilot: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanRun {
    pub ticket: String,
    pub title: String,
    pub agent: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResearchRun {
    pub question: String,
    pub title: String,
    pub agent: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeRun {
    pub ticket: String,
    pub title: String,
    pub agent: String,
    pub branch: String,
    pub target: String,
    /// Report of failed earlier merge sessions; none for the first.
    pub previous_attempts: Option<String>,
}

/// What a run is about, as far as its instruction needs to know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptRun {
    Work(WorkRun),
    Plan(PlanRun),
    Research(ResearchRun),
    Merge(MergeRun),
}

impl PromptRun {
    #[must_use]
    pub const fn kind(&self) -> PromptKind {
        match self {
            Self::Work(_) => PromptKind::Work,
            Self::Plan(_) => PromptKind::Plan,
            Self::Research(_) => PromptKind::Research,
            Self::Merge(_) => PromptKind::Merge,
        }
    }
}

fn values(pairs: &[(&str, &str)]) -> PromptValues {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

/// The decided questions as a block; the blank line in front belongs to the value.
fn answers_block(answers: &[AnsweredQuestion]) -> String {
    if answers.is_empty() {
        return String::new();
    }
    let mut lines = vec![
        String::new(),
        String::from(
            "Decisions on questions of this ticket (they take precedence over plan and handbook where they contradict them):",
        ),
    ];
    for answer in answers {
        lines.push(format!(
            "- {} \"{}\": {}",
            answer.key, answer.title, answer.decision
        ));
    }
    lines.join("\n")
}

/// The review feedback as a block; later lines of one entry are indented.
fn feedback_block(feedback: &[String]) -> String {
    if feedback.is_empty() {
        return String::new();
    }
    let mut lines = vec![
        String::new(),
        String::from(
            "Feedback from the review (work instruction, takes precedence over plan and handbook):",
        ),
    ];
    for item in feedback {
        lines.push(format!("- {}", item.replace('\n', "\n  ")));
    }
    lines.push(String::from(
        "A person looked at your implementation and sent it back. Apply the feedback on the same branch, then finish with \"done\" again.",
    ));
    lines.join("\n")
}

/// The failed required checks as a block; later lines of one entry are indented.
fn checks_block(failures: &[String]) -> String {
    if failures.is_empty() {
        return String::new();
    }
    let mut lines = vec![
        String::new(),
        String::from("The project checks failed after your last run (work instruction):"),
    ];
    for item in failures {
        lines.push(format!("- {}", item.replace('\n', "\n  ")));
    }
    lines.push(String::from(
        "Fix the cause on the same branch and run the check yourself, then finish with \"done\" again.",
    ));
    lines.join("\n")
}

fn previous_attempts_block(previous: Option<&str>) -> String {
    match previous.map(str::trim) {
        Some(text) if !text.is_empty() => format!("\n{text}"),
        _ => String::new(),
    }
}

/// The extra instruction with the blank line in front; empty when none is set.
fn prompt_extra(config: &DispatcherConfig) -> String {
    let extra = config.prompt_extra.trim();
    if extra.is_empty() {
        String::new()
    } else {
        format!("\n\n{extra}")
    }
}

fn worktree_setup_note(config: &DispatcherConfig) -> String {
    if config.worktree_setup.is_empty() {
        return String::new();
    }
    let steps: Vec<String> = config
        .worktree_setup
        .iter()
        .map(|step| format!("{}$ {}", step.cwd, step.run))
        .collect();
    format!(
        "- The dependencies are installed by the worktree setup of the dispatcher ({}).",
        steps.join("; ")
    )
}

fn work_values(
    run: &WorkRun,
    config: &DispatcherConfig,
) -> Result<PromptValues, UnknownPlaceholders> {
    let mut all = values(&[
        ("ticketId", &run.ticket),
        ("title", &run.title),
        ("agent", &run.agent),
        ("branch", &run.branch),
        ("linkRule", LINK_RULE),
        ("toolRule", TOOL_RULE),
    ]);
    all.insert("worktreeSetup".to_owned(), worktree_setup_note(config));
    all.insert("answers".to_owned(), answers_block(&run.answers));
    let feedback = feedback_block(&run.feedback) + &checks_block(&run.check_failures);
    all.insert("feedback".to_owned(), feedback);
    all.insert("promptExtra".to_owned(), prompt_extra(config));
    let outcomes = if run.autopilot {
        OUTCOMES_AUTOPILOT
    } else {
        OUTCOMES
    };
    let outcomes = render_template(outcomes, &all)?;
    all.insert("outcomes".to_owned(), outcomes);
    Ok(all)
}

fn run_values(
    run: &PromptRun,
    config: &DispatcherConfig,
) -> Result<PromptValues, UnknownPlaceholders> {
    let extra = prompt_extra(config);
    Ok(match run {
        PromptRun::Work(work) => work_values(work, config)?,
        PromptRun::Plan(plan) => {
            let acceptance = if config.planning.acceptance {
                ACCEPTANCE_RULE
            } else {
                ""
            };
            values(&[
                ("ticketId", &plan.ticket),
                ("title", &plan.title),
                ("agent", &plan.agent),
                ("acceptanceRule", acceptance),
                ("promptExtra", &extra),
            ])
        }
        PromptRun::Research(research) => values(&[
            ("questionId", &research.question),
            ("title", &research.title),
            ("agent", &research.agent),
            ("promptExtra", &extra),
        ]),
        PromptRun::Merge(merge) => values(&[
            ("ticketId", &merge.ticket),
            ("title", &merge.title),
            ("agent", &merge.agent),
            ("branch", &merge.branch),
            ("target", &merge.target),
            (
                "previousAttempts",
                &previous_attempts_block(merge.previous_attempts.as_deref()),
            ),
            ("linkRule", LINK_RULE),
            ("toolRule", TOOL_RULE),
            ("promptExtra", &extra),
        ]),
    })
}

/// Renders the instruction of a run with `template`; the default applies when it is none or fails.
pub fn render_prompt(
    run: &PromptRun,
    config: &DispatcherConfig,
    template: Option<&str>,
) -> Result<String, UnknownPlaceholders> {
    let all = run_values(run, config)?;
    if let Some(text) = template.and_then(|own| render_template(own, &all).ok()) {
        return Ok(text);
    }
    render_template(default_template(run.kind()), &all)
}

/// Renders the instruction of a team role; a placeholder the role lacks refuses the template.
pub fn render_role_prompt(
    role: RolePrompt,
    template: Option<&str>,
    given: &PromptValues,
) -> Result<String, UnknownPlaceholders> {
    let template = template.unwrap_or_else(|| role_template(role));
    let unknown = unknown_role_placeholders(role, template);
    if !unknown.is_empty() {
        return Err(UnknownPlaceholders(unknown));
    }
    let mut all: PromptValues = role_placeholders(role)
        .iter()
        .map(|known| {
            let value = given.get(known.name).cloned().unwrap_or_default();
            (known.name.to_owned(), value)
        })
        .collect();
    // a build prompt may still name the replies by their old name
    if role == RolePrompt::Build {
        let replies = all.get("replies").cloned().unwrap_or_default();
        all.insert(String::from("findings"), replies);
    }
    render_template(template, &all)
}

#[cfg(test)]
mod tests {
    use strum::IntoEnumIterator;

    use super::*;
    use crate::WorktreeSetupStep;

    fn config() -> DispatcherConfig {
        DispatcherConfig {
            prompt_extra: String::from("House rule: no any."),
            ..DispatcherConfig::default()
        }
    }

    fn work(answers: Vec<AnsweredQuestion>, feedback: Vec<String>, autopilot: bool) -> PromptRun {
        PromptRun::Work(WorkRun {
            ticket: String::from("ARC-9"),
            title: String::from("Discounts"),
            agent: String::from("worker-ARC-9"),
            branch: String::from("ticket/ARC-0009-discounts"),
            answers,
            feedback,
            check_failures: Vec::new(),
            autopilot,
        })
    }

    fn render(run: &PromptRun, config: &DispatcherConfig) -> String {
        render_prompt(run, config, config.prompts.get(run.kind())).unwrap()
    }

    #[test]
    fn a_work_prompt_without_extras_drops_the_empty_blocks() {
        let text = render(
            &work(Vec::new(), Vec::new(), false),
            &DispatcherConfig::default(),
        );
        assert!(text.starts_with("You are worker-ARC-9, a junior developer agent."));
        assert!(text.contains("nullradix ticket done ARC-9 --acceptance"));
        assert!(text.contains("Human Interaction: <what>"));
        assert!(text.contains("- Do not create links"));
        assert!(!text.contains("{{"));
        assert!(!text.contains("Decisions on questions"));
        assert!(!text.contains("dependencies are installed"));
        assert!(!text.contains("\n\n\n"));
        assert!(text.ends_with("without them."));
    }

    #[test]
    fn a_work_prompt_shows_answers_feedback_setup_and_the_extra() {
        let mut config = config();
        config.worktree_setup = vec![WorktreeSetupStep {
            cwd: String::from("web"),
            run: String::from("npm ci"),
        }];
        let answers = vec![AnsweredQuestion {
            key: String::from("ARC-Q7"),
            title: String::from("Which variant?"),
            decision: String::from("option O2 \"B\" chosen. Reason: cheaper"),
        }];
        let feedback = vec![String::from("Add a test\nfor the error case")];
        let text = render(&work(answers, feedback, false), &config);
        assert!(
            text.contains("- ARC-Q7 \"Which variant?\": option O2 \"B\" chosen. Reason: cheaper")
        );
        assert!(text.contains("- Add a test\n  for the error case"));
        assert!(text.contains("(web$ npm ci)"));
        assert!(text.ends_with("\n\nHouse rule: no any."));
    }

    #[test]
    fn a_work_prompt_shows_failed_checks_after_the_review_feedback() {
        let PromptRun::Work(mut run) = work(Vec::new(), vec![String::from("rename it")], false)
        else {
            unreachable!("work builds a work run")
        };
        run.check_failures = vec![String::from(
            "The required check `.$ cargo test` failed (exit code 101). The end of its output:\ntest a ... FAILED",
        )];
        let text = render(&PromptRun::Work(run), &DispatcherConfig::default());
        let review = text.find("- rename it").unwrap();
        let checks = text.find("The project checks failed").unwrap();
        assert!(review < checks);
        assert!(text.contains("(exit code 101). The end of its output:\n  test a ... FAILED"));
        assert!(text.contains("run the check yourself"));
        let clean = render(
            &work(Vec::new(), Vec::new(), false),
            &DispatcherConfig::default(),
        );
        assert!(!clean.contains("project checks"));
    }

    #[test]
    fn autopilot_takes_the_human_interaction_outcome_away() {
        let text = render(&work(Vec::new(), Vec::new(), true), &config());
        assert!(!text.contains("Human Interaction: <what>"));
        assert!(text.contains("End with exactly one of three outcomes"));
    }

    #[test]
    fn plan_research_and_merge_fill_their_values() {
        let config = config();
        let plan = render(
            &PromptRun::Plan(PlanRun {
                ticket: String::from("ARC-7"),
                title: String::from("Plan me"),
                agent: String::from("planner-ARC-7"),
            }),
            &config,
        );
        assert!(plan.contains("nullradix plan import ARC-7 --file plan.json"));
        assert!(plan.contains("acceptance of the ticket"));
        let research = render(
            &PromptRun::Research(ResearchRun {
                question: String::from("ARC-Q7"),
                title: String::from("Which?"),
                agent: String::from("research-ARC-Q7"),
            }),
            &config,
        );
        assert!(research.contains("nullradix research submit ARC-Q7 --file research.json"));
        let merge = render(
            &PromptRun::Merge(MergeRun {
                ticket: String::from("ARC-9"),
                title: String::from("Discounts"),
                agent: String::from("worker-ARC-9"),
                branch: String::from("ticket/arc-9"),
                target: String::from("main"),
                previous_attempts: Some(String::from("  Failed once.  ")),
            }),
            &config,
        );
        assert!(merge.contains("4. Commit everything (merge commit).\n\nFailed once.\n\nRules:"));
    }

    #[test]
    fn planning_without_acceptance_drops_that_rule() {
        let mut config = DispatcherConfig::default();
        config.planning.acceptance = false;
        let text = render(
            &PromptRun::Plan(PlanRun {
                ticket: String::from("ARC-7"),
                title: String::from("t"),
                agent: String::from("a"),
            }),
            &config,
        );
        assert!(!text.contains("acceptance of the ticket"));
    }

    #[test]
    fn an_own_template_wins_and_a_broken_one_falls_back() {
        let run = work(Vec::new(), Vec::new(), false);
        let config = DispatcherConfig::default();
        let own = render_prompt(&run, &config, Some("Do {{ticketId}} as {{agent}}")).unwrap();
        assert_eq!(own, "Do ARC-9 as worker-ARC-9");
        let broken = render_prompt(&run, &config, Some("Do {{nope}}")).unwrap();
        assert_eq!(broken, render_prompt(&run, &config, None).unwrap());
    }

    #[test]
    fn every_default_renders_for_every_kind() {
        let config = DispatcherConfig::default();
        let runs = [
            work(Vec::new(), Vec::new(), false),
            PromptRun::Plan(PlanRun {
                ticket: String::from("A-1"),
                title: String::new(),
                agent: String::from("a"),
            }),
            PromptRun::Research(ResearchRun {
                question: String::from("A-Q1"),
                title: String::new(),
                agent: String::from("a"),
            }),
            PromptRun::Merge(MergeRun {
                ticket: String::from("A-1"),
                title: String::new(),
                agent: String::from("a"),
                branch: String::from("b"),
                target: String::from("main"),
                previous_attempts: None,
            }),
        ];
        for run in runs {
            let text = render_prompt(&run, &config, None).unwrap();
            assert!(!text.contains("{{"), "{:?}", run.kind());
        }
    }

    fn role_values(pairs: &[(&str, &str)]) -> PromptValues {
        values(pairs)
    }

    #[test]
    fn a_role_prompt_fills_its_variables_and_drops_empty_blocks() {
        let given = role_values(&[
            ("ticketId", "ARC-9"),
            ("title", "Discounts"),
            ("branch", "ticket/ARC-0009-discounts"),
            ("round", "2"),
            ("maxRounds", "3"),
            ("focus", "Look for logic errors."),
            ("diffCommand", "git diff abc123..HEAD"),
            ("findings", "- must: src/price.ts:3 wrong rounding"),
        ]);
        let text = render_role_prompt(RolePrompt::Review, None, &given).unwrap();
        assert!(
            text.contains("ticket ARC-9 (\"Discounts\"), round 2 of 3"),
            "{text}"
        );
        assert!(text.contains("git diff abc123..HEAD"), "{text}");
        assert!(
            text.contains("- must: src/price.ts:3 wrong rounding"),
            "{text}"
        );
        assert!(text.contains("team_review"), "{text}");
        assert!(!text.contains("{{"), "{text}");
        // checks, outcomes and messages are empty and leave no blank line behind
        assert!(!text.contains("\n\n\n"), "{text}");
    }

    #[test]
    fn a_role_prompt_refuses_an_unknown_variable_in_the_template() {
        let given = role_values(&[("ticketId", "ARC-9"), ("nope", "x")]);
        let own = "Review {{ticketId}} with {{nope}} and {{agent}}";
        let error = render_role_prompt(RolePrompt::Review, Some(own), &given).unwrap_err();
        assert_eq!(error.0, ["nope", "agent"]);
        let fine = render_role_prompt(RolePrompt::Review, Some("Check {{ticketId}}"), &given);
        assert_eq!(fine.as_deref(), Ok("Check ARC-9"));
    }

    #[test]
    fn a_stored_build_prompt_may_still_use_the_old_name_of_the_replies() {
        let given = role_values(&[("replies", "Fixed it")]);
        let own = "Earlier: {{findings}} / {{replies}}";
        let text = render_role_prompt(RolePrompt::Build, Some(own), &given).unwrap();
        assert_eq!(text, "Earlier: Fixed it / Fixed it");
        let review = render_role_prompt(RolePrompt::Review, Some("{{findings}}"), &given);
        assert_eq!(review.as_deref(), Ok(""));
    }

    #[test]
    fn every_role_default_renders_with_no_values_at_all() {
        for role in RolePrompt::iter() {
            let text = render_role_prompt(role, None, &PromptValues::new()).unwrap();
            assert!(!text.contains("{{"), "{role:?}");
        }
    }

    #[test]
    fn the_material_and_the_part_briefs_reach_the_prompts_of_roles_without_ticket_show() {
        let given = role_values(&[
            ("ticketId", "ARC-9"),
            (
                "material",
                "The ticket:\nPlan:\nRound the price.\nAcceptance:\nTwo decimals.\n",
            ),
            ("partBriefs", "The parts:\nPart 1: build the rounding\n"),
            ("builders", "3"),
            ("branch", "team/ARC-9/2"),
        ]);
        for role in [
            RolePrompt::Orchestrate,
            RolePrompt::Build,
            RolePrompt::Review,
        ] {
            let text = render_role_prompt(role, None, &given).unwrap();
            assert!(
                text.contains("Round the price.\nAcceptance:\nTwo decimals."),
                "{role:?}"
            );
        }
        let review = render_role_prompt(RolePrompt::Review, None, &given).unwrap();
        assert!(review.contains("Part 1: build the rounding"));
        let split = render_role_prompt(RolePrompt::Orchestrate, None, &given).unwrap();
        assert!(split.contains("at most 3 builders run at once"));
        let build = render_role_prompt(RolePrompt::Build, None, &given).unwrap();
        assert!(build.contains("branch team/ARC-9/2 of your part"));
        // the command stays a hint; the text above carries the material
        for text in [&split, &build, &review] {
            assert!(text.contains("nullradix ticket show ARC-9 adds the comments"));
            assert!(text.contains("The ticket:\nPlan:\nRound"));
            assert!(text.contains("Two decimals.\n\n"));
        }
    }

    #[test]
    fn an_empty_material_leaves_no_header_and_no_gap_behind() {
        for role in [
            RolePrompt::Orchestrate,
            RolePrompt::Build,
            RolePrompt::Review,
        ] {
            let text = render_role_prompt(role, None, &PromptValues::new()).unwrap();
            assert!(!text.contains("\n\n\n"), "{role:?}");
            assert!(!text.contains("The ticket (plan"), "{role:?}");
            assert!(!text.contains("The parts of the round"), "{role:?}");
        }
    }

    #[test]
    fn ticket_text_cannot_inject_template_syntax() {
        let given = role_values(&[
            ("ticketId", "ARC-9"),
            ("title", "Fix {{part}} and {{ticketId}}"),
            ("part", "2"),
            ("material", "Plan: use {{part}} and {{nope}} here"),
            ("partBriefs", "{{branch}}"),
            ("branch", "team/ARC-9/2"),
        ]);
        for role in RolePrompt::iter() {
            let text = render_role_prompt(role, None, &given).unwrap();
            assert!(text.contains("Fix {{part}} and {{ticketId}}"), "{role:?}");
            assert!(!text.contains("Fix 2 and"), "{role:?}");
        }
        let build = render_role_prompt(RolePrompt::Build, None, &given).unwrap();
        assert!(build.contains("Plan: use {{part}} and {{nope}} here"));
        let review = render_role_prompt(RolePrompt::Review, None, &given).unwrap();
        assert!(review.contains("\n{{branch}}\n"));
    }
}
