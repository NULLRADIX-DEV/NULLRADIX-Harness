/// The name the system gives this computer; empty when it does not say.
#[must_use]
#[cfg(unix)]
pub fn host_name() -> String {
    nix::unistd::gethostname()
        .ok()
        .and_then(|name| name.into_string().ok())
        .unwrap_or_default()
}

/// The name the system gives this computer; empty when it does not say.
#[must_use]
#[cfg(not(unix))]
pub fn host_name() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_default()
}
