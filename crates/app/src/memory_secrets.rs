//! Finds keys, tokens, private keys and passwords in memory text; a hit never keeps the text.

use std::sync::LazyLock;

use nullradix_domain::{MemoryChanges, MemoryDetails, MemoryDraft, MemoryRecord};
use regex::{Captures, Regex};

use crate::{AppError, FieldProblem};

/// Shortest run of base64 or hex characters the entropy rule looks at.
pub const ENTROPY_MIN_LEN: usize = 32;
/// Bits per character a hex-only run needs; random hex of that length holds about 3.7.
pub const ENTROPY_HEX_BITS: f64 = 3.3;
/// Bits per character any other run needs; random base64 of that length holds about 4.6.
pub const ENTROPY_OTHER_BITS: f64 = 4.0;
/// Bits per character a token found by its prefix needs, which keeps `ghp_xxxx` placeholders out.
const PREFIXED_BITS: f64 = 3.2;
/// Bits per character a connection-string key needs.
const AZURE_BITS: f64 = 3.0;
/// Characters before a run in which the entropy rule looks for a key name.
const CONTEXT_CHARS: usize = 64;

/// What a hit looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretKind {
    PrivateKey,
    AwsAccessKey,
    GithubToken,
    AnthropicKey,
    OpenAiKey,
    SlackToken,
    GoogleKey,
    Jwt,
    UrlCredentials,
    Assignment,
    HighEntropy,
    StripeKey,
    GitlabToken,
    NpmToken,
    PypiToken,
    HuggingFaceToken,
    WebhookUrl,
    AzureKey,
}

impl SecretKind {
    /// Stable name for logs.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PrivateKey => "private-key",
            Self::AwsAccessKey => "aws-access-key",
            Self::GithubToken => "github-token",
            Self::AnthropicKey => "anthropic-key",
            Self::OpenAiKey => "openai-key",
            Self::SlackToken => "slack-token",
            Self::GoogleKey => "google-key",
            Self::Jwt => "jwt",
            Self::UrlCredentials => "url-credentials",
            Self::Assignment => "assignment",
            Self::HighEntropy => "high-entropy",
            Self::StripeKey => "stripe-key",
            Self::GitlabToken => "gitlab-token",
            Self::NpmToken => "npm-token",
            Self::PypiToken => "pypi-token",
            Self::HuggingFaceToken => "hugging-face-token",
            Self::WebhookUrl => "webhook-url",
            Self::AzureKey => "azure-key",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::PrivateKey => "a private key",
            Self::AwsAccessKey => "an AWS access key id",
            Self::GithubToken => "a GitHub token",
            Self::AnthropicKey => "an Anthropic API key",
            Self::OpenAiKey => "an OpenAI API key",
            Self::SlackToken => "a Slack token",
            Self::GoogleKey => "a Google API key",
            Self::Jwt => "a JSON web token",
            Self::UrlCredentials => "a password inside a URL",
            Self::Assignment => "a password, secret or token",
            Self::HighEntropy => "a random-looking key or token",
            Self::StripeKey => "a Stripe API key",
            Self::GitlabToken => "a GitLab token",
            Self::NpmToken => "an npm token",
            Self::PypiToken => "a PyPI token",
            Self::HuggingFaceToken => "a Hugging Face token",
            Self::WebhookUrl => "a webhook URL",
            Self::AzureKey => "an Azure storage or access key",
        }
    }
}

/// Where a secret was found and what kind it looks like; holds nothing of the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SecretHit {
    pub field: &'static str,
    pub kind: SecretKind,
}

/// The refusal of a write, naming the field and the kind but never the text.
#[must_use]
pub fn secret_refused(hit: SecretHit) -> AppError {
    let message = format!(
        "the {} looks like it holds {}; remove it, secrets do not belong in memory",
        hit.field,
        hit.kind.description()
    );
    AppError::invalid("memory-secret", message.clone()).with_fields(vec![FieldProblem {
        field: hit.field.to_owned(),
        message,
    }])
}

