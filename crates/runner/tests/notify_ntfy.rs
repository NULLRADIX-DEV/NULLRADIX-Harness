#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "integration tests fail loudly"
)]

use std::sync::Arc;

use nullradix_app::notifications::channel::{NoticeChannel, NoticeMessage};
use nullradix_app::notifier::{Notice, NoticeKind, NoticeSubject};
use nullradix_app::secrets::vault::Plaintext;
use nullradix_domain::NotificationSettings;
use nullradix_runner::{CurlPost, NtfyChannel};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

const TOKEN: &str = "ntfy-access-token-0123456789";

/// A server on this machine that takes one request and answers `answer`; gives the request back.
async fn serve(answer: &'static str) -> (u16, JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        let mut chunk = [0_u8; 4096];
        loop {
            let read = stream.read(&mut chunk).await.unwrap();
            if read == 0 {
                break;
            }
            request.extend_from_slice(&chunk[..read]);
            let text = String::from_utf8_lossy(&request).into_owned();
            let Some((head, body)) = text.split_once("\r\n\r\n") else {
                continue;
            };
            let length = head
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().unwrap())
                })
                .unwrap_or(0);
            if body.len() >= length {
                break;
            }
        }
        stream.write_all(answer.as_bytes()).await.unwrap();
        stream.shutdown().await.unwrap();
        String::from_utf8_lossy(&request).into_owned()
    });
    (port, handle)
}

fn settings(port: u16) -> NotificationSettings {
    let mut settings = NotificationSettings::default();
    settings.ntfy.enabled = true;
    settings.ntfy.topic = String::from("alerts");
    settings.ntfy.server = format!("http://127.0.0.1:{port}");
    settings
}

fn message(title: &str, settings: &NotificationSettings) -> NoticeMessage {
    let notice = Notice {
        kind: NoticeKind::Blocked,
        subject: NoticeSubject::None,
        title: title.to_owned(),
        text: String::from("it said \"no\" \\ twice"),
    };
    NoticeMessage::new(&notice, settings)
}

fn channel() -> NtfyChannel {
    NtfyChannel::new(Arc::new(CurlPost::new()))
}

#[tokio::test]
async fn curl_posts_the_json_and_the_bearer_header_to_the_server() {
    let (port, request) =
        serve("HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}").await;
    let settings = settings(port);
    let token = Plaintext::new(TOKEN.as_bytes().to_vec());
    channel()
        .send(
            &message("Fav \"x\" \\ y", &settings),
            Some(&token),
            &settings,
        )
        .await
        .unwrap();
    let request = request.await.unwrap();
    let (head, body) = request.split_once("\r\n\r\n").unwrap();
    assert!(head.starts_with("POST / HTTP/1.1\r\n"), "{head}");
    let lower = head.to_ascii_lowercase();
    assert!(lower.contains(&format!("authorization: bearer {TOKEN}").to_ascii_lowercase()));
    assert!(lower.contains("content-type: application/json"), "{head}");
    let json: serde_json::Value = serde_json::from_str(body).unwrap();
    assert_eq!(json["topic"], "alerts");
    assert_eq!(json["priority"], 4);
    assert_eq!(json["tags"], serde_json::json!(["no_entry"]));
    assert!(
        json["message"]
            .as_str()
            .unwrap()
            .contains("it said \"no\" \\ twice"),
        "{json}"
    );
}

#[tokio::test]
async fn a_request_without_a_token_sends_no_authorization() {
    let (port, request) =
        serve("HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
    let settings = settings(port);
    channel()
        .send(&message("Fav", &settings), None, &settings)
        .await
        .unwrap();
    let request = request.await.unwrap().to_ascii_lowercase();
    assert!(!request.contains("authorization"), "{request}");
}

#[tokio::test]
async fn a_403_answer_gives_the_failure_text_without_the_token() {
    let (port, _request) = serve(
        "HTTP/1.1 403 Forbidden\r\nContent-Length: 24\r\nConnection: close\r\n\r\n{\"error\":\"forbidden ok\"}",
    )
    .await;
    let settings = settings(port);
    let token = Plaintext::new(TOKEN.as_bytes().to_vec());
    let failure = channel()
        .send(&message("Fav", &settings), Some(&token), &settings)
        .await
        .unwrap_err();
    assert_eq!(failure.code, "ntfy-rejected");
    assert_eq!(
        failure.text,
        "ntfy answered 403: {\"error\":\"forbidden ok\"}"
    );
}

#[tokio::test]
async fn a_server_that_is_not_there_is_not_reachable_and_the_text_names_no_token() {
    let free = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let settings = settings(port);
    let token = Plaintext::new(TOKEN.as_bytes().to_vec());
    let failure = channel()
        .send(&message("Fav", &settings), Some(&token), &settings)
        .await
        .unwrap_err();
    assert_eq!(failure.code, "ntfy-unreachable");
    assert!(
        failure.text.starts_with("ntfy not reachable: "),
        "{}",
        failure.text
    );
    assert!(!failure.text.contains(TOKEN), "{}", failure.text);
}
