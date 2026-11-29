//! Tray status and quick actions, read from the daemon every few seconds.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use nullradix_api::{DispatcherPhaseDto, PauseDispatcher, RunKindDto};
use nullradix_client::Client;
use tauri::image::Image;
use tauri::menu::{MenuItem, Submenu};
use tauri::{AppHandle, Manager, Runtime};

use crate::launch::{self, LaunchError, Setup};
use crate::nav;

/// The tray icon has one id.
pub(crate) const TRAY_ID: &str = "main";
const INTERVAL: Duration = Duration::from_secs(10);
const TIMEOUT: Duration = Duration::from_secs(2);
/// A pause from the tray lasts as long as one from the board.
const PAUSE_MINUTES: u32 = 60;
/// Menu ids of the running agents: this, a number, a colon and the page to open.
pub(crate) const AGENT_ID: &str = "agent:";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrayState {
    Ready,
    Waiting,
    Question,
    /// The daemon does not answer.
    Offline,
}

impl TrayState {
    fn icon(self) -> tauri::Result<Image<'static>> {
        // the menu bar of macOS shrinks the icon; it gets twice the pixels
        #[cfg(target_os = "macos")]
        let bytes: &[u8] = match self {
            Self::Ready => include_bytes!("../icons/tray/ready@2x.png"),
            Self::Waiting => include_bytes!("../icons/tray/waiting@2x.png"),
            Self::Question => include_bytes!("../icons/tray/question@2x.png"),
            Self::Offline => include_bytes!("../icons/tray/offline@2x.png"),
        };
        #[cfg(not(target_os = "macos"))]
        let bytes: &[u8] = match self {
            Self::Ready => include_bytes!("../icons/tray/ready.png"),
            Self::Waiting => include_bytes!("../icons/tray/waiting.png"),
            Self::Question => include_bytes!("../icons/tray/question.png"),
            Self::Offline => include_bytes!("../icons/tray/offline.png"),
        };
        Image::from_bytes(bytes)
    }

    const fn word(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Waiting => "waiting",
            Self::Question => "question open",
            Self::Offline => "daemon not reachable",
        }
    }
}

/// What the daemon says about the dispatcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DispatcherLine {
    pub(crate) enabled: bool,
    pub(crate) phase: DispatcherPhaseDto,
    pub(crate) message: String,
    pub(crate) runs: Vec<RunLine>,
}

/// A run of the dispatcher not yet ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RunLine {
    pub(crate) kind: RunKindDto,
    pub(crate) subject: Option<String>,
    pub(crate) model: Option<String>,
}

/// What waits for the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InboxLine {
    pub(crate) questions: u32,
    pub(crate) total: u32,
}

impl InboxLine {
    const fn others(self) -> u32 {
        self.total.saturating_sub(self.questions)
    }
}

/// One look at the daemon; both parts missing means it is not reachable.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub(crate) dispatcher: Option<DispatcherLine>,
    pub(crate) inbox: Option<InboxLine>,
}

/// A question comes first, then anything else waiting; a running dispatcher is not waiting.
pub(crate) fn state(snapshot: &Snapshot) -> TrayState {
    if snapshot.dispatcher.is_none() && snapshot.inbox.is_none() {
        return TrayState::Offline;
    }
    match snapshot.inbox {
        Some(inbox) if inbox.questions > 0 => TrayState::Question,
        Some(inbox) if inbox.others() > 0 => TrayState::Waiting,
        _ => TrayState::Ready,
    }
}

/// The texts of tooltip and menu; they change together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Texts {
    pub(crate) tooltip: String,
    pub(crate) dispatcher: String,
    pub(crate) inbox: String,
}

pub(crate) fn texts(snapshot: &Snapshot) -> Texts {
    let state = state(snapshot);
    let dispatcher = match (&snapshot.dispatcher, snapshot.inbox) {
        (Some(line), _) if !line.enabled => String::from("Dispatcher: off"),
        (Some(line), _) if !line.message.is_empty() => format!("Dispatcher: {}", line.message),
        (Some(line), _) => format!("Dispatcher: {}", line.phase.word()),
        (None, Some(_)) => String::from("Dispatcher: unknown"),
        (None, None) => String::from("Daemon not reachable"),
    };
    let inbox = match snapshot.inbox {
        Some(inbox) => format!(
            "Open: {} questions, {} more",
            inbox.questions,
            inbox.others()
        ),
        None => String::from("Open: unknown"),
    };
    Texts {
        tooltip: format!("NULLRADIX - {}", state.word()),
        dispatcher,
        inbox,
    }
}

