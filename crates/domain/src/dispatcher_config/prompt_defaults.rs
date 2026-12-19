use super::values::{PromptKind, RolePrompt};

pub(super) const LINK_RULE: &str = include_str!("prompts/link_rule.txt");
pub(super) const TOOL_RULE: &str = include_str!("prompts/tool_rule.txt");
/// Outcomes of a work run; it holds `{{ticketId}}` and `{{agent}}` itself.
pub(super) const OUTCOMES: &str = include_str!("prompts/outcomes.txt");
/// Outcomes under autopilot: no Human Interaction, no acceptance by a person.
pub(super) const OUTCOMES_AUTOPILOT: &str = include_str!("prompts/outcomes_autopilot.txt");
pub(super) const ACCEPTANCE_RULE: &str = include_str!("prompts/acceptance_rule.txt");

const WORK_TEMPLATE: &str = include_str!("prompts/work.txt");
const PLAN_TEMPLATE: &str = include_str!("prompts/plan.txt");
const RESEARCH_TEMPLATE: &str = include_str!("prompts/research.txt");
const MERGE_TEMPLATE: &str = include_str!("prompts/merge.txt");
const ORCHESTRATE_TEMPLATE: &str = include_str!("prompts/orchestrate.txt");
const MERGE_PARTS_TEMPLATE: &str = include_str!("prompts/merge_parts.txt");
const BUILD_TEMPLATE: &str = include_str!("prompts/build.txt");
const REVIEW_TEMPLATE: &str = include_str!("prompts/review.txt");

/// The template a kind of run uses without an own one.
#[must_use]
pub const fn default_template(kind: PromptKind) -> &'static str {
    match kind {
        PromptKind::Work => WORK_TEMPLATE,
        PromptKind::Plan => PLAN_TEMPLATE,
        PromptKind::Research => RESEARCH_TEMPLATE,
        PromptKind::Merge => MERGE_TEMPLATE,
    }
}

/// The template a role of a team run uses without an own one.
#[must_use]
pub const fn role_template(role: RolePrompt) -> &'static str {
    match role {
        RolePrompt::Orchestrate => ORCHESTRATE_TEMPLATE,
        RolePrompt::MergeParts => MERGE_PARTS_TEMPLATE,
        RolePrompt::Build => BUILD_TEMPLATE,
        RolePrompt::Review => REVIEW_TEMPLATE,
    }
}

/// A placeholder a template may use and what goes there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaceholderInfo {
    pub name: &'static str,
    pub description: &'static str,
}

const fn info(name: &'static str, description: &'static str) -> PlaceholderInfo {
    PlaceholderInfo { name, description }
}

const AGENT: PlaceholderInfo = info("agent", "Name of the agent that does the run");
const TICKET_ID: PlaceholderInfo = info("ticketId", "Key of the ticket, such as ARC-9");
const QUESTION_ID: PlaceholderInfo = info("questionId", "Key of the question, such as ARC-Q7");
const TITLE: PlaceholderInfo = info("title", "Title of the ticket or the question");
const BRANCH: PlaceholderInfo = info("branch", "Branch of the ticket");
const LINK_RULE_INFO: PlaceholderInfo = info(
    "linkRule",
    "Rule against links to the main folder and other worktrees",
);
const TOOL_RULE_INFO: PlaceholderInfo = info("toolRule", "Rules for handling files and commands");
const PROMPT_EXTRA: PlaceholderInfo = info(
    "promptExtra",
    "Extra instruction from the dispatcher settings; empty when none is set",
);

const WORK_PLACEHOLDERS: [PlaceholderInfo; 11] = [
    AGENT,
    TICKET_ID,
    TITLE,
    BRANCH,
    info(
        "worktreeSetup",
        "Note on the setup the dispatcher runs; empty when no setup step is set",
    ),
    LINK_RULE_INFO,
    TOOL_RULE_INFO,
    info(
        "outcomes",
        "The possible outcomes of the run with their commands; without Human Interaction under autopilot",
    ),
    info(
        "answers",
        "Decided questions of this ticket; empty when there are none",
    ),
    info(
        "feedback",
        "Feedback from the review; empty when there is none",
    ),
    PROMPT_EXTRA,
];

const PLAN_PLACEHOLDERS: [PlaceholderInfo; 5] = [
    AGENT,
    TICKET_ID,
    TITLE,
    info(
        "acceptanceRule",
        "Instruction to write the acceptance into plan.json as well; empty when planning does not fill it",
    ),
    PROMPT_EXTRA,
];

