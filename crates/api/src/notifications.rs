//! Sending a test notice to one channel.

use axum::extract::{Extension, State};
use axum::http::StatusCode;
use nullradix_app::auth::decision_needs_person;
use nullradix_app::notifications::channel::ChannelKind;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::auth::{AgentContext, refuse_agent};
use crate::{ApiError, ApiJson, ApiState, Problem};

/// A way to reach the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum NotificationChannelDto {
    Desktop,
    Browser,
    Ntfy,
    Telegram,
    Discord,
}

impl From<NotificationChannelDto> for ChannelKind {
    fn from(channel: NotificationChannelDto) -> Self {
        match channel {
            NotificationChannelDto::Desktop => Self::Desktop,
            NotificationChannelDto::Browser => Self::Browser,
            NotificationChannelDto::Ntfy => Self::Ntfy,
            NotificationChannelDto::Telegram => Self::Telegram,
            NotificationChannelDto::Discord => Self::Discord,
        }
    }
}

/// The channel a test notice goes to.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TestNotification {
    pub channel: NotificationChannelDto,
}

#[utoipa::path(
    post,
    path = "/notifications/test",
    tag = "notifications",
    request_body = TestNotification,
    responses(
        (status = 204, description = "The channel took the test notice"),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for a run or session of an agent", body = Problem),
        (status = 409, description = "`notification-channel-not-ready`: the channel is off, lacks a setting or a secret, or does not exist on this machine; the detail says which. `vault-changed` when the secret vault changed meanwhile", body = Problem),
        (status = 422, description = "`input-invalid`: the channel is not one of desktop, browser, ntfy, telegram or discord", body = Problem),
        (status = 502, description = "`notification-failed`: the channel did not take the notice; the detail holds its answer", body = Problem),
        (status = 503, description = "The secret store did not answer: `secret-store-failed`", body = Problem),
    )
)]
pub(crate) async fn test_notification(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    ApiJson(body): ApiJson<TestNotification>,
) -> Result<StatusCode, ApiError> {
    refuse_agent(context, || decision_needs_person("sending a test notice"))?;
    state.notifications.test(body.channel.into()).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, header};
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use crate::tests::{TestApi, as_person, bearer, in_run, local, open_session, send, test_api};

    const PATH: &str = "/api/v1/notifications/test";

    /// The person in the browser.
    async fn person(api: &TestApi, body: &Value) -> (u16, Value) {
        let cookie = open_session(api).await;
        let request = as_person(Request::post(PATH), &cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        (status.as_u16(), json)
    }

    #[tokio::test]
    async fn the_channel_names_are_a_closed_list() {
        let api = test_api().await;
        for body in [
            json!({ "channel": "pager" }),
            json!({ "channel": "Desktop" }),
            json!({ "channel": "" }),
            json!({}),
            json!({ "channel": "ntfy", "extra": 1 }),
        ] {
            let (status, answer) = person(&api, &body).await;
            assert_eq!(status, 422, "{body}: {answer}");
        }
    }

    #[tokio::test]
    async fn a_channel_that_is_off_or_missing_is_not_ready() {
        let api = test_api().await;
        // the test daemon has no channel at all, and delivery is desktop
        let (status, body) = person(&api, &json!({ "channel": "desktop" })).await;
        assert_eq!(status, 409, "{body}");
        assert_eq!(body["code"], "notification-channel-not-ready");
        assert!(body["detail"].as_str().unwrap().contains("not available"));
        let (status, body) = person(&api, &json!({ "channel": "browser" })).await;
        assert_eq!(status, 409, "{body}");
        assert!(body["detail"].as_str().unwrap().contains("not browser"));
        let (status, body) = person(&api, &json!({ "channel": "ntfy" })).await;
        assert_eq!(status, 409, "{body}");
        assert!(body["detail"].as_str().unwrap().contains("not switched on"));
    }

    #[tokio::test]
    async fn the_browser_test_needs_an_open_tab_and_the_browser_delivery() {
        let api = test_api().await;
        let patch = bearer(Request::patch("/api/v1/settings/notifications"), &api.token)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "delivery": "browser" }).to_string()))
            .unwrap();
        let (status, _, answer) = send(&api.router, patch).await;
        assert_eq!(status, 200, "{answer}");
        let (status, body) = person(&api, &json!({ "channel": "browser" })).await;
        assert_eq!(status, 409, "{body}");
        assert_eq!(body["code"], "notification-channel-not-ready");
        assert!(body["detail"].as_str().unwrap().contains("no open tab"));
        let mut tab = api.notice_hub.subscribe();
        let (status, body) = person(&api, &json!({ "channel": "browser" })).await;
        assert_eq!(status, 204, "{body}");
        let notice = tab.try_recv().unwrap();
        assert_eq!(notice.title, "Session needs your answer");
        assert_eq!(notice.path, "/open/ticket/ARC-0042");
    }

    #[tokio::test]
    async fn an_agent_stream_is_no_open_tab() {
        let api = test_api().await;
        let patch = bearer(Request::patch("/api/v1/settings/notifications"), &api.token)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "delivery": "browser" }).to_string()))
            .unwrap();
        let (status, _, answer) = send(&api.router, patch).await;
        assert_eq!(status, 200, "{answer}");
        let stream = in_run(bearer(Request::get("/api/v1/events"), &api.token))
            .body(Body::empty())
            .unwrap();
        let response = api.router.clone().oneshot(stream).await.unwrap();
        assert_eq!(response.status(), 200);
        let (status, body) = person(&api, &json!({ "channel": "browser" })).await;
        assert_eq!(status, 409, "{body}");
        assert_eq!(body["code"], "notification-channel-not-ready");
        drop(response);
    }

    #[tokio::test]
    async fn a_token_may_send_a_test_but_an_agent_may_not() {
        let api = test_api().await;
        let body = json!({ "channel": "desktop" }).to_string();
        let post = |request: axum::http::request::Builder| {
            request
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.clone()))
                .unwrap()
        };
        let (status, _, answer) =
            send(&api.router, post(bearer(Request::post(PATH), &api.token))).await;
        assert_eq!(status, 409, "{answer}");
        let (status, _, answer) = send(
            &api.router,
            post(in_run(bearer(Request::post(PATH), &api.token))),
        )
        .await;
        assert_eq!(status, 403, "{answer}");
        assert_eq!(answer["code"], "decision-needs-person");
    }

    #[tokio::test]
    async fn nobody_signed_in_is_refused() {
        let api = test_api().await;
        let request = local(Request::post(PATH))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({ "channel": "desktop" }).to_string()))
            .unwrap();
        let (status, _, _) = send(&api.router, request).await;
        assert_eq!(status, 401);
    }
}
