/// Label asking for a team, such as `team:default`.
pub const TEAM_LABEL_PREFIX: &str = "team:";
/// The value of a `team:` label that keeps the ticket with one agent.
pub const TEAM_SINGLE: &str = "single";

/// The text of the `team:` label: `single` if any label says so, else the first nonblank one.
#[must_use]
pub fn team_label(labels: &[String]) -> Option<&str> {
    let mut values = labels
        .iter()
        .filter_map(|label| label.strip_prefix(TEAM_LABEL_PREFIX))
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let first = values.next()?;
    Some(
        if first == TEAM_SINGLE || values.any(|value| value == TEAM_SINGLE) {
            TEAM_SINGLE
        } else {
            first
        },
    )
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
        assert_eq!(team_label(&labels(&["team: ", "team:fast"])), Some("fast"));
    }

    #[test]
    fn team_single_wins_wherever_it_stands() {
        assert_eq!(
            team_label(&labels(&["team:fast", "team:single"])),
            Some("single")
        );
        assert_eq!(
            team_label(&labels(&["team: ", "team:fast", "x", "team:single"])),
            Some("single")
        );
    }
}
