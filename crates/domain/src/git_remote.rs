//! The git remote of a repository in one spelling, so clones of it can be told to be one project.

/// Longest normalized remote; the project column holds the same.
pub const REMOTE_URL_MAX: usize = 2000;

/// The schemes of a remote that names a host; anything else (`file`, a path) names no remote.
const SCHEMES: [&str; 5] = ["http", "https", "ssh", "git", "git+ssh"];

/// `host/owner/repo` in lower case from a remote URL, or none; user info, port and `.git` drop out.
#[must_use]
pub fn normalize_remote(url: &str) -> Option<String> {
    let url = url.trim();
    if url.is_empty() || url.chars().any(char::is_control) {
        return None;
    }
    let (host, path) = match url.split_once("://") {
        Some((scheme, rest)) => {
            if !SCHEMES.contains(&scheme.to_ascii_lowercase().as_str()) {
                return None;
            }
            let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
            (host_of(authority)?, path)
        }
        None => scp_like(url)?,
    };
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => return None,
            _ => parts.push(part),
        }
    }
    let last = parts.pop()?;
    let name = strip_git(last);
    if name.is_empty() {
        return None;
    }
    parts.push(name);
    let text = format!("{host}/{}", parts.join("/")).to_lowercase();
    (text.chars().count() <= REMOTE_URL_MAX).then_some(text)
}

/// `host` and the path of `user@host:path`; a drive path such as `C:\repo` is no remote.
fn scp_like(url: &str) -> Option<(String, &str)> {
    let (left, path) = url.split_once(':')?;
    if left.contains(['/', '\\']) || left.chars().count() < 2 {
        return None;
    }
    Some((host_of(left)?, path))
}

/// The host of `user:secret@host:port`, without user info and port.
fn host_of(authority: &str) -> Option<String> {
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let host = if let Some(inner) = host.strip_prefix('[') {
        inner.split_once(']')?.0
    } else {
        host.split(':').next().unwrap_or_default()
    };
    let valid = !host.is_empty()
        && host
            .chars()
            .all(|letter| letter.is_alphanumeric() || matches!(letter, '.' | '-' | '_' | ':'));
    valid.then(|| host.to_lowercase())
}

/// The name without a trailing `.git`, in any letter case.
fn strip_git(name: &str) -> &str {
    let cut = name.len().saturating_sub(4);
    match name.get(cut..) {
        Some(tail) if tail.eq_ignore_ascii_case(".git") => &name[..cut],
        _ => name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn same(text: &str) -> String {
        normalize_remote(text).unwrap_or_else(|| panic!("{text} should name a remote"))
    }

    #[test]
    fn spellings_of_one_repository_give_one_text() {
        let want = "github.com/acme/arches";
        for url in [
            "https://github.com/acme/arches",
            "https://github.com/acme/arches.git",
            "https://github.com/acme/arches/",
            "https://github.com/acme/arches.git/",
            "http://github.com/acme/arches",
            "git://github.com/acme/arches.git",
            "ssh://git@github.com/acme/arches.git",
            "ssh://git@github.com:22/acme/arches.git",
            "git+ssh://git@github.com/acme/arches",
            "git@github.com:acme/arches.git",
            "git@github.com:acme/arches",
            "github.com:acme/arches.git",
            "https://token:x-oauth@github.com/acme/arches.git",
            "https://me@github.com:443/acme/arches.git?x=1#top",
            "  https://github.com/acme/arches.git\n",
        ] {
            assert_eq!(same(url), want, "{url}");
        }
    }

    #[test]
    fn letter_case_and_repeated_slashes_do_not_matter() {
        let want = "github.com/acme/arches";
        for url in [
            "HTTPS://GitHub.COM/Acme/Arches.GIT",
            "git@GITHUB.com:ACME/Arches.Git",
            "https://github.com//acme///arches",
            "https://github.com/acme/./arches",
        ] {
            assert_eq!(same(url), want, "{url}");
        }
    }

    #[test]
    fn deeper_paths_and_other_hosts_stay_apart() {
        assert_eq!(
            same("https://dev.azure.com/org/proj/_git/arches"),
            "dev.azure.com/org/proj/_git/arches"
        );
        assert_eq!(
            same("git@gitlab.example.com:group/sub/arches.git"),
            "gitlab.example.com/group/sub/arches"
        );
        assert_ne!(
            same("https://github.com/acme/arches"),
            same("https://github.com/fork/arches")
        );
        assert_ne!(
            same("https://github.com/acme/arches"),
            same("https://gitlab.com/acme/arches")
        );
    }

    #[test]
    fn a_name_that_only_ends_like_git_keeps_its_letters() {
        assert_eq!(same("https://h.com/o/digit"), "h.com/o/digit");
        assert_eq!(same("https://h.com/o/x.github"), "h.com/o/x.github");
        assert_eq!(same("https://h.com/o/.git.git"), "h.com/o/.git");
        assert_eq!(same("https://h.com/o/\u{e9}.git"), "h.com/o/\u{e9}");
    }

    #[test]
    fn user_info_never_survives() {
        let text = same("https://ghp_secret123:x@github.com/acme/arches.git");
        assert!(
            !text.contains("ghp_secret123") && !text.contains('@'),
            "{text}"
        );
        assert_eq!(same("ssh://deploy:pw@h.example/a/b"), "h.example/a/b");
    }

    #[test]
    fn ipv6_hosts_keep_their_address() {
        assert_eq!(same("https://[::1]:8443/a/b.git"), "::1/a/b");
    }

    #[test]
    fn local_paths_and_odd_text_name_no_remote() {
        for url in [
            "",
            "   ",
            "/srv/git/arches.git",
            "./arches",
            "../arches",
            "C:\\work\\arches",
            "C:/work/arches",
            "\\\\server\\share\\arches",
            "file:///srv/arches.git",
            "ftp://host/a/b",
            "https://github.com",
            "https://github.com/",
            "https://github.com/.git",
            "https://github.com/acme/../arches",
            "git@github.com:",
            "git@:acme/arches",
            "https:///acme/arches",
            "arches",
            "a b:c/d",
            "https://git hub.com/a/b",
            "https://github.com/a/b\u{0}",
        ] {
            assert_eq!(normalize_remote(url), None, "{url:?}");
        }
    }

    #[test]
    fn a_very_long_remote_is_refused() {
        let long = format!("https://h.com/{}", "a".repeat(REMOTE_URL_MAX));
        assert_eq!(normalize_remote(&long), None);
        let fits = format!("https://h.com/{}", "a".repeat(REMOTE_URL_MAX - 6));
        assert_eq!(
            normalize_remote(&fits).map(|text| text.len()),
            Some(REMOTE_URL_MAX)
        );
    }
}