const RESEARCH_PLACEHOLDERS: [PlaceholderInfo; 4] = [AGENT, QUESTION_ID, TITLE, PROMPT_EXTRA];

const MERGE_PLACEHOLDERS: [PlaceholderInfo; 9] = [
    AGENT,
    BRANCH,
    TICKET_ID,
    TITLE,
    info("target", "Target branch of the merge, such as main"),
    info(
        "previousAttempts",
        "Report of earlier failed merge sessions; empty for the first one",
    ),
    LINK_RULE_INFO,
    TOOL_RULE_INFO,
    PROMPT_EXTRA,
];

const PART: PlaceholderInfo = info(
    "part",
    "Name of the part as in its branch: a number such as 2, or 2-r2 for a fix part of round 2",
);
const PART_BRIEF: PlaceholderInfo = info("partBrief", "What the part has to deliver");
const PART_BRANCH: PlaceholderInfo = info(
    "branch",
    "Branch of the part itself, such as team/ARC-9/2, not the branch of the ticket",
);
const MATERIAL: PlaceholderInfo = info(
    "material",
    "Plan, acceptance and handbook under a header, ending with a newline; empty when none",
);
const BUILDERS: PlaceholderInfo = info("builders", "Number of builders that may run at once");
const PART_BRIEFS: PlaceholderInfo = info(
    "partBriefs",
    "The parts of the round and their briefs under a header, ending with a newline; or empty",
);
const TOUCHES: PlaceholderInfo = info(
    "touches",
    "Paths the work touches, in a sentence; empty when none are named",
);
const ROUND: PlaceholderInfo = info("round", "Number of the round, from 1");
const MAX_ROUNDS: PlaceholderInfo = info("maxRounds", "Most rounds the team may use");
const REPLIES: PlaceholderInfo = info(
    "replies",
    "Replies of the builders of earlier rounds to review findings; empty when there are none",
);
const OLD_FINDINGS: PlaceholderInfo = info(
    "findings",
    "The old name of replies in a build prompt: the same text",
);
const FINDINGS: PlaceholderInfo = info(
    "findings",
    "Findings of earlier rounds to take into account; empty when there are none",
);
const TEAM_MESSAGES: PlaceholderInfo = info(
    "teamMessages",
    "The newest messages of the team channel; empty when there are none",
);
const CHECKS: PlaceholderInfo = info(
    "checks",
    "Summary of the project checks of the round; empty when none ran or failed",
);

const ORCHESTRATE_PLACEHOLDERS: [PlaceholderInfo; 7] = [
    TICKET_ID,
    TITLE,
    BRANCH,
    MATERIAL,
    BUILDERS,
    TOUCHES,
    TEAM_MESSAGES,
];

const MERGE_PARTS_PLACEHOLDERS: [PlaceholderInfo; 10] = [
    TICKET_ID,
    TITLE,
    BRANCH,
    info(
        "partBranch",
        "Branch of the part that conflicts, such as team/ARC-9/2",
    ),
    PART,
    PART_BRIEF,
    MATERIAL,
    TOUCHES,
    info(
        "conflicts",
        "The files that conflict, in a sentence; empty when none are named",
    ),
    TEAM_MESSAGES,
];

const BUILD_PLACEHOLDERS: [PlaceholderInfo; 13] = [
    TICKET_ID,
    TITLE,
    PART_BRANCH,
    PART,
    PART_BRIEF,
    MATERIAL,
    TOUCHES,
    ROUND,
    MAX_ROUNDS,
    REPLIES,
    OLD_FINDINGS,
    CHECKS,
    TEAM_MESSAGES,
];

const REVIEW_PLACEHOLDERS: [PlaceholderInfo; 13] = [
    TICKET_ID,
    TITLE,
    BRANCH,
    MATERIAL,
    PART_BRIEFS,
    ROUND,
    MAX_ROUNDS,
    info("focus", "What this reviewer looks at"),
    info(
        "diffCommand",
        "The git command that shows the change of the round",
    ),
    CHECKS,
    info(
        "outcomes",
        "What the builders of the round reported; empty when nothing was reported",
    ),
    FINDINGS,
    TEAM_MESSAGES,
];

/// The placeholders a role of a team knows, in the order the editor lists them.
#[must_use]
pub fn role_placeholders(role: RolePrompt) -> &'static [PlaceholderInfo] {
    match role {
        RolePrompt::Orchestrate => &ORCHESTRATE_PLACEHOLDERS,
        RolePrompt::MergeParts => &MERGE_PARTS_PLACEHOLDERS,
        RolePrompt::Build => &BUILD_PLACEHOLDERS,
        RolePrompt::Review => &REVIEW_PLACEHOLDERS,
    }
}

