//! Values are built from parts so that no source line looks like a live key to a scanner.

use nullradix_domain::{MemoryKind, MemoryScope, OriginRef, OriginRefKind, Validity};

use super::*;

fn parts(pieces: &[&str]) -> String {
    pieces.concat()
}

fn github() -> String {
    parts(&["ghp", "_", "R7kP2mXq9LzV4nB8tWc1YdF6hJsA3eGu0oIx"])
}

fn aws() -> String {
    parts(&["AK", "IA", "Z7VRQ2D5", "KXN3H6TP"])
}

fn anthropic() -> String {
    parts(&[
        "sk-",
        "ant-",
        "api03-",
        "Qv8Nf2LxT5mZk1Ra9YcW4pEh7JdUb3GsXo6Ti0VnMy-AzRq2KeLw5HtCx",
    ])
}

fn openai_project() -> String {
    parts(&[
        "sk-",
        "proj-",
        "Nf2LxT5mZk1Ra9YcW4pEh7JdUb3GsXo6Ti0VnMyAzRq2KeLw5HtCxQv8",
    ])
}

fn openai_legacy() -> String {
    parts(&["sk-", "T3BlbkFJq8Nf2LxT5mZk1Ra9YcW4pEh7JdUb3GsXo6Ti0Vn"])
}

fn private_key() -> String {
    parts(&[
        "-----BEGIN RSA ",
        "PRIVATE KEY-----\nMIIEpAIBAAKCAQEA3Zf8mQ1xV7\nkP2mXq9LzV4nB8tWc1Yd\n-----END RSA ",
        "PRIVATE KEY-----",
    ])
}

fn jwt() -> String {
    parts(&[
        "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9",
        ".",
        "eyJzdWIiOiI0MjQyIiwibmFtZSI6IkplYW4iLCJpYXQiOjE3MzMwMDAwMDB9",
        ".",
        "Zk82mQ91xLpR7vTn4WcYeH3dJa5GfUb0oIsXqNm",
    ])
}

fn google() -> String {
    parts(&["AI", "za", "SyD9kV2xQe7LmN4rT1pWb8YcHf3Zg6UaJ0o"])
}

fn slack() -> String {
    parts(&[
        "xo",
        "xb-",
        "263594206564-2343594206568-Vf4KbQmTz9XnL2wRcYe8HdJa",
    ])
}

const RANDOM_BASE64: &str = "Zk82mQ91xLpR7vTn4WcYeH3dJa5GfUb0oIsXqNm6";
const RANDOM_HEX_64: &str = "3f9a1c7e5b2d8f406a1e9c3b7d5f2a8e4c6b0d1f9e3a7c5b2d8f4a6e0c1b9d3f";
const SHA_1: &str = "44d2b02de219419933967a6b962742de95ef2c0b";
const SHA_256: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

#[test]
fn every_rule_compiles() {
    assert_eq!(COMPILED.len(), RULES.len());
    assert!(RUN.is_some() && KEY_NAME.is_some() && NOT_SECRET_NAME.is_some());
}

