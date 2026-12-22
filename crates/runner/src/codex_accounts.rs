//! The login and limits Codex keeps in the home of an account, read from its own files.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use nullradix_app::usage::{
    CodexAccounts, CodexCatalogRead, CodexLogin, CodexLoginRead, CodexUsage, UsageWindow,
};
use nullradix_app::{Clock, SystemClock};
use nullradix_domain::{ConfigDir, NetworkShares, Timestamp};
use serde_json::Value;

use crate::accounts::{expand_home, refuses_typed};

/// Only the end of a session file is read; it holds the newest limits.
const TAIL_BYTES: u64 = 256 * 1024;
/// How many of the newest session files are tried when the newest holds no limits yet.
const NEWEST_FILES: usize = 8;
/// `auth.json` holds a few tokens; a bigger file is not one.
const AUTH_MAX_BYTES: u64 = 1024 * 1024;
/// A window of at most this many minutes counts as the five hour window.
const SHORT_WINDOW_MINUTES: u64 = 360;

/// Reads logins and limits from the homes of Codex accounts on this machine.
#[derive(Clone)]
pub struct LocalCodexAccounts {
    home: Option<PathBuf>,
    clock: Arc<dyn Clock>,
    shares: NetworkShares,
}

impl std::fmt::Debug for LocalCodexAccounts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalCodexAccounts").finish_non_exhaustive()
    }
}

impl LocalCodexAccounts {
    #[must_use]
    pub fn new(home: Option<PathBuf>) -> Self {
        Self {
            home,
            clock: Arc::new(SystemClock),
            shares: NetworkShares::default(),
        }
    }

    /// From the home folder of the daemon.
    #[must_use]
    pub fn from_environment() -> Self {
        Self::new(nullradix_os::home_dir())
    }

    /// Lets account folders on these hosts be read.
    #[must_use]
    pub fn with_network_shares(mut self, shares: NetworkShares) -> Self {
        self.shares = shares;
        self
    }

    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    fn refused(&self, dir: Option<&ConfigDir>) -> bool {
        dir.is_some_and(|dir| refuses_typed(&self.shares, dir.as_str()))
    }

    /// The `CODEX_HOME` of the account; an account without a folder has none.
    fn home_of(&self, dir: Option<&ConfigDir>) -> Option<PathBuf> {
        dir.map(|dir| expand_home(self.home.as_deref(), dir.as_str()))
    }
}

/// The id token of `auth.json`, a JWT; its claims are read without checking the signature.
fn claims(token: &str) -> Option<Value> {
    let payload = token.split('.').nth(1)?;
    let bytes = URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn non_empty(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
}

/// The login of an `auth.json` document; none when it holds no token and no key.
fn parse_login(document: &Value, updated_at: Option<Timestamp>) -> Option<CodexLogin> {
    let tokens = document.get("tokens");
    let has_token = non_empty(tokens.and_then(|tokens| tokens.get("access_token"))).is_some();
    if !has_token && non_empty(document.get("OPENAI_API_KEY")).is_none() {
        return None;
    }
    let claims = non_empty(tokens.and_then(|tokens| tokens.get("id_token"))).and_then(claims);
    let email = claims.as_ref().and_then(|claims| {
        non_empty(claims.get("email"))
            .or_else(|| non_empty(claims.get("https://api.openai.com/profile")?.get("email")))
            .map(str::to_owned)
    });
    let plan = claims.as_ref().and_then(|claims| {
        non_empty(
            claims
                .get("https://api.openai.com/auth")?
                .get("chatgpt_plan_type"),
        )
        .map(str::to_owned)
    });
    Some(CodexLogin {
        email,
        plan,
        updated_at,
    })
}

/// Only a file that is not there is a missing login; one that cannot be read now is unknown.
fn read_login(home: &Path) -> CodexLoginRead {
    let mut text = String::new();
    let file = match File::open(home.join("auth.json")) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return CodexLoginRead::Missing;
        }
        Err(_) => return CodexLoginRead::Unknown,
    };
    let updated_at = file
        .metadata()
        .ok()
        .and_then(|meta| meta.modified().ok())
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|age| i64::try_from(age.as_millis()).ok())
        .map(Timestamp::from_millis);
    if file.take(AUTH_MAX_BYTES).read_to_string(&mut text).is_err() {
        return CodexLoginRead::Unknown;
    }
    // an empty or half written file is a refresh under way, not a logout
    let Ok(document) = serde_json::from_str::<Value>(&text) else {
        return CodexLoginRead::Unknown;
    };
    parse_login(&document, updated_at).map_or(CodexLoginRead::Missing, CodexLoginRead::Found)
}