/// What the pause entry does when clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PauseAction {
    Pause,
    Resume,
}

/// The pause entry; no action greys it out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PauseEntry {
    pub(crate) text: String,
    pub(crate) action: Option<PauseAction>,
}

/// A span of minutes in words: whole hours as hours.
fn minutes_words(minutes: u32) -> String {
    let (count, unit) = if minutes.is_multiple_of(60) {
        (minutes / 60, "hour")
    } else {
        (minutes, "minute")
    };
    if count == 1 {
        format!("1 {unit}")
    } else {
        format!("{count} {unit}s")
    }
}

/// A paused dispatcher resumes; one off or unknown cannot pause.
pub(crate) fn pause_entry(dispatcher: Option<&DispatcherLine>) -> PauseEntry {
    let pause = || format!("Pause dispatcher for {}", minutes_words(PAUSE_MINUTES));
    match dispatcher {
        Some(line) if line.phase == DispatcherPhaseDto::Paused => PauseEntry {
            text: String::from("Resume dispatcher"),
            action: Some(PauseAction::Resume),
        },
        Some(line) if line.enabled => PauseEntry {
            text: pause(),
            action: Some(PauseAction::Pause),
        },
        _ => PauseEntry {
            text: pause(),
            action: None,
        },
    }
}

/// One line below the running agents; a click opens its ticket or question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentEntry {
    pub(crate) id: String,
    pub(crate) text: String,
    pub(crate) enabled: bool,
}

pub(crate) fn agents_title(snapshot: &Snapshot) -> String {
    match &snapshot.dispatcher {
        Some(line) => format!("Running agents ({})", line.runs.len()),
        None => String::from("Running agents"),
    }
}

/// Research runs answer a question; every other run works on a ticket.
fn run_page(run: &RunLine) -> Option<String> {
    let subject = run.subject.as_deref()?;
    if run.kind == RunKindDto::Research {
        nav::question(subject)
    } else {
        nav::ticket(subject)
    }
}

pub(crate) fn agent_entries(snapshot: &Snapshot) -> Vec<AgentEntry> {
    let note = |text: &str| {
        vec![AgentEntry {
            id: String::from("agents-none"),
            text: text.to_owned(),
            enabled: false,
        }]
    };
    let Some(line) = &snapshot.dispatcher else {
        return note("Unknown");
    };
    if line.runs.is_empty() {
        return note("No agent running");
    }
    line.runs
        .iter()
        .enumerate()
        .map(|(index, run)| {
            let mut text = match &run.subject {
                Some(subject) => format!("{subject} - {}", run.kind.word()),
                None => format!("{} run", run.kind.word()),
            };
            if let Some(model) = &run.model {
                text = format!("{text} ({model})");
            }
            let page = run_page(run);
            AgentEntry {
                id: format!("{AGENT_ID}{index}:{}", page.as_deref().unwrap_or("")),
                text,
                enabled: page.is_some(),
            }
        })
        .collect()
}

/// The page an agent entry opens.
pub(crate) fn agent_page(id: &str) -> Option<&str> {
    let (_, page) = id.strip_prefix(AGENT_ID)?.split_once(':')?;
    (!page.is_empty()).then_some(page)
}

/// What the tray asks of the daemon; tests stand in for it.
pub(crate) trait Daemon {
    fn dispatcher(&self) -> Result<DispatcherLine, String>;
    fn inbox(&self) -> Result<InboxLine, String>;
    fn pause(&self) -> Result<(), String>;
    fn resume(&self) -> Result<(), String>;
}

/// Both parts of the tray; a part that failed stays unknown and its reason is returned.
fn look(daemon: &impl Daemon) -> (Snapshot, Option<String>) {
    let dispatcher = daemon.dispatcher();
    let inbox = daemon.inbox();
    let problems: Vec<String> = [
        dispatcher
            .as_ref()
            .err()
            .map(|error| format!("dispatcher: {error}")),
        inbox.as_ref().err().map(|error| format!("inbox: {error}")),
    ]
    .into_iter()
    .flatten()
    .collect();
    let snapshot = Snapshot {
        dispatcher: dispatcher.ok(),
        inbox: inbox.ok(),
    };
    (
        snapshot,
        (!problems.is_empty()).then(|| problems.join("; ")),
    )
}

