#![allow(clippy::unwrap_used, reason = "a failed request must stop the run")]

use std::cell::Cell;
use std::hint::black_box;
use std::time::Duration;

use criterion::{Criterion, criterion_group, criterion_main};
use nullradix_bench::{Daemon, calibration_workload, copy_dir, locate_daemon, seed};
use serde_json::{Value, json};

const TICKETS: usize = 300;
const REPLAY: i64 = 900;

fn version_of(detail: &Value) -> i64 {
    detail["ticket"]["version"].as_i64().unwrap()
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
    group.finish();
    daemon.stop().unwrap();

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
                    let (daemon, took) = Daemon::start(&binary, fresh.path()).unwrap();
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
                    let (daemon, took) = Daemon::start(&binary, snapshot.path()).unwrap();
                    daemon.stop().unwrap();
                    took
                })
                .sum()
        });
    });
    group.finish();
}

criterion_group!(benches, hot_paths);
criterion_main!(benches);