/// Subfolders of `dir` named by digits only, newest name first; the session folders are dates.
fn folders_newest_first(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            !name.is_empty() && name.chars().all(|letter| letter.is_ascii_digit())
        })
        .map(|entry| entry.path())
        .collect();
    found.sort_unstable_by(|left, right| right.cmp(left));
    found
}

/// Session files of one day, newest name first; the name starts with the start time.
fn rollouts_newest_first(day: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(day)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with("rollout-") && name.ends_with(".jsonl")
        })
        .map(|entry| entry.path())
        .collect();
    found.sort_unstable_by(|left, right| right.cmp(left));
    found
}

/// The newest session files below `sessions/YYYY/MM/DD`, newest first.
fn newest_rollouts(sessions: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for year in folders_newest_first(sessions) {
        for month in folders_newest_first(&year) {
            for day in folders_newest_first(&month) {
                found.extend(rollouts_newest_first(&day));
                if found.len() >= NEWEST_FILES {
                    found.truncate(NEWEST_FILES);
                    return found;
                }
            }
        }
    }
    found
}

/// The last `TAIL_BYTES` of a file, without the line cut at its start.
fn read_tail(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let start = length.saturating_sub(TAIL_BYTES);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.take(TAIL_BYTES).read_to_end(&mut bytes).ok()?;
    if start > 0 {
        let line_end = bytes.iter().position(|byte| *byte == b'\n')?;
        bytes.drain(..=line_end);
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

struct Window {
    minutes: u64,
    percent: u32,
    resets_at: Option<Timestamp>,
}

struct Reading {
    /// The `timestamp` of the event, RFC 3339 so that texts sort like times.
    at: String,
    plan: Option<String>,
    windows: Vec<Window>,
}

fn parse_window(value: Option<&Value>) -> Option<Window> {
    let value = value.filter(|value| value.is_object())?;
    let minutes = value.get("window_minutes").and_then(Value::as_u64)?;
    let used = value.get("used_percent").and_then(Value::as_f64)?;
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the value is clamped to 0..=100 first"
    )]
    let percent = used.clamp(0.0, 100.0).round() as u32;
    let resets_at = value
        .get("resets_at")
        .and_then(Value::as_i64)
        .and_then(|seconds| seconds.checked_mul(1000))
        .map(Timestamp::from_millis);
    Some(Window {
        minutes,
        percent,
        resets_at,
    })
}

/// The last `rate_limits` with a window in the lines of a session file.
fn last_reading(text: &str) -> Option<Reading> {
    text.lines().rev().find_map(|line| {
        if !line.contains("rate_limits") {
            return None;
        }
        let event: Value = serde_json::from_str(line).ok()?;
        let payload = event.get("payload")?;
        if payload.get("type")?.as_str()? != "token_count" {
            return None;
        }
        let limits = payload.get("rate_limits")?;
        let windows: Vec<Window> = ["primary", "secondary"]
            .into_iter()
            .filter_map(|name| parse_window(limits.get(name)))
            .collect();
        (!windows.is_empty()).then(|| Reading {
            at: event
                .get("timestamp")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            plan: non_empty(limits.get("plan_type")).map(str::to_owned),
            windows,
        })
    })
}

