//! Plays recorded scenarios against the real binaries and compares them with golden files.

mod daemon;
mod normalize;
mod runner;
mod scenario;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use serde_json::Value;

pub use daemon::Binaries;
use scenario::{Action, Scenario};

/// Set to record golden files instead of comparing with them.
pub const ACCEPT: &str = "NULLRADIX_ACCEPT";
const SCENARIO: &str = ".scenario.json";
const GOLDEN: &str = ".golden.json";

/// Every scenario below `root` with a name relative to it, sorted.
pub fn scenarios(root: &Path) -> anyhow::Result<Vec<(String, PathBuf)>> {
    let mut found = Vec::new();
    collect(root, root, &mut found)?;
    found.sort();
    Ok(found)
}

fn collect(root: &Path, dir: &Path, found: &mut Vec<(String, PathBuf)>) -> anyhow::Result<()> {
    for entry in fs::read_dir(dir).with_context(|| format!("cannot list {}", dir.display()))? {
        let path = entry?.path();
        if path.is_dir() {
            collect(root, &path, found)?;
        } else if let Some(name) = path
            .strip_prefix(root)?
            .to_string_lossy()
            .strip_suffix(SCENARIO)
        {
            found.push((name.replace('\\', "/"), path.clone()));
        }
    }
    Ok(())
}

/// Plays one scenario and checks, or with `NULLRADIX_ACCEPT` records, its golden file.
pub fn check(path: &Path, binaries: &Binaries) -> anyhow::Result<()> {
    let scenario = Scenario::load(path)?;
    let recording = runner::play(&scenario, binaries).with_context(|| scenario.title.clone())?;
    ensure_no_tokens(&recording)?;
    ensure_no_secret_values(&scenario, &recording)?;
    let golden = golden_path(path)?;
    if env::var_os(ACCEPT).is_some_and(|value| value == "1") {
        let text = serde_json::to_string_pretty(&recording)? + "\n";
        fs::write(&golden, text).with_context(|| format!("cannot write {}", golden.display()))?;
        return Ok(());
    }
    let text = fs::read_to_string(&golden)
        .with_context(|| format!("{} is missing; record it with {ACCEPT}=1", golden.display()))?;
    let expected: Vec<Value> = serde_json::from_str(&text)?;
    compare(&expected, &recording)
}

/// Refuses a recording holding a Claude run token; goldens never keep one.
fn ensure_no_tokens(recording: &[Value]) -> anyhow::Result<()> {
    let token = regex::Regex::new(r"sk-ant-oat[0-9]*-[A-Za-z0-9_-]{4,}")?;
    for (index, entry) in recording.iter().enumerate() {
        if token.is_match(&entry.to_string()) {
            bail!("step {} of the recording holds a run token", index + 1);
        }
    }
    Ok(())
}

/// Refuses a recording holding a value the scenario sent to a secret route; goldens never keep one.
fn ensure_no_secret_values(scenario: &Scenario, recording: &[Value]) -> anyhow::Result<()> {
    let sent: Vec<&str> = scenario
        .steps
        .iter()
        .filter_map(|step| match &step.action {
            Action::Http(http) if runner::is_secret_route(&http.path) => {
                http.body.as_ref()?.get("value")?.as_str().map(str::trim)
            }
            _ => None,
        })
        .filter(|value| !value.is_empty())
        .collect();
    for (index, entry) in recording.iter().enumerate() {
        let text = entry.to_string();
        if sent.iter().any(|value| text.contains(value)) {
            bail!("step {} of the recording holds a secret value", index + 1);
        }
    }
    Ok(())
}

fn golden_path(path: &Path) -> anyhow::Result<PathBuf> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_suffix(SCENARIO))
        .context("not a scenario file")?;
    Ok(path.with_file_name(format!("{name}{GOLDEN}")))
}

