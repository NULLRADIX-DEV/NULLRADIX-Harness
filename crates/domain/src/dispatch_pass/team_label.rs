use super::escalation::first_value;

/// Label asking for a team, such as `team:default`.
pub const TEAM_LABEL_PREFIX: &str = "team:";
/// The value of a `team:` label that keeps the ticket with one agent.
pub const TEAM_SINGLE: &str = "single";

/// The text of the first `team:` label, a template name or `single`.
#[must_use]
pub fn team_label(labels: &[String]) -> Option<&str> {
    first_value(labels, TEAM_LABEL_PREFIX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn the_first_team_label_is_read_and_blank_ones_are_not() {
        assert_eq!(team_label(&labels(&["auto", "team: fast "])), Some("fast"));
        assert_eq!(
            team_label(&labels(&["team:single", "team:x"])),
            Some("single")
        );
        assert_eq!(team_label(&labels(&["team:  "])), None);
        assert_eq!(team_label(&labels(&["teams:x", "model:opus"])), None);
    }
}
