use std::collections::BTreeMap;
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Where the committed numbers of the CI runner live, relative to the workspace root.
const BASELINE: &str = "tests/bench/baseline.json";
/// A benchmark may be this much slower than its baseline before the check fails.
pub(crate) const THRESHOLD: f64 = 0.5;

/// Median time per run of every benchmark, in nanoseconds, and the machine type it ran on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    runner: String,
    benchmarks: BTreeMap<String, u64>,
}

/// Times a fixed workload that runs none of our code; the other benchmarks are gated against it.
const CALIBRATION: &str = "calibration/workload";
/// A benchmark this much faster than its baseline is flagged, never failed.
const FASTER_BY: f64 = 0.5;

/// The runner type of a GitHub job with its image, or `local` anywhere else.
fn runner() -> String {
    match (
        env::var("RUNNER_OS"),
        env::var("RUNNER_ARCH"),
        env::var("ImageOS"),
    ) {
        (Ok(os), Ok(arch), Ok(image)) => format!("{os}-{arch}-{image}"),
        (Ok(os), Ok(arch), Err(_)) => format!("{os}-{arch}"),
        _ => "local".to_owned(),
    }
}

/// Numbers of another machine type or image are no baseline.
fn same_runner(baseline: &str, measured: &str) -> Result<()> {
    if baseline != measured {
        bail!(
            "the baseline is from {baseline} but this run is on {measured}; numbers of another machine do not compare"
        );
    }
    Ok(())
}

fn valid_threshold(threshold: f64) -> Result<()> {
    if !threshold.is_finite() || threshold <= 0.0 || threshold >= 1.0 {
        bail!("the threshold must be a share between 0 and 1, not {threshold}");
    }
    Ok(())
}

fn target_dir(root: &Path) -> PathBuf {
    env::var_os("CARGO_TARGET_DIR").map_or_else(|| root.join("target"), PathBuf::from)
}

fn measured_path(root: &Path) -> PathBuf {
    target_dir(root).join("bench").join("measured.json")
}

fn cargo(root: &Path, args: &[&str]) -> Result<()> {
    let status = Command::new("cargo")
        .args(args)
        .current_dir(root)
        .status()
        .context("failed to start cargo")?;
    if !status.success() {
        bail!("cargo {} exited with {status}", args.join(" "));
    }
    Ok(())
}

/// Builds the daemon, runs the benchmarks and writes what they measured.
pub(crate) fn run(root: &Path) -> Result<ExitCode> {
    let criterion = target_dir(root).join("criterion");
    if criterion.exists() {
        fs::remove_dir_all(&criterion)
            .with_context(|| format!("failed to clear {}", criterion.display()))?;
    }
    cargo(
        root,
        &["build", "--release", "--locked", "-p", "nullradix-cli"],
    )?;
    cargo(root, &["bench", "--locked", "-p", "nullradix-bench"])?;
    let report = Report {
        runner: runner(),
        benchmarks: collect(&criterion)?,
    };
    if report.benchmarks.is_empty() {
        bail!(
            "the benchmarks left no results below {}",
            criterion.display()
        );
    }
    let path = measured_path(root);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, serde_json::to_string_pretty(&report)? + "\n")
        .with_context(|| format!("failed to write {}", path.display()))?;
    println!("wrote {}", path.display());
    Ok(ExitCode::SUCCESS)
}

/// Median of an `estimates.json` of criterion, rounded to whole nanoseconds.
fn median(estimates: &str) -> Result<u64> {
    let value: Value = serde_json::from_str(estimates).context("unreadable estimates")?;
    let nanos = value["median"]["point_estimate"]
        .as_f64()
        .context("estimates without a median")?;
    if !nanos.is_finite() || nanos < 1.0 {
        bail!("implausible median of {nanos} ns");
    }
    #[expect(clippy::cast_possible_truncation, reason = "finite and rounded")]
    #[expect(clippy::cast_sign_loss, reason = "at least one")]
    let whole = nanos.round() as u64;
    Ok(whole)
}

/// Every benchmark below criterion's output folder with its median.
fn collect(criterion: &Path) -> Result<BTreeMap<String, u64>> {
    let mut found = BTreeMap::new();
    visit(criterion, criterion, &mut found)?;
    Ok(found)
}

fn visit(root: &Path, dir: &Path, found: &mut BTreeMap<String, u64>) -> Result<()> {
    let latest = dir.join("new");
    if latest.join("estimates.json").is_file() {
        let name = dir
            .strip_prefix(root)?
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        let estimates = fs::read_to_string(latest.join("estimates.json"))?;
        found.insert(
            name.clone(),
            median(&estimates).with_context(|| format!("benchmark {name}"))?,
        );
        return Ok(());
    }
    if !dir.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() && path.file_name().is_some_and(|name| name != "report") {
            visit(root, &path, found)?;
        }
    }
    Ok(())
}