type Accept = fn(&Captures<'_>) -> bool;

/// One pattern per kind, with ASCII-only word boundaries; the check drops placeholders and prose.
const RULES: &[(SecretKind, &str, Accept)] = &[
    (
        SecretKind::PrivateKey,
        r"-----BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY(?: BLOCK)?-----(?:\\n|\s|>)*(?:Proc-Type:|Version:|Comment:|Charset:|Hash:|[A-Za-z0-9+/]{16})",
        any,
    ),
    (
        SecretKind::AwsAccessKey,
        r"(?-u:\b)(?:AKIA|ASIA|ABIA|ACCA)[A-Z0-9]{16}(?-u:\b)",
        prefixed,
    ),
    (
        SecretKind::GithubToken,
        r"(?-u:\b)(?:gh[pousr]_[A-Za-z0-9]{36,255}|github_pat_[A-Za-z0-9_]{40,255})(?-u:\b)",
        prefixed,
    ),
    (
        SecretKind::AnthropicKey,
        r"(?-u:\b)sk-ant-[A-Za-z0-9_-]{20,}",
        prefixed,
    ),
    (
        SecretKind::OpenAiKey,
        r"(?-u:\b)sk-(?:(?:proj|svcacct|admin)-[A-Za-z0-9_-]{32,}|[A-Za-z0-9]{32,})",
        prefixed,
    ),
    (
        SecretKind::SlackToken,
        r"(?-u:\b)xox[abprs]-[A-Za-z0-9-]{10,}",
        slack,
    ),
    (
        SecretKind::GoogleKey,
        r"(?-u:\b)AIza[0-9A-Za-z_-]{35}",
        prefixed,
    ),
    (
        SecretKind::StripeKey,
        r"(?-u:\b)[sr]k_live_[A-Za-z0-9]{20,}",
        prefixed,
    ),
    (
        SecretKind::GitlabToken,
        r"(?-u:\b)glpat-[A-Za-z0-9_-]{20,}",
        prefixed,
    ),
    (
        SecretKind::NpmToken,
        r"(?-u:\b)npm_[A-Za-z0-9]{36}(?-u:\b)",
        prefixed,
    ),
    (
        SecretKind::PypiToken,
        r"(?-u:\b)pypi-[A-Za-z0-9_-]{40,}",
        prefixed,
    ),
    (
        SecretKind::HuggingFaceToken,
        r"(?-u:\b)hf_[A-Za-z0-9]{30,}(?-u:\b)",
        prefixed,
    ),
    (
        SecretKind::WebhookUrl,
        r"https://hooks\.slack\.com/services/T[A-Za-z0-9]{6,}/B[A-Za-z0-9]{6,}/[A-Za-z0-9]{16,}|https://(?:ptb\.|canary\.)?discord(?:app)?\.com/api/(?:v\d+/)?webhooks/\d{15,22}/[A-Za-z0-9_-]{40,}",
        prefixed,
    ),
    (
        SecretKind::AzureKey,
        r#"(?i)(?-u:\b)(?:AccountKey|SharedAccessKey|SharedAccessSignature)=([^\s;"'<>]{20,})"#,
        azure,
    ),
    (
        SecretKind::Jwt,
        r"(?-u:\b)eyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}",
        any,
    ),
    (
        SecretKind::UrlCredentials,
        r#"(?-u:\b)[A-Za-z][A-Za-z0-9+.-]{1,15}://([^\s/:@<>"'`]{1,64}):([^\s/@<>"'`]{4,128})@([^\s/<>"'`@]+)"#,
        url_password,
    ),
    (
        SecretKind::Assignment,
        r#"(?i)(?-u:\b)([a-z0-9_.-]*(?:password|passwd|secret|token|api[_-]?key|apikey|access[_-]?key|private[_-]?key|credentials?|(?:[_.-]|(?-u:\b))(?:pass|pwd)(?-u:\b)|_pw(?-u:\b))[a-z0-9_.-]*)["']?[ \t]*[:=][ \t]*["']?([^\s"'`,;]{8,200})"#,
        assignment,
    ),
];

struct Rule {
    kind: SecretKind,
    regex: Regex,
    accept: Accept,
}

/// A pattern that fails to compile is dropped; a test checks that none does.
static COMPILED: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    RULES
        .iter()
        .filter_map(|&(kind, pattern, accept)| {
            Regex::new(pattern).ok().map(|regex| Rule {
                kind,
                regex,
                accept,
            })
        })
        .collect()
});

/// A run of base64, base64url or hex characters, with up to two padding signs.
static RUN: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"[A-Za-z0-9+/_-]{32,}={0,2}").ok());

/// Words that make a nearby run a secret; the run itself is judged by its entropy.
static KEY_NAME: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"(?i)password|passwd|secret|token|credential|bearer|authorization|api[_-]?key|access[_-]?key|private[_-]?key|(?-u:\b)auth|(?-u:\b)key(?-u:\b)|_key(?-u:\b)|-key(?-u:\b)",
    )
    .ok()
});

/// Words that make a nearby run a hash, an identifier or something public.
static NOT_SECRET_NAME: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)hash|digest|sha\d*|checksum|fingerprint|etag|commit|revision|uuid|(?-u:\b)id(?-u:\b)|integrity|public|pubkey|signature")
        .ok()
});