/// The placeholders a kind of run knows, in the order the editor lists them.
#[must_use]
pub fn placeholders(kind: PromptKind) -> &'static [PlaceholderInfo] {
    match kind {
        PromptKind::Work => &WORK_PLACEHOLDERS,
        PromptKind::Plan => &PLAN_PLACEHOLDERS,
        PromptKind::Research => &RESEARCH_PLACEHOLDERS,
        PromptKind::Merge => &MERGE_PLACEHOLDERS,
    }
}

#[cfg(test)]
mod tests {
    use strum::IntoEnumIterator;

    use super::super::prompt_check::{
        missing_parts, missing_role_parts, unknown_placeholders, unknown_role_placeholders,
    };
    use super::super::prompt_template::placeholder_names;
    use super::*;

    #[test]
    fn defaults_are_ascii_with_unix_line_endings() {
        for kind in PromptKind::iter() {
            let text = default_template(kind);
            assert!(text.is_ascii(), "{kind:?}");
            assert!(!text.contains('\r'), "{kind:?}");
        }
        for text in [
            LINK_RULE,
            TOOL_RULE,
            OUTCOMES,
            OUTCOMES_AUTOPILOT,
            ACCEPTANCE_RULE,
        ] {
            assert!(text.is_ascii() && !text.contains('\r'));
        }
    }

    #[test]
    fn defaults_use_only_known_placeholders_and_hold_every_required_part() {
        for kind in PromptKind::iter() {
            let text = default_template(kind);
            assert_eq!(unknown_placeholders(kind, text), Vec::<String>::new());
            assert!(missing_parts(kind, text).is_empty(), "{kind:?}");
        }
    }

    #[test]
    fn every_listed_placeholder_is_used_by_the_default() {
        for kind in PromptKind::iter() {
            let used = placeholder_names(default_template(kind));
            for placeholder in placeholders(kind) {
                assert!(
                    used.iter().any(|name| name == placeholder.name),
                    "{kind:?} {}",
                    placeholder.name
                );
            }
        }
    }

    #[test]
    fn role_defaults_are_ascii_known_and_complete() {
        for role in RolePrompt::iter() {
            let text = role_template(role);
            assert!(text.is_ascii() && !text.contains('\r'), "{role:?}");
            assert_eq!(unknown_role_placeholders(role, text), Vec::<String>::new());
            assert!(missing_role_parts(role, text).is_empty(), "{role:?}");
            let used = placeholder_names(text);
            // the old name of the replies is for stored prompts only
            let current = role_placeholders(role).iter().filter(|placeholder| {
                !(role == RolePrompt::Build && placeholder.name == "findings")
            });
            for placeholder in current {
                assert!(
                    used.iter().any(|name| name == placeholder.name),
                    "{role:?} {}",
                    placeholder.name
                );
            }
        }
    }

    #[test]
    fn the_roles_know_the_variables_of_the_design() {
        let wanted = [
            "ticketId",
            "title",
            "branch",
            "part",
            "partBrief",
            "touches",
            "material",
            "partBriefs",
            "builders",
            "round",
            "maxRounds",
            "findings",
            "replies",
            "teamMessages",
            "focus",
            "diffCommand",
            "checks",
            "outcomes",
        ];
        for name in wanted {
            let known = RolePrompt::iter().any(|role| {
                role_placeholders(role)
                    .iter()
                    .any(|placeholder| placeholder.name == name)
            });
            assert!(known, "{name}");
        }
    }

    #[test]
    fn the_branch_of_a_builder_is_the_branch_of_its_part() {
        let describe = |role| {
            let branch = role_placeholders(role).iter().find(|p| p.name == "branch");
            branch.map(|placeholder| placeholder.description)
        };
        assert!(describe(RolePrompt::Build).is_some_and(|text| text.contains("part itself")));
        for role in [
            RolePrompt::Orchestrate,
            RolePrompt::MergeParts,
            RolePrompt::Review,
        ] {
            assert_eq!(describe(role), Some("Branch of the ticket"), "{role:?}");
        }
    }

    #[test]
    fn fragments_only_use_work_placeholders() {
        let allowed = ["ticketId", "agent"];
        for text in [OUTCOMES, OUTCOMES_AUTOPILOT] {
            for name in placeholder_names(text) {
                assert!(allowed.contains(&name.as_str()), "{name}");
            }
        }
    }
}
