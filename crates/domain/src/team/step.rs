use super::rounds::{RoundDecision, decide_round, rounds_used_up_text};
use super::schedule::{SchedulePart, parts_to_start};
use super::spend::TeamBudgetCheck;
use super::state::{RoundVerdict, TeamPartState, TeamState};

/// Failed splits after which the team builds the ticket as one part.
pub const SPLIT_ATTEMPTS_MAX: u32 = 2;

/// Where the split stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitFact {
    /// No orchestrator is running; `failed` of them ended without a valid split.
    Idle {
        failed: u32,
    },
    Running,
    /// A valid split arrived.
    Given,
}

/// How the checks of the round stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChecksFact {
    NotRun,
    Running,
    Passed,
    Failed,
}

/// How the reviews of the round stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewsFact {
    NotStarted,
    Running,
    /// Every reviewer has given a verdict.
    Done {
        all_pass: bool,
    },
}

/// One part as the step sees it.
#[derive(Debug, Clone, Copy)]
pub struct StepPart<'a> {
    pub position: usize,
    pub state: TeamPartState,
    /// Builder runs spent on the part.
    pub attempts: u32,
    pub touches: &'a [String],
}

/// What the step knows of a team; the app reads it from the database.
#[derive(Debug, Clone, Copy)]
pub struct TeamFacts<'a> {
    pub state: TeamState,
    pub round: u32,
    pub max_rounds: u32,
    /// Builder places of the template.
    pub builders: usize,
    pub reviewers: usize,
    pub max_attempts: u32,
    pub split: SplitFact,
    pub parts: &'a [StepPart<'a>],
    /// An orchestrator run resolves a merge conflict.
    pub merge_running: bool,
    pub checks: ChecksFact,
    pub reviews: ReviewsFact,
    /// The tip moved or the tree got dirty since the checks.
    pub tree_changed: bool,
    pub budget: TeamBudgetCheck,
}

/// One thing the app does for the team, each in its own transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TeamAction {
    /// Post the status message of the 80 % warning and note that it went out.
    WarnBudget,
    /// The budget is reached: no member run starts, the team is held.
    Hold,
    StartOrchestrator,
    /// Take the ticket as one part with its own touches.
    FallBackToOnePart,
    AdvanceTo(TeamState),
    StartBuilder {
        position: usize,
    },
    MergePart {
        position: usize,
    },
    RunChecks,
    StartReviewers,
    /// Open this round with fix builders for the findings and failed checks.
    StartRound(u32),
    Pass,
    Block {
        reason: String,
    },
}

impl TeamAction {
    fn starts_member(&self) -> bool {
        matches!(
            self,
            Self::StartOrchestrator
                | Self::StartBuilder { .. }
                | Self::StartReviewers
                | Self::StartRound(_)
        )
    }
}

/// The actions for a team now; the same facts give the same actions, so a restart repeats nothing.
#[must_use]
pub fn team_step(facts: &TeamFacts<'_>) -> Vec<TeamAction> {
    if !facts.state.is_driven() {
        return Vec::new();
    }
    let mut actions = match facts.state {
        TeamState::Splitting => splitting(facts),
        TeamState::Building => building(facts),
        TeamState::Integrating => integrating(facts),
        TeamState::Checking => checking(facts),
        _ => reviewing(facts),
    };
    match facts.budget {
        TeamBudgetCheck::Within => {}
        TeamBudgetCheck::Warn => actions.insert(0, TeamAction::WarnBudget),
        TeamBudgetCheck::Hold => {
            let before = actions.len();
            actions.retain(|action| !action.starts_member());
            if actions.len() < before {
                actions.push(TeamAction::Hold);
            }
        }
    }
    actions
}

fn splitting(facts: &TeamFacts<'_>) -> Vec<TeamAction> {
    match facts.split {
        SplitFact::Running => vec![],
        SplitFact::Given => vec![TeamAction::AdvanceTo(TeamState::Building)],
        SplitFact::Idle { failed } if failed >= SPLIT_ATTEMPTS_MAX => {
            vec![TeamAction::FallBackToOnePart]
        }
        SplitFact::Idle { .. } => vec![TeamAction::StartOrchestrator],
    }
}

fn block(reason: String) -> Vec<TeamAction> {
    vec![TeamAction::Block { reason }]
}

