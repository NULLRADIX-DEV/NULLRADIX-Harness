#![allow(clippy::unwrap_used, reason = "a failed request must stop the run")]

use std::cell::Cell;
use std::hint::black_box;
use std::path::Path;
use std::time::Duration;

use criterion::measurement::WallTime;
use criterion::{BenchmarkGroup, Criterion, criterion_group, criterion_main};
use nullradix_bench::{
    Api, Daemon, calibration_workload, copy_dir, locate_daemon, seed, seed_big_run,
};
use serde_json::{Value, json};

const TICKETS: usize = 300;
const REPLAY: i64 = 900;
/// Events of the big run: a long Claude session, which one request must serve whole.
const BIG_RUN_EVENTS: usize = 12_000;

fn version_of(detail: &Value) -> i64 {
    detail["ticket"]["version"].as_i64().unwrap()
}

/// Reads of one run with a long session in it, each served whole by one request.
fn bench_big_run(group: &mut BenchmarkGroup<'_, WallTime>, api: &Api, home: &Path, binary: &Path) {
    let big = seed_big_run(api, home, binary, BIG_RUN_EVENTS).unwrap();
    let log = format!("/api/v1/runs/{big}/log");
    let raw = format!("/api/v1/runs/{big}/log?raw=true");
    let transcript = format!("/api/v1/runs/{big}/transcript?limit=50000");
    for path in [&log, &raw, &transcript] {
        let page = api.get(path).unwrap();
        assert_eq!(
            page["lines"].as_array().map(Vec::len),
            Some(BIG_RUN_EVENTS),
            "{path}"
        );
        assert_eq!(page["more"], false, "one request must hold the whole run");
    }
    // each read takes tens of milliseconds, so fewer samples fit the same time
    group
        .sample_size(10)
        .measurement_time(Duration::from_secs(6));
    group.bench_function("run_log", |b| {
        b.iter(|| black_box(api.get_len(&log).unwrap()));
    });
    // the form the web page reads
    group.bench_function("run_log_raw", |b| {
        b.iter(|| black_box(api.get_len(&raw).unwrap()));
    });
    group.bench_function("run_transcript", |b| {
        b.iter(|| black_box(api.get_len(&transcript).unwrap()));
    });
    group
        .sample_size(30)
        .measurement_time(Duration::from_secs(4));
}

/// Time to the first health answer of a daemon on a new home and on a seeded one.
fn bench_startup(c: &mut Criterion, binary: &Path, snapshot: &Path) {
    let mut group = c.benchmark_group("startup");
    group
        .sample_size(10)
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_secs(5));
    group.bench_function("first_health_new_home", |b| {
        b.iter_custom(|runs| {
            (0..runs)
                .map(|_| {
                    let fresh = tempfile::tempdir().unwrap();
                    let (daemon, took) = Daemon::start(binary, fresh.path()).unwrap();
                    daemon.stop().unwrap();
                    took
                })
                .sum()
        });
    });
    group.bench_function("first_health_seeded_home", |b| {
        b.iter_custom(|runs| {
            (0..runs)
                .map(|_| {
                    let (daemon, took) = Daemon::start(binary, snapshot).unwrap();
                    daemon.stop().unwrap();
                    took
                })
                .sum()
        });
    });
    group.finish();
}

fn hot_paths(c: &mut Criterion) {
    let scratch = tempfile::tempdir().unwrap();
    let mut group = c.benchmark_group("calibration");
    group
        .sample_size(30)
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(3));
    group.bench_function("workload", |b| {
        b.iter(|| black_box(calibration_workload(scratch.path()).unwrap()));
    });
    group.finish();

    let binary = locate_daemon().unwrap();
    let home = tempfile::tempdir().unwrap();
    let (daemon, _) = Daemon::start(&binary, home.path()).unwrap();
    let api = daemon.api();
    let seeded = seed(&api, TICKETS).unwrap();
    daemon.stop().unwrap();
    let snapshot = tempfile::tempdir().unwrap();
    copy_dir(home.path(), snapshot.path()).unwrap();
    let (daemon, _) = Daemon::start(&binary, home.path()).unwrap();
    let api = daemon.api();
    let board = seeded.board.clone();
    let key = seeded.keys[0].clone();

    let mut group = c.benchmark_group("api");
    group
        .sample_size(30)
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(4));
    group.bench_function("health", |b| {
        b.iter(|| black_box(api.get("/api/v1/health").unwrap()));
    });
    group.bench_function("board_list", |b| {
        b.iter(|| black_box(api.get("/api/v1/boards").unwrap()));
    });
    group.bench_function("ticket_list", |b| {
        let path = format!("/api/v1/tickets?boardId={board}");
        b.iter(|| black_box(api.get(&path).unwrap()));
    });
    group.bench_function("card_list", |b| {
        let path = format!("/api/v1/cards?boardId={board}");
        b.iter(|| black_box(api.get(&path).unwrap()));
    });
    group.bench_function("ticket_detail", |b| {
        let path = format!("/api/v1/tickets/{key}");
        b.iter(|| black_box(api.get(&path).unwrap()));
    });
    group.bench_function("dispatcher_readiness", |b| {
        let path = format!("/api/v1/dispatcher?boardId={board}");
        b.iter(|| black_box(api.get(&path).unwrap()));
    });
    let since = seeded.head - REPLAY;
    let events = api.replay_events(since, seeded.head).unwrap();
    assert_eq!(
        events,
        u32::try_from(REPLAY).unwrap() + 1,
        "ready and every change"
    );
    group.bench_function("event_feed", |b| {
        b.iter(|| black_box(api.replay_events(since, seeded.head).unwrap()));
    });
    let written = format!("/api/v1/tickets/{}", seeded.keys[1]);
    let version = Cell::new(version_of(&api.get(&written).unwrap()));
    let toggle = Cell::new(false);
    group.bench_function("ticket_write", |b| {
        b.iter(|| {
            toggle.set(!toggle.get());
            let priority = if toggle.get() { "high" } else { "low" };
            let body = json!({ "version": version.get(), "priority": priority });
            let ticket = api.patch(&written, &body).unwrap();
            version.set(version_of(&ticket));
        });
    });
    // last, so the run it adds changes nothing the benchmarks above read
    bench_big_run(&mut group, &api, home.path(), &binary);
    group.finish();
    daemon.stop().unwrap();

    bench_startup(c, &binary, snapshot.path());
}

criterion_group!(benches, hot_paths);
criterion_main!(benches);