fn any(_: &Captures<'_>) -> bool {
    true
}

fn prefixed(caps: &Captures<'_>) -> bool {
    let text = &caps[0];
    !has_placeholder_word(text) && entropy(text) >= PREFIXED_BITS
}

fn slack(caps: &Captures<'_>) -> bool {
    let text = &caps[0];
    text.bytes().any(|byte| byte.is_ascii_digit()) && !has_placeholder_word(text)
}

fn azure(caps: &Captures<'_>) -> bool {
    let value = &caps[1];
    !is_placeholder_value(value) && entropy(value) >= AZURE_BITS
}

/// A URL password that is a stand-in, a well-known default or a development host's own.
fn url_password(caps: &Captures<'_>) -> bool {
    let (user, password, host) = (&caps[1], &caps[2], &caps[3]);
    let lower = password.to_ascii_lowercase();
    !is_placeholder_value(password)
        && !is_local_host(host)
        && !user.eq_ignore_ascii_case(password)
        && !matches!(
            lower.as_str(),
            "pass" | "password" | "passwd" | "secret" | "token" | "user" | "username"
        )
}

/// A host that only the machine itself reaches, with or without a port.
fn is_local_host(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    let name = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or_default(),
        None => host.split(':').next().unwrap_or_default(),
    };
    let name = name.trim_end_matches(['.', ',', ';', ')']);
    matches!(
        name,
        "localhost" | "127.0.0.1" | "::1" | "host.docker.internal"
    )
}

fn assignment(caps: &Captures<'_>) -> bool {
    let key = caps[1].to_ascii_lowercase();
    let value = &caps[2];
    !["hash", "digest", "checksum", "fingerprint", "sha"]
        .iter()
        .any(|word| key.contains(word))
        && !is_placeholder_value(value)
        && !is_resource_name(value)
        && looks_like_credential(value)
}

/// File extensions that make a value the name of a file, not a password.
const FILE_EXTENSIONS: &[&str] = &[
    "json",
    "yaml",
    "yml",
    "txt",
    "pem",
    "key",
    "crt",
    "cer",
    "env",
    "ini",
    "toml",
    "xml",
    "conf",
    "cfg",
    "properties",
    "p12",
    "pfx",
    "jks",
    "csv",
    "log",
    "md",
    "sh",
    "py",
    "js",
    "ts",
    "rs",
    "tpl",
    "tmpl",
    "gpg",
    "asc",
];

/// The name of a file or of a resource: a path, a file with an extension, or words with a version.
fn is_resource_name(value: &str) -> bool {
    (value.contains('/') && !value.contains(['+', '=']))
        || has_file_extension(value)
        || is_versioned_kebab(value)
}

fn has_file_extension(value: &str) -> bool {
    value.rsplit_once('.').is_some_and(|(stem, extension)| {
        !stem.is_empty()
            && FILE_EXTENSIONS
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
    })
}

/// Lowercase words and digits joined by hyphens, one part a version: `api-tls-v2`.
fn is_versioned_kebab(value: &str) -> bool {
    let parts: Vec<&str> = value.split('-').collect();
    let versioned = |part: &&str| {
        let digits = part.strip_prefix('v').unwrap_or(part);
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    };
    parts.len() >= 2
        && parts.iter().all(|part| !part.is_empty())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && parts
            .iter()
            .any(|part| part.len() >= 2 && part.bytes().all(|byte| byte.is_ascii_lowercase()))
        && parts.iter().any(versioned)
}

/// Words that mark text as a stand-in, in any case.
const PLACEHOLDER_WORDS: &[&str] = &[
    "example",
    "placeholder",
    "changeme",
    "change-me",
    "change_me",
    "redacted",
    "dummy",
    "sample",
    "your",
    "xxxx",
    "****",
    "....",
    "fake",
    "foobar",
    "1234567",
    "abcdefg",
];

fn has_placeholder_word(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    PLACEHOLDER_WORDS.iter().any(|word| lower.contains(word))
}

/// A template, a variable reference or a stand-in instead of a value.
fn is_placeholder_value(value: &str) -> bool {
    value.starts_with([
        '<', '$', '{', '%', '*', '[', '(', '#', '@', '/', '.', '~', '=', '&',
    ]) || value.contains("://")
        || has_placeholder_word(value)
}

/// Letters with digits or signs, as passwords are, and no code or identifier shape.
fn looks_like_credential(value: &str) -> bool {
    let letter = value.bytes().any(|byte| byte.is_ascii_alphabetic());
    let marked = value
        .bytes()
        .any(|byte| byte.is_ascii_digit() || b"!@#$%^*+=".contains(&byte));
    letter
        && marked
        && !value.contains(['(', ')', '<', '>', '{', '}', '[', ']'])
        && !is_identifier(value)
}

