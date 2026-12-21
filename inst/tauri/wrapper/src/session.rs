//! The run's session: what the crash, quit, permission
//! and download rules read about the run. It holds the page the main
//! window last committed, whether the app's server runs, the quit and
//! question flags, the address the app was last loaded from and the
//! crashed one, whether the recovery screen is loading, and the window's
//! shell. It holds no Tauri type, so each rule is testable without a
//! window.

use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use url::Url;

use crate::permissions::page_allows;
use crate::shell::{LAUNCHER_PAGE, is_shell_page};
use crate::status::{Phase, Status};
use crate::suite::SuiteShell;
use crate::urls::NavPolicy;

/// The run's session, shared by the window's hooks, the status observer
/// and the commands.
pub struct Session {
    state: Mutex<State>,
    shell: OnceLock<Arc<dyn SuiteShell>>,
}

/// What the session's lock guards.
#[derive(Default)]
struct State {
    /// The main frame's last committed page, until the wrapper leaves it.
    top_page: Option<Url>,
    /// The address the app was last loaded from (upstream's `lastAppUrl`).
    last_app_url: Option<Url>,
    server_running: bool,
    quitting: bool,
    question_open: bool,
    /// The app address the window showed when its page crashed.
    crashed_app_url: Option<Url>,
    recovery_loading: bool,
}

impl Session {
    /// A session with no page, no server, no flag set and no shell.
    pub fn new() -> Arc<Session> {
        Arc::new(Session {
            state: Mutex::default(),
            shell: OnceLock::new(),
        })
    }

    /// Records `url` as the page the main frame has committed, and follows it
    /// in `server_running`: a commit on `nav`'s app origin means a server
    /// runs, as the suite's shared shinylive server says `server_ready` only
    /// once, and a commit of the launcher, where no app is open, means none
    /// does. `windows` says how the shell pages are addressed.
    pub fn page_committed(&self, url: &Url, nav: &NavPolicy, windows: bool) {
        let mut state = self.lock();
        state.top_page = Some(url.clone());
        if is_shell_page(url, LAUNCHER_PAGE, windows) {
            state.server_running = false;
        } else if on_app_origin(url, nav) {
            state.server_running = true;
        }
    }

    /// Forgets the committed page: the wrapper is leaving it for a shell
    /// page of its own, which has not committed yet.
    pub fn leave_page(&self) {
        self.lock().top_page = None;
    }

    /// The main frame's last committed page, unless the wrapper has left
    /// it.
    pub fn top_page(&self) -> Option<Url> {
        self.lock().top_page.clone()
    }

    /// Whether the window shows the app page: the last commit was on
    /// `nav`'s app origin. `about:blank` is not the app page.
    pub fn on_app_page(&self, nav: &NavPolicy) -> bool {
        self.lock()
            .top_page
            .as_ref()
            .is_some_and(|url| on_app_origin(url, nav))
    }

    /// Records `url` as the address the app was last loaded from.
    pub fn app_loaded(&self, url: &Url) {
        self.lock().last_app_url = Some(url.clone());
    }

    /// The address the app was last loaded from, which is not the page the
    /// window shows once the app has moved on.
    pub fn last_app_url(&self) -> Option<Url> {
        self.lock().last_app_url.clone()
    }

    /// Follows `s` in `server_running`, as upstream's status listener does: `server_ready` sets it, and `stopping_server`,
    /// `error` and `server_crashed` clear it.
    pub fn status_pushed(&self, s: &Status) {
        let running = match s.phase {
            Phase::ServerReady => true,
            Phase::StoppingServer | Phase::Error | Phase::ServerCrashed => false,
            _ => return,
        };
        self.lock().server_running = running;
    }

    /// Whether the app's server runs.
    pub fn server_running(&self) -> bool {
        self.lock().server_running
    }

    /// Begins the quit: `true` the first time, `false` once it has begun.
    pub fn begin_quitting(&self) -> bool {
        !std::mem::replace(&mut self.lock().quitting, true)
    }

    /// Ends a quit that did not come to its exit: the app stays open after
    /// all.
    pub fn end_quitting(&self) {
        self.lock().quitting = false;
    }

    /// Whether the quit has begun.
    pub fn quitting(&self) -> bool {
        self.lock().quitting
    }

    /// Opens the quit question: `true` when none was open, `false` while
    /// one is.
    pub fn open_question(&self) -> bool {
        !std::mem::replace(&mut self.lock().question_open, true)
    }

    /// Closes the quit question.
    pub fn close_question(&self) {
        self.lock().question_open = false;
    }

    /// Whether the quit question is open.
    pub fn question_open(&self) -> bool {
        self.lock().question_open
    }

    /// Records `url` as the app address the window showed when its page
    /// crashed.
    pub fn set_crashed_app_url(&self, url: Url) {
        self.lock().crashed_app_url = Some(url);
    }

    /// The crashed app address. Reading it leaves it set: it stays until
    /// Retry finds no server there, or a pick or Back clears it.
    pub fn crashed_app_url(&self) -> Option<Url> {
        self.lock().crashed_app_url.clone()
    }

    /// Forgets the crashed app address.
    pub fn clear_crashed_app_url(&self) {
        self.lock().crashed_app_url = None;
    }

    /// Sets whether the recovery screen is loading: from a window crash
    /// until a shell page has finished loading.
    pub fn set_recovery_loading(&self, loading: bool) {
        self.lock().recovery_loading = loading;
    }

    /// Whether the recovery screen is loading.
    pub fn recovery_loading(&self) -> bool {
        self.lock().recovery_loading
    }

    /// Gives the session the window's shell, which the crash and quit
    /// screens are shown through. The first shell attached stays.
    pub fn attach_shell(&self, shell: Arc<dyn SuiteShell>) {
        let _ = self.shell.set(shell);
    }

    /// The window's shell, once setup has attached it.
    pub fn shell(&self) -> Option<Arc<dyn SuiteShell>> {
        self.shell.get().cloned()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Whether `url` is on `nav`'s app origin; never while it has none. The
/// permission and download rules judge the recorded page the same way.
fn on_app_origin(url: &Url, nav: &NavPolicy) -> bool {
    page_allows(Some(url), nav.app_origin())
}

#[cfg(test)]
#[path = "unit_tests/session.rs"]
mod tests;