fn provider_cases() -> Vec<(&'static str, String, SecretKind)> {
    vec![
        ("pem block", private_key(), SecretKind::PrivateKey),
        (
            "pem block in a quote",
            parts(&[
                "> -----BEGIN OPENSSH ",
                "PRIVATE KEY-----\n> b3BlbnNzaC1rZXktdjEAAAAA\n",
            ]),
            SecretKind::PrivateKey,
        ),
        (
            "aws key id",
            format!("key id {}", aws()),
            SecretKind::AwsAccessKey,
        ),
        (
            "temporary aws key id",
            aws().replacen("AKIA", "ASIA", 1),
            SecretKind::AwsAccessKey,
        ),
        (
            "github token",
            format!("use {} here", github()),
            SecretKind::GithubToken,
        ),
        (
            "github fine grained token",
            parts(&[
                "github",
                "_pat_",
                "11Qv8Nf2LxT5mZk1Ra9YcW_4pEh7JdUb3GsXo6Ti0VnMyAzRq2KeLw5HtCxk9Pb4",
            ]),
            SecretKind::GithubToken,
        ),
        (
            "anthropic key",
            format!("ANTHROPIC={}", anthropic()),
            SecretKind::AnthropicKey,
        ),
        (
            "openai project key",
            openai_project(),
            SecretKind::OpenAiKey,
        ),
        (
            "openai legacy key",
            format!("({})", openai_legacy()),
            SecretKind::OpenAiKey,
        ),
        ("slack token", slack(), SecretKind::SlackToken),
        (
            "google key",
            format!("?key={}", google()),
            SecretKind::GoogleKey,
        ),
        ("jwt", format!("cookie {}", jwt()), SecretKind::Jwt),
        (
            "url with a password",
            String::from("postgres://app:Hq7%2fZp4nK2@db.internal:5432/memory"),
            SecretKind::UrlCredentials,
        ),
        (
            "url with a plain password",
            String::from("git clone https://ben:hunter2hunter@host.example/repo.git"),
            SecretKind::UrlCredentials,
        ),
    ]
}