/// A UUID or a ULID, which name things instead of opening them.
fn is_identifier(value: &str) -> bool {
    let bytes = value.as_bytes();
    let dashed = bytes.len() == 36
        && bytes.iter().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                *byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        });
    let crockford = bytes.len() == 26
        && matches!(bytes[0], b'0'..=b'7')
        && bytes.iter().all(|byte| {
            byte.is_ascii_digit() || (byte.is_ascii_uppercase() && !b"ILOU".contains(byte))
        });
    dashed || crockford
}

/// Shannon entropy of the bytes, in bits per character.
#[must_use]
pub fn entropy(text: &str) -> f64 {
    let mut counts = [0u32; 256];
    for byte in text.bytes() {
        counts[usize::from(byte)] += 1;
    }
    let total = f64::from(u32::try_from(text.len()).unwrap_or(u32::MAX));
    if total == 0.0 {
        return 0.0;
    }
    counts
        .iter()
        .filter(|&&count| count > 0)
        .map(|&count| {
            let share = f64::from(count) / total;
            -share * share.log2()
        })
        .sum()
}

/// Whether most of the run is words joined by signs or camel case, as names are; tokens are not.
fn reads_as_words(run: &str) -> bool {
    let mut covered = 0;
    for part in run.split(['/', '_', '-']) {
        let bytes = part.as_bytes();
        let name = bytes.len() >= 3
            && (bytes.iter().all(u8::is_ascii_lowercase)
                || bytes.iter().all(u8::is_ascii_uppercase));
        if name || (bytes.len() >= 6 && bytes.iter().all(u8::is_ascii_digit)) {
            covered += bytes.len();
            continue;
        }
        let mut at = 0;
        while at < bytes.len() {
            let mut end = at + 1;
            if bytes[at].is_ascii_uppercase() {
                while end < bytes.len() && bytes[end].is_ascii_lowercase() {
                    end += 1;
                }
            }
            if end - at >= 3 {
                covered += end - at;
            }
            at = end;
        }
    }
    // the signs between the words count as part of the name
    let signs = run.len() - run.split(['/', '_', '-']).map(str::len).sum::<usize>();
    (covered + signs) * 10 >= run.len() * 7
}

fn has_entropy(run: &str) -> bool {
    if run.len() < ENTROPY_MIN_LEN || is_identifier(run) {
        return false;
    }
    let bits = entropy(run);
    if run.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return bits >= ENTROPY_HEX_BITS;
    }
    let classes = [
        run.bytes().any(|byte| byte.is_ascii_lowercase()),
        run.bytes().any(|byte| byte.is_ascii_uppercase()),
        run.bytes().any(|byte| byte.is_ascii_digit()),
    ]
    .into_iter()
    .filter(|present| *present)
    .count();
    classes >= 2 && bits >= ENTROPY_OTHER_BITS && !reads_as_words(run)
}

/// The text of the line before `start`, at most [`CONTEXT_CHARS`] bytes of it.
fn context_before(text: &str, start: usize) -> &str {
    let mut from = start.saturating_sub(CONTEXT_CHARS);
    while !text.is_char_boundary(from) {
        from += 1;
    }
    let window = &text[from..start];
    window.rsplit('\n').next().unwrap_or(window)
}

/// The run is the data of a `data:` URI, which holds files and not keys.
fn after_data_uri_marker(before: &str) -> bool {
    let bytes = before.as_bytes();
    bytes.len() >= 7 && bytes[bytes.len() - 7..].eq_ignore_ascii_case(b"base64,")
}

/// A run of the length of a git SHA-1 or SHA-256 in hex, not given to a key name: a hash.
fn reads_as_digest(run: &str, context: &str) -> bool {
    matches!(run.len(), 40 | 64)
        && run.bytes().all(|byte| byte.is_ascii_hexdigit())
        && !assigned_directly(context)
}

/// The run follows `name:`, `name=` or the word `Bearer` straight away, as a value does.
fn assigned_directly(context: &str) -> bool {
    let trimmed = context.trim_end_matches(['"', '\'', ' ', '\t']);
    let bytes = trimmed.as_bytes();
    trimmed.ends_with([':', '='])
        || (bytes.len() >= 6 && bytes[bytes.len() - 6..].eq_ignore_ascii_case(b"bearer"))
}

