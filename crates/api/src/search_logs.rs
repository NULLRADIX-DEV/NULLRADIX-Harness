//! Search in the output of runs.

use axum::Json;
use axum::extract::State;
use nullradix_app::search_logs::LogInput;
use nullradix_domain::{Id, LogHit, LogRequest, LogResults, LogStop};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::dispatch_runs::RunKindDto;
use crate::{ApiError, ApiQuery, ApiState, Problem};

/// What ended a log search.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum LogStopDto {
    /// The hit limit was reached.
    Hits,
    /// The byte budget was used up.
    Bytes,
    /// The time budget was used up.
    Time,
    /// Every run the filters pick was read.
    Done,
}

impl From<LogStop> for LogStopDto {
    fn from(stop: LogStop) -> Self {
        match stop {
            LogStop::Hits => Self::Hits,
            LogStop::Bytes => Self::Bytes,
            LogStop::Time => Self::Time,
            LogStop::Done => Self::Done,
        }
    }
}

/// A line of the output of a run that holds every word of the search.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LogHitDto {
    pub run_id: Uuid,
    /// Null for runs that no dispatcher started.
    pub run_kind: Option<RunKindDto>,
    /// The ticket or question of the run; null when it has none.
    pub subject_key: Option<String>,
    /// The title of the ticket or question, else the label of the run.
    pub title: String,
    /// The sequence number of the line, as `GET /runs/{id}/log` gives it.
    pub seq: i64,
    /// Unix milliseconds the runner read the line; null in runs written before it noted that.
    pub at: Option<i64>,
    /// Text of the line around the first match, matches between U+0002 and U+0003.
    pub snippet: String,
}

impl From<LogHit> for LogHitDto {
    fn from(hit: LogHit) -> Self {
        Self {
            run_id: hit.run.as_uuid(),
            run_kind: hit.run_kind.map(Into::into),
            subject_key: hit.subject_key,
            title: hit.title,
            seq: hit.seq,
            at: hit.at.map(nullradix_domain::Timestamp::as_millis),
            snippet: hit.snippet,
        }
    }
}

/// Hits from the newest run on, why the search stopped and where it goes on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LogAnswer {
    pub items: Vec<LogHitDto>,
    pub stopped_by: LogStopDto,
    /// Pass as `before` to go on; null when `stoppedBy` is `done`.
    pub before: Option<String>,
    /// Runs the filters picked whose output folder or file is gone or cannot be read.
    pub skipped_runs: u32,
}

