use nullradix_app::notification_settings::{TelegramChat, TelegramChats};
use serde_json::json;

use super::*;
use crate::notify::telegram::send_request;

const BOT_TOKEN: &str = "123456789:AAFabcdefghijklmnopqrstuvwxyz0123456";
const BOT_SECRET: &str = "AAFabcdefghijklmnopqrstuvwxyz0123456";
const SEND_URL: &str =
    "https://api.telegram.org/bot123456789:AAFabcdefghijklmnopqrstuvwxyz0123456/sendMessage";

fn telegram_settings() -> NotificationSettings {
    let mut settings = settings();
    settings.telegram.enabled = true;
    settings.telegram.chat_id = String::from("-1001234567890");
    settings
}

fn telegram_message(title: &str, line1: &str, line2: &str) -> NoticeMessage {
    let mut message = message(NoticeKind::Review);
    message.title = title.to_owned();
    message.line1 = line1.to_owned();
    message.line2 = line2.to_owned();
    message
}

async fn send_with(fake: &Arc<Fake>, message: &NoticeMessage) -> Result<(), ChannelFailure> {
    let token = secret(BOT_TOKEN);
    TelegramChannel::new(fake.clone())
        .send(message, Some(&token), &telegram_settings())
        .await
}

async fn failure_of(fake: Arc<Fake>) -> ChannelFailure {
    send_with(&fake, &message(NoticeKind::Blocked))
        .await
        .unwrap_err()
}

async fn chats_with(fake: &Arc<Fake>) -> Result<Vec<TelegramChat>, String> {
    TelegramChannel::new(fake.clone())
        .recent_chats(BOT_TOKEN)
        .await
}

#[tokio::test]
async fn a_notice_goes_to_the_chat_over_https_to_the_telegram_host_only() {
    let fake = Fake::ok();
    send_with(&fake, &message(NoticeKind::Blocked))
        .await
        .unwrap();
    let request = fake.request();
    assert_eq!(request.url, SEND_URL);
    assert_eq!(request.reach, Reach::Public);
    assert_eq!(header(&request, "Content-Type"), Some("application/json"));
    assert_eq!(header(&request, "Authorization"), None);
    let body = fake.json();
    assert_eq!(body["chat_id"], "-1001234567890");
    assert_eq!(body["parse_mode"], "HTML");
    assert_eq!(body["link_preview_options"], json!({ "is_disabled": true }));
    assert!(body.get("disable_web_page_preview").is_none());
    assert_eq!(
        body["text"],
        "<b>Blocked</b>\nFavorites\nARC-0042 needs you"
    );
}

#[tokio::test]
async fn only_an_urgent_notice_makes_a_sound() {
    for (kind, silent) in [
        (NoticeKind::Blocked, false),
        (NoticeKind::Question, false),
        (NoticeKind::Merged, true),
        (NoticeKind::SessionReady, true),
        (NoticeKind::Research, true),
    ] {
        let fake = Fake::ok();
        send_with(&fake, &message(kind)).await.unwrap();
        assert_eq!(fake.json()["disable_notification"], silent, "{kind:?}");
    }
}

#[tokio::test]
async fn an_empty_second_line_is_left_out_of_the_telegram_text() {
    let fake = Fake::ok();
    send_with(&fake, &telegram_message("T", "only", ""))
        .await
        .unwrap();
    assert_eq!(fake.json()["text"], "<b>T</b>\nonly");
}