/// A part that failed with no attempt left blocks the team.
fn exhausted(facts: &TeamFacts<'_>) -> Option<String> {
    facts
        .parts
        .iter()
        .find(|part| part.state == TeamPartState::Failed && part.attempts >= facts.max_attempts)
        .map(|part| {
            format!(
                "Team: part {} failed after {} attempts",
                part.position + 1,
                part.attempts
            )
        })
}

/// Parts that wait for a builder; a failed part with attempts left waits too.
fn is_pending(facts: &TeamFacts<'_>, part: &StepPart<'_>) -> bool {
    match part.state {
        TeamPartState::Waiting | TeamPartState::Building => true,
        TeamPartState::Failed => part.attempts < facts.max_attempts,
        TeamPartState::Built | TeamPartState::Merged => false,
    }
}

/// The built part with the lowest position; merges go one at a time into the ticket worktree.
fn next_merge(facts: &TeamFacts<'_>) -> Option<usize> {
    facts
        .parts
        .iter()
        .filter(|part| part.state == TeamPartState::Built)
        .map(|part| part.position)
        .min()
}

fn building(facts: &TeamFacts<'_>) -> Vec<TeamAction> {
    if let Some(reason) = exhausted(facts) {
        return block(reason);
    }
    if !facts.parts.iter().any(|part| is_pending(facts, part)) {
        return vec![TeamAction::AdvanceTo(TeamState::Integrating)];
    }
    let mut actions = Vec::new();
    if let Some(position) = next_merge(facts).filter(|_| !facts.merge_running) {
        actions.push(TeamAction::MergePart { position });
    }
    let view: Vec<SchedulePart<'_>> = facts
        .parts
        .iter()
        .map(|part| SchedulePart {
            position: part.position,
            state: match part.state {
                TeamPartState::Failed if is_pending(facts, part) => TeamPartState::Waiting,
                state => state,
            },
            touches: part.touches,
        })
        .collect();
    actions.extend(
        parts_to_start(&view, facts.builders)
            .into_iter()
            .map(|position| TeamAction::StartBuilder { position }),
    );
    actions
}

fn integrating(facts: &TeamFacts<'_>) -> Vec<TeamAction> {
    if let Some(reason) = exhausted(facts) {
        return block(reason);
    }
    if facts.parts.iter().any(|part| is_pending(facts, part)) {
        return vec![TeamAction::AdvanceTo(TeamState::Building)];
    }
    if facts.merge_running {
        return vec![];
    }
    match next_merge(facts) {
        Some(position) => vec![TeamAction::MergePart { position }],
        None => vec![TeamAction::AdvanceTo(TeamState::Checking)],
    }
}

/// What a round that is not a pass leads to: the next round or a block.
fn after_round(facts: &TeamFacts<'_>, verdict: RoundVerdict) -> Vec<TeamAction> {
    match decide_round(facts.round, facts.max_rounds, verdict) {
        RoundDecision::Pass => vec![TeamAction::Pass],
        RoundDecision::NextRound(round) => vec![TeamAction::StartRound(round)],
        RoundDecision::Block => block(rounds_used_up_text(facts.round, facts.max_rounds)),
    }
}

fn checking(facts: &TeamFacts<'_>) -> Vec<TeamAction> {
    match facts.checks {
        ChecksFact::NotRun => vec![TeamAction::RunChecks],
        ChecksFact::Running => vec![],
        ChecksFact::Passed if facts.reviewers == 0 => vec![TeamAction::Pass],
        ChecksFact::Passed => vec![TeamAction::AdvanceTo(TeamState::Reviewing)],
        ChecksFact::Failed => after_round(facts, RoundVerdict::FailedChecks),
    }
}