impl Daemon for Client {
    fn dispatcher(&self) -> Result<DispatcherLine, String> {
        let status = self
            .dispatcher_status()
            .map_err(|error| error.to_string())?;
        Ok(DispatcherLine {
            enabled: status.enabled,
            phase: status.state,
            runs: status
                .runs
                .iter()
                .map(|run| RunLine {
                    kind: run.kind,
                    subject: run.subject.clone(),
                    model: run.model.clone(),
                })
                .collect(),
            message: status.message,
        })
    }

    fn inbox(&self) -> Result<InboxLine, String> {
        let inbox = self
            .get_inbox(None, None)
            .map_err(|error| error.to_string())?;
        Ok(InboxLine {
            questions: inbox.counts.question,
            total: inbox.total,
        })
    }

    fn pause(&self) -> Result<(), String> {
        let input = PauseDispatcher {
            minutes: Some(PAUSE_MINUTES),
            until: None,
        };
        self.pause_dispatcher(&input)
            .map(drop)
            .map_err(|error| error.to_string())
    }

    fn resume(&self) -> Result<(), String> {
        self.resume_dispatcher()
            .map(drop)
            .map_err(|error| error.to_string())
    }
}

/// The running daemon of these settings, asked with the short timeout of the poll.
fn daemon(setup: &Setup) -> Result<Option<Client>, LaunchError> {
    Ok(launch::running_client(setup)?.map(|client| client.with_timeout(TIMEOUT)))
}

/// Looks at the daemon of these settings; a daemon not running gives an empty snapshot.
fn fetch(setup: &Setup) -> Result<(Snapshot, Option<String>), LaunchError> {
    Ok(daemon(setup)?.map_or_else(|| (Snapshot::default(), None), |client| look(&client)))
}

/// What a click on the pause entry came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Toggled {
    Done,
    /// The dispatcher no longer is as the menu showed it; nothing was changed.
    Stale,
}

/// Acts only while the daemon still is as the menu showed it: a pause set elsewhere stays.
pub(crate) fn toggle(daemon: &impl Daemon, shown: PauseAction) -> Result<Toggled, String> {
    if pause_entry(Some(&daemon.dispatcher()?)).action != Some(shown) {
        return Ok(Toggled::Stale);
    }
    match shown {
        PauseAction::Pause => daemon.pause()?,
        PauseAction::Resume => daemon.resume()?,
    }
    Ok(Toggled::Done)
}

/// Menu entries following the daemon.
pub(crate) struct Rows<R: Runtime> {
    pub(crate) dispatcher: MenuItem<R>,
    pub(crate) inbox: MenuItem<R>,
    pub(crate) pause: MenuItem<R>,
    pub(crate) agents: Submenu<R>,
}

/// The snapshot the menu shows and a way to look at the daemon again at once.
pub(crate) struct Live {
    shown: Mutex<Snapshot>,
    wake: Sender<()>,
}

impl Live {
    pub(crate) fn new() -> (Self, Receiver<()>) {
        let (wake, woken) = mpsc::channel();
        let live = Self {
            shown: Mutex::new(Snapshot::default()),
            wake,
        };
        (live, woken)
    }

