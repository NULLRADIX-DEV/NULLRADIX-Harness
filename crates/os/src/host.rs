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
    local_host_name().unwrap_or_else(unix_name)
}

/// `scutil` may hang when the system is busy; it gets two seconds.
#[cfg(target_os = "macos")]
fn local_host_name() -> Option<String> {
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let output = std::process::Command::new("scutil")
            .args(["--get", "LocalHostName"])
            .output();
        // nobody waits any more when the receiver is gone
        let _ = send.send(output);
    });
    let output = receive
        .recv_timeout(std::time::Duration::from_secs(2))
        .ok()?
        .ok()?;
    let name = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (output.status.success() && !name.is_empty()).then_some(name)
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