fn compare(expected: &[Value], recorded: &[Value]) -> anyhow::Result<()> {
    for (index, (want, got)) in expected.iter().zip(recorded).enumerate() {
        if want != got {
            bail!(
                "step {} differs from the golden file\nexpected: {}\nrecorded: {}",
                index + 1,
                serde_json::to_string_pretty(want)?,
                serde_json::to_string_pretty(got)?
            );
        }
    }
    if expected.len() != recorded.len() {
        bail!(
            "the golden file has {} steps, the scenario recorded {}",
            expected.len(),
            recorded.len()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn names_goldens_after_scenarios_and_reports_the_first_difference() {
        let golden = golden_path(Path::new("a/runs.scenario.json")).unwrap();
        assert_eq!(golden, Path::new("a/runs.golden.json"));
        let one = vec![json!({ "name": "a" }), json!({ "name": "b" })];
        assert!(compare(&one, &one).is_ok());
        let other = vec![json!({ "name": "a" }), json!({ "name": "c" })];
        let error = compare(&one, &other).unwrap_err().to_string();
        assert!(error.starts_with("step 2 differs"), "{error}");
        assert!(compare(&one, &one[..1]).is_err());
    }

    #[test]
    fn recordings_with_a_run_token_are_refused() {
        let clean =
            vec![json!({ "stderr": "a run token starts with sk-ant-oat and has no spaces" })];
        assert!(ensure_no_tokens(&clean).is_ok());
        let leaking = vec![json!({ "request": { "body": { "token": "sk-ant-oat01-abcdef" } } })];
        let error = ensure_no_tokens(&leaking).unwrap_err().to_string();
        assert_eq!(error, "step 1 of the recording holds a run token");
    }

    fn secret_scenario() -> Scenario {
        serde_json::from_value(json!({
            "title": "a secret is sent",
            "steps": [
                { "name": "set", "http": {
                    "method": "PUT",
                    "path": "/api/v1/settings/notifications/ntfy/secret",
                    "body": { "value": "  tk_a1b2c3d4e5f6g7h8  " } } },
                { "name": "other body", "http": {
                    "method": "PUT",
                    "path": "/api/v1/settings/notifications",
                    "body": { "value": "plain-setting" } } },
            ]
        }))
        .unwrap()
    }

    #[test]
    fn recordings_with_a_value_sent_to_a_secret_route_are_refused() {
        let scenario = secret_scenario();
        let clean = vec![
            json!({ "request": { "body": { "value": "<SECRET>" } } }),
            json!({ "request": { "body": { "value": "plain-setting" } } }),
        ];
        assert!(ensure_no_secret_values(&scenario, &clean).is_ok());
        let leaking = vec![
            json!({ "response": { "json": { "detail": "bad value" } } }),
            json!({ "response": { "json": { "detail": "\"tk_a1b2c3d4e5f6g7h8\" is wrong" } } }),
        ];
        let error = ensure_no_secret_values(&scenario, &leaking)
            .unwrap_err()
            .to_string();
        assert_eq!(error, "step 2 of the recording holds a secret value");
    }

    #[test]
    fn the_recorded_secret_scenario_never_holds_its_tokens() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("scenarios/settings");
        let scenario = Scenario::load(&folder.join("notification-secrets.scenario.json")).unwrap();
        let golden = fs::read_to_string(folder.join("notification-secrets.golden.json")).unwrap();
        let recording: Vec<Value> = serde_json::from_str(&golden).unwrap();
        assert_eq!(recording.len(), 25, "the golden has every step");
        assert!(ensure_no_secret_values(&scenario, &recording).is_ok());
        for token in [
            "123456:ABCdefGHIjklMNOpqrSTUvwxYZ0123456789",
            "654321:ZYXwvuTSRqponMLKjihGFEdcba9876543210",
            "AbCdEfGhIjKlMnOpQrStUvWxYz0123",
            "tk_a1b2c3d4e5f6g7h8",
        ] {
            assert!(!golden.contains(token), "the golden holds {token}");
        }
    }
}