    fn shown(&self) -> Snapshot {
        self.shown
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set_shown(&self, snapshot: Snapshot) {
        *self.shown.lock().unwrap_or_else(PoisonError::into_inner) = snapshot;
    }

    fn refresh(&self) {
        // the poll thread holds the other end for the life of the app
        if self.wake.send(()).is_err() {
            crate::report_problem("cannot refresh the tray: its poll has ended");
        }
    }
}

/// The pause entry and the running agents, as they read for this snapshot.
pub(crate) fn dispatcher_rows<R: Runtime, M: Manager<R>>(
    app: &M,
    snapshot: &Snapshot,
) -> tauri::Result<(MenuItem<R>, Submenu<R>)> {
    let entry = pause_entry(snapshot.dispatcher.as_ref());
    let pause = MenuItem::with_id(
        app,
        "pause",
        entry.text,
        entry.action.is_some(),
        None::<&str>,
    )?;
    let agents = Submenu::with_id(app, "agents", agents_title(snapshot), true)?;
    fill_agents(app, &agents, snapshot)?;
    Ok((pause, agents))
}

fn fill_agents<R: Runtime, M: Manager<R>>(
    app: &M,
    agents: &Submenu<R>,
    snapshot: &Snapshot,
) -> tauri::Result<()> {
    for item in agents.items()? {
        agents.remove(&item)?;
    }
    for entry in agent_entries(snapshot) {
        let item = MenuItem::with_id(app, entry.id, entry.text, entry.enabled, None::<&str>)?;
        agents.append(&item)?;
    }
    Ok(())
}

/// Polls the daemon and updates icon, tooltip and menu when something changed.
pub(crate) fn watch<R: Runtime>(app: &AppHandle<R>, rows: Rows<R>, woken: Receiver<()>) {
    let app = app.clone();
    thread::spawn(move || {
        let mut shown: Option<Snapshot> = None;
        let mut problem: Option<String> = None;
        loop {
            let (snapshot, now) = match Setup::from_env().and_then(|setup| fetch(&setup)) {
                Ok(looked) => looked,
                Err(error) => (Snapshot::default(), Some(error.to_string())),
            };
            // a lasting problem is told once, not every few seconds
            if now != problem {
                if let Some(text) = &now {
                    crate::report_problem(&format!("cannot look at the daemon: {text}"));
                }
                problem = now;
            }
            if shown.as_ref() != Some(&snapshot) {
                if let Err(error) = show(&app, &rows, shown.as_ref(), &snapshot) {
                    crate::report_failure(&error);
                }
                if let Some(live) = app.try_state::<Live>() {
                    live.set_shown(snapshot.clone());
                }
                shown = Some(snapshot);
            }
            if woken.recv_timeout(INTERVAL) == Err(mpsc::RecvTimeoutError::Disconnected) {
                thread::sleep(INTERVAL);
            }
        }
    });
}

/// Pauses or resumes the dispatcher as the menu shows it, then looks at the daemon again.
pub(crate) fn toggle_pause<R: Runtime>(app: &AppHandle<R>) {
    let Some(live) = app.try_state::<Live>() else {
        return;
    };
    let Some(action) = pause_entry(live.shown().dispatcher.as_ref()).action else {
        return;
    };
    let app = app.clone();
    thread::spawn(move || {
        let done = Setup::from_env()
            .and_then(|setup| daemon(&setup))
            .map_err(|error| error.to_string())
            .and_then(|found| found.ok_or_else(|| String::from("the daemon does not run")))
            .and_then(|client| toggle(&client, action));
        match done {
            Ok(Toggled::Done) => {}
            Ok(Toggled::Stale) => {
                crate::tell("The dispatcher changed meanwhile; nothing was changed. Look again.");
            }
            Err(error) => crate::tell(&format!("The dispatcher was not changed: {error}")),
        }
        if let Some(live) = app.try_state::<Live>() {
            live.refresh();
        }
    });
}

fn show<R: Runtime>(
    app: &AppHandle<R>,
    rows: &Rows<R>,
    before: Option<&Snapshot>,
    snapshot: &Snapshot,
) -> tauri::Result<()> {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return Ok(());
    };
    let texts = texts(snapshot);
    tray.set_icon(Some(state(snapshot).icon()?))?;
    tray.set_tooltip(Some(&texts.tooltip))?;
    rows.dispatcher.set_text(&texts.dispatcher)?;
    rows.inbox.set_text(&texts.inbox)?;
    let pause = pause_entry(snapshot.dispatcher.as_ref());
    rows.pause.set_text(&pause.text)?;
    rows.pause.set_enabled(pause.action.is_some())?;
    rows.agents.set_text(agents_title(snapshot))?;
    if agents_changed(before, snapshot) {
        fill_agents(app, &rows.agents, snapshot)?;
    }
    Ok(())
}

/// An open submenu is rebuilt only when its lines differ.
fn agents_changed(before: Option<&Snapshot>, snapshot: &Snapshot) -> bool {
    before.map(agent_entries) != Some(agent_entries(snapshot))
}