fn generic_cases() -> Vec<(&'static str, String, SecretKind)> {
    vec![
        (
            "password assignment",
            String::from("password = \"Tr0ub4dor&3xKq\""),
            SecretKind::Assignment,
        ),
        (
            "env style assignment",
            String::from("DB_PASSWORD=s3cr3t-Pa55w0rd"),
            SecretKind::Assignment,
        ),
        (
            "json assignment",
            String::from(r#"{"client_secret": "a8Fk3Lm9Qp2Zx7Vb"}"#),
            SecretKind::Assignment,
        ),
        (
            "token in a query",
            String::from("GET /hook?access_token=Zk82mQ91xLpR&x=1"),
            SecretKind::Assignment,
        ),
        (
            "yaml secret",
            String::from("secret: Winter2024!"),
            SecretKind::Assignment,
        ),
        (
            "aws secret key",
            // the slashes keep the assignment rule out; the entropy rule holds it
            String::from("aws_secret_access_key = wJalrXUtnFEMI/K7MDENG/bPxRfiCYzQ8vTnL2mP"),
            SecretKind::HighEntropy,
        ),
        (
            "api key header",
            format!("curl -H 'X-Api-Key: {RANDOM_BASE64}'"),
            SecretKind::Assignment,
        ),
        (
            "bearer header without a key name rule",
            format!("Authorization: Bearer {RANDOM_BASE64}"),
            SecretKind::HighEntropy,
        ),
        (
            "hex secret assigned to a key word",
            format!("the signing key for webhooks: {RANDOM_HEX_64}"),
            SecretKind::HighEntropy,
        ),
        (
            "secret deep in a long text",
            format!(
                "{}\nthe deploy auth value is {RANDOM_BASE64}\n{}",
                "A line of plain prose about the build.\n".repeat(500),
                "Another line.\n".repeat(500)
            ),
            SecretKind::HighEntropy,
        ),
        (
            "private key inside Markdown code",
            format!("Notes:\n\n```\n{}\n```\n", private_key()),
            SecretKind::PrivateKey,
        ),
    ]
}

fn format_cases() -> Vec<(&'static str, String, SecretKind)> {
    vec![
        (
            "service account json with an escaped newline",
            parts(&[
                "{\"type\": \"service_account\", \"private_key\": \"-----BEGIN ",
                "PRIVATE KEY-----\\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASC\\nKYwggSmAgEAAoIBAQC7\\n-----END ",
                "PRIVATE KEY-----\\n\"}",
            ]),
            SecretKind::PrivateKey,
        ),
        (
            "pgp block",
            parts(&[
                "-----BEGIN PGP ",
                "PRIVATE KEY BLOCK-----\n\nlQdGBF8nR3gBEADHq5Kx9mZp2LwT\n",
            ]),
            SecretKind::PrivateKey,
        ),
        (
            "pgp block with a version header",
            parts(&[
                "-----BEGIN PGP ",
                "PRIVATE KEY BLOCK-----\nVersion: GnuPG v2\n\nlQdGBF8nR3gB\n",
            ]),
            SecretKind::PrivateKey,
        ),
        (
            "db pass in an env file",
            String::from("DB_PASS=Zq8Lm2Xv9Kp4"),
            SecretKind::Assignment,
        ),
        (
            "smtp pwd in an env file",
            String::from("SMTP_PWD=Rt5Yn7Bc3Wd8"),
            SecretKind::Assignment,
        ),
        (
            "pw suffix in an env file",
            String::from("X_PW=Hj6Gf1Ds4Ap9"),
            SecretKind::Assignment,
        ),
    ]
}

fn token_format_cases() -> Vec<(&'static str, String, SecretKind)> {
    vec![
        (
            "stripe live key",
            parts(&["sk_", "live_", "51Nf2LxT5mZk1Ra9YcW4pEh7"]),
            SecretKind::StripeKey,
        ),
        (
            "stripe restricted key",
            format!(
                "STRIPE={}",
                parts(&["rk_", "live_", "51Nf2LxT5mZk1Ra9YcW4pEh7"])
            ),
            SecretKind::StripeKey,
        ),
        (
            "gitlab token",
            parts(&["gl", "pat-", "Qv8Nf2LxT5mZk1Ra9YcW"]),
            SecretKind::GitlabToken,
        ),
        (
            "npm token",
            parts(&["np", "m_", "Qv8Nf2LxT5mZk1Ra9YcW4pEh7JdUb3GsXo6T"]),
            SecretKind::NpmToken,
        ),
        (
            "pypi token",
            parts(&[
                "py",
                "pi-",
                "AgEIcHlwaS5vcmcCJDk4Nf2LxT5mZk1Ra9YcW4pEh7JdUb3GsXo6Ti0VnMyAzRq2KeLw5HtCx",
            ]),
            SecretKind::PypiToken,
        ),
        (
            "hugging face token",
            parts(&["h", "f_", "Qv8Nf2LxT5mZk1Ra9YcW4pEh7JdUb3GsXo"]),
            SecretKind::HuggingFaceToken,
        ),
        (
            "slack webhook",
            parts(&[
                "https://hooks.",
                "slack.com/services/",
                "T0Q7KD2XM/B05NF2LXT5M/Zk82mQ91xLpR7vTn4WcYeH3dJ",
            ]),
            SecretKind::WebhookUrl,
        ),
        (
            "discord webhook",
            parts(&[
                "https://discord.",
                "com/api/webhooks/1112223334445556677/",
                "Qv8Nf2LxT5mZk1Ra9YcW4pEh7JdUb3GsXo6Ti0VnMyAzRq2KeLw5HtCxk9Pb4",
            ]),
            SecretKind::WebhookUrl,
        ),
        (
            "azure storage account key",
            parts(&[
                "DefaultEndpointsProtocol=https;AccountName=acme;Account",
                "Key=Zk82mQ91xLpR7vTn4WcYeH3dJa5GfUb0oIsXqNm6Zk82mQ91xLpR7vTn4WcYeH3dJa5GfUb0oIsXqNm6Qv8Nf2Lx==;EndpointSuffix=core.windows.net",
            ]),
            SecretKind::AzureKey,
        ),
        (
            "azure shared access signature",
            parts(&[
                "Shared",
                "AccessSignature=sv=2022-11-02&ss=b&srt=sco&sp=rwdl&sig=Zk82mQ91xLpR7vTn4WcYeH3dJa5Gf%2BUb0oIs",
            ]),
            SecretKind::AzureKey,
        ),
        (
            "default password for another user on a remote host",
            String::from("postgres://app:postgres@db.internal:5432/memory"),
            SecretKind::UrlCredentials,
        ),
        (
            "hex digest assigned to a key name",
            format!("api_key: {SHA_1}"),
            SecretKind::Assignment,
        ),
        (
            "hex digest of key length assigned with an equals sign",
            format!("signing key={SHA_256}"),
            SecretKind::HighEntropy,
        ),
        (
            "hex token of sha 256 length in a bearer header",
            format!("curl -H \"Authorization: Bearer {SHA_256}\" http://x"),
            SecretKind::HighEntropy,
        ),
        (
            "short base64 password with a slash",
            String::from("password: Ab3/xY9+Qz7k"),
            SecretKind::Assignment,
        ),
    ]
}

#[test]
fn texts_with_a_secret_are_found() {
    let cases = [
        provider_cases(),
        generic_cases(),
        format_cases(),
        token_format_cases(),
    ]
    .concat();
    assert!(cases.len() >= 15);
    for (label, text, kind) in cases {
        assert_eq!(scan(&text), Some(kind), "{label}");
    }
}

fn identifier_cases() -> Vec<(&'static str, String)> {
    vec![
        (
            "git sha in prose",
            String::from("Fixed in commit 2b6a15a0ba1c4f3e9d7a58c0e1f2a3b4c5d6e7f8 on main."),
        ),
        (
            "uuid in prose",
            String::from("The run 0190a3c4-7b2e-7c1a-9f3d-2e5a8b6c4d10 failed."),
        ),
        (
            "uuid after a key name",
            String::from("session token: 0190a3c4-7b2e-7c1a-9f3d-2e5a8b6c4d10"),
        ),
        (
            "ulid",
            String::from("ticket 01HZX3K9QJ8N4M2P5R7T6V0WYB is open"),
        ),
        (
            "content hash in prose",
            format!("The content hash is sha256 {SHA_256} for this file."),
        ),
        ("token hash", format!("token_hash: {SHA_256}")),
        (
            "digest after a key word",
            format!("the secret digest is {SHA_256}"),
        ),
        (
            "angle bracket placeholder",
            String::from("Send the header `Authorization: Bearer <token>` with each call."),
        ),
        ("xxx placeholder", String::from("password=xxxxxxxxxxxx")),
        ("changeme", String::from("password: changeme123")),
        (
            "template variable",
            String::from("api_key=${NULLRADIX_API_KEY}"),
        ),
        (
            "powershell variable",
            String::from("token: $env:GITHUB_TOKEN_VALUE"),
        ),
        ("percent variable", String::from("secret=%SECRET_VALUE%")),
        (
            "your key here",
            String::from("api_key = \"your-api-key-1\""),
        ),
        (
            "aws documentation key",
            String::from("AKIAIOSFODNN7EXAMPLE"),
        ),
        (
            "anthropic placeholder",
            parts(&["sk-", "ant-your-key-goes-right-here-ok"]),
        ),
        ("github placeholder", parts(&["ghp", "_", &"x".repeat(36)])),
        (
            "slack placeholder",
            parts(&["xo", "xb-your-token-here-please"]),
        ),
    ]
}

fn placeholder_cases() -> Vec<(&'static str, String)> {
    vec![
        (
            "the harness's own key names",
            String::from(
                "The header `X-Nullradix-Key` and the variables `ANTHROPIC_API_KEY`, \
                 `ANTHROPIC_AUTH_TOKEN` and `NULLRADIX_RUN` are kept out of runs.",
            ),
        ),
        (
            "markdown code about tokens",
            String::from(
                "```rust\nlet token = generate_token(32);\nlet secret_store = SecretStore::new();\n\
                 token: Option<String>,\n```",
            ),
        ),
        (
            "token budget",
            String::from("max_tokens: 4096 and token_count=10000000"),
        ),
        (
            "long branch name near a key word",
            String::from("the key is feature/memory-secret-scan-with-a-long-branch-name"),
        ),
        (
            "camel case identifier",
            String::from("the secret type is MemorySecretScannerConfigurationBuilderFactory"),
        ),
    ]
}

fn prose_cases() -> Vec<(&'static str, String)> {
    vec![
        (
            "urls without a password",
            String::from(
                "see https://github.com/NullRadix/harness and ssh://git@github.com:22/o/r.git",
            ),
        ),
        (
            "url with a placeholder password",
            String::from(
                "postgres://user:<password>@localhost/db and postgres://u:${DB_PASSWORD}@h/d",
            ),
        ),
        (
            "mention of a private key block",
            String::from(
                "A PEM block starts with -----BEGIN PRIVATE KEY----- and ends with \
                 -----END PRIVATE KEY-----.",
            ),
        ),
        (
            "token file path",
            String::from(
                "token=/home/user/.nullradix/token.txt, the token file: C:\\Users\\x\\.token",
            ),
        ),
        (
            "prose after a key name",
            String::from("password: required, secret: none"),
        ),
        (
            "base64 without a key name",
            String::from(
                "Image data: iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==",
            ),
        ),
        (
            "author line",
            String::from("author: Ben Sowieja\nauthored: 2026-12-02"),
        ),
        ("short password", String::from("password=short")),
        (
            "hyphenated sk word",
            String::from("sk-learn-is-a-python-package-and-task-runner-for-tests"),
        ),
        (
            "type syntax after a key name",
            String::from("health shows `secrets: ready|locked`; `limitTokens: number|null`"),
        ),
        (
            "rust parameters",
            String::from("fn put(secret: &StoredSecret, token: &SecretValue) -> Result<()>"),
        ),
        (
            "public key",
            String::from(
                "the public key is RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3",
            ),
        ),
        (
            "path with a timestamp near a key word",
            String::from("the key is crates/store/migrations/20261125030000_notes.sql"),
        ),
        (
            "jwt mentioned in words",
            String::from("The eyJ... tokens are signed JWTs."),
        ),
    ]
}

fn review_cases() -> Vec<(&'static str, String)> {
    vec![
        (
            "postgres default on localhost",
            String::from("postgres://postgres:postgres@localhost:5432/app"),
        ),
        (
            "rabbitmq default on localhost",
            String::from("amqp://guest:guest@localhost"),
        ),
        (
            "any password on a loopback address",
            String::from("redis://default:Hq7ZpK4nT2@127.0.0.1:6379/0"),
        ),
        (
            "any password on the ipv6 loopback",
            String::from("postgres://app:Hq7ZpK4nT2@[::1]:5432/app"),
        ),
        (
            "any password on the docker host",
            String::from("mysql://root:Hq7ZpK4nT2@host.docker.internal/db"),
        ),
        (
            "password equal to the user name",
            String::from("https://deploy:deploy@ci.internal/job"),
        ),
        (
            "root default",
            String::from("mysql://root:root@db.internal/app"),
        ),
        (
            "admin default",
            String::from("http://admin:admin@router.internal/"),
        ),
        (
            "git sha after a key word",
            format!("fixed the auth bug in {SHA_1}"),
        ),
        (
            "git sha after the word token",
            format!("rotated the token handling in {SHA_1}"),
        ),
        (
            "sha 256 after a key word",
            format!("rotated the secret in {SHA_256}"),
        ),
        (
            "sha 256 sized hex in a sentence",
            format!("the signing key for webhooks is {RANDOM_HEX_64}"),
        ),
        (
            "data uri after a key word",
            format!("the auth icon is data:image/png;base64,{RANDOM_BASE64}"),
        ),
        (
            "credentials file name",
            String::from("credentials_file: creds-v2.json"),
        ),
        (
            "password file path",
            String::from("password_file: secrets/db2.txt"),
        ),
        (
            "kubernetes secret name",
            String::from("secretName: api-tls-v2"),
        ),
        (
            "token budget per day",
            String::from("token-budget: 200k-tokens/day"),
        ),
        (
            "key file in yaml",
            String::from("private_key: deploy-key2.pem"),
        ),
    ]
}

fn token_placeholder_cases() -> Vec<(&'static str, String)> {
    vec![
        (
            "gitlab placeholder",
            parts(&["gl", "pat-", "xxxxxxxxxxxxxxxxxxxxxxxx"]),
        ),
        (
            "hugging face placeholder",
            parts(&["h", "f_", &"x".repeat(34)]),
        ),
        (
            "stripe placeholder",
            parts(&["sk_", "live_", &"x".repeat(24)]),
        ),
        (
            "stripe publishable key",
            parts(&["pk_", "live_", "51Nf2LxT5mZk1Ra9YcW4pEh7"]),
        ),
        (
            "slack webhook placeholder",
            parts(&[
                "https://hooks.",
                "slack.com/services/T00000000/B00000000/XXXXXXXXXXXXXXXXXXXXXXXX",
            ]),
        ),
        (
            "azure key placeholder",
            String::from("AccountName=acme;AccountKey=${AZURE_STORAGE_ACCOUNT_KEY};"),
        ),
        (
            "npm names in prose",
            String::from("set npm_config_cache and npm_package_version for the script"),
        ),
        (
            "pass as a word",
            String::from("bypass: enabled-for-tests and compass: north-west"),
        ),
    ]
}

#[test]
fn texts_without_a_secret_pass() {
    let cases = [
        identifier_cases(),
        placeholder_cases(),
        prose_cases(),
        review_cases(),
        token_placeholder_cases(),
    ]
    .concat();
    assert!(cases.len() >= 15);
    for (label, text) in cases {
        assert_eq!(scan(&text), None, "{label}");
    }
}

#[test]
fn entropy_follows_the_alphabet() {
    assert!(entropy("") < f64::EPSILON);
    assert!(entropy("aaaaaaaa") < f64::EPSILON);
    assert!((entropy("abcdabcd") - 2.0).abs() < 1e-9);
    assert!(entropy(RANDOM_BASE64) >= ENTROPY_OTHER_BITS);
    assert!(entropy(RANDOM_HEX_64) >= ENTROPY_HEX_BITS);
}

#[test]
fn the_entropy_rule_needs_a_key_name_next_to_the_run() {
    assert_eq!(scan(RANDOM_BASE64), None);
    assert_eq!(scan(&format!("value {RANDOM_BASE64}")), None);
    assert_eq!(
        scan(&format!("the key {RANDOM_BASE64}")),
        Some(SecretKind::HighEntropy)
    );
    // the key name must be on the same line
    assert_eq!(scan(&format!("the key\n{RANDOM_BASE64}")), None);
    // runs that are too short or too regular do not count
    assert_eq!(scan("the key Zk82mQ91xLpR7vTn4WcYeH3dJa5"), None);
    assert_eq!(scan(&format!("the key {}", "ab".repeat(20))), None);
    assert_eq!(scan(&format!("the key {}", "0".repeat(40))), None);
    assert_eq!(scan(&format!("the key {}", "Xy9".repeat(14))), None);
}

#[test]
fn a_hit_names_the_field_and_never_the_text() {
    let secret = github();
    let hit = scan_fields([("title", "fine"), ("body", format!("x {secret}").as_str())]);
    let hit = hit.unwrap();
    assert_eq!(hit.field, "body");
    assert_eq!(hit.kind, SecretKind::GithubToken);
    let error = secret_refused(hit);
    assert_eq!(error.code(), "memory-secret");
    assert_eq!(error.fields().len(), 1);
    assert_eq!(error.fields()[0].field, "body");
    let shown = format!("{hit:?} {error} {error:?} {}", error.fields()[0].message);
    assert!(!shown.contains(&secret[..8]), "{shown}");
    assert!(shown.contains("GitHub token"));
}

#[test]
fn the_first_field_with_a_secret_is_named() {
    let secret = format!("password = \"{}\"", "Tr0ub4dor&3xKq");
    let hit = scan_fields([("title", secret.as_str()), ("body", secret.as_str())]).unwrap();
    assert_eq!(hit.field, "title");
    assert_eq!(hit.kind, SecretKind::Assignment);
    assert_eq!(scan_fields([("title", "a"), ("tags", "b")]), None);
}

fn draft_with(details: MemoryDetails) -> MemoryDraft {
    let draft = MemoryDraft::new(
        MemoryScope::Global,
        MemoryKind::Knowledge,
        "Title",
        "Plain body",
        &["tag"],
        false,
        Validity::default(),
    )
    .unwrap();
    draft.with_details(details)
}

#[test]
fn every_text_field_of_a_draft_and_an_edit_is_scanned() {
    let secret = "password = \"Tr0ub4dor&3xKq\"";
    let origin = OriginRef::new(OriginRefKind::Run, &github()).unwrap();
    for (field, details) in [
        (
            "why",
            MemoryDetails::new(Some(secret), None, None, None, None).unwrap(),
        ),
        (
            "howToApply",
            MemoryDetails::new(None, Some(secret), None, None, None).unwrap(),
        ),
        (
            "description",
            MemoryDetails::new(None, None, Some(secret), None, None).unwrap(),
        ),
        (
            "originRef",
            MemoryDetails::new(None, None, None, None, Some(origin.clone())).unwrap(),
        ),
    ] {
        let draft_fields = draft_fields(&draft_with(details.clone()));
        let hit = scan_fields(
            draft_fields
                .iter()
                .map(|(name, text)| (*name, text.as_str())),
        );
        assert_eq!(hit.map(|hit| hit.field), Some(field), "draft {field}");
        let changes = MemoryChanges {
            details: Some(details),
            ..MemoryChanges::default()
        };
        let edit_fields = changes_fields(&changes);
        let hit = scan_fields(
            edit_fields
                .iter()
                .map(|(name, text)| (*name, text.as_str())),
        );
        assert_eq!(hit.map(|hit| hit.field), Some(field), "edit {field}");
    }
    // an edit scans only what it sets
    let changes = MemoryChanges {
        always: Some(true),
        ..MemoryChanges::default()
    };
    assert_eq!(changes_fields(&changes).len(), 0);
}

fn adversarial_texts() -> Vec<(&'static str, String)> {
    let size = 64 * 1024;
    let fill = |unit: &str| unit.repeat(size / unit.len() + 1);
    vec![
        // every assignment is read and dropped for its file name
        ("assignments", fill("password=Ab1Ab1Ab1Ab1.json\n")),
        // every run follows a key word and is dropped as a git sha
        ("runs after a key word", fill(&format!("token {SHA_1} "))),
        // multi byte text around the key words
        (
            "umlauts",
            fill(
                "Gr\u{f6}\u{df}e \u{fc}ber \u{c4}pfel: password=\u{dc}n\u{ef}c\u{f6}d\u{e9}.json token \n",
            ),
        ),
        // one long line, one long run
        ("one long run", format!("secret={}", "ab".repeat(size / 2))),
        // many short runs with no key word at all
        (
            "runs without a key word",
            fill(&format!("{RANDOM_BASE64} ")),
        ),
    ]
}

/// The slowest adversarial scan took 0.25 s in a debug build; the bound is ten times that.
const SCAN_BOUND: std::time::Duration = std::time::Duration::from_secs(3);

#[test]
fn an_adversarial_body_is_scanned_in_bounded_time() {
    for (label, text) in adversarial_texts() {
        assert!(text.len() >= 64 * 1024, "{label}");
        let started = std::time::Instant::now();
        assert_eq!(scan(&text), None, "{label}");
        let took = started.elapsed();
        assert!(took < SCAN_BOUND, "{label} took {took:?}");
    }
}

#[test]
fn a_large_body_is_scanned_in_bounded_time() {
    let line = format!("{} key\n", "Ab1".repeat(40));
    let text = line.repeat(2200);
    assert!(text.len() > 256 * 1024);
    let started = std::time::Instant::now();
    assert_eq!(scan(&text), None);
    assert!(started.elapsed() < SCAN_BOUND);
}
