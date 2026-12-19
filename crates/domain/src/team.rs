//! Agent teams: template, states, split and review parsing, scheduling, rounds and budget.

mod choice;
mod message;
mod names;
mod problem;
mod review;
mod rounds;
mod routing;
mod schedule;
mod spend;
mod split;
mod state;
mod step;
mod template;

pub use choice::{TeamChoice, choose_team, team_label_keywords, template_not_ready};
pub use message::{MessageAuthor, MessageKind, Team, TeamMessage};
pub use names::{branch_subject, part_branch, part_label, part_launch_key};
pub use problem::FieldProblem;
pub use review::{
    FINDING_PATH_MAX, FINDING_TEXT_MAX, FINDINGS_MAX, FindingFields, FindingSeverity, ReviewError,
    ReviewFinding, ReviewReport, ReviewVerdict, VerdictFields, read_verdict,
};
pub use rounds::{RoundDecision, decide_round, rounds_used_up_text};
pub use routing::{FIX_PARTS_MAX, FixRouting, GeneralFix, PartFixes, RoutePart, route_findings};
pub use schedule::{SchedulePart, parts_to_start};
pub use spend::{
    TeamBudget, TeamBudgetCheck, check_budget, hold_text, spend_cents, spend_percent, warning_text,
};
pub use split::{
    PART_BRIEF_MAX, PART_TITLE_MAX, PART_TOUCHES_MAX, PartFields, SPLIT_PARTS_MAX, SplitError,
    TeamPart, fallback_part, read_split,
};
pub use state::{MemberStep, RoundVerdict, TeamOrigin, TeamPartState, TeamState};
pub use step::{
    CONFLICT_ATTEMPTS_MAX, CONFLICT_UNRESOLVED_TEXT, ChecksFact, MergeFact, NO_VERDICT_TEXT,
    REVIEW_RESTARTS_MAX, ResolverRun, ResolverState, ReviewsFact, SPLIT_ATTEMPTS_MAX,
    SPLIT_CHANGED_TEXT, SplitFact, StepPart, TREE_MOVED_TEXT, TeamAction, TeamFacts, merge_fact,
    next_merge_of, team_step,
};
pub use template::{
    BUILDERS_MAX, BUILDERS_MIN, PROFILE_GONE, REVIEWERS_MAX, ROUNDS_DEFAULT, ROUNDS_MAX,
    ROUNDS_MIN, ReviewFocus, SLOTS_MAX, TEAM_PROMPT_MAX, TEAM_TEMPLATE_NAME_MAX, TeamMember,
    TeamRole, TeamTemplate, TemplateProblem, default_template,
};
