//! The raw log of a run in big pages, as written or with its events as JSON values.

use axum::extract::State;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use nullradix_app::AppError;
use nullradix_app::runs::{OutputLine, OutputStream, RunProgress};
use nullradix_domain::{Id, Timestamp};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use utoipa::{IntoParams, ToSchema};

use crate::runs::{OutputStreamDto, RunPath};
use crate::{ApiError, ApiPath, ApiQuery, ApiState, Problem, Uncompressed};

/// Lines of the run log one request returns at most; the runner also stops at a byte budget.
pub(crate) const MAX_LOG_LINES: u32 = 50_000;

/// One line of the run log: the text, or the event when asked for and the line is a JSON object.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RunLogLineDto {
    pub seq: i64,
    pub stream: OutputStreamDto,
    /// The line as written; absent when `event` holds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The line as a JSON value, trimmed and not byte for byte; for readers of events only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<serde_json::Value>)]
    pub event: Option<Box<RawValue>>,
    /// The line goes on in the next piece of its stream, as it was too long for one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub continues: bool,
    /// Unix milliseconds the runner read the line; absent on raw pages and in older runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
}

impl RunLogLineDto {
    /// The line as text, or as an event when it is a whole JSON object and `as_text` allows it.
    fn new(line: OutputLine, as_text: bool, raw: bool) -> Self {
        let event = (!as_text && !line.continues && line.text.trim_start().starts_with('{'))
            .then(|| serde_json::from_str::<Box<RawValue>>(&line.text).ok())
            .flatten();
        let text = event.is_none().then_some(line.text);
        Self {
            seq: line.seq,
            stream: line.stream.into(),
            text,
            event,
            continues: line.continues,
            at: line.at.filter(|_| !raw).map(Timestamp::as_millis),
        }
    }
}

