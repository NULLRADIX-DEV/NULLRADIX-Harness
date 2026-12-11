use std::net::IpAddr;
use std::sync::Arc;

use async_trait::async_trait;
use nullradix_app::notifications::channel::{ChannelFailure, NoticeChannel, NoticeMessage};
use nullradix_app::notifier::{Notice, NoticeKind, NoticeSubject};
use nullradix_app::secrets::testing::plaintext;
use nullradix_app::secrets::vault::Plaintext;
use nullradix_domain::{NotificationSettings, Reach};
use parking_lot::Mutex;
use serde_json::Value;

use super::*;

const TOKEN: &str = "ntfy-access-token-0123456789";
const WEBHOOK_TOKEN: &str = "abcdefghijklmnopqrstuvwxyz-ABC_def";
const WEBHOOK: &str =
    "https://discord.com/api/webhooks/123456789012345678/abcdefghijklmnopqrstuvwxyz-ABC_def";

/// Records what it is asked and answers what it was told.
struct Fake {
    seen: Mutex<Vec<PostRequest>>,
    answer: Mutex<Result<PostAnswer, String>>,
}

impl Fake {
    fn answering(answer: Result<PostAnswer, String>) -> Arc<Self> {
        Arc::new(Self {
            seen: Mutex::new(Vec::new()),
            answer: Mutex::new(answer),
        })
    }

    fn ok() -> Arc<Self> {
        Self::answering(Ok(PostAnswer {
            status: 200,
            body: String::new(),
        }))
    }

    fn status(status: u16, body: &str) -> Arc<Self> {
        Self::answering(Ok(PostAnswer {
            status,
            body: body.to_owned(),
        }))
    }

    fn failing(text: &str) -> Arc<Self> {
        Self::answering(Err(text.to_owned()))
    }

    fn request(&self) -> PostRequest {
        self.seen.lock().first().cloned().unwrap()
    }

    fn json(&self) -> Value {
        serde_json::from_str(&self.request().body).unwrap()
    }
}

#[async_trait]
impl Post for Fake {
    async fn post(&self, request: &PostRequest) -> Result<PostAnswer, String> {
        self.seen.lock().push(request.clone());
        self.answer.lock().clone()
    }
}

fn notice(kind: NoticeKind, title: &str, text: &str) -> Notice {
    Notice {
        kind,
        subject: NoticeSubject::None,
        title: title.to_owned(),
        text: text.to_owned(),
    }
}

fn settings() -> NotificationSettings {
    let mut settings = NotificationSettings::default();
    settings.ntfy.enabled = true;
    settings.ntfy.topic = String::from("alerts");
    settings.ntfy.server = String::from("https://ntfy.example.org/base/");
    settings
}

fn message(kind: NoticeKind) -> NoticeMessage {
    NoticeMessage::new(
        &notice(kind, "Favorites", "ARC-0042 needs you"),
        &settings(),
    )
}

fn secret(text: &str) -> Plaintext {
    plaintext(text.as_bytes())
}

