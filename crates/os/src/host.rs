/// The name the system gives this computer, short and lower case; empty when it says none.
#[must_use]
pub fn host_name() -> String {
    short_name(&raw_name())
}

/// The part before the first dot, lower case: a network may add or drop the rest.
fn short_name(name: &str) -> String {
    name.trim()
        .split('.')
        .next()
        .unwrap_or_default()
        .to_lowercase()
}

#[cfg(target_os = "macos")]
fn raw_name() -> String {
    // the host name of a Mac follows the network; this name is the one it keeps
    let local = std::process::Command::new("scutil")
        .args(["--get", "LocalHostName"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|name| !name.is_empty());
    local.unwrap_or_else(unix_name)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn raw_name() -> String {
    unix_name()
}

#[cfg(unix)]
fn unix_name() -> String {
    nix::unistd::gethostname()
        .ok()
        .and_then(|name| name.into_string().ok())
        .unwrap_or_default()
}

#[cfg(not(unix))]
fn raw_name() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::short_name;

    #[test]
    fn the_name_is_the_part_before_the_first_dot_in_lower_case() {
        assert_eq!(short_name("Box.example.com"), "box");
        assert_eq!(short_name("Box.local"), "box");
        assert_eq!(short_name(" BOX "), "box");
        assert_eq!(short_name("DESKTOP-7K2"), "desktop-7k2");
        assert_eq!(short_name(""), "");
        assert_eq!(short_name(".local"), "");
    }
}
