//! Takes a secret out of a text, in every form a channel may echo it back.

/// What stands in the place of a secret.
const MARK: &str = "[secret]";
/// Shortest part of a URL or token that is redacted on its own.
const PART_MIN: usize = 16;

/// The text with the secret replaced by `[secret]`, also when it comes back encoded or in pieces.
#[must_use]
pub fn redact(text: &str, secret: &str) -> String {
    replace(text, secret, MARK)
}

/// The text with the secret replaced by `with`, in its forms, also with `%XX` decoded first.
#[must_use]
pub fn replace(text: &str, secret: &str, with: &str) -> String {
    let needles = forms(secret);
    if needles.is_empty() {
        return text.to_owned();
    }
    let plain = text.as_bytes().to_ascii_lowercase();
    let (decoded, starts, ends) = decode(&plain);
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for needle in &needles {
        let needle = needle.as_bytes();
        ranges.extend(find_all(&plain, needle).map(|at| (at, at + needle.len())));
        ranges
            .extend(find_all(&decoded, needle).map(|at| (starts[at], ends[at + needle.len() - 1])));
    }
    if ranges.is_empty() {
        return text.to_owned();
    }
    ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, end) in ranges {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut done = 0;
    for (start, end) in merged {
        out.extend_from_slice(&bytes[done..start]);
        out.extend_from_slice(with.as_bytes());
        done = end;
    }
    out.extend_from_slice(&bytes[done..]);
    String::from_utf8_lossy(&out).into_owned()
}

/// Where `needle` starts in `haystack`.
fn find_all<'a>(haystack: &'a [u8], needle: &'a [u8]) -> impl Iterator<Item = usize> + 'a {
    haystack
        .windows(needle.len())
        .enumerate()
        .filter(move |(_, window)| *window == needle)
        .map(|(at, _)| at)
}

/// The bytes with `%XX` escapes decoded, and for each byte where it starts and ends in the input.
fn decode(bytes: &[u8]) -> (Vec<u8>, Vec<usize>, Vec<usize>) {
    let mut out = Vec::with_capacity(bytes.len());
    let mut starts = Vec::with_capacity(bytes.len());
    let mut ends = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let escaped = match bytes[at..] {
            [b'%', high, low, ..] => hex(high).zip(hex(low)).map(|(h, l)| h * 16 + l),
            _ => None,
        };
        let (byte, width) = escaped.map_or((bytes[at], 1), |byte| (byte, 3));
        out.push(byte.to_ascii_lowercase());
        starts.push(at);
        ends.push(at + width);
        at += width;
    }
    (out, starts, ends)
}

const fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Every lower case spelling of the secret: raw, percent-encoded, JSON-escaped, in parts.
#[must_use]
pub fn forms(secret: &str) -> Vec<String> {
    if secret.is_empty() {
        return Vec::new();
    }
    let mut bases = vec![secret.to_owned()];
    bases.extend(
        secret
            .split(['/', ':'])
            .filter(|part| part.len() >= PART_MIN)
            .map(str::to_owned),
    );
    let mut forms = Vec::new();
    for base in &bases {
        forms.push(base.clone());
        forms.push(base.replace('/', "\\/"));
        let json = base.replace('\\', "\\\\").replace('"', "\\\"");
        forms.push(json.replace('/', "\\/"));
        forms.push(json);
        for keep_marks in [false, true] {
            forms.push(percent(base, keep_marks, false));
            forms.push(percent(base, keep_marks, true));
        }
    }
    let mut forms: Vec<String> = forms
        .into_iter()
        .map(|form| form.to_ascii_lowercase())
        .collect();
    forms.sort_unstable();
    forms.dedup();
    forms.retain(|form| !form.is_empty());
    forms
}

