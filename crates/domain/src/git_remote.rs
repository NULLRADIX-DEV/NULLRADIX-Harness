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
    let mut parts: Vec<String> = Vec::new();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => return None,
            _ => parts.push(decode(part)?),
        }
    }
    let last = parts.pop()?;
    let name = strip_git(&last);
    if name.is_empty() {
        return None;
    }
    parts.push(name.to_owned());
    let (host, parts) = canonical(host, parts);
    let text = format!("{host}/{}", parts.join("/")).to_lowercase();
    (text.chars().count() <= REMOTE_URL_MAX).then_some(text)
}

/// Spellings of one service's repository as one: Azure DevOps (ssh, legacy hosts), GitHub over 443.
fn canonical(host: String, parts: Vec<String>) -> (String, Vec<String>) {
    let lower = host.to_lowercase();
    if lower == "ssh.github.com" {
        return (String::from("github.com"), parts);
    }
    let azure = String::from("dev.azure.com");
    let git_url = |org: &str, project: &str, repo: &str| {
        [org, project, "_git", repo].map(str::to_owned).to_vec()
    };
    // `v3/org/project/repo` over ssh
    if matches!(
        lower.as_str(),
        "ssh.dev.azure.com" | "vs-ssh.visualstudio.com"
    ) && parts.len() == 4
        && parts[0].eq_ignore_ascii_case("v3")
    {
        return (azure, git_url(&parts[1], &parts[2], &parts[3]));
    }
    if lower == "dev.azure.com" {
        return (azure, parts);
    }
    // `org.visualstudio.com/[DefaultCollection/]project/_git/repo`
    if let Some(org) = lower.strip_suffix(".visualstudio.com")
        && !org.contains('.')
    {
        let rest: Vec<String> = match parts.first() {
            Some(first) if first.eq_ignore_ascii_case("DefaultCollection") => parts[1..].to_vec(),
            _ => parts.clone(),
        };
        if rest.len() >= 3 && rest[rest.len() - 2].eq_ignore_ascii_case("_git") {
            return (azure, [vec![org.to_owned()], rest].concat());
        }
    }
    (host, parts)
}

/// `%20` and the like back to letters; `%2F` becomes a `/` inside the part on purpose.
fn decode(part: &str) -> Option<String> {
    let bytes = part.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let pair = bytes
            .get(at + 1..at + 3)
            .and_then(|pair| std::str::from_utf8(pair).ok());
        match (
            bytes[at],
            pair.and_then(|pair| u8::from_str_radix(pair, 16).ok()),
        ) {
            (b'%', Some(byte)) => {
                out.push(byte);
                at += 3;
            }
            (byte, _) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8(out)
        .ok()
        .filter(|text| !text.chars().any(char::is_control))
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
    fn azure_devops_spellings_are_one() {
        let want = "dev.azure.com/org/proj/_git/repo";
        for url in [
            "git@ssh.dev.azure.com:v3/org/proj/repo",
            "https://dev.azure.com/org/proj/_git/repo",
            "https://org@dev.azure.com/org/proj/_git/repo",
            "https://org.visualstudio.com/proj/_git/repo",
            "https://org.visualstudio.com/DefaultCollection/proj/_git/repo",
            "org@vs-ssh.visualstudio.com:v3/org/proj/repo",
            "ssh://git@ssh.dev.azure.com/v3/Org/Proj/Repo",
        ] {
            assert_eq!(same(url), want, "{url}");
        }
        assert_eq!(
            same("https://dev.azure.com/org/my%20proj/_git/repo"),
            "dev.azure.com/org/my proj/_git/repo"
        );
        assert_eq!(
            same("git@ssh.dev.azure.com:v3/org/my%20proj/repo"),
            "dev.azure.com/org/my proj/_git/repo"
        );
    }

    #[test]
    fn on_prem_tfs_over_https_and_ssh_match() {
        assert_eq!(
            same("https://tfs.example.com/tfs/Collection/Proj/_git/Repo"),
            same("ssh://tfs.example.com:22/tfs/Collection/Proj/_git/Repo")
        );
    }

    #[test]
    fn github_over_port_443_ssh_is_github() {
        assert_eq!(
            same("ssh://git@ssh.github.com:443/acme/arches.git"),
            "github.com/acme/arches"
        );
    }

    #[test]
    fn broken_percent_escapes_stay_and_bad_bytes_are_refused() {
        assert_eq!(same("https://h.com/o/100%"), "h.com/o/100%");
        assert_eq!(same("https://h.com/o/a%zzb"), "h.com/o/a%zzb");
        assert_eq!(normalize_remote("https://h.com/o/%ff"), None);
        assert_eq!(normalize_remote("https://h.com/o/a%00b"), None);
        assert_eq!(normalize_remote("https://h.com/o/a%0ab"), None);
        assert_eq!(normalize_remote("https://h.com/o/a%7fb"), None);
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