/// A window past its reset starts over, so it counts as unused.
fn shown(window: &Window, now: Timestamp) -> UsageWindow {
    if window.resets_at.is_some_and(|at| at <= now) {
        UsageWindow {
            percent: 0,
            resets_at: None,
        }
    } else {
        UsageWindow {
            percent: window.percent,
            resets_at: window.resets_at,
        }
    }
}

/// The short window fills the five hour slot, the longest of the others the week slot.
fn usage_of(reading: &Reading, now: Timestamp) -> CodexUsage {
    let five_hour = reading
        .windows
        .iter()
        .filter(|window| window.minutes <= SHORT_WINDOW_MINUTES)
        .min_by_key(|window| window.minutes);
    let week = reading
        .windows
        .iter()
        .filter(|window| window.minutes > SHORT_WINDOW_MINUTES)
        .max_by_key(|window| window.minutes);
    CodexUsage {
        plan: reading.plan.clone(),
        five_hour: five_hour.map(|window| shown(window, now)),
        seven_day: week.map(|window| shown(window, now)),
    }
}

fn read_limits(home: &Path, now: Timestamp) -> Option<CodexUsage> {
    newest_rollouts(&home.join("sessions"))
        .iter()
        .filter_map(|path| read_tail(path))
        .filter_map(|text| last_reading(&text))
        // a resumed session writes into a file named by its start; ties keep the newest name
        .fold(None, |best: Option<Reading>, next| match best {
            Some(best) if best.at >= next.at => Some(best),
            _ => Some(next),
        })
        .map(|reading| usage_of(&reading, now))
}

#[async_trait]
impl CodexAccounts for LocalCodexAccounts {
    async fn login(&self, dir: Option<&ConfigDir>) -> CodexLoginRead {
        if self.refused(dir) {
            return CodexLoginRead::Missing;
        }
        let Some(home) = self.home_of(dir) else {
            return CodexLoginRead::Missing;
        };
        tokio::task::spawn_blocking(move || read_login(&home))
            .await
            .unwrap_or(CodexLoginRead::Unknown)
    }

    async fn limits(&self, dir: Option<&ConfigDir>) -> Option<CodexUsage> {
        if self.refused(dir) {
            return None;
        }
        let home = self.home_of(dir)?;
        let now = self.clock.now();
        tokio::task::spawn_blocking(move || read_limits(&home, now))
            .await
            .ok()
            .flatten()
    }

    async fn models(&self, dir: Option<&ConfigDir>) -> Option<CodexCatalogRead> {
        if self.refused(dir) {
            return None;
        }
        crate::codex_models::read_models(self.home_of(dir)?).await
    }

    fn folder(&self, dir: Option<&ConfigDir>) -> String {
        self.home_of(dir)
            .map_or_else(String::new, |home| home.to_string_lossy().into_owned())
    }

    async fn ensure_rules(&self, dir: Option<&ConfigDir>, content: &str) -> Result<(), String> {
        if self.refused(dir) {
            return Err(String::from("the folder of the account is not allowed"));
        }
        // never the own Codex home of the person: an account without a folder has no rules
        let home = self
            .home_of(dir)
            .ok_or_else(|| String::from("the account has no folder"))?;
        let content = content.to_owned();
        tokio::task::spawn_blocking(move || write_rules(&home, &content))
            .await
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())
    }
}