/// Percent-encodes everything but letters and digits, and the marks `-._~` when `keep_marks`.
fn percent(text: &str, keep_marks: bool, lower: bool) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(text.len() * 2);
    for byte in text.bytes() {
        let keep = byte.is_ascii_alphanumeric()
            || (keep_marks && matches!(byte, b'-' | b'.' | b'_' | b'~'));
        if keep {
            out.push(char::from(byte));
        } else if lower {
            let _ = write!(out, "%{byte:02x}");
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const WEBHOOK: &str =
        "https://discord.com/api/webhooks/123456789012345678/abcdefghijklmnopqrstuvwxyz-ABC_def";
    const TOKEN: &str = "abcdefghijklmnopqrstuvwxyz-ABC_def";

    #[test]
    fn every_occurrence_of_the_secret_goes() {
        let text = format!("one {TOKEN} two {TOKEN}");
        assert_eq!(redact(&text, TOKEN), "one [secret] two [secret]");
    }

    #[test]
    fn nothing_is_redacted_without_a_secret_or_a_match() {
        assert_eq!(redact("plain text", ""), "plain text");
        assert_eq!(redact("plain text", "other-secret"), "plain text");
    }

    #[test]
    fn a_percent_encoded_secret_goes_in_both_cases_of_hex() {
        let upper = "bad%3A%2F%2Fhost%2Fabcdefghijklmnopqrstuvwxyz%2DABC%5Fdef";
        let lower = upper.to_ascii_lowercase();
        for text in [upper.to_owned(), lower] {
            let out = redact(&text, WEBHOOK);
            assert!(!out.contains("abcdefghijklmnopqrstuvwxyz"), "{out}");
        }
        let whole = redact(
            "see https%3A%2F%2Fdiscord.com%2Fapi%2Fwebhooks%2F123456789012345678%2Fabcdefghijklmnopqrstuvwxyz-ABC_def end",
            WEBHOOK,
        );
        assert_eq!(whole, "see [secret] end");
    }

    #[test]
    fn the_token_segment_of_a_webhook_goes_alone_and_encoded() {
        for echo in [
            format!("path /api/webhooks/123456789012345678/{TOKEN} unknown"),
            format!("token {TOKEN}"),
            format!("token {}", TOKEN.replace('-', "%2D").replace('_', "%5F")),
        ] {
            let out = redact(&echo, WEBHOOK);
            assert!(!out.contains("abcdefghijklmnopqrstuvwxyz"), "{out}");
            assert!(out.contains(MARK), "{out}");
        }
    }

    #[test]
    fn a_secret_echoed_in_another_case_or_json_escaped_goes_too() {
        let shouted = redact(&format!("bad {}", TOKEN.to_ascii_uppercase()), TOKEN);
        assert_eq!(shouted, "bad [secret]");
        let escaped = redact(
            r"url https:\/\/discord.com\/api\/webhooks\/1\/x",
            "https://discord.com/api/webhooks/1/x",
        );
        assert_eq!(escaped, "url [secret]");
    }

    #[test]
    fn touching_and_overlapping_matches_become_one_mark() {
        assert_eq!(redact(&format!("{TOKEN}{TOKEN}"), TOKEN), "[secret]");
        let overlapping = redact(&format!("x {WEBHOOK} y"), WEBHOOK);
        assert_eq!(overlapping, "x [secret] y");
    }

    #[test]
    fn a_json_escaped_quote_and_backslash_go_too() {
        let secret = "pa\"ss\\word-with-a-long-tail";
        let out = redact(r#"said "pa\"ss\\word-with-a-long-tail" twice"#, secret);
        assert_eq!(out, "said \"[secret]\" twice");
    }

    #[test]
    fn mixed_percent_encoding_is_read_before_matching() {
        let mixed = "bad abcdefghij%6Blmnopqrstuvwxyz%2dABC_def end";
        assert_eq!(redact(mixed, TOKEN), "bad [secret] end");
        let half = "go https%3A//discord.com/api%2Fwebhooks/123456789012345678/abcdefghijklmnopqrstuvwxyz-ABC_def!";
        assert_eq!(redact(half, WEBHOOK), "go [secret]!");
        let plain_percent = "100% sure %zz and %4";
        assert_eq!(redact(plain_percent, TOKEN), plain_percent);
    }

    #[test]
    fn text_beside_a_match_keeps_its_characters() {
        let out = redact(&format!("\u{e9}t\u{e9} {TOKEN} \u{fc}ber %C3%A9"), TOKEN);
        assert_eq!(out, "\u{e9}t\u{e9} [secret] \u{fc}ber %C3%A9");
    }

    #[test]
    fn short_parts_of_a_url_stay_readable() {
        let out = redact("host discord.com api webhooks", WEBHOOK);
        assert_eq!(out, "host discord.com api webhooks");
    }
}