fn header<'a>(request: &'a PostRequest, name: &str) -> Option<&'a str> {
    request
        .headers
        .iter()
        .find(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

#[tokio::test]
async fn an_urgent_notice_goes_to_ntfy_with_priority_four_and_the_bearer_token() {
    let fake = Fake::ok();
    let channel = NtfyChannel::new(fake.clone());
    let token = secret(TOKEN);
    channel
        .send(&message(NoticeKind::Blocked), Some(&token), &settings())
        .await
        .unwrap();
    let request = fake.request();
    assert_eq!(request.url, "https://ntfy.example.org/base");
    assert_eq!(request.reach, Reach::Anywhere);
    assert_eq!(
        header(&request, "Authorization"),
        Some(format!("Bearer {TOKEN}").as_str())
    );
    assert_eq!(header(&request, "Content-Type"), Some("application/json"));
    let body = fake.json();
    assert_eq!(body["topic"], "alerts");
    assert_eq!(body["priority"], 4);
    assert_eq!(body["tags"], serde_json::json!(["no_entry"]));
    assert_eq!(body["title"], "Blocked");
    let text = body["message"].as_str().unwrap();
    assert!(!text.is_empty() && !text.contains("\n\n") && !text.ends_with('\n'));
}

#[tokio::test]
async fn a_plain_notice_goes_without_a_token_header_and_with_priority_three() {
    let fake = Fake::ok();
    let channel = NtfyChannel::new(fake.clone());
    channel
        .send(&message(NoticeKind::Merged), None, &settings())
        .await
        .unwrap();
    let request = fake.request();
    assert_eq!(header(&request, "Authorization"), None);
    let body = fake.json();
    assert_eq!(body["priority"], 3);
    assert_eq!(body["tags"], serde_json::json!(["white_check_mark"]));
}

#[test]
fn every_kind_has_its_tag() {
    use NoticeKind::*;
    let tags = [
        (SessionReady, "white_check_mark"),
        (SessionWaiting, "raising_hand"),
        (SessionsWaiting, "bell"),
        (Question, "grey_question"),
        (QuestionNew, "grey_question"),
        (Research, "mag"),
        (Merged, "white_check_mark"),
        (Review, "eyes"),
        (Blocked, "no_entry"),
        (Stuck, "no_entry"),
        (MergeWaiting, "hourglass"),
        (Paused, "pause_button"),
        (BudgetWarning, "moneybag"),
        (BudgetReached, "moneybag"),
    ];
    for (kind, tag) in tags {
        let request = ntfy::request(&message(kind), None, &settings());
        let body: Value = serde_json::from_str(&request.body).unwrap();
        assert_eq!(body["tags"], serde_json::json!([tag]), "{kind:?}");
    }
}

#[tokio::test]
async fn an_empty_second_line_is_left_out_of_the_ntfy_message() {
    let fake = Fake::ok();
    let channel = NtfyChannel::new(fake.clone());
    let mut one = message(NoticeKind::Merged);
    one.line1 = String::from("only");
    one.line2 = String::new();
    channel.send(&one, None, &settings()).await.unwrap();
    assert_eq!(fake.json()["message"], "only");
}

#[tokio::test]
async fn ntfy_without_a_topic_sends_nothing() {
    let fake = Fake::ok();
    let channel = NtfyChannel::new(fake.clone());
    let mut empty = settings();
    empty.ntfy.topic.clear();
    let failure = channel
        .send(&message(NoticeKind::Merged), None, &empty)
        .await
        .unwrap_err();
    assert_eq!(failure.code, "ntfy-rejected");
    assert!(fake.seen.lock().is_empty());
}

#[tokio::test]
async fn a_refusal_of_ntfy_says_the_status_and_the_first_200_characters() {
    let body = "e".repeat(500);
    let channel = NtfyChannel::new(Fake::status(403, &body));
    let failure = channel
        .send(&message(NoticeKind::Merged), None, &settings())
        .await
        .unwrap_err();
    assert_eq!(failure.code, "ntfy-rejected");
    assert_eq!(
        failure.text,
        format!("ntfy answered 403: {}", "e".repeat(200))
    );
    let bare = NtfyChannel::new(Fake::status(502, ""))
        .send(&message(NoticeKind::Merged), None, &settings())
        .await
        .unwrap_err();
    assert_eq!(bare.text, "ntfy answered 502");
}

#[tokio::test]
async fn an_error_before_an_answer_is_not_reachable() {
    let channel = NtfyChannel::new(Fake::failing("Failed to connect"));
    let failure = channel
        .send(&message(NoticeKind::Merged), None, &settings())
        .await
        .unwrap_err();
    assert_eq!(failure.code, "ntfy-unreachable");
    assert_eq!(failure.text, "ntfy not reachable: Failed to connect");
}

#[tokio::test]
async fn a_failure_never_holds_the_ntfy_token_in_any_form() {
    let percent = TOKEN.replace('-', "%2D");
    let shouted = TOKEN.to_ascii_uppercase();
    for echo in [
        format!("curl said {TOKEN} twice {TOKEN}"),
        format!("curl said {percent}"),
        format!("curl said {shouted}"),
    ] {
        let channel = NtfyChannel::new(Fake::failing(&echo));
        let token = secret(TOKEN);
        let failure = channel
            .send(&message(NoticeKind::Merged), Some(&token), &settings())
            .await
            .unwrap_err();
        assert!(failure.text.contains("[secret]"), "{}", failure.text);
        assert!(!failure.text.to_ascii_lowercase().contains("0123456789"));
        let answered = NtfyChannel::new(Fake::status(401, &echo))
            .send(&message(NoticeKind::Merged), Some(&token), &settings())
            .await
            .unwrap_err();
        assert!(answered.text.contains("[secret]"), "{}", answered.text);
        assert!(!answered.text.to_ascii_lowercase().contains("0123456789"));
    }
}

#[test]
fn a_request_shows_no_address_and_no_header_value_when_printed() {
    let mut asked = request(WEBHOOK, "{\"content\":\"hi\"}");
    asked
        .headers
        .push((String::from("Authorization"), format!("Bearer {TOKEN}")));
    let shown = format!("{asked:?}");
    for hidden in [WEBHOOK_TOKEN, "discord.com", TOKEN, "Bearer", "content"] {
        assert!(!shown.contains(hidden), "{shown}");
    }
    assert!(shown.contains("Authorization"), "{shown}");
}

#[tokio::test]
async fn no_piece_of_a_secret_shows_wherever_an_old_cut_would_have_fallen() {
    let hook = secret(WEBHOOK);
    // some padding puts the 1000 or 1200 character mark inside the token of a copy
    for pad in 0..WEBHOOK.len() {
        let text = format!("{}{}", "x".repeat(pad), WEBHOOK.repeat(30));
        for fake in [Fake::status(500, &text), Fake::failing(&text)] {
            let failure = DiscordChannel::new(fake)
                .send(&discord_message("t", "a", "b"), Some(&hook), &settings())
                .await
                .unwrap_err();
            let token = WEBHOOK_TOKEN.as_bytes();
            for window in token.windows(8) {
                let piece = std::str::from_utf8(window).unwrap();
                assert!(!failure.text.contains(piece), "{pad}: {}", failure.text);
            }
        }
    }
}

#[tokio::test]
async fn a_token_cut_by_the_shown_length_leaves_no_piece_of_it() {
    // the token starts 190 characters in: a cut before the redaction would leave ten characters
    let body = format!("{}{TOKEN}", "x".repeat(190));
    let channel = NtfyChannel::new(Fake::status(401, &body));
    let token = secret(TOKEN);
    let failure = channel
        .send(&message(NoticeKind::Merged), Some(&token), &settings())
        .await
        .unwrap_err();
    assert!(!failure.text.contains("ntfy-acces"), "{}", failure.text);
    assert!(failure.text.ends_with("[secret]"), "{}", failure.text);
}

fn content_of(fake: &Fake) -> String {
    fake.json()["content"].as_str().unwrap().to_owned()
}

fn discord_message(title: &str, line1: &str, line2: &str) -> NoticeMessage {
    let mut message = message(NoticeKind::Review);
    message.title = title.to_owned();
    message.line1 = line1.to_owned();
    message.line2 = line2.to_owned();
    message
}

#[tokio::test]
async fn a_discord_message_is_bold_title_and_lines_with_mentions_off() {
    let fake = Fake::ok();
    let channel = DiscordChannel::new(fake.clone());
    let hook = secret(WEBHOOK);
    channel
        .send(
            &discord_message("Ready for review", "Favorites", "ARC-0042"),
            Some(&hook),
            &settings(),
        )
        .await
        .unwrap();
    let request = fake.request();
    assert_eq!(request.url, WEBHOOK);
    assert_eq!(request.reach, Reach::Public);
    assert_eq!(header(&request, "Authorization"), None);
    let body = fake.json();
    assert_eq!(body["content"], "**Ready for review**\nFavorites\nARC-0042");
    assert_eq!(body["username"], "NULLRADIX");
    assert_eq!(body["allowed_mentions"], serde_json::json!({ "parse": [] }));
}

#[tokio::test]
async fn formatting_characters_and_mentions_are_escaped_in_our_parts() {
    let fake = Fake::ok();
    let channel = DiscordChannel::new(fake.clone());
    let hook = secret(WEBHOOK);
    channel
        .send(
            &discord_message(
                "a*b_c",
                "~x~ `y` |z| > #h \\ @everyone [x](http://e) <@1>",
                "",
            ),
            Some(&hook),
            &settings(),
        )
        .await
        .unwrap();
    assert_eq!(
        content_of(&fake),
        "**a\\*b\\_c**\n\\~x\\~ \\`y\\` \\|z\\| \\> \\#h \\\\ \\@everyone \\[x\\](http://e) \\<\\@1\\>"
    );
}

#[tokio::test]
async fn the_content_is_cut_to_2000_characters_without_a_stray_escape() {
    let fake = Fake::ok();
    let channel = DiscordChannel::new(fake.clone());
    let hook = secret(WEBHOOK);
    channel
        .send(
            &discord_message("t", &"a".repeat(3000), ""),
            Some(&hook),
            &settings(),
        )
        .await
        .unwrap();
    assert_eq!(content_of(&fake).chars().count(), 2000);
    // 5 characters of title, then stars escaped: the 2000th character lands on a backslash
    let tricky = Fake::ok();
    let line = format!("{}**", "a".repeat(1991));
    DiscordChannel::new(tricky.clone())
        .send(&discord_message("t", &line, ""), Some(&hook), &settings())
        .await
        .unwrap();
    let text = content_of(&tricky);
    assert!(text.chars().count() <= 2000);
    let slashes = text.chars().rev().take_while(|c| *c == '\\').count();
    assert_eq!(slashes % 2, 0, "{text}");
}

#[tokio::test]
async fn discord_needs_a_stored_webhook_on_a_discord_host() {
    let fake = Fake::ok();
    let channel = DiscordChannel::new(fake.clone());
    let none = channel
        .send(&discord_message("t", "a", "b"), None, &settings())
        .await
        .unwrap_err();
    assert_eq!(none.text, "discord has no webhook");
    for stored in [
        "https://example.org/api/webhooks/123456789/abcdefghijklmnopqrstuvwxyz",
        "http://discord.com/api/webhooks/123456789/abcdefghijklmnopqrstuvwxyz",
        "https://discord.com.evil.example/api/webhooks/123456789/abcdefghijklmnopqrstuvwxyz",
        "https://discord.com/api/webhooks/123456789/short",
    ] {
        let hook = secret(stored);
        let failure = channel
            .send(&discord_message("t", "a", "b"), Some(&hook), &settings())
            .await
            .unwrap_err();
        assert_eq!(
            failure.text,
            "the stored webhook is not a Discord webhook URL"
        );
    }
    assert!(fake.seen.lock().is_empty());
}

#[tokio::test]
async fn a_webhook_with_a_mixed_case_host_is_sent_to_the_lower_case_host_and_stays_hidden() {
    let mixed =
        "https://DisCord.COM/api/webhooks/123456789012345678/abcdefghijklmnopqrstuvwxyz-ABC_def";
    let fake = Fake::ok();
    let channel = DiscordChannel::new(fake.clone());
    let hook = secret(mixed);
    channel
        .send(&discord_message("t", "a", "b"), Some(&hook), &settings())
        .await
        .unwrap();
    assert_eq!(fake.request().url, WEBHOOK);
    // curl echoes the host in lower case: the whole address no longer matches the stored text
    let echo = format!("curl said {WEBHOOK} is unknown");
    let failed = DiscordChannel::new(Fake::failing(&echo))
        .send(&discord_message("t", "a", "b"), Some(&hook), &settings())
        .await
        .unwrap_err();
    assert_eq!(failed.code, "discord-unreachable");
    assert!(!failed.text.contains(WEBHOOK_TOKEN), "{}", failed.text);
    assert!(!failed.text.contains("discord.com/api"), "{}", failed.text);
}

#[tokio::test]
async fn a_failure_never_holds_the_webhook_in_any_form() {
    let encoded = WEBHOOK.replace(':', "%3A").replace('/', "%2F");
    let escaped = WEBHOOK.replace('/', "\\/");
    let segment = WEBHOOK_TOKEN.replace('-', "%2D").replace('_', "%5F");
    let hook = secret(WEBHOOK);
    for echo in [
        format!("failed to post {WEBHOOK}"),
        format!("failed to post {encoded}"),
        format!("failed to post {escaped}"),
        format!("unknown webhook /api/webhooks/123456789012345678/{WEBHOOK_TOKEN}"),
        format!("bad token {segment}"),
        format!("bad token {}", WEBHOOK_TOKEN.to_ascii_uppercase()),
    ] {
        for fake in [Fake::failing(&echo), Fake::status(404, &echo)] {
            let failure = DiscordChannel::new(fake)
                .send(&discord_message("t", "a", "b"), Some(&hook), &settings())
                .await
                .unwrap_err();
            let shown = failure.text.to_ascii_lowercase();
            assert!(failure.text.contains("[secret]"), "{}", failure.text);
            assert!(!shown.contains("abcdefghijklmnopqrstuvwxyz"), "{shown}");
        }
    }
}

#[tokio::test]
async fn too_many_requests_is_a_failure_without_a_retry() {
    let fake = Fake::status(429, "{\"retry_after\": 1}");
    let hook = secret(WEBHOOK);
    let failure = DiscordChannel::new(fake.clone())
        .send(&discord_message("t", "a", "b"), Some(&hook), &settings())
        .await
        .unwrap_err();
    assert_eq!(failure.code, "discord-rejected");
    assert_eq!(failure.text, "discord answered 429: {\"retry_after\": 1}");
    assert_eq!(fake.seen.lock().len(), 1);
    let done = DiscordChannel::new(Fake::status(204, ""))
        .send(&discord_message("t", "a", "b"), Some(&hook), &settings())
        .await;
    assert!(done.is_ok());
}

fn request(url: &str, body: &str) -> PostRequest {
    PostRequest {
        url: url.to_owned(),
        headers: vec![(
            String::from("Content-Type"),
            String::from("application/json"),
        )],
        body: body.to_owned(),
        reach: Reach::Anywhere,
    }
}

fn config_of(request: &PostRequest) -> Result<String, String> {
    let url = CatalogUrl::parse(&request.url, request.reach).unwrap();
    CurlPost::config(request, &url, None)
}

/// The text of a curl config string, as curl reads it.
fn unquoted(config: &str, option: &str) -> String {
    let line = config
        .lines()
        .find_map(|line| line.strip_prefix(&format!("{option} = \"")))
        .unwrap();
    let inner = line.strip_suffix('"').unwrap();
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            out.push(chars.next().unwrap());
        } else {
            out.push(c);
        }
    }
    out
}