/// Writes `rules/nullradix.rules` unless it holds the content, through a temp file and a rename.
fn write_rules(home: &Path, content: &str) -> std::io::Result<()> {
    let folder = home.join("rules");
    let file = folder.join("nullradix.rules");
    if fs::read_to_string(&file).is_ok_and(|found| found == content) {
        return Ok(());
    }
    fs::create_dir_all(&folder)?;
    let temp = folder.join(format!("nullradix.rules.{}.tmp", std::process::id()));
    fs::write(&temp, content)?;
    fs::rename(&temp, &file).inspect_err(|_| {
        let _ = fs::remove_file(&temp);
    })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicI64, Ordering};

    use serde_json::json;

    use super::*;

    const NOW_SECONDS: i64 = 1_800_000_000;

    struct FixedClock(AtomicI64);

    impl Clock for FixedClock {
        fn now(&self) -> Timestamp {
            Timestamp::from_millis(self.0.load(Ordering::SeqCst))
        }
    }

    fn accounts(home: &Path) -> LocalCodexAccounts {
        LocalCodexAccounts::new(Some(home.to_path_buf()))
            .with_clock(Arc::new(FixedClock(AtomicI64::new(NOW_SECONDS * 1000))))
    }

    fn dir(home: &Path) -> ConfigDir {
        ConfigDir::parse(home.join("gpt").to_str().unwrap()).unwrap()
    }

    fn window(minutes: u64, used: f64, resets_at: i64) -> Value {
        json!({ "used_percent": used, "window_minutes": minutes, "resets_at": resets_at })
    }

    /// One `token_count` line the way Codex writes it.
    fn token_count(primary: &Value, secondary: &Value) -> String {
        json!({
            "timestamp": "2026-12-14T08:27:47.741Z",
            "type": "event_msg",
            "payload": {
                "type": "token_count",
                "info": null,
                "rate_limits": {
                    "limit_id": "codex",
                    "primary": primary,
                    "secondary": secondary,
                    "credits": null,
                },
            },
        })
        .to_string()
    }

    fn put_session(home: &Path, day: &str, name: &str, lines: &[String]) -> PathBuf {
        let folder = home.join("gpt/sessions").join(day);
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join(name);
        fs::write(&file, lines.join("\n") + "\n").unwrap();
        file
    }

    async fn limits(home: &Path) -> Option<CodexUsage> {
        accounts(home).limits(Some(&dir(home))).await
    }

    fn percent(window: Option<UsageWindow>) -> Option<u32> {
        window.map(|window| window.percent)
    }

    #[tokio::test]
    async fn windows_are_mapped_by_their_length_in_minutes() {
        let temp = nullradix_testkit::tempdir();
        let later = NOW_SECONDS + 3600;
        let line = token_count(&window(300, 12.4, later), &window(10_080, 55.0, later + 9));
        put_session(
            temp.path(),
            "2026/12/14",
            "rollout-2026-12-14T08-27-25-a.jsonl",
            &[line],
        );
        let usage = limits(temp.path()).await.unwrap();
        assert_eq!(percent(usage.five_hour), Some(12));
        assert_eq!(percent(usage.seven_day), Some(55));
        assert_eq!(
            usage.seven_day.unwrap().resets_at,
            Some(Timestamp::from_millis((later + 9) * 1000))
        );
    }

    #[tokio::test]
    async fn a_thirty_day_window_alone_fills_the_week_slot() {
        let temp = nullradix_testkit::tempdir();
        let line = token_count(&window(43_200, 43.0, NOW_SECONDS + 10), &Value::Null);
        put_session(
            temp.path(),
            "2026/12/14",
            "rollout-2026-12-14T08-27-25-a.jsonl",
            &[line],
        );
        let usage = limits(temp.path()).await.unwrap();
        assert_eq!(usage.five_hour, None);
        assert_eq!(percent(usage.seven_day), Some(43));
    }

    #[tokio::test]
    async fn a_window_past_its_reset_is_unused() {
        let temp = nullradix_testkit::tempdir();
        let line = token_count(
            &window(300, 90.0, NOW_SECONDS - 1),
            &window(10_080, 60.0, NOW_SECONDS + 100),
        );
        put_session(
            temp.path(),
            "2026/12/14",
            "rollout-2026-12-14T08-27-25-a.jsonl",
            &[line],
        );
        let usage = limits(temp.path()).await.unwrap();
        assert_eq!(
            usage.five_hour,
            Some(UsageWindow {
                percent: 0,
                resets_at: None
            })
        );
        assert_eq!(percent(usage.seven_day), Some(60));
    }

    #[tokio::test]
    async fn the_newest_file_wins_across_month_and_year_folders() {
        let temp = nullradix_testkit::tempdir();
        let at = |used| token_count(&window(300, used, NOW_SECONDS + 5), &Value::Null);
        put_session(
            temp.path(),
            "2025/12/31",
            "rollout-2025-12-31T23-00-00-a.jsonl",
            &[at(1.0)],
        );
        put_session(
            temp.path(),
            "2026/11/30",
            "rollout-2026-11-30T09-00-00-b.jsonl",
            &[at(2.0)],
        );
        put_session(
            temp.path(),
            "2026/12/01",
            "rollout-2026-12-01T09-00-00-c.jsonl",
            &[at(3.0)],
        );
        put_session(
            temp.path(),
            "2026/12/01",
            "rollout-2026-12-01T08-00-00-d.jsonl",
            &[at(4.0)],
        );
        let usage = limits(temp.path()).await.unwrap();
        assert_eq!(percent(usage.five_hour), Some(3));
    }

    #[tokio::test]
    async fn the_last_event_of_a_file_counts_and_events_without_windows_are_skipped() {
        let temp = nullradix_testkit::tempdir();
        let lines = [
            token_count(&window(300, 10.0, NOW_SECONDS + 5), &Value::Null),
            token_count(&window(300, 20.0, NOW_SECONDS + 5), &Value::Null),
            json!({"type":"event_msg","payload":{"type":"token_count","rate_limits":{"limit_id":"codex"}}})
                .to_string(),
            String::from("not json with rate_limits in it"),
        ];
        put_session(
            temp.path(),
            "2026/12/14",
            "rollout-2026-12-14T08-27-25-a.jsonl",
            &lines,
        );
        let usage = limits(temp.path()).await.unwrap();
        assert_eq!(percent(usage.five_hour), Some(20));
    }

    #[tokio::test]
    async fn an_older_file_answers_while_the_newest_has_no_limits_yet() {
        let temp = nullradix_testkit::tempdir();
        let line = token_count(&window(300, 33.0, NOW_SECONDS + 5), &Value::Null);
        put_session(
            temp.path(),
            "2026/12/13",
            "rollout-2026-12-13T08-00-00-a.jsonl",
            &[line],
        );
        let fresh = json!({"type":"session_meta","payload":{"id":"x"}}).to_string();
        put_session(
            temp.path(),
            "2026/12/14",
            "rollout-2026-12-14T08-00-00-b.jsonl",
            &[fresh],
        );
        let usage = limits(temp.path()).await.unwrap();
        assert_eq!(percent(usage.five_hour), Some(33));
    }

    #[tokio::test]
    async fn only_the_tail_of_a_big_file_is_read() {
        let temp = nullradix_testkit::tempdir();
        let early = token_count(&window(300, 99.0, NOW_SECONDS + 5), &Value::Null);
        let filler =
            json!({"type":"response_item","payload":{"text":"x".repeat(1000)}}).to_string();
        let mut lines = vec![early];
        lines.extend(std::iter::repeat_n(filler, 400));
        let file = put_session(
            temp.path(),
            "2026/12/14",
            "rollout-2026-12-14T08-27-25-a.jsonl",
            &lines,
        );
        assert!(fs::metadata(&file).unwrap().len() > TAIL_BYTES * 3 / 2);
        assert_eq!(limits(temp.path()).await, None);

        let late = token_count(&window(300, 7.0, NOW_SECONDS + 5), &Value::Null);
        lines.push(late);
        put_session(
            temp.path(),
            "2026/12/14",
            "rollout-2026-12-14T08-27-25-a.jsonl",
            &lines,
        );
        let usage = limits(temp.path()).await.unwrap();
        assert_eq!(percent(usage.five_hour), Some(7));
    }

    #[test]
    fn the_tail_starts_on_a_whole_line() {
        let temp = nullradix_testkit::tempdir();
        let lines: Vec<String> = (0..600)
            .map(|n| json!({ "n": n, "pad": "x".repeat(1000) }).to_string())
            .collect();
        let file = temp.path().join("rollout-a.jsonl");
        fs::write(&file, lines.join("\n") + "\n").unwrap();
        let tail = read_tail(&file).unwrap();
        assert!(tail.len() <= usize::try_from(TAIL_BYTES).unwrap());
        assert!(tail.lines().count() > 100);
        for line in tail.lines() {
            assert!(serde_json::from_str::<Value>(line).is_ok(), "cut line kept");
        }
        assert!(tail.ends_with("}\n"));
    }

    #[tokio::test]
    async fn the_file_written_last_wins_even_when_an_older_one_was_named_later() {
        let temp = nullradix_testkit::tempdir();
        let at = |time: &str, used| {
            let mut event: Value = serde_json::from_str(&token_count(
                &window(300, used, NOW_SECONDS + 5),
                &Value::Null,
            ))
            .unwrap();
            event["timestamp"] = json!(time);
            event.to_string()
        };
        // started later, but its last event is older than the resumed session's
        put_session(
            temp.path(),
            "2026/12/14",
            "rollout-2026-12-14T09-00-00-b.jsonl",
            &[at("2026-12-14T09:01:00.000Z", 10.0)],
        );
        put_session(
            temp.path(),
            "2026/12/13",
            "rollout-2026-12-13T08-00-00-a.jsonl",
            &[at("2026-12-14T10:30:00.000Z", 77.0)],
        );
        let usage = limits(temp.path()).await.unwrap();
        assert_eq!(percent(usage.five_hour), Some(77));
    }

    #[tokio::test]
    async fn folders_that_are_not_dates_are_ignored() {
        let temp = nullradix_testkit::tempdir();
        let line = token_count(&window(300, 5.0, NOW_SECONDS + 5), &Value::Null);
        put_session(
            temp.path(),
            "backup/12/14",
            "rollout-2026-12-14T08-00-00-z.jsonl",
            &[line],
        );
        assert_eq!(limits(temp.path()).await, None);
    }

    #[tokio::test]
    async fn an_account_without_a_folder_has_no_login_and_no_limits() {
        let temp = nullradix_testkit::tempdir();
        let reader = accounts(temp.path());
        assert_eq!(reader.login(None).await, CodexLoginRead::Missing);
        assert_eq!(reader.limits(None).await, None);
    }

    #[tokio::test]
    async fn no_file_gives_no_limits() {
        let temp = nullradix_testkit::tempdir();
        assert_eq!(limits(temp.path()).await, None);
        fs::create_dir_all(temp.path().join("gpt/sessions/2026/12/14")).unwrap();
        assert_eq!(limits(temp.path()).await, None);
    }

    fn jwt(claims: &Value) -> String {
        let part = |value: &Value| URL_SAFE_NO_PAD.encode(value.to_string());
        format!("{}.{}.sig", part(&json!({"alg": "none"})), part(claims))
    }

    fn write_auth(home: &Path, document: &Value) {
        let folder = home.join("gpt");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("auth.json"), document.to_string()).unwrap();
    }

    #[tokio::test]
    async fn the_login_gives_the_email_and_plan_of_the_id_token() {
        let temp = nullradix_testkit::tempdir();
        let id_token = jwt(&json!({
            "email": "me@example.com",
            "https://api.openai.com/auth": { "chatgpt_plan_type": "plus" },
        }));
        write_auth(
            temp.path(),
            &json!({
                "OPENAI_API_KEY": null,
                "tokens": {
                    "id_token": id_token,
                    "access_token": "fake-access",
                    "refresh_token": "fake-refresh",
                    "account_id": "00000000-0000-0000-0000-000000000000",
                },
            }),
        );
        let login = accounts(temp.path())
            .login(Some(&dir(temp.path())))
            .await
            .found()
            .unwrap();
        assert_eq!(login.email.as_deref(), Some("me@example.com"));
        assert_eq!(login.plan.as_deref(), Some("plus"));
    }

    #[tokio::test]
    async fn a_missing_or_empty_auth_file_is_no_login_and_a_broken_one_is_unknown() {
        let temp = nullradix_testkit::tempdir();
        let reader = accounts(temp.path());
        let dir = dir(temp.path());
        assert_eq!(reader.login(Some(&dir)).await, CodexLoginRead::Missing);
        write_auth(
            temp.path(),
            &json!({ "OPENAI_API_KEY": null, "tokens": null }),
        );
        assert_eq!(reader.login(Some(&dir)).await, CodexLoginRead::Missing);
        // a file half written during a refresh must not look like a logout
        fs::write(temp.path().join("gpt/auth.json"), "{ half a file").unwrap();
        assert_eq!(reader.login(Some(&dir)).await, CodexLoginRead::Unknown);
        fs::write(temp.path().join("gpt/auth.json"), "").unwrap();
        assert_eq!(reader.login(Some(&dir)).await, CodexLoginRead::Unknown);
    }

    #[tokio::test]
    async fn a_login_without_readable_claims_is_still_a_login() {
        let temp = nullradix_testkit::tempdir();
        write_auth(
            temp.path(),
            &json!({ "tokens": { "id_token": "garbage", "access_token": "fake-access" } }),
        );
        let login = accounts(temp.path())
            .login(Some(&dir(temp.path())))
            .await
            .found()
            .unwrap();
        assert_eq!((login.email, login.plan), (None, None));
        assert!(login.updated_at.is_some());
    }

    #[tokio::test]
    async fn the_rules_are_replaced_whole_and_an_account_without_a_folder_gets_none() {
        let temp = nullradix_testkit::tempdir();
        let reader = accounts(temp.path());
        let dir = dir(temp.path());
        reader.ensure_rules(Some(&dir), "one\n").await.unwrap();
        reader.ensure_rules(Some(&dir), "two\n").await.unwrap();
        let rules = temp.path().join("gpt/rules");
        assert_eq!(
            fs::read_to_string(rules.join("nullradix.rules")).unwrap(),
            "two\n"
        );
        assert_eq!(fs::read_dir(&rules).unwrap().count(), 1);
        assert!(reader.ensure_rules(None, "x").await.is_err());
        assert!(!temp.path().join(".codex").exists());
    }

    #[tokio::test]
    async fn the_models_come_from_the_cache_file_in_the_folder_of_the_account() {
        let temp = nullradix_testkit::tempdir();
        let reader = accounts(temp.path());
        let folder = temp.path().join("gpt");
        fs::create_dir_all(&folder).unwrap();
        let cache = r#"{"models": [{"slug": "gpt-x", "visibility": "list"}]}"#;
        fs::write(folder.join("models_cache.json"), cache).unwrap();
        let read = reader.models(Some(&dir(temp.path()))).await.unwrap();
        assert_eq!(read.models[0].slug, "gpt-x");
        // the own home of the person is never read
        assert_eq!(reader.models(None).await, None);
    }

    #[test]
    fn the_folder_is_the_typed_one_with_tilde_resolved_or_none() {
        let home = Path::new("/h");
        let reader = LocalCodexAccounts::new(Some(home.to_path_buf()));
        let typed = ConfigDir::parse("~/.nr/gpt").unwrap();
        assert_eq!(
            Path::new(&reader.folder(Some(&typed))),
            home.join(".nr/gpt")
        );
        assert_eq!(reader.folder(None), "");
    }
}
