use super::state::RoundVerdict;

/// What follows a finished round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoundDecision {
    Pass,
    /// Fix builders start this round.
    NextRound(u32),
    /// The rounds are used up and a person decides.
    Block,
}

/// Checks and reviews share the counter; a round that needs changes opens the next while it fits.
#[must_use]
pub fn decide_round(round: u32, max_rounds: u32, verdict: RoundVerdict) -> RoundDecision {
    match verdict {
        RoundVerdict::Pass => RoundDecision::Pass,
        RoundVerdict::Changes | RoundVerdict::FailedChecks if round < max_rounds => {
            RoundDecision::NextRound(round + 1)
        }
        RoundVerdict::Changes | RoundVerdict::FailedChecks => RoundDecision::Block,
    }
}

/// The reason on the blocked ticket.
#[must_use]
pub fn rounds_used_up_text(round: u32, max_rounds: u32) -> String {
    format!("Team: review rounds used up ({round}/{max_rounds})")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pass_ends_the_team_in_any_round() {
        assert_eq!(decide_round(1, 3, RoundVerdict::Pass), RoundDecision::Pass);
        assert_eq!(decide_round(3, 3, RoundVerdict::Pass), RoundDecision::Pass);
    }

    #[test]
    fn changes_and_failed_checks_open_the_next_round_while_it_fits() {
        for verdict in [RoundVerdict::Changes, RoundVerdict::FailedChecks] {
            assert_eq!(decide_round(1, 3, verdict), RoundDecision::NextRound(2));
            assert_eq!(decide_round(2, 3, verdict), RoundDecision::NextRound(3));
        }
    }

    #[test]
    fn round_three_with_changes_blocks() {
        assert_eq!(
            decide_round(3, 3, RoundVerdict::Changes),
            RoundDecision::Block
        );
        assert_eq!(
            decide_round(3, 3, RoundVerdict::FailedChecks),
            RoundDecision::Block
        );
        assert_eq!(
            decide_round(1, 1, RoundVerdict::Changes),
            RoundDecision::Block
        );
        assert_eq!(
            rounds_used_up_text(3, 3),
            "Team: review rounds used up (3/3)"
        );
    }
}
