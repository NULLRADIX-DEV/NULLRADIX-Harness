use crate::{CLAUDE_TOOLS, DEFAULT_ALLOWED_TOOLS, DispatcherConfig};

/// `--allowedTools` names: the built-in ones, the defaults and those `config` allows, each once.
#[must_use]
pub fn known_tools(config: &DispatcherConfig) -> Vec<String> {
    let mut tools: Vec<String> = Vec::new();
    let named = CLAUDE_TOOLS
        .into_iter()
        .chain(DEFAULT_ALLOWED_TOOLS)
        .chain(config.claude.allowed_tools.iter().map(String::as_str));
    for tool in named {
        if !tools.iter().any(|known| known == tool) {
            tools.push(tool.to_owned());
        }
    }
    tools
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_tools_add_the_tools_the_configuration_allows_after_the_built_in_ones() {
        let mut config = DispatcherConfig::default();
        config.claude.allowed_tools =
            vec![String::from("Read"), String::from("Bash(cargo test:*)")];
        let tools = known_tools(&config);
        assert_eq!(tools[..CLAUDE_TOOLS.len()], CLAUDE_TOOLS);
        assert!(tools.contains(&String::from("Bash(git diff:*)")));
        assert_eq!(tools.last().map(String::as_str), Some("Bash(cargo test:*)"));
        assert_eq!(tools.iter().filter(|tool| *tool == "Read").count(), 1);
    }
}