/// The lines of a page; the tail of a split line is text; `before` is the line ahead of the page.
fn log_lines(lines: Vec<OutputLine>, raw: bool, before: Option<&OutputLine>) -> Vec<RunLogLineDto> {
    let pipe = |stream: OutputStream| usize::from(stream == OutputStream::Stderr);
    // per pipe: whether the last piece seen goes on in the next one
    let mut open = [false; 2];
    if let Some(line) = before {
        open[pipe(line.stream)] = line.continues;
    }
    lines
        .into_iter()
        .map(|line| {
            let tail = std::mem::replace(&mut open[pipe(line.stream)], line.continues);
            RunLogLineDto::new(line, raw || tail, raw)
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RunLogPage {
    pub lines: Vec<RunLogLineDto>,
    /// The last line read; ask for lines after it.
    pub last_seq: i64,
    /// The run ended and no output is left.
    pub finished: bool,
    /// The read stopped at its limit; ask again at once.
    pub more: bool,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct LogQuery {
    /// Return lines after this sequence number.
    #[serde(default)]
    after: i64,
    /// At most this many lines, up to 50000; a read also ends after a few megabytes.
    limit: Option<u32>,
    /// Give every line as `text`, exactly as the process wrote it, and none as `event`.
    #[serde(default)]
    raw: bool,
}

/// Builds a page and writes its JSON off the async runtime.
pub(crate) async fn json_body<T: Serialize + Send + 'static>(
    build: impl FnOnce() -> T + Send + 'static,
) -> Result<Response, ApiError> {
    let body = tokio::task::spawn_blocking(move || serde_json::to_vec(&build()))
        .await
        .map_err(AppError::internal)?
        .map_err(AppError::internal)?;
    Ok(([(header::CONTENT_TYPE, "application/json")], body).into_response())
}

/// Like `json_body`, but the page goes out unpacked.
pub(crate) async fn json_page<T: Serialize + Send + 'static>(
    build: impl FnOnce() -> T + Send + 'static,
) -> Result<Response, ApiError> {
    let mut response = json_body(build).await?;
    response.extensions_mut().insert(Uncompressed);
    Ok(response)
}

/// Whether the read took all that was written, rather than stopping at a limit.
pub(crate) fn drained(progress: &RunProgress, limit: u32) -> bool {
    !progress.more && u32::try_from(progress.lines.len()).is_ok_and(|read| read < limit)
}

#[utoipa::path(
    get,
    path = "/runs/{id}/log",
    tag = "runs",
    params(RunPath, LogQuery),
    responses(
        (status = 200, body = RunLogPage),
        (status = 401, body = Problem),
        (status = 404, body = Problem),
        (status = 503, body = Problem),
    )
)]
pub(crate) async fn run_log(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<RunPath>,
    ApiQuery(query): ApiQuery<LogQuery>,
) -> Result<Response, ApiError> {
    let id = Id::from_uuid(path.id);
    let after = query.after.max(0);
    let limit = query.limit.unwrap_or(MAX_LOG_LINES).clamp(1, MAX_LOG_LINES);
    // held while the page is read and written, not while it is sent
    let _page = state.limits.run_page().await?;
    let (run, progress) = state.runs.output(id, after, limit).await?;
    let before = if query.raw || after == 0 {
        None
    } else {
        let (_, ahead) = state.runs.output(id, after - 1, 1).await?;
        ahead.lines.into_iter().find(|line| line.seq == after)
    };
    // a lost run has no report but will not write more either
    let ended = progress.report.is_some() || !run.status().is_active();
    let drained = drained(&progress, limit);
    // checking megabytes of events must not hold the async runtime
    json_page(move || {
        let last_seq = progress.lines.last().map_or(after, |line| line.seq);
        RunLogPage {
            lines: log_lines(progress.lines, query.raw, before.as_ref()),
            last_seq,
            finished: ended && drained,
            more: !drained,
        }
    })
    .await
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::io::Write;
    use std::path::PathBuf;

    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use nullradix_app::runs::{OUTPUT_READ_BYTES, RunRepository as _};
    use nullradix_domain::{Run, RunLabel, Timestamp};
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use super::MAX_LOG_LINES;
    use crate::tests::{TestApi, bearer, test_api};

    /// A piece of output: stream, text and whether its line goes on in the next piece.
    type Piece = (&'static str, String, bool);

    fn event(text: &str) -> String {
        json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": text }] } })
            .to_string()
    }

    fn folder(api: &TestApi, id: &str) -> PathBuf {
        api.runs_dir.path().join(id)
    }

    /// Writes the output files of a run as the supervisor does, a half written line last if asked.
    fn write_output(api: &TestApi, id: &str, pieces: &[Piece], torn: bool) {
        write_output_at(api, id, pieces, |_| None, torn);
    }

    /// Like `write_output`, with the read time `at` gives for each sequence number.
    fn write_output_at(
        api: &TestApi,
        id: &str,
        pieces: &[Piece],
        at: impl Fn(i64) -> Option<i64>,
        torn: bool,
    ) {
        fs::create_dir_all(folder(api, id)).unwrap();
        let mut output = File::create(folder(api, id).join("output.jsonl")).unwrap();
        let mut index = File::create(folder(api, id).join("output.idx")).unwrap();
        let mut offset = 0_u64;
        for (seq, (stream, text, continues)) in (1..).zip(pieces) {
            let mut record = json!({ "seq": seq, "stream": stream, "text": text });
            if *continues {
                record["continues"] = json!(true);
            }
            if let Some(millis) = at(seq) {
                record["at"] = json!(millis);
            }
            let mut line = record.to_string().into_bytes();
            line.push(b'\n');
            output.write_all(&line).unwrap();
            index.write_all(&offset.to_le_bytes()).unwrap();
            offset += u64::try_from(line.len()).unwrap();
        }
        if torn {
            output.write_all(br#"{"seq":999,"str"#).unwrap();
            index.write_all(&offset.to_le_bytes()[..3]).unwrap();
        }
    }

    fn stdout(text: &str) -> Piece {
        ("stdout", text.to_owned(), false)
    }

    /// A run that failed at its start, so it has ended and its folder is free for output.
    async fn ended_run(api: &TestApi) -> String {
        let body = json!({ "label": "echo", "program": "echo", "cwd": std::env::temp_dir() });
        let request = bearer(Request::post("/api/v1/runs"), &api.token)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        assert_eq!(
            api.router.clone().oneshot(request).await.unwrap().status(),
            503
        );
        let (_, list) = get(api, "/api/v1/runs").await;
        list["items"][0]["id"].as_str().unwrap().to_owned()
    }

    /// A run that is still going; its output may be growing.
    async fn active_run(api: &TestApi) -> String {
        let now = Timestamp::from_millis(1_764_000_000_000);
        let run = Run::new(
            nullradix_domain::Id::from_uuid(uuid::Uuid::now_v7()),
            RunLabel::parse("long job").unwrap(),
            now,
        )
        .started(4242, now)
        .unwrap();
        api.store.insert(&run).await.unwrap();
        run.id().to_string()
    }

    async fn get_bytes(api: &TestApi, path: &str) -> (u16, Vec<u8>) {
        let request = bearer(Request::get(path), &api.token)
            .body(Body::empty())
            .unwrap();
        let response = api.router.clone().oneshot(request).await.unwrap();
        let status = response.status().as_u16();
        let body = to_bytes(response.into_body(), 256 * 1024 * 1024)
            .await
            .unwrap();
        (status, body.to_vec())
    }

    async fn get(api: &TestApi, path: &str) -> (u16, Value) {
        let (status, body) = get_bytes(api, path).await;
        (status, serde_json::from_slice(&body).unwrap())
    }

    #[tokio::test]
    async fn events_are_served_as_json_values_in_order_and_other_lines_as_text() {
        let api = test_api().await;
        let id = ended_run(&api).await;
        let pieces = [
            stdout(&event("first")),
            stdout("plain text"),
            ("stderr", String::from("{ not json"), false),
            // a piece of a longer line is text even when it reads as an object
            ("stdout", String::from("{\"type\":\"user\"}"), true),
            stdout("42"),
            stdout(&event("last")),
        ];
        write_output(&api, &id, &pieces, false);

        let (status, log) = get(&api, &format!("/api/v1/runs/{id}/log")).await;
        assert_eq!(status, 200);
        assert_eq!(
            (&log["lastSeq"], &log["finished"], &log["more"]),
            (&json!(6), &json!(true), &json!(false))
        );
        let lines = log["lines"].as_array().unwrap();
        let seqs: Vec<i64> = lines
            .iter()
            .map(|line| line["seq"].as_i64().unwrap())
            .collect();
        assert_eq!(seqs, [1, 2, 3, 4, 5, 6]);
        assert_eq!(lines[0]["event"]["message"]["content"][0]["text"], "first");
        assert_eq!(lines[0].get("text"), None);
        assert_eq!(
            lines[1],
            json!({ "seq": 2, "stream": "stdout", "text": "plain text" })
        );
        assert_eq!(
            lines[2],
            json!({ "seq": 3, "stream": "stderr", "text": "{ not json" })
        );
        assert_eq!(lines[3]["text"], "{\"type\":\"user\"}");
        assert_eq!(lines[4]["text"], "42");
        assert_eq!(lines[5]["event"]["message"]["content"][0]["text"], "last");

        // the lines that are events cost less as values than as strings
        let (_, text_only) = get(&api, &format!("/api/v1/runs/{id}/output")).await;
        let size = |page: &Value| -> usize {
            [0, 5]
                .iter()
                .map(|&at| page["lines"][at].to_string().len())
                .sum()
        };
        let (as_values, as_strings) = (size(&log), size(&text_only));
        assert!(
            as_values < as_strings,
            "{as_values} bytes as values, {as_strings} as strings"
        );
    }

    #[tokio::test]
    async fn the_log_continues_after_the_last_line_read() {
        let api = test_api().await;
        let id = ended_run(&api).await;
        let pieces: Vec<Piece> = (1..=5).map(|n| stdout(&format!("line {n}"))).collect();
        write_output(&api, &id, &pieces, false);

        let (_, page) = get(&api, &format!("/api/v1/runs/{id}/log?limit=2")).await;
        assert_eq!(
            (&page["lastSeq"], &page["finished"], &page["more"]),
            (&json!(2), &json!(false), &json!(true))
        );
        let (_, page) = get(&api, &format!("/api/v1/runs/{id}/log?after=2&limit=2")).await;
        assert_eq!(page["lines"][0]["text"], "line 3");
        assert_eq!((&page["lastSeq"], &page["more"]), (&json!(4), &json!(true)));
        let (_, page) = get(&api, &format!("/api/v1/runs/{id}/log?after=4&limit=2")).await;
        assert_eq!(
            (&page["lastSeq"], &page["finished"], &page["more"]),
            (&json!(5), &json!(true), &json!(false))
        );
        // asking past the end gives nothing and keeps the cursor
        let (_, page) = get(&api, &format!("/api/v1/runs/{id}/log?after=5")).await;
        assert_eq!(page["lines"], json!([]));
        assert_eq!(
            (&page["lastSeq"], &page["finished"]),
            (&json!(5), &json!(true))
        );
        // a negative cursor reads from the start
        let (_, page) = get(&api, &format!("/api/v1/runs/{id}/log?after=-3&limit=1")).await;
        assert_eq!(page["lines"][0]["seq"], 1);
    }

    #[tokio::test]
    async fn a_page_holds_at_most_the_line_cap_whatever_limit_is_asked() {
        let api = test_api().await;
        let id = ended_run(&api).await;
        let total = usize::try_from(MAX_LOG_LINES).unwrap() + 1;
        let pieces: Vec<Piece> = (0..total).map(|_| stdout("x")).collect();
        write_output(&api, &id, &pieces, false);

        for query in ["", "?limit=4000000000"] {
            let (_, page) = get(&api, &format!("/api/v1/runs/{id}/log{query}")).await;
            assert_eq!(
                page["lines"].as_array().unwrap().len(),
                total - 1,
                "{query}"
            );
            assert_eq!(
                (&page["lastSeq"], &page["finished"], &page["more"]),
                (&json!(MAX_LOG_LINES), &json!(false), &json!(true)),
                "{query}"
            );
        }
        let (_, page) = get(
            &api,
            &format!("/api/v1/runs/{id}/log?after={MAX_LOG_LINES}"),
        )
        .await;
        assert_eq!(page["lines"].as_array().unwrap().len(), 1);
        assert_eq!(
            (&page["finished"], &page["more"]),
            (&json!(true), &json!(false))
        );
    }

    #[tokio::test]
    async fn a_page_ends_at_the_byte_budget_and_says_more_waits() {
        let api = test_api().await;
        let id = ended_run(&api).await;
        // pieces of the longest size the supervisor writes; 131 of them pass the budget
        let pieces: Vec<Piece> = (0..131)
            .map(|_| ("stdout", "x".repeat(64 * 1024), true))
            .collect();
        const { assert!(131 * 64 * 1024 > OUTPUT_READ_BYTES) };
        write_output(&api, &id, &pieces, false);

        let (_, page) = get(&api, &format!("/api/v1/runs/{id}/log")).await;
        let read = page["lines"].as_array().unwrap().len();
        assert!((1..131).contains(&read), "{read} lines");
        assert_eq!(
            (&page["finished"], &page["more"]),
            (&json!(false), &json!(true))
        );
        let last = page["lastSeq"].as_i64().unwrap();
        let (_, rest) = get(&api, &format!("/api/v1/runs/{id}/log?after={last}")).await;
        assert_eq!(read + rest["lines"].as_array().unwrap().len(), 131);
        assert_eq!(
            (&rest["finished"], &rest["more"]),
            (&json!(true), &json!(false))
        );
        // the older page of strings must not call the run finished either
        let (_, old) = get(&api, &format!("/api/v1/runs/{id}/output")).await;
        assert_eq!(old["finished"], false);
    }

    #[tokio::test]
    async fn a_run_without_output_has_an_empty_log() {
        let api = test_api().await;
        let id = ended_run(&api).await;
        let (status, log) = get(&api, &format!("/api/v1/runs/{id}/log")).await;
        assert_eq!(status, 200);
        assert_eq!(
            log,
            json!({ "lines": [], "lastSeq": 0, "finished": true, "more": false })
        );
        let (_, log) = get(&api, &format!("/api/v1/runs/{id}/log?after=7")).await;
        assert_eq!(log["lastSeq"], 7);
    }

    #[tokio::test]
    async fn an_unknown_run_has_no_log() {
        let api = test_api().await;
        let id = uuid::Uuid::now_v7();
        let (status, problem) = get(&api, &format!("/api/v1/runs/{id}/log")).await;
        assert_eq!(
            (status, problem["code"].as_str()),
            (404, Some("run-not-found"))
        );
    }

    #[tokio::test]
    async fn a_run_still_writing_is_not_finished_and_its_half_written_line_waits() {
        let api = test_api().await;
        let id = active_run(&api).await;
        write_output(&api, &id, &[stdout(&event("a")), stdout("b")], true);

        let (_, log) = get(&api, &format!("/api/v1/runs/{id}/log")).await;
        assert_eq!(log["lines"].as_array().unwrap().len(), 2);
        assert_eq!(
            (&log["lastSeq"], &log["finished"], &log["more"]),
            (&json!(2), &json!(false), &json!(false))
        );
        let (_, log) = get(&api, &format!("/api/v1/runs/{id}/log?after=2")).await;
        assert_eq!(log["lines"], json!([]));
        assert_eq!(log["lastSeq"], 2, "nothing new keeps the cursor");

        // the line is completed and the supervisor reports the end
        write_output(
            &api,
            &id,
            &[stdout(&event("a")), stdout("b"), stdout("c")],
            false,
        );
        fs::write(
            folder(&api, &id).join("result.json"),
            json!({ "outcome": "succeeded", "exitCode": 0, "error": null }).to_string(),
        )
        .unwrap();
        let (_, log) = get(&api, &format!("/api/v1/runs/{id}/log?after=2")).await;
        assert_eq!(log["lines"][0]["text"], "c");
        assert_eq!(
            (&log["finished"], &log["more"]),
            (&json!(true), &json!(false))
        );
    }

    #[tokio::test]
    async fn the_raw_log_gives_every_line_byte_for_byte_as_text() {
        let api = test_api().await;
        let id = ended_run(&api).await;
        let stored = [
            r#"{"id":18446744073709551615,"big":9007199254740993,"n":1.0,"x":1e2}"#,
            r#"{"10":"a","2":"b","1":"c"}"#,
            r#"{"s":"\u00e9 \/ \u0041","dup":1,"dup":2}"#,
            r#"   {"a" :  1}   "#,
            "plain  text with  spaces ",
        ];
        let pieces: Vec<Piece> = stored.iter().map(|text| stdout(text)).collect();
        write_output(&api, &id, &pieces, false);

        let (status, body) = get_bytes(&api, &format!("/api/v1/runs/{id}/log?raw=true")).await;
        assert_eq!(status, 200);
        let page: Value = serde_json::from_slice(&body).unwrap();
        let lines = page["lines"].as_array().unwrap();
        assert_eq!(lines.len(), stored.len());
        for (line, text) in lines.iter().zip(stored) {
            assert_eq!(line["text"], text);
            assert_eq!(line.get("event"), None);
        }
        // the same paging as the other form
        let path = format!("/api/v1/runs/{id}/log?raw=true&after=3&limit=1");
        let (_, next) = get(&api, &path).await;
        assert_eq!(next["lines"][0]["text"], stored[3]);
        assert_eq!((&next["lastSeq"], &next["more"]), (&json!(4), &json!(true)));
        // without the flag an object comes as a value, which is not its bytes
        let (_, events) = get(&api, &format!("/api/v1/runs/{id}/log?limit=2")).await;
        assert_eq!(events["lines"][1]["event"]["10"], "a");
        assert_eq!(events["lines"][1].get("text"), None);
    }

    #[tokio::test]
    async fn event_pages_give_the_read_time_of_each_line_and_raw_pages_do_not() {
        let api = test_api().await;
        let id = ended_run(&api).await;
        let pieces: Vec<Piece> = vec![
            stdout(&event("first")),
            ("stdout", String::from(r#"{"a":"#), true),
            ("stdout", String::from(r#"1}"#), false),
            ("stderr", String::from("warn"), false),
            stdout("no time"),
        ];
        // the last line was written by a runner that did not know the field
        let at = |seq: i64| (seq < 5).then_some(1_764_000_000_000 + seq);
        write_output_at(&api, &id, &pieces, at, false);

        let (_, page) = get(&api, &format!("/api/v1/runs/{id}/log")).await;
        let times: Vec<Option<i64>> = page["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| line["at"].as_i64())
            .collect();
        assert_eq!(
            times,
            [
                Some(1_764_000_000_001),
                Some(1_764_000_000_002),
                Some(1_764_000_000_003),
                Some(1_764_000_000_004),
                None
            ]
        );
        assert_eq!(page["lines"][4].get("at"), None);

        let (_, raw) = get(&api, &format!("/api/v1/runs/{id}/log?raw=true")).await;
        assert!(
            raw["lines"]
                .as_array()
                .unwrap()
                .iter()
                .all(|line| line.get("at").is_none())
        );
    }

    #[tokio::test]
    async fn the_tail_of_a_split_line_is_never_an_event() {
        let api = test_api().await;
        let id = ended_run(&api).await;
        let pieces: Vec<Piece> = vec![
            ("stdout", String::from(r#"{"a":"#), true),
            ("stderr", String::from(r#"{"e":1}"#), false),
            ("stdout", String::from(r#"{"b":1}"#), false),
            ("stdout", String::from(r#"{"c":1}"#), false),
        ];
        write_output(&api, &id, &pieces, false);
        let kinds = |page: &Value| -> Vec<&'static str> {
            page["lines"]
                .as_array()
                .unwrap()
                .iter()
                .map(|line| {
                    if line.get("event").is_some() {
                        "event"
                    } else {
                        "text"
                    }
                })
                .collect()
        };

        let (_, page) = get(&api, &format!("/api/v1/runs/{id}/log")).await;
        assert_eq!(kinds(&page), ["text", "event", "text", "event"]);
        // the pieces say they belong together, so a reader can join them
        let continues: Vec<bool> = page["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| line.get("continues") == Some(&json!(true)))
            .collect();
        assert_eq!(continues, [true, false, false, false]);
        // a page starting inside the split line knows it from the line ahead of it
        let (_, page) = get(&api, &format!("/api/v1/runs/{id}/log?after=1")).await;
        assert_eq!(kinds(&page), ["event", "text", "event"]);
        let (_, page) = get(&api, &format!("/api/v1/runs/{id}/log?after=3")).await;
        assert_eq!(kinds(&page), ["event"]);
    }

    #[tokio::test]
    async fn pages_of_run_output_wait_for_a_permit_and_release_it_before_sending() {
        let limits = crate::Limits::default();
        let api = crate::tests::test_api_with(None, limits.clone()).await;
        let id = ended_run(&api).await;
        write_output(&api, &id, &[stdout("a")], false);
        let mut held = Vec::new();
        for _ in 0..crate::limits::RUN_PAGES {
            held.push(limits.run_page().await.unwrap());
        }
        let mut requests = Vec::new();
        for path in ["log", "log?raw=true", "output"] {
            let request = bearer(
                Request::get(format!("/api/v1/runs/{id}/{path}")),
                &api.token,
            )
            .body(Body::empty())
            .unwrap();
            let router = api.router.clone();
            requests.push(tokio::spawn(async move {
                router.oneshot(request).await.unwrap()
            }));
        }
        // the requests stop at the wait, and nothing is built while no page is free
        for _ in 0..10_000 {
            if limits.waiting_run_pages() == requests.len() {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert_eq!(limits.waiting_run_pages(), requests.len());
        assert!(requests.iter().all(|request| !request.is_finished()));
        assert_eq!(limits.free_run_pages(), 0);
        drop(held);
        for request in requests {
            let response = request.await.unwrap();
            assert_eq!(response.status(), 200);
        }
        // the answers are in hand, their bodies not yet read, and every permit is back
        assert_eq!(limits.free_run_pages(), crate::limits::RUN_PAGES);
        assert_eq!(limits.waiting_run_pages(), 0);
    }

    #[tokio::test]
    async fn a_cancelled_wait_leaves_the_count_of_waiting_requests() {
        let limits = crate::Limits::default();
        let mut held = Vec::new();
        for _ in 0..crate::limits::RUN_PAGES {
            held.push(limits.run_page().await.unwrap());
        }
        assert_eq!(limits.waiting_run_pages(), 0, "a free page is no wait");
        let waiter = {
            let limits = limits.clone();
            tokio::spawn(async move { limits.run_page().await })
        };
        for _ in 0..10_000 {
            if limits.waiting_run_pages() == 1 {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert_eq!(limits.waiting_run_pages(), 1);
        waiter.abort();
        assert!(waiter.await.unwrap_err().is_cancelled());
        assert_eq!(limits.waiting_run_pages(), 0);
        // the page a cancelled request never took is still free to the next
        held.pop();
        assert!(limits.run_page().await.is_ok());
    }

    #[tokio::test]
    async fn the_log_and_the_transcript_go_out_unpacked_and_the_older_output_packed() {
        let api = test_api().await;
        let id = ended_run(&api).await;
        let pieces: Vec<Piece> = (0..3000).map(|_| stdout(&"x".repeat(200))).collect();
        write_output(&api, &id, &pieces, false);

        let encoding = async |path: String| {
            let request = bearer(Request::get(path), &api.token)
                .header(axum::http::header::ACCEPT_ENCODING, "gzip")
                .body(Body::empty())
                .unwrap();
            let response = api.router.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), 200);
            response
                .headers()
                .get(axum::http::header::CONTENT_ENCODING)
                .map(|value| value.to_str().unwrap().to_owned())
        };
        assert_eq!(encoding(format!("/api/v1/runs/{id}/log")).await, None);
        assert_eq!(
            encoding(format!("/api/v1/runs/{id}/transcript?limit=5000")).await,
            None
        );
        assert_eq!(
            encoding(format!("/api/v1/runs/{id}/output"))
                .await
                .as_deref(),
            Some("gzip")
        );
    }

    #[tokio::test]
    async fn the_transcript_takes_more_than_a_thousand_lines_in_one_page() {
        let api = test_api().await;
        let id = ended_run(&api).await;
        let pieces: Vec<Piece> = (0..1500)
            .map(|n| stdout(&event(&format!("say {n}"))))
            .collect();
        write_output(&api, &id, &pieces, false);

        let (status, page) = get(&api, &format!("/api/v1/runs/{id}/transcript?limit=5000")).await;
        assert_eq!(status, 200);
        assert_eq!(page["lines"].as_array().unwrap().len(), 1500);
        assert_eq!(
            (&page["lastSeq"], &page["finished"], &page["more"]),
            (&json!(1500), &json!(true), &json!(false))
        );
    }

    #[tokio::test]
    async fn a_transcript_page_holds_at_most_the_line_cap_and_continues() {
        let api = test_api().await;
        let id = ended_run(&api).await;
        let total = usize::try_from(nullradix_app::dispatch::runs::MAX_TRANSCRIPT_LINES).unwrap();
        let pieces: Vec<Piece> = (0..=total).map(|_| stdout("x")).collect();
        write_output(&api, &id, &pieces, false);

        let (_, page) = get(
            &api,
            &format!("/api/v1/runs/{id}/transcript?limit=4000000000"),
        )
        .await;
        assert_eq!(page["lines"].as_array().unwrap().len(), total);
        assert_eq!(
            (&page["lastSeq"], &page["finished"], &page["more"]),
            (&json!(total), &json!(false), &json!(true))
        );
        let (_, page) = get(&api, &format!("/api/v1/runs/{id}/transcript?after={total}")).await;
        assert_eq!(page["lines"].as_array().unwrap().len(), 1);
        assert_eq!(
            (&page["finished"], &page["more"]),
            (&json!(true), &json!(false))
        );
    }

    #[tokio::test]
    async fn a_transcript_page_ends_at_the_byte_budget_and_says_more_waits() {
        let api = test_api().await;
        let id = ended_run(&api).await;
        let pieces: Vec<Piece> = (0..131).map(|_| stdout(&"x".repeat(64 * 1024))).collect();
        write_output(&api, &id, &pieces, false);

        let (_, page) = get(&api, &format!("/api/v1/runs/{id}/transcript?limit=5000")).await;
        let read = page["lines"].as_array().unwrap().len();
        assert!((1..131).contains(&read), "{read} lines");
        assert_eq!(
            (&page["finished"], &page["more"]),
            (&json!(false), &json!(true))
        );
        let last = page["lastSeq"].as_i64().unwrap();
        let (_, rest) = get(
            &api,
            &format!("/api/v1/runs/{id}/transcript?after={last}&limit=5000"),
        )
        .await;
        assert_eq!(read + rest["lines"].as_array().unwrap().len(), 131);
        assert_eq!(
            (&rest["finished"], &rest["more"]),
            (&json!(true), &json!(false))
        );
    }
}