#[derive(Debug, PartialEq)]
struct Row {
    name: String,
    baseline: u64,
    measured: u64,
    /// How much slower this machine ran the calibration than the baseline machine.
    scale: f64,
}

impl Row {
    #[expect(clippy::cast_precision_loss, reason = "times far below 2^52 ns")]
    fn raw(&self) -> f64 {
        self.measured as f64 / self.baseline as f64 - 1.0
    }

    /// Change of the time relative to the calibration; this is what the gate looks at.
    fn change(&self) -> f64 {
        (self.raw() + 1.0) / self.scale - 1.0
    }
}

#[derive(Debug, PartialEq)]
struct Comparison {
    threshold: f64,
    scale: f64,
    calibration: (u64, u64),
    rows: Vec<Row>,
    /// In the baseline but not measured: a benchmark that was removed or broke.
    missing: Vec<String>,
    /// Measured but not in the baseline: not gated until the baseline is renewed.
    unlisted: Vec<String>,
}

impl Comparison {
    fn slower(&self) -> Vec<&Row> {
        self.rows
            .iter()
            .filter(|row| row.change() > self.threshold)
            .collect()
    }

    fn failed(&self) -> bool {
        !self.slower().is_empty() || !self.missing.is_empty()
    }
}

fn calibration(report: &Report, whose: &str) -> Result<u64> {
    report
        .benchmarks
        .get(CALIBRATION)
        .copied()
        .with_context(|| format!("the {whose} has no {CALIBRATION} to scale the others by"))
}

/// Compares every benchmark with its baseline after scaling by the speed of the calibration.
fn compare(baseline: &Report, measured: &Report, threshold: f64) -> Result<Comparison> {
    let base_calibration = calibration(baseline, "baseline")?;
    let measured_calibration = calibration(measured, "measurement")?;
    #[expect(clippy::cast_precision_loss, reason = "times far below 2^52 ns")]
    let scale = measured_calibration as f64 / base_calibration as f64;
    let gated = |name: &&String| name.as_str() != CALIBRATION;
    let rows = baseline
        .benchmarks
        .iter()
        .filter(|(name, _)| gated(name))
        .filter_map(|(name, base)| {
            Some(Row {
                name: name.clone(),
                baseline: *base,
                measured: *measured.benchmarks.get(name)?,
                scale,
            })
        })
        .collect();
    let missing = baseline
        .benchmarks
        .keys()
        .filter(gated)
        .filter(|name| !measured.benchmarks.contains_key(*name))
        .cloned()
        .collect();
    let unlisted = measured
        .benchmarks
        .keys()
        .filter(gated)
        .filter(|name| !baseline.benchmarks.contains_key(*name))
        .cloned()
        .collect();
    Ok(Comparison {
        threshold,
        scale,
        calibration: (base_calibration, measured_calibration),
        rows,
        missing,
        unlisted,
    })
}

#[expect(clippy::cast_precision_loss, reason = "display only")]
fn human(nanos: u64) -> String {
    let nanos = nanos as f64;
    if nanos >= 1e9 {
        format!("{:.2} s", nanos / 1e9)
    } else if nanos >= 1e6 {
        format!("{:.2} ms", nanos / 1e6)
    } else {
        format!("{:.1} us", nanos / 1e3)
    }
}

/// One line per benchmark; `|` columns make it a Markdown table as well.
fn render(comparison: &Comparison) -> String {
    let (base, now) = comparison.calibration;
    let mut text = format!(
        "This machine ran the calibration at {:.2}x the baseline time ({} against {});          the last column is the change after that scale.

",
        comparison.scale,
        human(now),
        human(base)
    );
    text.push_str(
        "| benchmark | baseline | measured | raw | scaled |
|---|---|---|---|---|
",
    );
    for row in &comparison.rows {
        let flag = if row.change() > comparison.threshold {
            " SLOWER"
        } else if row.change() <= -FASTER_BY {
            " FASTER"
        } else {
            ""
        };
        let _ = writeln!(
            text,
            "| {} | {} | {} | {:+.1}% | {:+.1}%{flag} |",
            row.name,
            human(row.baseline),
            human(row.measured),
            row.raw() * 100.0,
            row.change() * 100.0
        );
    }
    for name in &comparison.missing {
        let _ = writeln!(
            text,
            "| {name} | in the baseline | not measured | MISSING |"
        );
    }
    for name in &comparison.unlisted {
        let _ = writeln!(
            text,
            "| {name} | not in the baseline | measured | not gated |"
        );
    }
    text
}

