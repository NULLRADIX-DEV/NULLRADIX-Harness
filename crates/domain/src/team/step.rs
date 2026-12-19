use super::rounds::{RoundDecision, decide_round, rounds_used_up_text};
use super::schedule::{SchedulePart, parts_to_start};
use super::spend::TeamBudgetCheck;
use super::state::{RoundVerdict, TeamPartState, TeamState};

/// Failed splits after which the team builds the ticket as one part.
pub const SPLIT_ATTEMPTS_MAX: u32 = 2;
/// Failed conflict resolutions after which the team is blocked.
pub const CONFLICT_ATTEMPTS_MAX: u32 = 2;
/// Reviewer runs without a valid verdict are restarted this often per round.
pub const REVIEW_RESTARTS_MAX: u32 = 1;
/// Block reason of a reviewer that ended twice without a valid verdict.
pub const NO_VERDICT_TEXT: &str = "Team: a reviewer ended without a valid verdict";
/// Block reason of a review whose tip or tree moved.
pub const TREE_MOVED_TEXT: &str = "Team: the tip moved or the tree changed during the review";
/// Block reason of a split that changed the ticket.
pub const SPLIT_CHANGED_TEXT: &str = "Team: the split changed the ticket";
/// Words of the block reason of a conflict that its resolvers did not settle.
pub const CONFLICT_UNRESOLVED_TEXT: &str = "not resolved after";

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
    /// No reviewer run is going; `missing` of them ended without a valid verdict.
    Settled {
        /// Some valid verdict asks for changes.
        changes: bool,
        missing: usize,
        /// Reviewer restarts spent in this round.
        restarts: u32,
    },
}

/// Where the merge of built parts into the ticket branch stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeFact {
    Idle,
    /// An orchestrator run resolves a conflict.
    Running,
    /// The merge of this part conflicted; `failed` resolutions ended without a result.
    Conflict {
        position: usize,
        failed: u32,
    },
}

/// How one conflict resolver run of a part stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolverState {
    Running,
    /// It ended and the conflict is still there.
    Failed,
    /// It ended on a usage limit or a missing agent; no attempt is counted.
    Paused,
}

/// One conflict resolver run and the part it works on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolverRun {
    pub position: usize,
    pub state: ResolverState,
}

/// The merge fact for the part next in line, from the resolver runs of the team.
#[must_use]
pub fn merge_fact(next: Option<usize>, runs: &[ResolverRun]) -> MergeFact {
    // merges go into one folder, so any running resolver holds all of them
    if runs.iter().any(|run| run.state == ResolverState::Running) {
        return MergeFact::Running;
    }
    let Some(position) = next else {
        return MergeFact::Idle;
    };
    let failed = runs
        .iter()
        .filter(|run| run.position == position && run.state == ResolverState::Failed)
        .count();
    match u32::try_from(failed) {
        Ok(0) => MergeFact::Idle,
        Ok(failed) => MergeFact::Conflict { position, failed },
        Err(_) => MergeFact::Conflict {
            position,
            failed: u32::MAX,
        },
    }
}

/// The built part with the lowest position, which the next merge takes.
#[must_use]
pub fn next_merge_of(parts: &[StepPart<'_>]) -> Option<usize> {
    parts
        .iter()
        .filter(|part| part.state == TeamPartState::Built)
        .map(|part| part.position)
        .min()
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
    pub merge: MergeFact,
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
    /// Take the ticket as one part with its own touches; the advance follows in the same step.
    FallBackToOnePart,
    AdvanceTo(TeamState),
    StartBuilder {
        position: usize,
    },
    /// A clean merge starts no run, so a held budget does not stop it.
    MergePart {
        position: usize,
    },
    /// Start an orchestrator run that resolves the conflict of this part.
    ResolveConflict {
        position: usize,
    },
    RunChecks,
    StartReviewers,
    /// Start the reviewers again that ended without a valid verdict.
    RestartReviewers,
    /// Open this round with up to 9 fix parts (8 part fixes, one general): positions 0-8.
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
                | Self::ResolveConflict { .. }
                | Self::StartReviewers
                | Self::RestartReviewers
                | Self::StartRound(_)
        )
    }
}