#[cfg(test)]
mod tests {
    use super::*;

    use DispatcherPhaseDto::{Idle, Off, Paused, Running};

    #[allow(clippy::unnecessary_wraps, reason = "every snapshot takes an Option")]
    fn dispatcher(
        enabled: bool,
        phase: DispatcherPhaseDto,
        message: &str,
    ) -> Option<DispatcherLine> {
        Some(DispatcherLine {
            enabled,
            phase,
            message: message.to_owned(),
            runs: Vec::new(),
        })
    }

    fn run(kind: RunKindDto, subject: Option<&str>, model: Option<&str>) -> RunLine {
        RunLine {
            kind,
            subject: subject.map(str::to_owned),
            model: model.map(str::to_owned),
        }
    }

    fn with_runs(runs: Vec<RunLine>) -> Snapshot {
        let mut line = dispatcher(true, Running, "").unwrap();
        line.runs = runs;
        Snapshot {
            dispatcher: Some(line),
            inbox: inbox(0, 0),
        }
    }

    #[test]
    fn a_paused_dispatcher_resumes_and_one_that_is_off_cannot_pause() {
        let paused = dispatcher(true, Paused, "paused until 18:00");
        assert_eq!(
            pause_entry(paused.as_ref()),
            PauseEntry {
                text: String::from("Resume dispatcher"),
                action: Some(PauseAction::Resume)
            }
        );
        let idle = dispatcher(true, Idle, "");
        assert_eq!(
            pause_entry(idle.as_ref()),
            PauseEntry {
                text: String::from("Pause dispatcher for 1 hour"),
                action: Some(PauseAction::Pause)
            }
        );
        let off = dispatcher(false, Off, "");
        assert_eq!(pause_entry(off.as_ref()).action, None);
        assert_eq!(pause_entry(None).action, None);
    }

    #[test]
    fn a_pause_reads_in_hours_when_it_is_whole_hours() {
        assert_eq!(minutes_words(60), "1 hour");
        assert_eq!(minutes_words(120), "2 hours");
        assert_eq!(minutes_words(1), "1 minute");
        assert_eq!(minutes_words(90), "90 minutes");
    }

