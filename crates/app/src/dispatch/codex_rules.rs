//! What Codex work and merge runs may not run: one list for the prompt and the rules file.

use super::invocation::WORK_DENIED_TOOLS;

/// The commands of the work denials, as the words a command starts with.
fn forbidden_commands() -> Vec<Vec<String>> {
    WORK_DENIED_TOOLS
        .iter()
        .filter_map(|rule| {
            let command = rule.strip_prefix("Bash(")?.strip_suffix(":*)")?;
            (!command.contains('*')).then(|| command.split(' ').map(str::to_owned).collect())
        })
        .collect()
}

/// Wildcard flags (--profile, --home) are prompt-only; the agent token checks are the guard.
fn forbidden_flags() -> Vec<String> {
    let mut flags: Vec<String> = Vec::new();
    let wildcard = |rule: &&&str| {
        rule.strip_prefix("Bash(")
            .and_then(|rest| rest.strip_suffix(":*)"))
            .is_none_or(|command| command.contains('*'))
    };
    for rule in WORK_DENIED_TOOLS.iter().filter(wildcard) {
        for word in rule.split([' ', '(', ')', ':']) {
            let flag = word.trim_end_matches('*').split('=').next().unwrap_or("");
            if flag.starts_with("--") && !flags.iter().any(|known| known == flag) {
                flags.push(flag.to_owned());
            }
        }
    }
    flags
}

/// The sentence of the work and merge prompt naming what the run may not run.
#[must_use]
pub fn forbidden_note() -> String {
    let commands: Vec<String> = forbidden_commands()
        .iter()
        .map(|words| words.join(" "))
        .collect();
    let flags = forbidden_flags().join(" and ");
    format!(
        "Never run these commands: {}. Never pass {flags} to nullradix.",
        commands.join(", ")
    )
}

/// The content of `rules/nullradix.rules` in the Codex home of a work or merge run.
#[must_use]
pub fn rules_file() -> String {
    let mut lines = vec![String::from(
        "# Written by NULLRADIX before every work or merge run.",
    )];
    for words in forbidden_commands() {
        let mut pattern = vec![String::from("[\"nullradix\", \"nullradix.exe\"]")];
        pattern.extend(words.iter().skip(1).map(|word| format!("\"{word}\"")));
        lines.push(format!(
            "prefix_rule(pattern=[{}], decision=\"forbidden\", justification=\"{}\")",
            pattern.join(", "),
            "NULLRADIX runs may not use this command"
        ));
    }
    lines.push(String::new());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rules_forbid_every_plain_command_of_the_work_denials() {
        let rules = rules_file();
        for needle in [
            "pattern=[[\"nullradix\", \"nullradix.exe\"], \"run\"]",
            "pattern=[[\"nullradix\", \"nullradix.exe\"], \"serve\"]",
            "pattern=[[\"nullradix\", \"nullradix.exe\"], \"account\"]",
            "pattern=[[\"nullradix\", \"nullradix.exe\"], \"ticket\", \"merge\"]",
            "pattern=[[\"nullradix\", \"nullradix.exe\"], \"--profile\"]",
            "pattern=[[\"nullradix\", \"nullradix.exe\"], \"--home\"]",
        ] {
            assert!(rules.contains(needle), "{needle}");
        }
        let lines = rules.lines().filter(|line| line.starts_with("prefix_rule"));
        assert!(
            lines
                .clone()
                .all(|line| line.contains("decision=\"forbidden\""))
        );
        assert_eq!(lines.count(), forbidden_commands().len());
    }

    #[test]
    fn the_prompt_names_the_same_commands_and_the_flags_a_rule_cannot_match() {
        let note = forbidden_note();
        for needle in [
            "nullradix run,",
            "nullradix ticket merge",
            "nullradix account",
            "--profile",
            "--home",
        ] {
            assert!(note.contains(needle), "{needle}");
        }
    }
}
