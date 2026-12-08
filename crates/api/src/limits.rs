use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::extract::{Request, State};
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use nullradix_app::AppError;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, TryAcquireError};

use crate::{API_PREFIX, problem};

/// A client gets this long for a request head, also between requests on one connection.
const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(10);
/// Above the 140 s a theme download gets with its queue.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(150);
/// Time to copy and check a large database for a backup or a restore.
pub const BACKUP_TIMEOUT: Duration = Duration::from_mins(30);
/// Far above a person's tabs, CLI and hooks, and below a Unix soft limit of 256 files.
const MAX_CONNECTIONS: usize = 128;
/// One stream per open tab; the rest of the connections stay free for requests.
const MAX_EVENT_STREAMS: usize = 32;
/// Pages of run output built at once; each holds up to 8 MiB read, plus its copies and its JSON.
pub(crate) const RUN_PAGES: usize = 4;
/// Searches in run output at once; each may read files for seconds, so they keep to themselves.
pub(crate) const LOG_SEARCHES: usize = 2;
/// Searches in the documents of boards at once; each may read up to 64 MiB.
pub(crate) const DOC_SEARCHES: usize = 2;

/// Time and count limits of the HTTP edge.
#[derive(Debug, Clone)]
pub struct Limits {
    /// Time to send a request head; a slower client is dropped.
    pub header_read_timeout: Duration,
    /// Time to answer a request, body included; event streams are exempt.
    pub request_timeout: Duration,
    /// Connections served at once; more wait in the accept queue.
    pub max_connections: usize,
    streams: Arc<Semaphore>,
    pages: Arc<Semaphore>,
    log_searches: Arc<Semaphore>,
    doc_searches: Arc<Semaphore>,
    /// Requests waiting for a page.
    waiting: Arc<AtomicUsize>,
}

/// One request waiting for a page; it leaves the count when the wait ends or is cancelled.
struct Waiting(Arc<AtomicUsize>);