/// The actions for a team now; the same facts give the same actions, so a restart repeats nothing.
#[must_use]
pub fn team_step(facts: &TeamFacts<'_>) -> Vec<TeamAction> {
    let mut actions = match facts.state {
        TeamState::Splitting => splitting(facts),
        TeamState::Building => building(facts),
        TeamState::Integrating => integrating(facts),
        TeamState::Checking => checking(facts),
        TeamState::Reviewing => reviewing(facts),
        TeamState::Waiting
        | TeamState::Held
        | TeamState::Blocked
        | TeamState::Passed
        | TeamState::Stopped => return Vec::new(),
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
            vec![
                TeamAction::FallBackToOnePart,
                TeamAction::AdvanceTo(TeamState::Building),
            ]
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
    next_merge_of(facts.parts)
}

/// The merge to do now: a clean merge, a conflict to resolve, or a block after failed resolutions.
fn merge_action(facts: &TeamFacts<'_>) -> Option<TeamAction> {
    match facts.merge {
        MergeFact::Running => None,
        MergeFact::Conflict { position, failed } if failed >= CONFLICT_ATTEMPTS_MAX => {
            Some(TeamAction::Block {
                reason: format!(
                    "Team: merge conflict of part {} {CONFLICT_UNRESOLVED_TEXT} {failed} attempts",
                    position + 1
                ),
            })
        }
        MergeFact::Conflict { position, .. } => Some(TeamAction::ResolveConflict { position }),
        MergeFact::Idle => next_merge(facts).map(|position| TeamAction::MergePart { position }),
    }
}

fn building(facts: &TeamFacts<'_>) -> Vec<TeamAction> {
    if let Some(reason) = exhausted(facts) {
        return block(reason);
    }
    if !facts.parts.iter().any(|part| is_pending(facts, part)) {
        return vec![TeamAction::AdvanceTo(TeamState::Integrating)];
    }
    let mut actions = Vec::new();
    if let Some(action) = merge_action(facts) {
        if matches!(action, TeamAction::Block { .. }) {
            return vec![action];
        }
        actions.push(action);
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
    match merge_action(facts) {
        Some(action) => vec![action],
        None if facts.merge == MergeFact::Running => vec![],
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
    if facts.reviewers == 0 {
        return vec![TeamAction::Pass];
    }
    if facts.tree_changed {
        return block(String::from(TREE_MOVED_TEXT));
    }
    match facts.reviews {
        ReviewsFact::NotStarted => vec![TeamAction::StartReviewers],
        ReviewsFact::Running => vec![],
        ReviewsFact::Settled {
            missing, restarts, ..
        } if missing > 0 => {
            if restarts < REVIEW_RESTARTS_MAX {
                vec![TeamAction::RestartReviewers]
            } else {
                block(String::from(NO_VERDICT_TEXT))
            }
        }
        ReviewsFact::Settled { changes: true, .. } => after_round(facts, RoundVerdict::Changes),
        ReviewsFact::Settled { changes: false, .. } => after_round(facts, RoundVerdict::Pass),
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
        merge: MergeFact,
        reviewers: usize,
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
                merge: MergeFact::Idle,
                reviewers: 2,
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
                reviewers: self.reviewers,
                max_attempts: 2,
                split: self.split,
                parts: &parts,
                merge: self.merge,
                checks: self.checks,
                reviews: self.reviews,
                tree_changed: self.tree_changed,
                budget: self.budget,
            })
        }
    }

    fn settled(changes: bool, missing: usize, restarts: u32) -> ReviewsFact {
        ReviewsFact::Settled {
            changes,
            missing,
            restarts,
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
        assert_eq!(
            team.actions(),
            [
                TeamAction::FallBackToOnePart,
                TeamAction::AdvanceTo(TeamState::Building)
            ]
        );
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
        team.merge = MergeFact::Running;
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
        merging.merge = MergeFact::Running;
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
        team.reviews = settled(false, 0, 0);
        assert_eq!(team.actions(), [TeamAction::Pass]);
    }

    #[test]
    fn changes_open_the_next_round_and_round_three_blocks() {
        let mut team = Fixture::new(TeamState::Reviewing);
        team.reviews = settled(true, 0, 0);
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
        team.reviews = settled(false, 0, 0);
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
        idle.reviews = settled(false, 0, 0);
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

    #[test]
    fn no_round_opens_while_a_reviewer_still_runs() {
        let mut team = Fixture::new(TeamState::Reviewing);
        team.reviews = ReviewsFact::Running;
        assert_eq!(team.actions(), []);
    }

    #[test]
    fn a_reviewer_without_a_verdict_is_restarted_once_then_the_team_blocks() {
        let mut team = Fixture::new(TeamState::Reviewing);
        team.reviews = settled(true, 1, 0);
        assert_eq!(team.actions(), [TeamAction::RestartReviewers]);
        team.reviews = settled(false, 1, 0);
        assert_eq!(team.actions(), [TeamAction::RestartReviewers]);
        team.reviews = settled(true, 1, REVIEW_RESTARTS_MAX);
        assert_eq!(
            block_text(&team.actions()),
            "Team: a reviewer ended without a valid verdict"
        );
    }

    #[test]
    fn a_team_without_reviewers_in_reviewing_passes_and_never_starts_them() {
        let mut team = Fixture::new(TeamState::Reviewing);
        team.reviewers = 0;
        assert_eq!(team.actions(), [TeamAction::Pass]);
    }

    #[test]
    fn a_conflict_starts_a_resolver_and_the_second_failure_blocks() {
        for state in [TeamState::Integrating, TeamState::Building] {
            let mut team = Fixture::new(state).part(Built, 1, &["src"]);
            if state == TeamState::Building {
                team = team.part(Waiting, 0, &["web"]);
            }
            team.merge = MergeFact::Conflict {
                position: 0,
                failed: 0,
            };
            assert!(
                team.actions()
                    .contains(&TeamAction::ResolveConflict { position: 0 })
            );
            team.merge = MergeFact::Conflict {
                position: 0,
                failed: 1,
            };
            assert!(
                team.actions()
                    .contains(&TeamAction::ResolveConflict { position: 0 })
            );
            team.merge = MergeFact::Conflict {
                position: 0,
                failed: 2,
            };
            assert_eq!(
                block_text(&team.actions()),
                "Team: merge conflict of part 1 not resolved after 2 attempts"
            );
        }
    }

    #[test]
    fn a_held_budget_stops_the_conflict_resolver_but_not_a_clean_merge() {
        let mut team = Fixture::new(TeamState::Integrating).part(Built, 1, &["src"]);
        team.budget = TeamBudgetCheck::Hold;
        team.merge = MergeFact::Conflict {
            position: 0,
            failed: 0,
        };
        assert_eq!(team.actions(), [TeamAction::Hold]);
        team.merge = MergeFact::Idle;
        assert_eq!(team.actions(), [TeamAction::MergePart { position: 0 }]);
    }

    #[test]
    fn a_pending_part_sends_integrating_back_to_building() {
        let team = Fixture::new(TeamState::Integrating)
            .part(Built, 1, &["src"])
            .part(Waiting, 0, &["web"]);
        assert_eq!(team.actions(), [TeamAction::AdvanceTo(TeamState::Building)]);
    }

    #[test]
    fn integrating_blocks_on_a_part_with_its_attempts_used_up() {
        let team = Fixture::new(TeamState::Integrating)
            .part(Built, 1, &["src"])
            .part(Failed, 2, &["web"]);
        assert_eq!(
            block_text(&team.actions()),
            "Team: part 2 failed after 2 attempts"
        );
    }

    #[test]
    fn a_held_budget_drops_every_action_that_starts_a_member_run() {
        let held = |mut team: Fixture| {
            team.budget = TeamBudgetCheck::Hold;
            team.actions()
        };
        let only_hold = [TeamAction::Hold];
        assert_eq!(held(Fixture::new(TeamState::Splitting)), only_hold);
        let mut changes = Fixture::new(TeamState::Reviewing);
        changes.reviews = settled(true, 0, 0);
        assert_eq!(held(changes), only_hold);
        let mut checks = Fixture::new(TeamState::Checking);
        checks.checks = ChecksFact::Failed;
        assert_eq!(held(checks), only_hold);
        assert_eq!(held(Fixture::new(TeamState::Reviewing)), only_hold);
        let mut restart = Fixture::new(TeamState::Reviewing);
        restart.reviews = settled(false, 1, 0);
        assert_eq!(held(restart), only_hold);
    }

    fn resolver(position: usize, state: ResolverState) -> ResolverRun {
        ResolverRun { position, state }
    }

    #[test]
    fn no_resolver_run_leaves_the_merge_idle() {
        assert_eq!(merge_fact(Some(0), &[]), MergeFact::Idle);
        assert_eq!(merge_fact(None, &[]), MergeFact::Idle);
    }

    #[test]
    fn one_running_resolver_holds_every_merge_of_the_team() {
        let runs = [
            resolver(2, ResolverState::Failed),
            resolver(1, ResolverState::Running),
        ];
        assert_eq!(merge_fact(Some(0), &runs), MergeFact::Running);
        assert_eq!(merge_fact(None, &runs), MergeFact::Running);
    }

    #[test]
    fn failed_resolvers_of_the_next_part_count_and_paused_ones_do_not() {
        let runs = [
            resolver(0, ResolverState::Failed),
            resolver(1, ResolverState::Failed),
            resolver(0, ResolverState::Paused),
        ];
        assert_eq!(
            merge_fact(Some(0), &runs),
            MergeFact::Conflict {
                position: 0,
                failed: 1
            }
        );
        let twice = [runs[0], runs[0], runs[2]];
        assert_eq!(
            merge_fact(Some(0), &twice),
            MergeFact::Conflict {
                position: 0,
                failed: CONFLICT_ATTEMPTS_MAX
            }
        );
        // a part never tried has no conflict yet; paused runs alone leave it idle
        assert_eq!(merge_fact(Some(2), &runs), MergeFact::Idle);
        assert_eq!(merge_fact(Some(0), &[runs[2]]), MergeFact::Idle);
    }

    #[test]
    fn the_next_merge_is_the_built_part_with_the_lowest_position() {
        let touches: Vec<String> = Vec::new();
        let part = |position, state| StepPart {
            position,
            state,
            attempts: 1,
            touches: &touches,
        };
        let parts = [
            part(0, Merged),
            part(2, Built),
            part(1, Built),
            part(3, Waiting),
        ];
        assert_eq!(next_merge_of(&parts), Some(1));
        assert_eq!(next_merge_of(&parts[..1]), None);
    }

    #[test]
    fn the_fallback_part_is_not_held_back_by_a_budget() {
        let mut team = Fixture::new(TeamState::Splitting);
        team.split = SplitFact::Idle {
            failed: SPLIT_ATTEMPTS_MAX,
        };
        team.budget = TeamBudgetCheck::Hold;
        assert_eq!(team.actions().len(), 2);
    }
}