impl From<LogResults> for LogAnswer {
    fn from(results: LogResults) -> Self {
        Self {
            items: results.items.into_iter().map(Into::into).collect(),
            stopped_by: results.stopped_by.into(),
            before: results.before.map(|cursor| cursor.to_string()),
            skipped_runs: results.skipped_runs,
        }
    }
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
pub(crate) struct LogSearchParams {
    /// Words every line contains, at most 20 and 500 characters; a missing one is a 422.
    #[param(required = true)]
    q: Option<String>,
    /// Only runs of this project.
    project_id: Option<Uuid>,
    /// Only runs of this board, which leaves out runs of questions.
    board_id: Option<Uuid>,
    /// Comma list of run statuses; any other status picks no run.
    status: Option<String>,
    /// Comma list of labels or tags the ticket or question of a run must have all of.
    label: Option<String>,
    /// Unix milliseconds, inclusive start of the creation time of a run.
    from: Option<i64>,
    /// Unix milliseconds, exclusive end of the creation time of a run.
    to: Option<i64>,
    /// Hits, 1 to 50, 50 when left out.
    limit: Option<i64>,
    /// The `before` of an earlier answer: go on where it stopped.
    before: Option<String>,
}

/// Looks through the output of the runs the filters pick, newest run first.
#[utoipa::path(
    get,
    path = "/search/logs",
    tag = "search",
    description = "Stops at the hit limit, 64 MiB read or 3 seconds, whichever comes first. A stop \
        inside a run goes on in that run after the last line looked at, so no line is read twice \
        and none is left out.",
    params(LogSearchParams),
    responses(
        (status = 200, description = "Hits, why the search stopped and where to go on", body = LogAnswer),
        (status = 401, body = Problem),
        (status = 422, description = "Empty or bad search, filter, scope or cursor", body = Problem),
        (status = 503, body = Problem),
    )
)]
pub(crate) async fn search_logs(
    State(state): State<ApiState>,
    ApiQuery(params): ApiQuery<LogSearchParams>,
) -> Result<Json<LogAnswer>, ApiError> {
    let input = LogInput {
        request: LogRequest {
            q: params.q.as_deref().unwrap_or_default(),
            status: params.status.as_deref(),
            label: params.label.as_deref(),
            from: params.from,
            to: params.to,
            limit: params.limit,
            before: params.before.as_deref(),
        },
        project: params.project_id.map(Id::from_uuid),
        board: params.board_id.map(Id::from_uuid),
    };
    // reads files for seconds; its own places keep the pages of live run logs free
    let _search = state.limits.log_search().await?;
    Ok(Json(state.search.search_logs(&input).await?.into()))
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::io::Write;

    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use nullradix_app::runs::RunRepository as _;
    use nullradix_domain::{Run, RunLabel, Timestamp};
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use crate::tests::{TestApi, bearer, local, test_api};

    /// A run in the journal whose output holds `lines`, written as the supervisor does.
    async fn run_with_output(api: &TestApi, label: &str, at: i64, lines: &[&str]) -> String {
        let now = Timestamp::from_millis(at);
        let run = Run::new(
            nullradix_domain::Id::from_uuid(uuid::Uuid::now_v7()),
            RunLabel::parse(label).unwrap(),
            now,
        )
        .started(4242, now)
        .unwrap();
        api.store.insert(&run).await.unwrap();
        let id = run.id().to_string();
        if !lines.is_empty() {
            let folder = api.runs_dir.path().join(&id);
            fs::create_dir_all(&folder).unwrap();
            let mut output = File::create(folder.join("output.jsonl")).unwrap();
            let mut index = File::create(folder.join("output.idx")).unwrap();
            let mut offset = 0_u64;
            for (seq, text) in (1..).zip(lines) {
                let record =
                    json!({ "seq": seq, "stream": "stdout", "text": text, "at": at + seq });
                let mut line = record.to_string().into_bytes();
                line.push(b'\n');
                output.write_all(&line).unwrap();
                index.write_all(&offset.to_le_bytes()).unwrap();
                offset += u64::try_from(line.len()).unwrap();
            }
        }
        id
    }

    async fn get(api: &TestApi, path: &str) -> (u16, Value) {
        let request = bearer(Request::get(path), &api.token)
            .body(Body::empty())
            .unwrap();
        let response = api.router.clone().oneshot(request).await.unwrap();
        let status = response.status().as_u16();
        let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }

    #[tokio::test]
    async fn the_log_search_reads_the_newest_runs_first_and_goes_on_after_a_page() {
        let api = test_api().await;
        let old = run_with_output(&api, "old run", 1_764_000_000_000, &["a harbour gate"]).await;
        let new = run_with_output(
            &api,
            "new run",
            1_764_000_100_000,
            &["nothing", "the harbour gate opens", "harbour gate again"],
        )
        .await;
        let gone = run_with_output(&api, "no output", 1_764_000_050_000, &[]).await;

        let (status, answer) = get(&api, "/api/v1/search/logs?q=harbour%20gate&limit=2").await;
        assert_eq!(status, 200, "{answer}");
        let items = answer["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["runId"], new);
        assert_eq!(items[0]["seq"], 2);
        assert_eq!(items[0]["title"], "new run");
        assert_eq!(items[0]["subjectKey"], Value::Null);
        assert_eq!(items[0]["runKind"], Value::Null);
        assert_eq!(items[0]["at"], 1_764_000_100_002_i64);
        assert_eq!(
            items[0]["snippet"],
            "the \u{2}harbour\u{3} \u{2}gate\u{3} opens"
        );
        assert_eq!(items[1]["seq"], 3);
        assert_eq!(answer["stoppedBy"], "hits");
        assert_eq!(answer["skippedRuns"], 0);
        let before = answer["before"].as_str().unwrap().to_owned();

        let (status, rest) = get(
            &api,
            &format!("/api/v1/search/logs?q=harbour%20gate&limit=2&before={before}"),
        )
        .await;
        assert_eq!(status, 200, "{rest}");
        let ids: Vec<&str> = rest["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|hit| hit["runId"].as_str().unwrap())
            .collect();
        assert_eq!(
            ids,
            [old.as_str()],
            "the run without output is only skipped"
        );
        assert_eq!(rest["stoppedBy"], "done");
        assert_eq!(rest["before"], Value::Null);
        assert_eq!(rest["skippedRuns"], 1, "{gone}");
    }

    #[tokio::test]
    async fn bad_log_searches_are_a_422_and_never_a_500() {
        let api = test_api().await;
        run_with_output(&api, "a run", 1_764_000_000_000, &["harbour"]).await;
        for (query, code) in [
            ("", "search-query-empty"),
            ("?q=", "search-query-empty"),
            ("?q=harbour&limit=0", "search-limit-invalid"),
            ("?q=harbour&limit=51", "search-limit-invalid"),
            ("?q=harbour&before=garbage", "search-cursor-invalid"),
            ("?q=harbour&before=1.nope", "search-cursor-invalid"),
            ("?q=harbour&status=%01", "search-status-invalid"),
            ("?q=harbour%01", "search-query-invalid"),
        ] {
            let (status, problem) = get(&api, &format!("/api/v1/search/logs{query}")).await;
            assert_eq!(
                (status, problem["code"].as_str()),
                (422, Some(code)),
                "{query}: {problem}"
            );
        }
    }

    #[tokio::test]
    async fn the_log_search_needs_the_token_like_a_run_log() {
        let api = test_api().await;
        let id = run_with_output(&api, "a run", 1_764_000_000_000, &["harbour"]).await;
        for path in [
            "/api/v1/search/logs?q=harbour".to_owned(),
            format!("/api/v1/runs/{id}/log"),
        ] {
            let request = local(Request::get(&path)).body(Body::empty()).unwrap();
            let response = api.router.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), 401, "{path}");
        }
    }

    #[tokio::test]
    async fn log_searches_and_run_log_pages_do_not_wait_for_each_other() {
        use std::time::Duration;

        use crate::limits::{LOG_SEARCHES, RUN_PAGES};
        let limits = crate::Limits::default();
        let api = crate::tests::test_api_with(None, limits.clone()).await;
        let id = run_with_output(&api, "a run", 1_764_000_000_000, &["harbour"]).await;
        let answers = async |path: String| {
            tokio::time::timeout(Duration::from_secs(5), get(&api, &path))
                .await
                .map(|(status, _)| status)
        };
        let log = format!("/api/v1/runs/{id}/log");
        let search = String::from("/api/v1/search/logs?q=harbour");

        let mut searches = Vec::new();
        for _ in 0..LOG_SEARCHES {
            searches.push(limits.log_search().await.unwrap());
        }
        assert_eq!(
            answers(log.clone()).await.unwrap(),
            200,
            "searches hold no page"
        );
        let waiting = tokio::time::timeout(Duration::from_millis(200), get(&api, &search)).await;
        assert!(
            waiting.is_err(),
            "a search waits when the searches are taken"
        );
        drop(searches);
        assert_eq!(answers(search.clone()).await.unwrap(), 200);

        let mut pages = Vec::new();
        for _ in 0..RUN_PAGES {
            pages.push(limits.run_page().await.unwrap());
        }
        assert_eq!(answers(search).await.unwrap(), 200, "pages hold no search");
    }
}