#[tokio::test]
async fn markup_in_a_title_or_a_line_is_escaped_and_opens_no_tag_or_link() {
    let fake = Fake::ok();
    send_with(
        &fake,
        &telegram_message(
            "<b>x</b> & y",
            "<a href=\"http://evil.example\">go</a> &amp; <tg-spoiler>s</tg-spoiler>",
            "1 < 2 > 0",
        ),
    )
    .await
    .unwrap();
    let text = fake.json()["text"].as_str().unwrap().to_owned();
    assert_eq!(
        text,
        "<b>&lt;b&gt;x&lt;/b&gt; &amp; y</b>\n&lt;a href=\"http://evil.example\"&gt;go&lt;/a&gt; &amp;amp; &lt;tg-spoiler&gt;s&lt;/tg-spoiler&gt;\n1 &lt; 2 &gt; 0"
    );
    // the only tags left are the two of the bold title
    assert_eq!(text.matches('<').count(), 2, "{text}");
    assert_eq!(text.matches('>').count(), 2, "{text}");
    // and every ampersand starts one of the three entities
    for (at, _) in text.match_indices('&') {
        let rest = &text[at..];
        assert!(
            ["&amp;", "&lt;", "&gt;"]
                .iter()
                .any(|entity| rest.starts_with(entity)),
            "{rest}"
        );
    }
}

#[tokio::test]
async fn the_longest_notice_stays_inside_the_limit_of_a_telegram_message() {
    let flood = "&".repeat(5000);
    let notice = notice(
        NoticeKind::SessionsWaiting,
        &flood,
        &format!("{flood}\n{flood}"),
    );
    let fake = Fake::ok();
    send_with(&fake, &NoticeMessage::new(&notice, &telegram_settings()))
        .await
        .unwrap();
    let text = fake.json()["text"].as_str().unwrap().to_owned();
    assert!(text.chars().count() <= 4096, "{}", text.chars().count());
    assert!(text.contains("&amp;"));
}

#[tokio::test]
async fn without_a_chat_or_a_usable_token_nothing_is_sent() {
    let fake = Fake::ok();
    let channel = TelegramChannel::new(fake.clone());
    let notice = message(NoticeKind::Blocked);
    let token = secret(BOT_TOKEN);
    let mut no_chat = telegram_settings();
    no_chat.telegram.chat_id.clear();
    let failure = channel
        .send(&notice, Some(&token), &no_chat)
        .await
        .unwrap_err();
    assert_eq!(
        (failure.code, failure.text.as_str()),
        ("telegram-rejected", "Telegram has no chat")
    );
    let failure = channel
        .send(&notice, None, &telegram_settings())
        .await
        .unwrap_err();
    assert_eq!(failure.text, "Telegram has no bot token");
    for stored in [
        "no-colon-at-all",
        "123456789:short",
        "123456789:AAFabcdefghijklmnopqrstuvwxyz0123456/../x",
        "1234:AAFabcdefghijklmnopqrstuvwxyz0123456",
    ] {
        let odd = secret(stored);
        let failure = channel
            .send(&notice, Some(&odd), &telegram_settings())
            .await
            .unwrap_err();
        assert_eq!(failure.text, "the stored token is not a Telegram bot token");
        assert!(!failure.text.contains(stored));
    }
    assert!(fake.seen.lock().is_empty());
}