#[test]
fn a_body_with_a_quote_a_backslash_and_a_newline_round_trips_through_the_config() {
    let body = serde_json::json!({ "message": "say \"hi\"\\ now\nnext\r\tend" }).to_string();
    assert!(body.contains("\\\""), "the JSON escapes the quote");
    let config = config_of(&request("http://127.0.0.1:8080/x", &body)).unwrap();
    assert_eq!(unquoted(&config, "data-binary"), body);
    assert!(!config.lines().any(str::is_empty), "{config}");
}

#[test]
fn nothing_can_break_out_of_the_config() {
    for (url, header, body) in [
        (
            "http://127.0.0.1:8080/x",
            ("X-A", "v\nurl = \"http://evil\""),
            "{}",
        ),
        ("http://127.0.0.1:8080/x", ("X-A", "v"), "{\n\"a\":1}"),
        ("http://127.0.0.1:8080/x", ("X-A\nurl", "v"), "{}"),
        ("http://127.0.0.1:8080/x", ("X-A:", "v"), "{}"),
        ("http://127.0.0.1:8080/x", ("", "v"), "{}"),
        (
            "http://127.0.0.1:8080/x",
            ("X-A", "v"),
            "@C:/Users/someone/secret.txt",
        ),
    ] {
        let mut asked = request(url, body);
        asked
            .headers
            .push((header.0.to_owned(), header.1.to_owned()));
        assert!(config_of(&asked).is_err(), "{header:?} {body:?}");
    }
    let asked = request("http://127.0.0.1:8080/x\"\nurl = \"http://evil", "{}");
    assert!(CatalogUrl::parse(&asked.url, Reach::Anywhere).is_err());
}

