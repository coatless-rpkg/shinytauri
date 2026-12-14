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
mod tests {
    use super::*;
    use crate::shell::LIFECYCLE_PAGE;
    use crate::urls::shell_page_url;

    fn url(text: &str) -> Url {
        Url::parse(text).expect("a URL")
    }

    /// A suite's navigation rules, whose app origin is
    /// `http://127.0.0.1:3838`.
    fn nav_on_3838() -> NavPolicy {
        let shell_urls = vec![
            shell_page_url(LIFECYCLE_PAGE, false),
            shell_page_url(LAUNCHER_PAGE, false),
        ];
        let mut nav = NavPolicy::new(shell_urls, true);
        nav.set_app_origin(Some("http://127.0.0.1:3838".to_owned()));
        nav
    }

    /// `server_running` follows the statuses as upstream's
    /// listener does, and the page commits.
    #[test]
    fn the_server_runs_from_ready_until_a_stop_error_or_crash() {
        for phase in [Phase::StoppingServer, Phase::Error, Phase::ServerCrashed] {
            let session = Session::new();
            assert!(!session.server_running());
            session.status_pushed(&Status::bare(Phase::ServerReady));
            assert!(session.server_running(), "{phase:?}");
            session.status_pushed(&Status::bare(Phase::StartingServer));
            assert!(session.server_running(), "{phase:?}");
            session.status_pushed(&Status::bare(phase));
            assert!(!session.server_running(), "{phase:?}");
        }

        let nav = nav_on_3838();
        let session = Session::new();
        session.page_committed(&url("http://127.0.0.1:3838/"), &nav, false);
        assert!(session.server_running());
        session.page_committed(&shell_page_url(LIFECYCLE_PAGE, false), &nav, false);
        assert!(session.server_running());
        session.page_committed(&shell_page_url(LAUNCHER_PAGE, false), &nav, false);
        assert!(!session.server_running());
    }

    /// The window shows the app page while its last main-frame commit
    /// is on the current app origin.
    #[test]
    fn the_app_page_is_the_last_commit_on_the_app_origin() {
        let nav = nav_on_3838();
        let app = url("http://127.0.0.1:3838/");
        let session = Session::new();
        assert!(!session.on_app_page(&nav));

        session.page_committed(&app, &nav, false);
        assert!(session.on_app_page(&nav));
        assert_eq!(session.top_page(), Some(app.clone()));

        for other in [
            url("about:blank"),
            shell_page_url(LIFECYCLE_PAGE, false),
            url("http://127.0.0.1:4000/"),
        ] {
            session.page_committed(&app, &nav, false);
            session.page_committed(&other, &nav, false);
            assert!(!session.on_app_page(&nav), "{other}");
        }

        session.page_committed(&app, &nav, false);
        session.leave_page();
        assert!(!session.on_app_page(&nav));
        assert_eq!(session.top_page(), None);

        // Back clears the app origin.
        session.page_committed(&app, &nav, false);
        let mut back = nav.clone();
        back.set_app_origin(None);
        assert!(!session.on_app_page(&back));
    }

    #[test]
    fn the_quit_and_question_flags_hold_once() {
        let session = Session::new();
        assert!(!session.quitting());
        assert!(session.begin_quitting());
        assert!(!session.begin_quitting());
        assert!(session.quitting());
        session.end_quitting();
        assert!(!session.quitting());
        assert!(session.begin_quitting(), "a later quit begins again");

        assert!(session.open_question());
        assert!(!session.open_question());
        session.close_question();
        assert!(session.open_question());
    }

    /// The question reads open from its opening until it is closed.
    #[test]
    fn the_question_is_open_until_closed() {
        let session = Session::new();
        assert!(!session.question_open());
        session.open_question();
        assert!(session.question_open());
        session.close_question();
        assert!(!session.question_open());
    }

    /// The crashed address stays until it is cleared, and the address
    /// the app was last loaded from is not the page the window shows.
    #[test]
    fn the_crashed_address_stays_until_cleared() {
        let session = Session::new();
        let app = url("http://127.0.0.1:3838/");
        session.set_crashed_app_url(app.clone());
        assert_eq!(session.crashed_app_url(), Some(app.clone()));
        assert_eq!(session.crashed_app_url(), Some(app.clone()));
        session.clear_crashed_app_url();
        assert_eq!(session.crashed_app_url(), None);

        session.app_loaded(&app);
        session.page_committed(&url("http://127.0.0.1:3838/x"), &nav_on_3838(), false);
        assert_eq!(session.last_app_url(), Some(app));
    }
}