#[tokio::test]
async fn a_refusal_says_the_status_and_the_description_telegram_gave() {
    let json = r#"{"ok":false,"error_code":400,"description":"Bad Request: chat not found"}"#;
    let failure = failure_of(Fake::status(400, json)).await;
    assert_eq!(failure.code, "telegram-rejected");
    assert_eq!(
        failure.text,
        "Telegram answered 400: Bad Request: chat not found"
    );
    // without a description the answer shows as it came, cut at 200 characters
    let plain = failure_of(Fake::status(502, &"e".repeat(500))).await;
    assert_eq!(
        plain.text,
        format!("Telegram answered 502: {}", "e".repeat(200))
    );
    let no_description = failure_of(Fake::status(403, r#"{"ok":false}"#)).await;
    assert_eq!(no_description.text, "Telegram answered 403: {\"ok\":false}");
    let blank = failure_of(Fake::status(403, r#"{"description":"  "}"#)).await;
    assert_eq!(
        blank.text,
        "Telegram answered 403: {\"description\":\"  \"}"
    );
    let bare = failure_of(Fake::status(500, "")).await;
    assert_eq!(bare.text, "Telegram answered 500");
    let long = format!(r#"{{"description":"{}"}}"#, "d".repeat(500));
    let cut = failure_of(Fake::status(400, &long)).await;
    assert_eq!(
        cut.text,
        format!("Telegram answered 400: {}", "d".repeat(200))
    );
}

#[tokio::test]
async fn an_error_before_an_answer_is_not_reachable_and_a_success_is_any_2xx() {
    let failure = failure_of(Fake::failing("Failed to connect")).await;
    assert_eq!(failure.code, "telegram-unreachable");
    assert_eq!(failure.text, "Telegram not reachable: Failed to connect");
    for status in [200, 201] {
        let fake = Fake::status(status, r#"{"ok":true}"#);
        assert!(
            send_with(&fake, &message(NoticeKind::Blocked))
                .await
                .is_ok()
        );
    }
}

/// Every way a failure may echo the token back.
fn echoes() -> Vec<String> {
    let encoded = BOT_TOKEN.replace(':', "%3A");
    let lower = BOT_TOKEN.replace(':', "%3a");
    vec![
        format!("curl said {BOT_TOKEN} twice {BOT_TOKEN}"),
        format!("failed to post {SEND_URL}"),
        format!("failed to post https://api.telegram.org/bot{encoded}/sendMessage"),
        format!("failed to post https://api.telegram.org/bot{lower}/sendMessage"),
        format!("failed to post https:\\/\\/api.telegram.org\\/bot{BOT_TOKEN}\\/sendMessage"),
        format!("secret half only {BOT_SECRET}"),
        format!("shouted {}", BOT_TOKEN.to_ascii_uppercase()),
        format!(
            "mixed {}",
            BOT_TOKEN.replace('a', "%61").replace('F', "%46")
        ),
        format!("percent all {}", BOT_SECRET.replace('b', "%62")),
    ]
}

#[tokio::test]
async fn a_failure_never_holds_the_bot_token_in_any_form() {
    for echo in echoes() {
        // as the error before an answer, as the answer without a description and as the description
        let body = serde_json::to_string(&json!({ "ok": false, "note": echo })).unwrap();
        let described = serde_json::to_string(&json!({ "description": echo })).unwrap();
        for fake in [
            Fake::failing(&echo),
            Fake::status(404, &echo),
            Fake::status(404, &body),
            Fake::status(404, &described),
        ] {
            let failure = failure_of(fake).await;
            let shown = failure.text.to_ascii_lowercase();
            assert!(
                failure.text.contains("[secret]"),
                "{echo}: {}",
                failure.text
            );
            for hidden in ["abcdefghijklmnopqrstuvwxyz", "0123456", "123456789"] {
                assert!(!shown.contains(hidden), "{echo}: {shown}");
            }
        }
    }
}

#[tokio::test]
async fn no_piece_of_the_token_shows_wherever_the_cut_falls() {
    let token = secret(BOT_TOKEN);
    // some padding puts the 200 or 300 character mark inside the token of a copy
    for pad in 0..BOT_TOKEN.len() * 2 {
        let text = format!("{}{}", "x".repeat(pad), BOT_TOKEN.repeat(30));
        for (fake, cut_at) in [(Fake::status(500, &text), 200), (Fake::failing(&text), 300)] {
            let failure = TelegramChannel::new(fake)
                .send(
                    &message(NoticeKind::Blocked),
                    Some(&token),
                    &telegram_settings(),
                )
                .await
                .unwrap_err();
            assert!(failure.text.chars().count() < cut_at + 40, "{pad}");
            for window in BOT_SECRET.as_bytes().windows(8) {
                let piece = std::str::from_utf8(window).unwrap();
                assert!(!failure.text.contains(piece), "{pad}: {}", failure.text);
            }
        }
    }
    // the token starts 190 characters in: a cut before the redaction would leave ten characters
    let body = format!("{}{BOT_TOKEN}", "x".repeat(190));
    let failure = failure_of(Fake::status(401, &body)).await;
    assert!(!failure.text.contains("123456789"), "{}", failure.text);
    assert!(failure.text.ends_with("[secret]"), "{}", failure.text);
    // the same inside a description
    let described = json!({ "description": body }).to_string();
    let failure = failure_of(Fake::status(401, &described)).await;
    assert!(!failure.text.contains("123456789"), "{}", failure.text);
    assert!(failure.text.ends_with("[secret]"), "{}", failure.text);
}

#[test]
fn a_request_shows_neither_the_token_nor_the_address_when_printed() {
    let asked = send_request(
        BOT_TOKEN,
        &message(NoticeKind::Blocked),
        &telegram_settings(),
    );
    let shown = format!("{asked:?}");
    for hidden in [
        BOT_TOKEN,
        BOT_SECRET,
        "api.telegram.org",
        "chat_id",
        "1001234567890",
    ] {
        assert!(!shown.contains(hidden), "{shown}");
    }
    let channel = format!("{:?}", TelegramChannel::new(Fake::ok()));
    assert_eq!(channel, "TelegramChannel { .. }");
}

#[tokio::test]
async fn a_telegram_host_that_resolves_to_this_machine_is_refused_before_curl_runs() {
    for answer in ["127.0.0.1", "10.0.0.8", "::1", "169.254.169.254"] {
        let post = CurlPost {
            resolver: Box::new(Fixed(vec![answer.parse().unwrap()])),
        };
        let token = secret(BOT_TOKEN);
        let failure = TelegramChannel::new(Arc::new(post))
            .send(
                &message(NoticeKind::Blocked),
                Some(&token),
                &telegram_settings(),
            )
            .await
            .unwrap_err();
        assert_eq!(
            failure.text, "Telegram not reachable: the host resolves to a private address",
            "{answer}"
        );
        let post = CurlPost {
            resolver: Box::new(Fixed(vec![answer.parse().unwrap()])),
        };
        let chats = TelegramChannel::new(Arc::new(post))
            .recent_chats(BOT_TOKEN)
            .await
            .unwrap_err();
        assert_eq!(
            chats, "Telegram not reachable: the host resolves to a private address",
            "{answer}"
        );
    }
}

#[test]
fn the_token_is_only_in_the_url_of_the_request_and_that_goes_into_the_curl_config() {
    let asked = send_request(
        BOT_TOKEN,
        &message(NoticeKind::Blocked),
        &telegram_settings(),
    );
    assert!(!asked.body.contains(BOT_SECRET));
    assert!(
        asked
            .headers
            .iter()
            .all(|(_, value)| !value.contains(BOT_SECRET))
    );
    let url = CatalogUrl::parse(&asked.url, asked.reach).unwrap();
    let config = CurlPost::config(&asked, &url, None).unwrap();
    assert!(
        config.contains(&format!("url = \"{SEND_URL}\"")),
        "{config}"
    );
    assert!(config.contains("proto = \"=https\""), "{config}");
}

/// A recorded `getUpdates` answer: a person, a group, a supergroup, a channel and a membership.
const RECORDED: &str = r#"{
  "ok": true,
  "result": [
    {"update_id": 10, "message": {"message_id": 1, "date": 1, "text": "hi",
      "chat": {"id": 555, "first_name": "Ada", "last_name": "Lovelace", "username": "ada", "type": "private"}}},
    {"update_id": 11, "message": {"message_id": 2, "date": 1,
      "chat": {"id": -4242, "title": "Family <b>chat</b>", "type": "group"}}},
    {"update_id": 12, "channel_post": {"message_id": 3, "date": 1,
      "chat": {"id": -1001234567890, "title": "News", "username": "news", "type": "channel"}}},
    {"update_id": 13, "my_chat_member": {"date": 1, "chat": {"id": -1009999999999, "title": "Team", "type": "supergroup"},
      "from": {"id": 1, "is_bot": false, "first_name": "X"}}},
    {"update_id": 14, "message": {"message_id": 4, "date": 1,
      "chat": {"id": 555, "first_name": "Ada", "last_name": "Lovelace", "type": "private"}}},
    {"update_id": 15, "message": {"message_id": 5, "date": 1,
      "chat": {"id": 777, "first_name": "Grace", "type": "private"}}},
    {"update_id": 16, "message": {"message_id": 6, "date": 1,
      "chat": {"id": 888, "username": "hopper", "type": "private"}}},
    {"update_id": 17, "message": {"message_id": 7, "date": 1,
      "chat": {"id": 999, "first_name": "  ", "title": "", "type": "private"}}},
    {"update_id": 9, "message": {"message_id": 8, "date": 1,
      "chat": {"id": 111, "first_name": "Old", "type": "private"}}}
  ]
}"#;

fn chat(id: &str, title: &str) -> TelegramChat {
    TelegramChat {
        id: id.to_owned(),
        title: title.to_owned(),
    }
}

#[tokio::test]
async fn the_chats_come_newest_first_each_once_with_the_title_of_their_kind() {
    let fake = Fake::status(200, RECORDED);
    let chats = chats_with(&fake).await.unwrap();
    assert_eq!(
        chats,
        [
            chat("999", "999"),
            chat("888", "@hopper"),
            chat("777", "Grace"),
            // update 14 is the newest of chat 555
            chat("555", "Ada Lovelace"),
            chat("-1009999999999", "Team"),
            chat("-1001234567890", "News"),
            chat("-4242", "Family <b>chat</b>"),
            chat("111", "Old"),
        ]
    );
    let asked = fake.request();
    assert_eq!(
        asked.url,
        "https://api.telegram.org/bot123456789:AAFabcdefghijklmnopqrstuvwxyz0123456/getUpdates"
    );
    assert_eq!(asked.reach, Reach::Public);
    assert_eq!(
        fake.json(),
        // no allowed_updates: it would stay set for every later reader of the bot
        json!({ "limit": 20, "timeout": 0 })
    );
    assert!(!fake.request().body.contains("allowed_updates"));
}

#[tokio::test]
async fn at_most_twenty_chats_are_listed_the_newest_of_them() {
    let updates: Vec<_> = (1..=30)
        .map(|n| {
            json!({ "update_id": n, "message": { "chat": { "id": n, "first_name": format!("n{n}") } } })
        })
        .collect();
    let fake = Fake::status(200, &json!({ "ok": true, "result": updates }).to_string());
    let chats = chats_with(&fake).await.unwrap();
    assert_eq!(chats.len(), 20);
    assert_eq!(chats[0], chat("30", "n30"));
    assert_eq!(chats[19], chat("11", "n11"));
    // a repeat of one chat does not use up a place
    let repeats: Vec<_> = (1..=40)
        .map(|n| json!({ "update_id": n, "message": { "chat": { "id": n % 2, "first_name": "r" } } }))
        .collect();
    let fake = Fake::status(200, &json!({ "ok": true, "result": repeats }).to_string());
    assert_eq!(chats_with(&fake).await.unwrap().len(), 2);
}

#[tokio::test]
async fn a_title_is_one_line_of_at_most_100_characters_and_an_empty_answer_is_no_chat() {
    let long = format!("a\nb\u{7}{}", "c".repeat(300));
    let body = json!({ "ok": true, "result": [
        { "update_id": 1, "message": { "chat": { "id": 1, "title": long } } }
    ] });
    let chats = chats_with(&Fake::status(200, &body.to_string()))
        .await
        .unwrap();
    assert_eq!(chats[0].title.chars().count(), 100);
    assert!(chats[0].title.starts_with("abc"), "{}", chats[0].title);
    let none = chats_with(&Fake::status(200, r#"{"ok":true,"result":[]}"#)).await;
    assert_eq!(none.unwrap(), []);
    let missing = chats_with(&Fake::status(200, r#"{"ok":true}"#)).await;
    assert_eq!(missing.unwrap(), []);
}

#[tokio::test]
async fn a_bot_with_a_webhook_says_to_enter_the_chat_id_by_hand() {
    let body = r#"{"ok":false,"error_code":409,"description":"Conflict: can't use getUpdates method while webhook is active"}"#;
    let error = chats_with(&Fake::status(409, body)).await.unwrap_err();
    assert_eq!(error, "this bot uses a webhook; enter the chat id by hand");
    let shouted = r#"{"description":"Conflict: WebHook is active"}"#;
    let error = chats_with(&Fake::status(409, shouted)).await.unwrap_err();
    assert_eq!(error, "this bot uses a webhook; enter the chat id by hand");
}

#[tokio::test]
async fn a_conflict_without_a_webhook_names_another_reader_of_the_updates() {
    let body = r#"{"ok":false,"error_code":409,"description":"Conflict: terminated by other getUpdates request; make sure that only one bot instance is running"}"#;
    for body in [body, "", "not json"] {
        let error = chats_with(&Fake::status(409, body)).await.unwrap_err();
        assert_eq!(
            error, "another program is reading this bot's updates",
            "{body}"
        );
    }
}

#[tokio::test]
async fn at_most_twenty_updates_are_asked_for() {
    let fake = Fake::status(200, r#"{"ok":true,"result":[]}"#);
    chats_with(&fake).await.unwrap();
    assert_eq!(fake.json()["limit"], 20);
}

#[tokio::test]
async fn a_title_drops_bidi_and_other_format_characters() {
    let tricky = "a\u{202e}b\u{200e}c\u{200f}d\u{2066}e\u{2069}f\u{202a}g\u{200b}h\u{feff}i\u{ad}j\u{e0041}k";
    let body = json!({ "ok": true, "result": [
        { "update_id": 1, "message": { "chat": { "id": 1, "title": tricky } } }
    ] });
    let chats = chats_with(&Fake::status(200, &body.to_string()))
        .await
        .unwrap();
    assert_eq!(chats[0].title, "abcdefghijk");
    let plain = json!({ "ok": true, "result": [
        { "update_id": 1, "message": { "chat": { "id": 1, "title": "Caf\u{e9} \u{1f600} \u{4e2d}\u{6587}" } } }
    ] });
    let chats = chats_with(&Fake::status(200, &plain.to_string()))
        .await
        .unwrap();
    assert_eq!(chats[0].title, "Caf\u{e9} \u{1f600} \u{4e2d}\u{6587}");
}

#[tokio::test]
async fn a_failed_listing_says_why_and_never_holds_the_token() {
    let unauthorized = r#"{"ok":false,"error_code":401,"description":"Unauthorized"}"#;
    let error = chats_with(&Fake::status(401, unauthorized))
        .await
        .unwrap_err();
    assert_eq!(error, "Telegram answered 401: Unauthorized");
    let error = chats_with(&Fake::failing("Failed to connect"))
        .await
        .unwrap_err();
    assert_eq!(error, "Telegram not reachable: Failed to connect");
    let refused = r#"{"ok":false,"description":"nope"}"#;
    let error = chats_with(&Fake::status(200, refused)).await.unwrap_err();
    assert_eq!(error, "Telegram refused the request: nope");
    let error = chats_with(&Fake::status(200, "<html>")).await.unwrap_err();
    assert_eq!(error, "Telegram sent an answer that cannot be read");
    let error = TelegramChannel::new(Fake::ok())
        .recent_chats("nonsense")
        .await
        .unwrap_err();
    assert_eq!(error, "the stored token is not a Telegram bot token");
    for echo in echoes() {
        let body = json!({ "description": echo }).to_string();
        let refused = json!({ "ok": false, "description": echo }).to_string();
        for fake in [
            Fake::failing(&echo),
            Fake::status(404, &echo),
            Fake::status(404, &body),
            Fake::status(200, &refused),
        ] {
            let error = chats_with(&fake).await.unwrap_err();
            let shown = error.to_ascii_lowercase();
            assert!(error.contains("[secret]"), "{echo}: {error}");
            for hidden in ["abcdefghijklmnopqrstuvwxyz", "0123456", "123456789"] {
                assert!(!shown.contains(hidden), "{echo}: {shown}");
            }
        }
    }
    // the cut of a refusal falls on redacted text too
    let body = json!({ "ok": false, "description": format!("{}{BOT_TOKEN}", "x".repeat(190)) });
    let error = chats_with(&Fake::status(200, &body.to_string()))
        .await
        .unwrap_err();
    assert!(!error.contains("123456789"), "{error}");
}