#[test]
fn the_config_keeps_the_request_on_its_url_and_pins_the_limits() {
    let mut asked = request("https://ntfy.example.org/a[1]", "{}");
    asked
        .headers
        .push((String::from("Authorization"), format!("Bearer {TOKEN}")));
    let config = config_of(&asked).unwrap();
    for line in [
        "request = \"POST\"",
        "globoff",
        "max-time = 10",
        "connect-timeout = 5",
        "max-filesize = 1048576",
        "noproxy = \"*\"",
        "max-redirs = 0",
        "proto = \"=https\"",
        "header = \"Content-Type: application/json\"",
        &format!("header = \"Authorization: Bearer {TOKEN}\""),
    ] {
        assert!(
            config.lines().any(|candidate| candidate == line),
            "{line}\n{config}"
        );
    }
    let plain = config_of(&request("http://127.0.0.1:8080/x", "{}")).unwrap();
    assert!(!plain.contains("proto"), "{plain}");
}

#[test]
fn a_failure_text_never_names_the_address_it_was_posted_to() {
    let url = CatalogUrl::parse(WEBHOOK, Reach::Public).unwrap();
    let asked = request(WEBHOOK, "{}");
    let encoded = WEBHOOK.replace(':', "%3A").replace('/', "%2F");
    for said in [
        format!("curl: (3) bad {WEBHOOK} here"),
        format!("curl: (3) bad {} here", WEBHOOK.to_ascii_uppercase()),
        format!("curl: (3) bad {encoded} here"),
    ] {
        let shown = complaint(&said, &asked, &url);
        assert!(shown.contains("[url]"), "{shown}");
        assert!(!shown.contains("webhooks"), "{shown}");
        assert!(
            !shown.to_ascii_lowercase().contains("abcdefghij"),
            "{shown}"
        );
    }
    let host_only = complaint(
        "curl: (6) Could not resolve host: discord.com",
        &asked,
        &url,
    );
    assert_eq!(host_only, "curl: (6) Could not resolve host: discord.com");
}

