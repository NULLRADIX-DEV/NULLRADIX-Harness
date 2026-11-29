//! Tray status and quick actions, read from the daemon every few seconds.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use nullradix_api::{PauseDispatcher, RunKindDto};
use nullradix_client::{Client, DiscoveryFile, token};
use tauri::image::Image;
use tauri::menu::{MenuItem, Submenu};
use tauri::{AppHandle, Manager, Runtime};

use crate::launch::Setup;
use crate::nav;

/// The tray icon has one id.
pub(crate) const TRAY_ID: &str = "main";
const INTERVAL: Duration = Duration::from_secs(10);
const CONNECT_TIMEOUT: Duration = Duration::from_millis(500);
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
    pub(crate) state: String,
    pub(crate) message: String,
    pub(crate) runs: Vec<RunLine>,
}

/// A run of the dispatcher not yet ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RunLine {
    pub(crate) kind: String,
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
        (Some(line), _) => format!("Dispatcher: {}", line.state),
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PauseEntry {
    pub(crate) text: &'static str,
    pub(crate) action: Option<PauseAction>,
}

/// A paused dispatcher resumes; one off or unknown cannot pause.
pub(crate) fn pause_entry(snapshot: &Snapshot) -> PauseEntry {
    match &snapshot.dispatcher {
        Some(line) if line.state == "paused" => PauseEntry {
            text: "Resume dispatcher",
            action: Some(PauseAction::Resume),
        },
        Some(line) if line.enabled => PauseEntry {
            text: "Pause dispatcher for 1 hour",
            action: Some(PauseAction::Pause),
        },
        _ => PauseEntry {
            text: "Pause dispatcher for 1 hour",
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
    if run.kind == "research" {
        nav::question(subject)
    } else {
        nav::ticket(subject)
    }
}

pub(crate) fn agent_entries(snapshot: &Snapshot) -> Vec<AgentEntry> {
    let runs = snapshot
        .dispatcher
        .as_ref()
        .map_or(&[][..], |line| line.runs.as_slice());
    if runs.is_empty() {
        return vec![AgentEntry {
            id: String::from("agents-none"),
            text: String::from("No agent running"),
            enabled: false,
        }];
    }
    runs.iter()
        .enumerate()
        .map(|(index, run)| {
            let mut text = match &run.subject {
                Some(subject) => format!("{subject} - {}", run.kind),
                None => format!("{} run", run.kind),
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

/// A client of the running daemon with the local token; none while it does not run.
fn client(setup: &Setup) -> Option<Client> {
    let paths = setup.paths().ok()?;
    let discovery = DiscoveryFile::in_dir(&paths.data).read().ok()??;
    if !discovery.process_alive() {
        return None;
    }
    let secret = token::read(&token::path(&paths)).ok()??;
    Some(Client::new(discovery.address, CONNECT_TIMEOUT, TIMEOUT).with_token(secret))
}

/// The wire word of a run kind.
fn kind_word(kind: RunKindDto) -> String {
    serde_json::to_value(kind)
        .ok()
        .and_then(|kind| kind.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// Looks at the daemon of these settings; a daemon not running gives an empty snapshot.
fn fetch(setup: &Setup) -> Snapshot {
    let Some(client) = client(setup) else {
        return Snapshot::default();
    };
    Snapshot {
        dispatcher: client
            .dispatcher_status()
            .ok()
            .map(|status| DispatcherLine {
                enabled: status.enabled,
                state: status.state_word().to_owned(),
                runs: status
                    .runs
                    .iter()
                    .map(|run| RunLine {
                        kind: kind_word(run.kind),
                        subject: run.subject.clone(),
                        model: run.model.clone(),
                    })
                    .collect(),
                message: status.message,
            }),
        inbox: client.get_inbox(None, None).ok().map(|inbox| InboxLine {
            questions: inbox.counts.question,
            total: inbox.total,
        }),
    }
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
            eprintln!("cannot refresh the tray: its poll has ended");
        }
    }
}

/// The pause entry and the running agents, as they read for this snapshot.
pub(crate) fn dispatcher_rows<R: Runtime, M: Manager<R>>(
    app: &M,
    snapshot: &Snapshot,
) -> tauri::Result<(MenuItem<R>, Submenu<R>)> {
    let entry = pause_entry(snapshot);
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
        loop {
            let snapshot =
                Setup::from_env().map_or_else(|_| Snapshot::default(), |setup| fetch(&setup));
            if shown.as_ref() != Some(&snapshot) {
                if let Err(error) = show(&app, &rows, &snapshot) {
                    eprintln!("cannot update the tray: {error}");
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
    let Some(action) = pause_entry(&live.shown()).action else {
        return;
    };
    let app = app.clone();
    thread::spawn(move || {
        let done =
            Setup::from_env()
                .ok()
                .and_then(|setup| client(&setup))
                .map(|client| match action {
                    PauseAction::Pause => client.pause_dispatcher(&PauseDispatcher {
                        minutes: Some(PAUSE_MINUTES),
                        until: None,
                    }),
                    PauseAction::Resume => client.resume_dispatcher(),
                });
        match done {
            Some(Ok(_)) => {}
            Some(Err(error)) => eprintln!("cannot change the dispatcher: {error}"),
            None => eprintln!("cannot change the dispatcher: the daemon does not run"),
        }
        if let Some(live) = app.try_state::<Live>() {
            live.refresh();
        }
    });
}

fn show<R: Runtime>(app: &AppHandle<R>, rows: &Rows<R>, snapshot: &Snapshot) -> tauri::Result<()> {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return Ok(());
    };
    let texts = texts(snapshot);
    tray.set_icon(Some(state(snapshot).icon()?))?;
    tray.set_tooltip(Some(&texts.tooltip))?;
    rows.dispatcher.set_text(&texts.dispatcher)?;
    rows.inbox.set_text(&texts.inbox)?;
    let pause = pause_entry(snapshot);
    rows.pause.set_text(pause.text)?;
    rows.pause.set_enabled(pause.action.is_some())?;
    rows.agents.set_text(agents_title(snapshot))?;
    fill_agents(app, &rows.agents, snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::unnecessary_wraps)]
    fn dispatcher(enabled: bool, state: &str, message: &str) -> Option<DispatcherLine> {
        Some(DispatcherLine {
            enabled,
            state: state.to_owned(),
            message: message.to_owned(),
            runs: Vec::new(),
        })
    }

    fn run(kind: &str, subject: Option<&str>, model: Option<&str>) -> RunLine {
        RunLine {
            kind: kind.to_owned(),
            subject: subject.map(str::to_owned),
            model: model.map(str::to_owned),
        }
    }

    fn with_runs(runs: Vec<RunLine>) -> Snapshot {
        let mut line = dispatcher(true, "running", "").unwrap();
        line.runs = runs;
        Snapshot {
            dispatcher: Some(line),
            inbox: inbox(0, 0),
        }
    }

    #[test]
    fn a_paused_dispatcher_resumes_and_one_that_is_off_cannot_pause() {
        let paused = Snapshot {
            dispatcher: dispatcher(true, "paused", "paused until 18:00"),
            inbox: None,
        };
        assert_eq!(
            pause_entry(&paused),
            PauseEntry {
                text: "Resume dispatcher",
                action: Some(PauseAction::Resume)
            }
        );
        let idle = Snapshot {
            dispatcher: dispatcher(true, "idle", ""),
            inbox: None,
        };
        assert_eq!(pause_entry(&idle).action, Some(PauseAction::Pause));
        let off = Snapshot {
            dispatcher: dispatcher(false, "off", ""),
            inbox: None,
        };
        assert_eq!(pause_entry(&off).action, None);
        assert_eq!(pause_entry(&Snapshot::default()).action, None);
    }

    #[test]
    fn running_agents_open_their_ticket_or_question() {
        let snapshot = with_runs(vec![
            run("work", Some("ARC-0042"), Some("opus")),
            run("research", Some("ARC-Q0007"), None),
            run("merge", Some("ARC-0042"), None),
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
                Some("/board?ticket=ARC-0042"),
                Some("/questions?question=ARC-Q0007"),
                Some("/board?ticket=ARC-0042"),
            ]
        );
        // two runs on one ticket still get ids of their own
        assert_ne!(entries[0].id, entries[2].id);
        assert!(entries.iter().all(|entry| entry.enabled));
    }

    #[test]
    fn an_agent_without_a_usable_subject_opens_nothing() {
        let entries = agent_entries(&with_runs(vec![
            run("plan", None, None),
            run("work", Some("ARC-1&new=1"), None),
        ]));
        assert_eq!(entries[0].text, "plan run");
        assert!(entries.iter().all(|entry| !entry.enabled));
        assert!(entries.iter().all(|entry| agent_page(&entry.id).is_none()));
    }

    #[test]
    fn no_agent_running_says_so() {
        for snapshot in [with_runs(Vec::new()), Snapshot::default()] {
            let entries = agent_entries(&snapshot);
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].text, "No agent running");
            assert!(!entries[0].enabled);
        }
        assert_eq!(agents_title(&Snapshot::default()), "Running agents");
        assert_eq!(agent_page("open"), None);
        assert_eq!(agent_page("agent:0:"), None);
    }

    #[test]
    fn run_kinds_read_as_their_wire_words() {
        assert_eq!(kind_word(RunKindDto::Research), "research");
        assert_eq!(kind_word(RunKindDto::Work), "work");
    }

    #[allow(clippy::unnecessary_wraps)]
    fn inbox(questions: u32, others: u32) -> Option<InboxLine> {
        Some(InboxLine {
            questions,
            total: questions + others,
        })
    }

    #[test]
    fn a_question_comes_before_other_waiting_items() {
        let snapshot = Snapshot {
            dispatcher: dispatcher(true, "running", "running 1/2"),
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
            dispatcher: dispatcher(true, "running", "running 2/2"),
            inbox: inbox(0, 0),
        };
        assert_eq!(state(&running), TrayState::Ready);
    }

    #[test]
    fn the_lines_say_what_the_daemon_reported() {
        let full = texts(&Snapshot {
            dispatcher: dispatcher(true, "paused", "paused until 18:00"),
            inbox: inbox(1, 2),
        });
        assert_eq!(full.tooltip, "NULLRADIX - question open");
        assert_eq!(full.dispatcher, "Dispatcher: paused until 18:00");
        assert_eq!(full.inbox, "Open: 1 questions, 2 more");

        let off = texts(&Snapshot {
            dispatcher: dispatcher(false, "off", ""),
            inbox: inbox(0, 0),
        });
        assert_eq!(off.dispatcher, "Dispatcher: off");
        assert_eq!(off.tooltip, "NULLRADIX - ready");

        let bare = texts(&Snapshot {
            dispatcher: dispatcher(true, "idle", ""),
            inbox: None,
        });
        assert_eq!(bare.dispatcher, "Dispatcher: idle");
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
        assert_eq!(fetch(&setup), Snapshot::default());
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
