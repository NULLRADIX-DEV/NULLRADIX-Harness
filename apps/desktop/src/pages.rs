//! Pages asked for from outside the window: opened at once, or once the daemon's page has loaded.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// A page nobody could open for this long is forgotten; it would surprise later.
const KEEP: Duration = Duration::from_secs(60);

#[derive(Debug, Default)]
struct State {
    /// A page of the daemon is loading; its script does not listen yet.
    loading: bool,
    waiting: Option<(String, Instant)>,
}

/// The page waiting for the window and whether the window can take one.
#[derive(Debug, Default)]
pub(crate) struct Pages(Mutex<State>);

impl Pages {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The page to open now; a window loading or not signed in keeps it for later.
    pub(crate) fn ask(&self, path: &str, signed_in: bool, now: Instant) -> Option<String> {
        let mut state = self.state();
        if signed_in && !state.loading {
            state.waiting = None;
            return Some(path.to_owned());
        }
        state.waiting = Some((path.to_owned(), now));
        None
    }

    /// A page of the daemon began to load.
    pub(crate) fn started(&self) {
        self.state().loading = true;
    }

    /// A page finished loading; a signed-in window takes the waiting page unless it is old.
    pub(crate) fn finished(&self, signed_in: bool, now: Instant) -> Option<String> {
        let mut state = self.state();
        state.loading = false;
        if !signed_in {
            return None;
        }
        let (path, asked) = state.waiting.take()?;
        (now.duration_since(asked) <= KEEP).then_some(path)
    }

    /// No sign-in is coming; the waiting page is dropped.
    pub(crate) fn forget(&self) -> Option<String> {
        self.state().waiting.take().map(|(path, _)| path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signed_in_window_at_rest_opens_the_page_at_once() {
        let pages = Pages::default();
        let now = Instant::now();
        assert_eq!(pages.ask("/board", true, now).as_deref(), Some("/board"));
        assert_eq!(pages.finished(true, now), None);
    }

    #[test]
    fn a_click_during_the_sign_in_waits_for_the_page_to_finish_loading() {
        let pages = Pages::default();
        let now = Instant::now();
        // the address is the daemon's already, its script has not run yet
        pages.started();
        assert_eq!(pages.ask("/board?new=1", true, now), None);
        assert_eq!(pages.finished(true, now).as_deref(), Some("/board?new=1"));
        assert_eq!(pages.finished(true, now), None);
    }

    #[test]
    fn a_window_not_signed_in_keeps_the_page_until_it_is() {
        let pages = Pages::default();
        let now = Instant::now();
        assert_eq!(pages.ask("/board", false, now), None);
        // the local page finishing is not the daemon
        assert_eq!(pages.finished(false, now), None);
        pages.started();
        assert_eq!(pages.finished(true, now).as_deref(), Some("/board"));
    }

    #[test]
    fn the_last_page_asked_for_wins() {
        let pages = Pages::default();
        let now = Instant::now();
        assert_eq!(pages.ask("/board", false, now), None);
        assert_eq!(pages.ask("/inbox", false, now), None);
        assert_eq!(pages.finished(true, now).as_deref(), Some("/inbox"));
    }

    #[test]
    fn a_page_that_waited_too_long_is_forgotten() {
        let pages = Pages::default();
        let asked = Instant::now();
        assert_eq!(pages.ask("/board", false, asked), None);
        assert_eq!(
            pages.finished(true, asked + KEEP + Duration::from_secs(1)),
            None
        );
        assert_eq!(pages.ask("/board", false, asked), None);
        assert_eq!(
            pages.finished(true, asked + KEEP).as_deref(),
            Some("/board")
        );
    }

    #[test]
    fn a_sign_in_that_will_not_come_drops_the_page() {
        let pages = Pages::default();
        let now = Instant::now();
        assert_eq!(pages.ask("/board", false, now), None);
        assert_eq!(pages.forget().as_deref(), Some("/board"));
        assert_eq!(pages.finished(true, now), None);
    }
}