fn reviewing(facts: &TeamFacts<'_>) -> Vec<TeamAction> {
    if facts.tree_changed {
        return block(String::from(
            "Team: the tip moved or the tree changed during the review",
        ));
    }
    match facts.reviews {
        ReviewsFact::NotStarted => vec![TeamAction::StartReviewers],
        ReviewsFact::Running => vec![],
        ReviewsFact::Done { all_pass: true } => after_round(facts, RoundVerdict::Pass),
        ReviewsFact::Done { all_pass: false } => after_round(facts, RoundVerdict::Changes),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use TeamPartState::{Building, Built, Failed, Merged, Waiting};

    fn paths(touches: &[&str]) -> Vec<String> {
        touches.iter().map(|path| (*path).to_owned()).collect()
    }

    struct Fixture {
        state: TeamState,
        round: u32,
        split: SplitFact,
        parts: Vec<(TeamPartState, u32, Vec<String>)>,
        merge_running: bool,
        checks: ChecksFact,
        reviews: ReviewsFact,
        tree_changed: bool,
        budget: TeamBudgetCheck,
    }

    impl Fixture {
        fn new(state: TeamState) -> Self {
            Self {
                state,
                round: 1,
                split: SplitFact::Idle { failed: 0 },
                parts: Vec::new(),
                merge_running: false,
                checks: ChecksFact::NotRun,
                reviews: ReviewsFact::NotStarted,
                tree_changed: false,
                budget: TeamBudgetCheck::Within,
            }
        }

        fn part(mut self, state: TeamPartState, attempts: u32, touches: &[&str]) -> Self {
            self.parts.push((state, attempts, paths(touches)));
            self
        }

        fn actions(&self) -> Vec<TeamAction> {
            let parts: Vec<StepPart<'_>> = self
                .parts
                .iter()
                .enumerate()
                .map(|(position, (state, attempts, touches))| StepPart {
                    position,
                    state: *state,
                    attempts: *attempts,
                    touches,
                })
                .collect();
            team_step(&TeamFacts {
                state: self.state,
                round: self.round,
                max_rounds: 3,
                builders: 2,
                reviewers: 2,
                max_attempts: 2,
                split: self.split,
                parts: &parts,
                merge_running: self.merge_running,
                checks: self.checks,
                reviews: self.reviews,
                tree_changed: self.tree_changed,
                budget: self.budget,
            })
        }
    }

    fn block_text(actions: &[TeamAction]) -> String {
        match actions {
            [TeamAction::Block { reason }] => reason.clone(),
            other => format!("not a block: {other:?}"),
        }
    }

    #[test]
    fn a_splitting_team_starts_one_orchestrator_and_waits_for_its_split() {
        let mut team = Fixture::new(TeamState::Splitting);
        assert_eq!(team.actions(), [TeamAction::StartOrchestrator]);
        team.split = SplitFact::Idle { failed: 1 };
        assert_eq!(team.actions(), [TeamAction::StartOrchestrator]);
        team.split = SplitFact::Running;
        assert_eq!(team.actions(), []);
        team.split = SplitFact::Given;
        assert_eq!(team.actions(), [TeamAction::AdvanceTo(TeamState::Building)]);
    }

    #[test]
    fn two_failed_splits_fall_back_to_one_part() {
        let mut team = Fixture::new(TeamState::Splitting);
        team.split = SplitFact::Idle {
            failed: SPLIT_ATTEMPTS_MAX,
        };
        assert_eq!(team.actions(), [TeamAction::FallBackToOnePart]);
    }

    #[test]
    fn building_starts_parts_that_do_not_overlap_up_to_the_builders() {
        let team = Fixture::new(TeamState::Building)
            .part(Waiting, 0, &["src/a"])
            .part(Waiting, 0, &["src/a/b"])
            .part(Waiting, 0, &["web"])
            .part(Waiting, 0, &["docs"]);
        assert_eq!(
            team.actions(),
            [
                TeamAction::StartBuilder { position: 0 },
                TeamAction::StartBuilder { position: 2 }
            ]
        );
    }

    #[test]
    fn a_built_part_is_merged_while_others_build_and_one_at_a_time() {
        let mut team = Fixture::new(TeamState::Building)
            .part(Built, 1, &["src"])
            .part(Built, 1, &["web"])
            .part(Waiting, 0, &["src/x"])
            .part(Building, 1, &["docs"]);
        assert_eq!(team.actions(), [TeamAction::MergePart { position: 0 }]);
        team.merge_running = true;
        assert_eq!(team.actions(), []);
    }

    #[test]
    fn once_nothing_builds_any_more_the_team_integrates_then_checks() {
        let team = Fixture::new(TeamState::Building)
            .part(Built, 1, &["src"])
            .part(Merged, 1, &["web"]);
        assert_eq!(
            team.actions(),
            [TeamAction::AdvanceTo(TeamState::Integrating)]
        );
        let mut merging = Fixture::new(TeamState::Integrating)
            .part(Built, 1, &["src"])
            .part(Merged, 1, &["web"]);
        assert_eq!(merging.actions(), [TeamAction::MergePart { position: 0 }]);
        merging.merge_running = true;
        assert_eq!(merging.actions(), []);
        let done = Fixture::new(TeamState::Integrating).part(Merged, 1, &["src"]);
        assert_eq!(done.actions(), [TeamAction::AdvanceTo(TeamState::Checking)]);
    }

    #[test]
    fn a_failed_part_retries_until_its_attempts_are_used_up_then_blocks() {
        let retry = Fixture::new(TeamState::Building).part(Failed, 1, &["src"]);
        assert_eq!(retry.actions(), [TeamAction::StartBuilder { position: 0 }]);
        let spent = Fixture::new(TeamState::Building)
            .part(Failed, 2, &["src"])
            .part(Waiting, 0, &["web"]);
        assert_eq!(
            block_text(&spent.actions()),
            "Team: part 1 failed after 2 attempts"
        );
    }

    #[test]
    fn checks_run_once_and_a_pass_goes_on_to_the_reviewers() {
        let mut team = Fixture::new(TeamState::Checking);
        assert_eq!(team.actions(), [TeamAction::RunChecks]);
        team.checks = ChecksFact::Running;
        assert_eq!(team.actions(), []);
        team.checks = ChecksFact::Passed;
        assert_eq!(
            team.actions(),
            [TeamAction::AdvanceTo(TeamState::Reviewing)]
        );
    }

    #[test]
    fn failed_checks_share_the_round_counter_with_the_reviews() {
        let mut team = Fixture::new(TeamState::Checking);
        team.checks = ChecksFact::Failed;
        assert_eq!(team.actions(), [TeamAction::StartRound(2)]);
        team.round = 3;
        assert_eq!(
            block_text(&team.actions()),
            "Team: review rounds used up (3/3)"
        );
    }

    #[test]
    fn reviewers_start_once_and_all_passes_pass_the_team() {
        let mut team = Fixture::new(TeamState::Reviewing);
        assert_eq!(team.actions(), [TeamAction::StartReviewers]);
        team.reviews = ReviewsFact::Running;
        assert_eq!(team.actions(), []);
        team.reviews = ReviewsFact::Done { all_pass: true };
        assert_eq!(team.actions(), [TeamAction::Pass]);
    }

    #[test]
    fn changes_open_the_next_round_and_round_three_blocks() {
        let mut team = Fixture::new(TeamState::Reviewing);
        team.reviews = ReviewsFact::Done { all_pass: false };
        assert_eq!(team.actions(), [TeamAction::StartRound(2)]);
        team.round = 3;
        assert_eq!(
            block_text(&team.actions()),
            "Team: review rounds used up (3/3)"
        );
    }

    #[test]
    fn a_moved_tip_voids_the_verdict_and_blocks() {
        let mut team = Fixture::new(TeamState::Reviewing);
        team.reviews = ReviewsFact::Done { all_pass: true };
        team.tree_changed = true;
        assert!(block_text(&team.actions()).contains("tip moved"));
    }

    #[test]
    fn eighty_percent_warns_and_a_held_budget_starts_no_member() {
        let mut team = Fixture::new(TeamState::Building).part(Waiting, 0, &["src"]);
        team.budget = TeamBudgetCheck::Warn;
        assert_eq!(
            team.actions(),
            [
                TeamAction::WarnBudget,
                TeamAction::StartBuilder { position: 0 }
            ]
        );
        team.budget = TeamBudgetCheck::Hold;
        assert_eq!(team.actions(), [TeamAction::Hold]);
        let mut merging = Fixture::new(TeamState::Building)
            .part(Built, 1, &["src"])
            .part(Waiting, 0, &["src/a"]);
        merging.budget = TeamBudgetCheck::Hold;
        assert_eq!(merging.actions(), [TeamAction::MergePart { position: 0 }]);
        let mut idle = Fixture::new(TeamState::Reviewing);
        idle.reviews = ReviewsFact::Done { all_pass: true };
        idle.budget = TeamBudgetCheck::Hold;
        assert_eq!(idle.actions(), [TeamAction::Pass]);
    }

    #[test]
    fn states_a_person_or_an_answer_moves_take_no_step() {
        for state in [
            TeamState::Waiting,
            TeamState::Held,
            TeamState::Blocked,
            TeamState::Passed,
            TeamState::Stopped,
        ] {
            let team = Fixture::new(state).part(Waiting, 0, &["src"]);
            assert_eq!(team.actions(), [], "{state:?}");
        }
    }
}