fn read(path: &Path) -> Result<Report> {
    let text =
        fs::read_to_string(path).with_context(|| format!("failed to read {}", path.display()))?;
    let report: Report = serde_json::from_str(&text)
        .with_context(|| format!("failed to parse {}", path.display()))?;
    if report.benchmarks.is_empty() {
        bail!("{} holds no benchmark", path.display());
    }
    if report.benchmarks.values().any(|nanos| *nanos == 0) {
        bail!("{} holds a benchmark of zero time", path.display());
    }
    Ok(report)
}

/// Fails when a benchmark is more than `threshold` slower than the baseline of the same runner.
pub(crate) fn check(root: &Path, threshold: f64) -> Result<ExitCode> {
    valid_threshold(threshold)?;
    let baseline_path = root.join(BASELINE);
    if !baseline_path.is_file() {
        bail!("there is no baseline at {BASELINE}; commit the measured file of a CI run there");
    }
    let baseline = read(&baseline_path)?;
    let measured =
        read(&measured_path(root)).context("run `cargo xtask bench run` first to measure")?;
    same_runner(&baseline.runner, &measured.runner)?;
    let comparison = compare(&baseline, &measured, threshold)?;
    let table = render(&comparison);
    print!("{table}");
    if let Some(summary) = env::var_os("GITHUB_STEP_SUMMARY") {
        let mut file = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(summary)?;
        writeln!(file, "### Benchmarks against the baseline\n\n{table}")?;
    }
    if !comparison.unlisted.is_empty() {
        println!(
            "{} benchmark(s) are not in the baseline yet and not gated",
            comparison.unlisted.len()
        );
    }
    if comparison.failed() {
        println!(
            "bench check failed: {} slower than {:.0}% over the baseline, {} missing",
            comparison.slower().len(),
            threshold * 100.0,
            comparison.missing.len()
        );
        return Ok(ExitCode::FAILURE);
    }
    println!("bench check passed");
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(runner: &str, benchmarks: &[(&str, u64)]) -> Report {
        let mut benchmarks: BTreeMap<String, u64> = benchmarks
            .iter()
            .map(|(name, nanos)| ((*name).to_owned(), *nanos))
            .collect();
        benchmarks.entry(CALIBRATION.to_owned()).or_insert(1_000);
        Report {
            runner: runner.to_owned(),
            benchmarks,
        }
    }

    fn compared(baseline: &Report, measured: &Report) -> Comparison {
        compare(baseline, measured, 0.25).unwrap()
    }

    #[test]
    fn a_benchmark_within_the_threshold_passes_and_one_beyond_it_fails() {
        let baseline = report("ci", &[("a", 1_000), ("b", 1_000), ("c", 1_000)]);
        let measured = report("ci", &[("a", 1_250), ("b", 1_251), ("c", 400)]);
        let comparison = compared(&baseline, &measured);
        let slower: Vec<&str> = comparison
            .slower()
            .iter()
            .map(|r| r.name.as_str())
            .collect();
        assert_eq!(slower, ["b"]);
        assert!(comparison.failed());
        let steady = compared(
            &baseline,
            &report("ci", &[("a", 1_250), ("b", 900), ("c", 1)]),
        );
        assert!(!steady.failed());
    }

    #[test]
    fn a_uniform_swing_of_the_machine_is_not_a_regression() {
        let baseline = report("ci", &[("a", 1_000), ("b", 1_000)]);
        let slow_machine = report("ci", &[("a", 1_500), ("b", 1_900), (CALIBRATION, 1_500)]);
        let comparison = compared(&baseline, &slow_machine);
        let slower: Vec<&str> = comparison
            .slower()
            .iter()
            .map(|r| r.name.as_str())
            .collect();
        assert_eq!(slower, ["b"], "1.9 against 1.5 is a quarter more");
        let fast_machine = report("ci", &[("a", 500), ("b", 600), (CALIBRATION, 500)]);
        assert!(!compared(&baseline, &fast_machine).failed());
    }

    #[test]
    fn a_report_without_the_calibration_cannot_be_compared() {
        let with = report("ci", &[("a", 10)]);
        let mut without = with.clone();
        without.benchmarks.remove(CALIBRATION);
        assert!(compare(&with, &without, 0.25).is_err());
        assert!(compare(&without, &with, 0.25).is_err());
    }

    #[test]
    fn a_missing_benchmark_fails_and_a_new_one_is_only_listed() {
        let baseline = report("ci", &[("a", 10), ("gone", 10)]);
        let measured = report("ci", &[("a", 10), ("new", 10)]);
        let comparison = compared(&baseline, &measured);
        assert_eq!(comparison.missing, ["gone"]);
        assert_eq!(comparison.unlisted, ["new"]);
        assert!(comparison.failed());
        let only_new = compared(&report("ci", &[("a", 10)]), &measured);
        assert!(!only_new.failed());
    }

    #[test]
    fn the_table_names_what_is_slower_missing_or_not_gated() {
        let baseline = report("ci", &[("slow", 1_000_000), ("gone", 5)]);
        let measured = report("ci", &[("slow", 2_000_000), ("new", 5)]);
        let table = render(&compared(&baseline, &measured));
        assert!(
            table.contains("| slow | 1.00 ms | 2.00 ms | +100.0% | +100.0% SLOWER |"),
            "{table}"
        );
        assert!(table.contains("| gone | in the baseline | not measured | MISSING |"));
        assert!(table.contains("| new | not in the baseline | measured | not gated |"));
        assert!(table.contains("calibration at 1.00x"), "{table}");
    }

    #[test]
    fn reads_the_median_of_criterion_estimates() {
        let estimates = r#"{"mean":{"point_estimate":9.0},"median":{"point_estimate":1234.6}}"#;
        assert_eq!(median(estimates).unwrap(), 1235);
        assert!(median(r#"{"mean":{"point_estimate":9.0}}"#).is_err());
        assert!(median(r#"{"median":{"point_estimate":0.0}}"#).is_err());
        assert!(median("not json").is_err());
    }

    #[test]
    fn collects_benchmarks_by_their_folder_and_skips_reports() {
        let dir = tempfile::tempdir().unwrap();
        for (path, nanos) in [("api/health", 100), ("startup/first", 200)] {
            let latest = dir.path().join(path).join("new");
            fs::create_dir_all(&latest).unwrap();
            let estimates = format!(r#"{{"median":{{"point_estimate":{nanos}.0}}}}"#);
            fs::write(latest.join("estimates.json"), estimates).unwrap();
            fs::create_dir_all(dir.path().join(path).join("base")).unwrap();
        }
        fs::create_dir_all(dir.path().join("report")).unwrap();
        let found = collect(dir.path()).unwrap();
        assert_eq!(
            found,
            BTreeMap::from([
                ("api/health".to_owned(), 100),
                ("startup/first".to_owned(), 200)
            ])
        );
    }

    #[test]
    fn a_report_with_zero_time_no_benchmark_or_unknown_fields_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let zero = dir.path().join("zero.json");
        fs::write(&zero, r#"{"runner":"ci","benchmarks":{"a":0}}"#).unwrap();
        assert!(read(&zero).is_err());
        let extra = dir.path().join("extra.json");
        fs::write(&extra, r#"{"runner":"ci","benchmarks":{},"more":1}"#).unwrap();
        assert!(read(&extra).is_err());
        let empty = dir.path().join("empty.json");
        fs::write(&empty, r#"{"runner":"ci","benchmarks":{}}"#).unwrap();
        assert!(read(&empty).is_err());
        let good = dir.path().join("good.json");
        fs::write(
            &good,
            r#"{"runner":"ci","benchmarks":{"a":5,"calibration/workload":1000}}"#,
        )
        .unwrap();
        assert_eq!(read(&good).unwrap(), report("ci", &[("a", 5)]));
    }

    #[test]
    fn another_runner_or_image_is_refused() {
        assert!(same_runner("Linux-X64-ubuntu24", "Linux-X64-ubuntu24").is_ok());
        assert!(same_runner("Linux-X64-ubuntu24", "Linux-X64-ubuntu26").is_err());
        assert!(same_runner("Linux-X64-ubuntu24", "local").is_err());
    }

    #[test]
    fn only_a_share_between_zero_and_one_is_a_threshold() {
        assert!(valid_threshold(0.25).is_ok());
        for bad in [0.0, 1.0, -0.1, 2.0, f64::NAN, f64::INFINITY] {
            assert!(valid_threshold(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_big_speed_up_is_flagged_and_does_not_fail() {
        let baseline = report("ci", &[("fast", 1_000), ("same", 1_000), ("some", 1_000)]);
        let measured = report("ci", &[("fast", 500), ("same", 1_000), ("some", 501)]);
        let comparison = compared(&baseline, &measured);
        assert!(!comparison.failed());
        let table = render(&comparison);
        assert!(
            table.contains("| fast | 1.0 us | 0.5 us | -50.0% | -50.0% FASTER |"),
            "{table}"
        );
        assert!(
            table.contains("| some | 1.0 us | 0.5 us | -49.9% | -49.9% |"),
            "{table}"
        );
        assert!(
            table.contains("| same | 1.0 us | 1.0 us | +0.0% | +0.0% |"),
            "{table}"
        );
    }
}