struct Fixed(Vec<IpAddr>);

#[async_trait]
impl Resolve for Fixed {
    async fn resolve(&self, _host: &str, _port: u16) -> std::io::Result<Vec<IpAddr>> {
        Ok(self.0.clone())
    }
}

#[tokio::test]
async fn a_public_address_is_refused_when_the_host_resolves_to_this_machine() {
    for answer in ["127.0.0.1", "10.0.0.8", "::1", "169.254.169.254"] {
        let post = CurlPost {
            resolver: Box::new(Fixed(vec![answer.parse().unwrap()])),
        };
        let mut asked = request(WEBHOOK, "{}");
        asked.reach = Reach::Public;
        let error = post.post(&asked).await.unwrap_err();
        assert_eq!(error, "the host resolves to a private address", "{answer}");
    }
    // one private address among public ones is enough to refuse it
    let mixed = CurlPost {
        resolver: Box::new(Fixed(vec![
            "93.184.216.34".parse().unwrap(),
            "127.0.0.1".parse().unwrap(),
        ])),
    };
    let mut asked = request(WEBHOOK, "{}");
    asked.reach = Reach::Public;
    assert!(mixed.post(&asked).await.is_err());
}

#[tokio::test]
async fn a_public_reach_refuses_a_private_address_and_plain_http() {
    let post = CurlPost::new();
    for url in [
        "http://127.0.0.1:1/x",
        "https://127.0.0.1/x",
        "http://hooks.example.org/x",
        "https://localhost/x",
    ] {
        let mut asked = request(url, "{}");
        asked.reach = Reach::Public;
        let error = post.post(&asked).await.unwrap_err();
        assert!(
            error.starts_with("the address is not usable"),
            "{url}: {error}"
        );
    }
}

#[test]
fn failures_are_judged_by_status_and_hide_the_secret() {
    let voice = Voice {
        name: "x",
        rejected: "x-rejected",
        unreachable: "x-unreachable",
    };
    for status in [200, 201, 204, 299] {
        let answer = PostAnswer {
            status,
            body: String::new(),
        };
        assert!(voice.judge(Ok(answer), None).is_ok());
    }
    for status in [199, 301, 400, 429, 500] {
        let answer = PostAnswer {
            status,
            body: String::from("no"),
        };
        let failure: ChannelFailure = voice.judge(Ok(answer), None).unwrap_err();
        assert_eq!(failure.text, format!("x answered {status}: no"));
    }
}

mod telegram;