fn entropy_hit(text: &str) -> bool {
    let (Some(run), Some(key), Some(hash)) =
        (RUN.as_ref(), KEY_NAME.as_ref(), NOT_SECRET_NAME.as_ref())
    else {
        return false;
    };
    run.find_iter(text).any(|found| {
        let context = context_before(text, found.start());
        key.is_match(context)
            && !hash.is_match(context)
            && !after_data_uri_marker(&text[..found.start()])
            && !reads_as_digest(found.as_str(), context)
            && !has_placeholder_word(found.as_str())
            && has_entropy(found.as_str())
    })
}

/// The kind of secret `text` seems to hold, by pattern first and then by entropy.
#[must_use]
pub fn scan(text: &str) -> Option<SecretKind> {
    for rule in COMPILED.iter() {
        if rule
            .regex
            .captures_iter(text)
            .any(|caps| (rule.accept)(&caps))
        {
            return Some(rule.kind);
        }
    }
    entropy_hit(text).then_some(SecretKind::HighEntropy)
}

/// The first field that seems to hold a secret, in the order given.
pub fn scan_fields<'a>(
    fields: impl IntoIterator<Item = (&'static str, &'a str)>,
) -> Option<SecretHit> {
    fields
        .into_iter()
        .find_map(|(field, text)| scan(text).map(|kind| SecretHit { field, kind }))
}

/// Like [`scan_fields`], off the async runtime: bodies are big.
pub async fn scan_blocking(
    fields: Vec<(&'static str, String)>,
) -> Result<Option<SecretHit>, AppError> {
    tokio::task::spawn_blocking(move || {
        scan_fields(fields.iter().map(|(field, text)| (*field, text.as_str())))
    })
    .await
    .map_err(AppError::internal)
}

/// The optional text fields of an entry, under the names a request gives them.
pub(crate) fn details_fields(details: &MemoryDetails) -> Vec<(&'static str, String)> {
    // every field is named, so a new one fails to compile until it is scanned or let go
    let MemoryDetails {
        why,
        how_to_apply,
        description,
        review_at: _,
        origin_ref,
    } = details;
    let mut fields = Vec::new();
    for (name, text) in [
        ("why", why),
        ("howToApply", how_to_apply),
        ("description", description),
    ] {
        if let Some(text) = text {
            fields.push((name, text.clone()));
        }
    }
    if let Some(origin_ref) = origin_ref {
        fields.push(("originRef", origin_ref.to_string()));
    }
    fields
}

/// The text fields of an entry about to be stored, under the names a request gives them.
#[must_use]
pub fn draft_fields(draft: &MemoryDraft) -> Vec<(&'static str, String)> {
    let MemoryDraft {
        scope: _,
        kind: _,
        title,
        body,
        tags,
        always: _,
        validity: _,
        details,
    } = draft;
    let mut fields = vec![
        ("title", title.clone()),
        ("body", body.clone()),
        ("tags", tags.join(" ")),
    ];
    fields.extend(details_fields(details));
    fields
}

/// The text fields an edit sets; a field it leaves alone is not scanned.
#[must_use]
pub fn changes_fields(changes: &MemoryChanges) -> Vec<(&'static str, String)> {
    let MemoryChanges {
        scope: _,
        kind: _,
        title,
        body,
        tags,
        always: _,
        validity: _,
        details,
    } = changes;
    let mut fields = Vec::new();
    if let Some(title) = title {
        fields.push(("title", title.clone()));
    }
    if let Some(body) = body {
        fields.push(("body", body.clone()));
    }
    if let Some(tags) = tags {
        fields.push(("tags", tags.join(" ")));
    }
    if let Some(details) = details {
        fields.extend(details_fields(details));
    }
    fields
}

/// Every text field of a stored entry: what an edit that makes it more visible has to scan.
#[must_use]
pub fn record_fields(record: &MemoryRecord) -> Vec<(&'static str, String)> {
    let MemoryRecord {
        id: _,
        scope: _,
        kind: _,
        state: _,
        title,
        body,
        tags,
        always: _,
        origin: _,
        proposed_by: _,
        source: _,
        validity: _,
        details,
        decided_at: _,
        decision_note: _,
        created_at: _,
        updated_at: _,
        version: _,
    } = record;
    let mut fields = vec![
        ("title", title.clone()),
        ("body", body.clone()),
        ("tags", tags.join(" ")),
    ];
    fields.extend(details_fields(details));
    fields
}

/// Refuses a write whose fields seem to hold a secret.
pub async fn refuse_secrets(fields: Vec<(&'static str, String)>) -> Result<(), AppError> {
    match scan_blocking(fields).await? {
        Some(hit) => Err(secret_refused(hit)),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests;