impl Waiting {
    /// Joins the wait; the number waiting, this one included.
    fn join(count: &Arc<AtomicUsize>) -> (Self, usize) {
        let waiting = count.fetch_add(1, Ordering::SeqCst) + 1;
        (Self(Arc::clone(count)), waiting)
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Limits {
    #[must_use]
    pub fn new(
        header_read_timeout: Duration,
        request_timeout: Duration,
        max_connections: usize,
        max_event_streams: usize,
    ) -> Self {
        Self {
            header_read_timeout,
            request_timeout,
            max_connections: max_connections.max(1),
            streams: Arc::new(Semaphore::new(max_event_streams)),
            pages: Arc::new(Semaphore::new(RUN_PAGES)),
            log_searches: Arc::new(Semaphore::new(LOG_SEARCHES)),
            doc_searches: Arc::new(Semaphore::new(DOC_SEARCHES)),
            waiting: Arc::default(),
        }
    }

    /// Waits for the right to build one page of run output; drop it before the page is sent.
    pub(crate) async fn run_page(&self) -> Result<OwnedSemaphorePermit, AppError> {
        match Arc::clone(&self.pages).try_acquire_owned() {
            Ok(permit) => return Ok(permit),
            Err(TryAcquireError::NoPermits) => {}
            Err(error @ TryAcquireError::Closed) => return Err(AppError::internal(error)),
        }
        let (_waiting, count) = Waiting::join(&self.waiting);
        tracing::debug!(waiting = count, "a run page waits for a free slot");
        Arc::clone(&self.pages)
            .acquire_owned()
            .await
            .map_err(AppError::internal)
    }

    /// Waits for the right to search the output of runs, apart from the pages of run output.
    pub(crate) async fn log_search(&self) -> Result<OwnedSemaphorePermit, AppError> {
        Arc::clone(&self.log_searches)
            .acquire_owned()
            .await
            .map_err(AppError::internal)
    }

    /// Waits for the right to search the documents of a board.
    pub(crate) async fn doc_search(&self) -> Result<OwnedSemaphorePermit, AppError> {
        Arc::clone(&self.doc_searches)
            .acquire_owned()
            .await
            .map_err(AppError::internal)
    }

    /// Requests now waiting for a page.
    #[cfg(test)]
    pub(crate) fn waiting_run_pages(&self) -> usize {
        self.waiting.load(Ordering::SeqCst)
    }

    /// Pages that could be built now.
    #[cfg(test)]
    pub(crate) fn free_run_pages(&self) -> usize {
        self.pages.available_permits()
    }

    /// A place for one more event stream, held until the stream ends.
    pub(crate) fn event_stream(&self) -> Option<OwnedSemaphorePermit> {
        self.streams.clone().try_acquire_owned().ok()
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self::new(
            HEADER_READ_TIMEOUT,
            REQUEST_TIMEOUT,
            MAX_CONNECTIONS,
            MAX_EVENT_STREAMS,
        )
    }
}

fn is_event_stream(request: &Request) -> bool {
    request.method() == Method::GET
        && request.uri().path().strip_prefix(API_PREFIX) == Some("/events")
}

/// A backup, a restore or a plugin install runs long before it answers.
fn is_backup_work(request: &Request) -> bool {
    request.method() == Method::POST
        && matches!(
            request.uri().path().strip_prefix(API_PREFIX),
            Some("/backups" | "/backups/restore" | "/plugin/install")
        )
}

/// Ends slow requests; the event stream is exempt and long work gets its own limit.
pub(crate) async fn limit_request_time(
    State(limit): State<Duration>,
    request: Request,
    next: Next,
) -> Response {
    if is_event_stream(&request) {
        return next.run(request).await;
    }
    let limit = if is_backup_work(&request) {
        BACKUP_TIMEOUT.max(limit)
    } else {
        limit
    };
    match tokio::time::timeout(limit, next.run(request)).await {
        Ok(response) => response,
        // 408 makes Chromium resend the request on a reused connection
        Err(_) => problem::response(
            StatusCode::SERVICE_UNAVAILABLE,
            "request-timeout",
            "the request took too long",
        ),
    }
}

#[cfg(test)]
mod tests {
    use axum::Router;
    use axum::body::Body;
    use axum::http::Request;
    use axum::middleware::from_fn_with_state;
    use axum::routing::get;
    use tower::ServiceExt;

    use super::*;

    async fn after(delay: Duration) -> &'static str {
        tokio::time::sleep(delay).await;
        "late"
    }

    fn router(limit: Duration) -> Router {
        Router::new()
            .route("/api/v1/events", get(move || after(limit * 3)))
            .route("/api/v1/other", get(move || after(limit * 3)))
            .route("/api/v1/quick", get(|| after(Duration::ZERO)))
            .route(
                "/api/v1/backups",
                get(move || after(limit * 3)).post(move || after(limit * 3)),
            )
            .route(
                "/api/v1/backups/restore",
                axum::routing::post(move || after(limit * 3)),
            )
            .route(
                "/api/v1/plugin/install",
                axum::routing::post(move || after(limit * 3)),
            )
            .layer(from_fn_with_state(limit, limit_request_time))
    }

    async fn status(router: Router, path: &str) -> StatusCode {
        let request = Request::get(path).body(Body::empty()).unwrap();
        router.oneshot(request).await.unwrap().status()
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_request_ends_with_a_problem() {
        let limit = Duration::from_millis(100);
        let response = router(limit)
            .oneshot(Request::get("/api/v1/other").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["code"], "request-timeout");
    }

    #[tokio::test(start_paused = true)]
    async fn the_event_stream_and_quick_requests_are_not_cut() {
        let limit = Duration::from_millis(100);
        assert_eq!(
            status(router(limit), "/api/v1/events").await,
            StatusCode::OK
        );
        assert_eq!(status(router(limit), "/api/v1/quick").await, StatusCode::OK);
    }

    #[tokio::test(start_paused = true)]
    async fn backup_work_gets_longer_but_still_ends() {
        let limit = Duration::from_millis(100);
        for path in [
            "/api/v1/backups",
            "/api/v1/backups/restore",
            "/api/v1/plugin/install",
        ] {
            let request = Request::post(path).body(Body::empty()).unwrap();
            let response = router(limit).oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{path}");
        }
        assert_eq!(
            status(router(limit), "/api/v1/backups").await,
            StatusCode::SERVICE_UNAVAILABLE
        );
        let slow = Router::new()
            .route(
                "/api/v1/backups",
                axum::routing::post(|| after(BACKUP_TIMEOUT * 2)),
            )
            .layer(from_fn_with_state(limit, limit_request_time));
        let request = Request::post("/api/v1/backups")
            .body(Body::empty())
            .unwrap();
        let response = slow.oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[test]
    fn a_theme_download_with_its_queue_ends_before_the_request_does() {
        assert!(nullradix_app::theme_fetch::FETCH_BUDGET < REQUEST_TIMEOUT);
    }

    #[test]
    fn the_stream_cap_frees_a_place_when_a_stream_ends() {
        let limits = Limits::new(Duration::from_secs(1), Duration::from_secs(1), 4, 2);
        let first = limits.event_stream();
        let second = limits.event_stream();
        assert!(first.is_some() && second.is_some());
        assert!(limits.event_stream().is_none());
        drop(first);
        assert!(limits.event_stream().is_some());
    }
}