    #[test]
    fn running_agents_open_their_ticket_or_question() {
        let snapshot = with_runs(vec![
            run(RunKindDto::Work, Some("ARC-0042"), Some("opus")),
            run(RunKindDto::Research, Some("ARC-Q0007"), None),
            run(RunKindDto::Merge, Some("ARC-0042"), None),
        ]);
        assert_eq!(agents_title(&snapshot), "Running agents (3)");
        let entries = agent_entries(&snapshot);
        let texts: Vec<&str> = entries.iter().map(|entry| entry.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "ARC-0042 - work (opus)",
                "ARC-Q0007 - research",
                "ARC-0042 - merge"
            ]
        );
        let pages: Vec<Option<&str>> = entries.iter().map(|entry| agent_page(&entry.id)).collect();
        assert_eq!(
            pages,
            [
                Some("/open/ticket/ARC-0042"),
                Some("/open/question/ARC-Q0007"),
                Some("/open/ticket/ARC-0042"),
            ]
        );
        // two runs on one ticket still get ids of their own
        assert_ne!(entries[0].id, entries[2].id);
        assert!(entries.iter().all(|entry| entry.enabled));
    }

    #[test]
    fn an_agent_without_a_usable_subject_opens_nothing() {
        let entries = agent_entries(&with_runs(vec![
            run(RunKindDto::Plan, None, None),
            run(RunKindDto::Work, Some("ARC-1&new=1"), None),
        ]));
        assert_eq!(entries[0].text, "plan run");
        assert!(entries.iter().all(|entry| !entry.enabled));
        assert!(entries.iter().all(|entry| agent_page(&entry.id).is_none()));
    }

    #[test]
    fn no_agent_running_says_so_and_an_unreachable_daemon_is_unknown() {
        for (snapshot, text) in [
            (with_runs(Vec::new()), "No agent running"),
            (Snapshot::default(), "Unknown"),
        ] {
            let entries = agent_entries(&snapshot);
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].text, text);
            assert!(!entries[0].enabled);
        }
        assert_eq!(agents_title(&Snapshot::default()), "Running agents");
        assert_eq!(agent_page("open"), None);
        assert_eq!(agent_page("agent:0:"), None);
    }

    #[test]
    fn the_agents_are_rebuilt_only_when_their_lines_change() {
        let one = with_runs(vec![run(RunKindDto::Work, Some("ARC-1"), None)]);
        assert!(agents_changed(None, &one));
        assert!(!agents_changed(Some(&one), &one));
        let mut busier = one.clone();
        busier.inbox = inbox(2, 0);
        assert!(!agents_changed(Some(&one), &busier));
        let two = with_runs(vec![run(RunKindDto::Work, Some("ARC-2"), None)]);
        assert!(agents_changed(Some(&one), &two));
    }

    /// A daemon in a given state, counting what it was asked to do.
    struct Fake {
        state: Result<DispatcherLine, String>,
        inbox: Result<InboxLine, String>,
        inbox_looks: std::cell::Cell<u32>,
        pauses: std::cell::Cell<u32>,
        resumes: std::cell::Cell<u32>,
        refuse: bool,
    }

    impl Fake {
        fn in_state(phase: DispatcherPhaseDto, enabled: bool) -> Self {
            Self {
                state: dispatcher(enabled, phase, "").ok_or_else(String::new),
                inbox: Ok(InboxLine {
                    questions: 0,
                    total: 0,
                }),
                inbox_looks: std::cell::Cell::new(0),
                pauses: std::cell::Cell::new(0),
                resumes: std::cell::Cell::new(0),
                refuse: false,
            }
        }
    }

    impl Daemon for Fake {
        fn dispatcher(&self) -> Result<DispatcherLine, String> {
            self.state.clone()
        }

        fn inbox(&self) -> Result<InboxLine, String> {
            self.inbox_looks.set(self.inbox_looks.get() + 1);
            self.inbox.clone()
        }

        fn pause(&self) -> Result<(), String> {
            if self.refuse {
                return Err(String::from("refused"));
            }
            self.pauses.set(self.pauses.get() + 1);
            Ok(())
        }

        fn resume(&self) -> Result<(), String> {
            self.resumes.set(self.resumes.get() + 1);
            Ok(())
        }
    }

    #[test]
    fn a_click_pauses_or_resumes_a_daemon_still_as_the_menu_showed_it() {
        let idle = Fake::in_state(Idle, true);
        assert_eq!(toggle(&idle, PauseAction::Pause), Ok(Toggled::Done));
        assert_eq!((idle.pauses.get(), idle.resumes.get()), (1, 0));
        let paused = Fake::in_state(Paused, true);
        assert_eq!(toggle(&paused, PauseAction::Resume), Ok(Toggled::Done));
        assert_eq!((paused.pauses.get(), paused.resumes.get()), (0, 1));
        // a click asks only about the dispatcher
        assert_eq!(idle.inbox_looks.get() + paused.inbox_looks.get(), 0);
    }

    #[test]
    fn a_dispatcher_that_does_not_answer_is_an_error_not_a_change() {
        let mut slow = Fake::in_state(Idle, true);
        slow.state = Err(String::from("timed out"));
        assert_eq!(
            toggle(&slow, PauseAction::Pause),
            Err(String::from("timed out"))
        );
        assert_eq!(slow.pauses.get(), 0);
    }

    #[test]
    fn a_part_that_fails_stays_unknown_and_says_why() {
        let mut daemon = Fake::in_state(Idle, true);
        assert_eq!(look(&daemon).1, None);
        daemon.inbox = Err(String::from("timed out"));
        let (snapshot, problem) = look(&daemon);
        assert_eq!(snapshot.inbox, None);
        assert!(snapshot.dispatcher.is_some());
        assert_eq!(problem.as_deref(), Some("inbox: timed out"));
        daemon.state = Err(String::from("refused"));
        assert_eq!(
            look(&daemon).1.as_deref(),
            Some("dispatcher: refused; inbox: timed out")
        );
    }

    #[test]
    fn a_pause_set_elsewhere_is_not_replaced_by_a_stale_menu() {
        // the menu still offered a pause; the board paused for longer meanwhile
        let paused = Fake::in_state(Paused, true);
        assert_eq!(toggle(&paused, PauseAction::Pause), Ok(Toggled::Stale));
        let resumed = Fake::in_state(Idle, true);
        assert_eq!(toggle(&resumed, PauseAction::Resume), Ok(Toggled::Stale));
        let off = Fake::in_state(Off, false);
        assert_eq!(toggle(&off, PauseAction::Pause), Ok(Toggled::Stale));
        for daemon in [&paused, &resumed, &off] {
            assert_eq!((daemon.pauses.get(), daemon.resumes.get()), (0, 0));
        }
    }

    #[test]
    fn a_refused_pause_is_reported() {
        let mut idle = Fake::in_state(Idle, true);
        idle.refuse = true;
        assert_eq!(
            toggle(&idle, PauseAction::Pause),
            Err(String::from("refused"))
        );
    }

    #[allow(clippy::unnecessary_wraps, reason = "every snapshot takes an Option")]
    fn inbox(questions: u32, others: u32) -> Option<InboxLine> {
        Some(InboxLine {
            questions,
            total: questions + others,
        })
    }

    #[test]
    fn a_question_comes_before_other_waiting_items() {
        let snapshot = Snapshot {
            dispatcher: dispatcher(true, Running, "running 1/2"),
            inbox: inbox(1, 3),
        };
        assert_eq!(state(&snapshot), TrayState::Question);
        let waiting = Snapshot {
            dispatcher: None,
            inbox: inbox(0, 2),
        };
        assert_eq!(state(&waiting), TrayState::Waiting);
    }

    #[test]
    fn nothing_waiting_is_ready_and_no_daemon_is_offline() {
        let empty = Snapshot {
            dispatcher: None,
            inbox: inbox(0, 0),
        };
        assert_eq!(state(&empty), TrayState::Ready);
        assert_eq!(state(&Snapshot::default()), TrayState::Offline);
    }

    #[test]
    fn a_dispatcher_that_runs_does_not_change_the_icon() {
        let running = Snapshot {
            dispatcher: dispatcher(true, Running, "running 2/2"),
            inbox: inbox(0, 0),
        };
        assert_eq!(state(&running), TrayState::Ready);
    }

    #[test]
    fn the_lines_say_what_the_daemon_reported() {
        let full = texts(&Snapshot {
            dispatcher: dispatcher(true, Paused, "paused until 18:00"),
            inbox: inbox(1, 2),
        });
        assert_eq!(full.tooltip, "NULLRADIX - question open");
        assert_eq!(full.dispatcher, "Dispatcher: paused until 18:00");
        assert_eq!(full.inbox, "Open: 1 questions, 2 more");

        let off = texts(&Snapshot {
            dispatcher: dispatcher(false, Off, ""),
            inbox: inbox(0, 0),
        });
        assert_eq!(off.dispatcher, "Dispatcher: off");
        assert_eq!(off.tooltip, "NULLRADIX - ready");

        let bare = texts(&Snapshot {
            dispatcher: dispatcher(true, DispatcherPhaseDto::OutsideWindow, ""),
            inbox: None,
        });
        assert_eq!(bare.dispatcher, "Dispatcher: outside-window");
        assert_eq!(bare.inbox, "Open: unknown");
    }

    #[test]
    fn a_missing_daemon_and_a_missing_part_read_differently() {
        let gone = texts(&Snapshot::default());
        assert_eq!(gone.tooltip, "NULLRADIX - daemon not reachable");
        assert_eq!(gone.dispatcher, "Daemon not reachable");
        assert_eq!(gone.inbox, "Open: unknown");
        let partial = texts(&Snapshot {
            dispatcher: None,
            inbox: inbox(0, 1),
        });
        assert_eq!(partial.dispatcher, "Dispatcher: unknown");
    }

    #[test]
    fn a_stopped_daemon_gives_an_empty_snapshot() {
        let home = tempfile::tempdir().unwrap();
        let setup = Setup {
            profile: "dev",
            home: Some(home.path().to_path_buf()),
            daemon: home.path().join("nullradix"),
            web_dir: None,
        };
        assert_eq!(fetch(&setup).unwrap(), (Snapshot::default(), None));
    }

    #[test]
    fn every_icon_decodes() {
        for state in [
            TrayState::Ready,
            TrayState::Waiting,
            TrayState::Question,
            TrayState::Offline,
        ] {
            assert!(state.icon().is_ok(), "{state:?}");
        }
    }
}
