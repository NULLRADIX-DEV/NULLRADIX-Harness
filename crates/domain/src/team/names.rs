/// The part as its names spell it: `2` in round 1, `2-r2` in later rounds.
#[must_use]
pub fn part_label(position: u32, round: u32) -> String {
    let number = position.saturating_add(1);
    if round <= 1 {
        number.to_string()
    } else {
        format!("{number}-r{round}")
    }
}

/// The branch a builder commits on: `team/<KEY>/<label>`.
#[must_use]
pub fn part_branch(key: &str, label: &str) -> String {
    format!("team/{key}/{label}")
}

/// The subject of the builder folder `build-<subject>`: the branch after `team/`, `/` as `-`.
#[must_use]
pub fn branch_subject(branch: &str) -> String {
    let name = branch.strip_prefix("team/").unwrap_or(branch);
    name.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .take(64)
        .collect()
}

/// The key a builder launch is held under while it sets up: `<KEY>#<label>`.
#[must_use]
pub fn part_launch_key(key: &str, label: &str) -> String {
    format!("{key}#{label}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_is_named_by_its_number_and_later_rounds() {
        assert_eq!(part_label(0, 1), "1");
        assert_eq!(part_label(2, 1), "3");
        assert_eq!(part_label(1, 2), "2-r2");
        assert_eq!(part_label(8, 3), "9-r3");
    }

    #[test]
    fn branch_folder_subject_and_launch_key_share_the_label() {
        assert_eq!(part_branch("ARC-0001", "2"), "team/ARC-0001/2");
        assert_eq!(branch_subject("team/ARC-0001/2-r2"), "ARC-0001-2-r2");
        assert_eq!(branch_subject("team/ARC-0001/1-3"), "ARC-0001-1-3");
        assert_eq!(branch_subject("team/a b/\u{e9}.x"), "a-b---x");
        assert_eq!(branch_subject(&"x".repeat(80)).len(), 64);
        assert_eq!(part_launch_key("ARC-0001", "2"), "ARC-0001#2");
    }
}
