//! The quit question: whether a close of the main
//! window asks it, its texts and buttons, and how its answer reads. Then
//! the quit after its Quit: the shutdown screen, the stop and
//! the exit, and the stops of every exit. It holds no Tauri
//! type, so each rule is testable without a window;
//! `app.rs` shows the dialog and hands the quit its parts.

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant};

use rfd::{MessageButtons, MessageDialogResult};
use tokio::runtime::Handle;
use tokio::sync::{Notify, watch};
use tokio::time::{sleep_until, timeout, timeout_at};

use crate::app::stop_limit_line;
use crate::backend::Backend;
use crate::config::{QUIT_ANSWER_ENV, QuitAnswer};
use crate::debug::{self, Level};
use crate::process::kill_registered_groups;
use crate::r_launch::Os;
use crate::session::Session;
use crate::status::{Phase, Status, StatusLog};
use crate::suite::Suite;

/// How long after the stop has ended the app exits.
pub const EXIT_DELAY: Duration = Duration::from_millis(700);

/// How long after the shutdown screen's navigation the stop starts when
/// the screen has not reported its load.
pub const STOP_START_LIMIT: Duration = Duration::from_secs(2);

/// The shutdown screen's `shutting_down` message when the app quits.
const CLOSING: &str = "Closing application...";

/// The button that quits.
const QUIT_LABEL: &str = "Quit";
/// The button that keeps the app open.
const CANCEL_LABEL: &str = "Cancel";

/// What a close of the main window does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseStep {
    /// The window closes, and the app quits as it does with no question.
    GoAhead,
    /// The close is held and the question asked; `install` when an R
    /// package install runs, which the question then names.
    Ask { install: bool },
    /// The close is held and nothing is asked: the question is open.
    Hold,
    /// The close is held and the window hides in the tray.
    Hide,
}

/// What the tray makes of a close.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayClose {
    /// No tray was built.
    None,
    /// A tray without `close_to_tray`: the close ends the app.
    Quit,
    /// A tray with `close_to_tray`.
    Hide,
}

/// What a close of the main window does: it goes ahead
/// while the app is quitting; it is held while the question is open, so a
/// second close asks nothing; it hides the window with `close_to_tray`; it
/// asks while an R package install runs, or while the app's server does and
/// there is no tray; otherwise, at the launcher, during a start, after an
/// error or a crash, it goes ahead with no question.
pub fn close_step(
    quitting: bool,
    question_open: bool,
    server_running: bool,
    installing: bool,
    tray: TrayClose,
) -> CloseStep {
    if quitting {
        CloseStep::GoAhead
    } else if question_open {
        CloseStep::Hold
    } else if tray == TrayClose::Hide {
        CloseStep::Hide
    } else if installing || (server_running && tray == TrayClose::None) {
        CloseStep::Ask {
            install: installing,
        }
    } else {
        CloseStep::GoAhead
    }
}

/// The question's title and description: `Close <app name>`,
/// and a description that names a running R package install when
/// `install`.
pub fn question(app_name: &str, install: bool) -> (String, String) {
    let description = if install {
        "Are you sure you want to quit? R packages are still being installed, \
         and quitting stops the install."
    } else {
        "Are you sure you want to quit?"
    };
    (format!("Close {app_name}"), description.to_owned())
}

/// The two buttons' labels in the order the dialog shows them: Cancel
/// first on macOS and Windows, where the first button is the default, and
/// Quit first on Linux, where the first label takes the OK slot, the only
/// answer Escape and the close button cannot give.
pub fn button_labels(os: Os) -> (&'static str, &'static str) {
    match os {
        Os::Mac | Os::Windows => (CANCEL_LABEL, QUIT_LABEL),
        Os::Linux => (QUIT_LABEL, CANCEL_LABEL),
    }
}

/// The dialog's buttons: [`button_labels`] as rfd's `OkCancelCustom`.
pub fn buttons(os: Os) -> MessageButtons {
    let (first, second) = button_labels(os);
    MessageButtons::OkCancelCustom(first.to_owned(), second.to_owned())
}

/// Whether the dialog's `result` is Quit. On macOS and Windows rfd
/// gives `Custom(<label>)` for either button, so only `Custom("Quit")`
/// quits. On Linux rfd's GTK dialog gives `Ok` for the OK slot, where Quit
/// is, and `Cancel` for the Cancel button, Escape and the close button, so
/// only `Ok` quits. Every other result keeps the app open.
pub fn quit_chosen(result: &MessageDialogResult, os: Os) -> bool {
    match os {
        Os::Mac | Os::Windows => {
            matches!(result, MessageDialogResult::Custom(label) if label == QUIT_LABEL)
        }
        Os::Linux => *result == MessageDialogResult::Ok,
    }
}

/// The debug line for an answer `SHINYTAURI_QUIT_ANSWER` gave.
pub fn quit_answer_line(answer: QuitAnswer) -> String {
    format!(
        "quit question answered from {QUIT_ANSWER_ENV}: {}",
        answer.as_str()
    )
}

/// What the quit question's answer does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnswerStep {
    /// The quit begins.
    Quit,
    /// Nothing: Cancel, or a Quit that comes once the app quits or exits.
    Nothing,
}

/// What the answer does: Quit, when `chosen`, quits unless the quit has
/// begun (`quitting`) or the exit has (`exiting`), as after Cmd+Q, a quit
/// signal or a second close while the question was open. Then the app
/// exits once and its servers stop once.
pub fn answer_step(chosen: bool, quitting: bool, exiting: bool) -> AnswerStep {
    if chosen && !quitting && !exiting {
        AnswerStep::Quit
    } else {
        AnswerStep::Nothing
    }
}

/// One quit's stop and exit: the stop, started once, runs as a task
/// on the runtime it was given, so it can be started from any thread, the
/// main thread included; the deadline is the Quit
/// answer plus `shutdown_timeout`. A stop that ends at the deadline or
/// later, which its limit cut short, does not count as finished.
pub struct QuitRun {
    deadline: Instant,
    rt: Handle,
    started: AtomicBool,
    finished: watch::Sender<bool>,
}

impl QuitRun {
    /// A run with no stop yet, whose stop runs on `rt`.
    pub fn new(deadline: Instant, rt: Handle) -> Arc<QuitRun> {
        Arc::new(QuitRun {
            deadline,
            rt,
            started: AtomicBool::new(false),
            finished: watch::Sender::new(false),
        })
    }

    /// When the app exits whatever the stop is doing.
    pub fn deadline(&self) -> Instant {
        self.deadline
    }

    /// Runs `stop` as a task on the run's runtime, unless a stop has
    /// started; gives whether it was started. A second stop is dropped
    /// unrun.
    pub fn start_stop(self: &Arc<Self>, stop: impl Future<Output = ()> + Send + 'static) -> bool {
        let first = self.claim_stop();
        if first {
            self.spawn_stop(stop);
        }
        first
    }

    /// Whether the stop has started.
    pub fn stop_started(&self) -> bool {
        self.started.load(SeqCst)
    }

    /// Whether the stop has ended before the deadline.
    pub fn stop_finished(&self) -> bool {
        *self.finished.borrow()
    }

    /// Waits until the stop has ended or the deadline has passed, and gives
    /// whether it ended first.
    pub async fn wait_finished(&self) -> bool {
        let mut finished = self.finished.subscribe();
        let ended = timeout_at(self.deadline.into(), finished.wait_for(|done| *done)).await;
        ended.is_ok_and(|seen| seen.is_ok())
    }

    /// Calls `exit` once: [`EXIT_DELAY`] after the stop has ended, or at the
    /// deadline, whichever comes first. A stop that never starts counts as one
    /// that has not ended.
    pub async fn exit_when_done(self: Arc<Self>, exit: impl FnOnce() + Send + 'static) {
        let at = if self.wait_finished().await {
            (Instant::now() + EXIT_DELAY).min(self.deadline)
        } else {
            self.deadline
        };
        sleep_until(at.into()).await;
        exit();
    }

    /// Takes the run's one stop: `true` the first time.
    fn claim_stop(&self) -> bool {
        !self.started.swap(true, SeqCst)
    }

    /// Runs `stop` on the runtime, and marks it finished when it ends
    /// before the deadline.
    fn spawn_stop(self: &Arc<Self>, stop: impl Future<Output = ()> + Send + 'static) {
        let run = Arc::clone(self);
        self.rt.spawn(async move {
            stop.await;
            if Instant::now() < run.deadline {
                run.finished.send_replace(true);
            }
        });
    }
}

/// The exit's wait after a quit: starts the stop with `start`, only
/// when the quit has not started one, then waits for it until the deadline.
/// `shutdown()` then kills the groups still registered.
pub async fn finish_after_quit<F: Future<Output = ()> + Send + 'static>(
    run: &Arc<QuitRun>,
    start: impl FnOnce() -> F,
) {
    if run.claim_stop() {
        run.spawn_stop(start());
    }
    run.wait_finished().await;
}

/// What a quit is run with. The shutdown screen is shown
/// through `session.shell()`.
pub struct QuitParts {
    pub session: Arc<Session>,
    /// A single app's server.
    pub backend: Option<Arc<Backend>>,
    /// A suite's controller.
    pub suite: Option<Arc<Suite>>,
    pub log: Arc<StatusLog>,
    pub shutdown_timeout: Duration,
    /// Whether an R package install runs, when the answer came.
    pub installing: bool,
    /// Where the stop and the exit run.
    pub rt: Handle,
}

impl QuitParts {
    /// Whether the quit has anything to stop: an R
    /// package install, a single app's running server, or a suite's
    /// running pick or shared shinylive server.
    pub fn runs_anything(&self) -> bool {
        self.installing
            || match &self.suite {
                Some(suite) => suite.runs_anything(),
                None => self.backend.is_some() && self.session.server_running(),
            }
    }
}

/// After the question's Quit. With nothing to stop, calls `exit` at once and
/// gives `None`. Otherwise it begins the quit, which the crash screens and the
/// window's close then read; marks the log and shows the shutdown screen, the
/// current pick's startup page in a suite, with `shutting_down`; and runs two
/// tasks on `parts.rt`. One waits for `shown`, which the screen's finished
/// load notifies, or for [`STOP_START_LIMIT`], then starts the stop
/// ([`stop_until`]). The other calls `exit` as [`QuitRun::exit_when_done`]
/// says, from the start, so the deadline holds even when the stop has not
/// started. Gives the run, for the exit's `shutdown()`.
pub fn run_quit(
    parts: QuitParts,
    shown: Arc<Notify>,
    exit: impl FnOnce() + Send + 'static,
) -> Option<Arc<QuitRun>> {
    if !parts.runs_anything() {
        exit();
        return None;
    }
    let QuitParts {
        session,
        backend,
        suite,
        log,
        shutdown_timeout,
        rt,
        ..
    } = parts;
    session.begin_quitting();
    let run = QuitRun::new(Instant::now() + shutdown_timeout, rt.clone());
    rt.spawn(Arc::clone(&run).exit_when_done(exit));
    show_shutdown(&session, suite.as_deref(), &log, CLOSING);
    let stopper = Arc::clone(&run);
    rt.spawn(async move {
        screen_shown(&shown).await;
        let deadline = stopper.deadline();
        stopper.start_stop(stop_until(deadline, backend, suite, log));
    });
    Some(run)
}

/// Marks the log and shows the shutdown screen, the current pick's startup
/// page in a suite, with `shutting_down` and `message`.
pub fn show_shutdown(
    session: &Session,
    suite: Option<&Suite>,
    log: &Arc<StatusLog>,
    message: &str,
) {
    log.mark_shell_load();
    if let Some(shell) = session.shell() {
        let pick = suite.and_then(Suite::current);
        if let Err(e) = shell.show_screen(pick.as_deref()) {
            debug::log(Level::Error, &format!("Could not show the shell page: {e}"));
        }
    }
    log.push(Status::new(Phase::ShuttingDown, message));
}

/// Waits for `shown`, which the shutdown screen's finished load notifies, or
/// for [`STOP_START_LIMIT`].
pub async fn screen_shown(shown: &Notify) {
    let _ = timeout(STOP_START_LIMIT, shown.notified()).await;
}

/// The stop: [`stop_servers`] with the time left until `deadline` as its
/// limit, so the whole quit stays within one `shutdown_timeout`.
pub async fn stop_until(
    deadline: Instant,
    backend: Option<Arc<Backend>>,
    suite: Option<Arc<Suite>>,
    log: Arc<StatusLog>,
) {
    let limit = deadline.saturating_duration_since(Instant::now());
    stop_servers(backend.as_deref(), suite.as_deref(), &log, limit).await;
}

/// Stops `backend`, when there is one, or everything `suite` runs, waiting up to `limit`. Then kills every process group still
/// registered: the one a stop that ran out of time leaves, or one that an
/// overlapping stop returned without waiting for. So no R outlives the exit
/// that follows.
pub async fn stop_servers(
    backend: Option<&Backend>,
    suite: Option<&Suite>,
    log: &Arc<StatusLog>,
    limit: Duration,
) {
    if let Some(backend) = backend
        && timeout(limit, backend.stop(log)).await.is_err()
    {
        debug::log(Level::Warn, &stop_limit_line(limit));
    }
    if let Some(suite) = suite {
        suite.stop_all(limit).await;
    }
    kill_registered_groups();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;

    use crate::backend::shinylive::Shinylive;
    use crate::status::Status;

    const BOTH: [bool; 2] = [false, true];

    /// The close goes ahead while quitting, holds while the
    /// question is open, and asks while a server runs or an install does.
    #[test]
    fn close_steps() {
        let close_step = |quitting, open, running, installing| {
            close_step(quitting, open, running, installing, TrayClose::None)
        };
        for open in BOTH {
            for running in BOTH {
                for installing in BOTH {
                    assert_eq!(
                        close_step(true, open, running, installing),
                        CloseStep::GoAhead
                    );
                    assert_eq!(
                        close_step(false, true, running, installing),
                        CloseStep::Hold
                    );
                }
            }
        }
        assert_eq!(
            close_step(false, false, true, false),
            CloseStep::Ask { install: false }
        );
        for running in BOTH {
            assert_eq!(
                close_step(false, false, running, true),
                CloseStep::Ask { install: true }
            );
        }
        assert_eq!(close_step(false, false, false, false), CloseStep::GoAhead);
    }

    /// With a tray a running server never asks, and an R install
    /// still does where the close would end the app.
    #[test]
    fn close_step_with_a_tray() {
        let install = CloseStep::Ask { install: true };
        for running in BOTH {
            let close = |installing, tray| close_step(false, false, running, installing, tray);
            assert_eq!(close(false, TrayClose::Quit), CloseStep::GoAhead);
            assert_eq!(close(true, TrayClose::Quit), install);
            assert_eq!(close(false, TrayClose::Hide), CloseStep::Hide);
            assert_eq!(close(true, TrayClose::Hide), CloseStep::Hide);
            for installing in BOTH {
                for tray in [TrayClose::None, TrayClose::Quit, TrayClose::Hide] {
                    assert_eq!(
                        close_step(true, false, running, installing, tray),
                        CloseStep::GoAhead
                    );
                    assert_eq!(
                        close_step(false, true, running, installing, tray),
                        CloseStep::Hold
                    );
                }
            }
        }
    }

    /// Where no tray was built, a close asks as it does
    /// with no tray set, and hides nothing.
    #[test]
    fn no_tray_means_no_hiding() {
        assert_eq!(
            close_step(false, false, true, false, TrayClose::None),
            CloseStep::Ask { install: false }
        );
        for quitting in BOTH {
            for open in BOTH {
                for running in BOTH {
                    for installing in BOTH {
                        let step = close_step(quitting, open, running, installing, TrayClose::None);
                        assert_ne!(step, CloseStep::Hide);
                    }
                }
            }
        }
    }

    /// Every result the button does not give keeps the app, Escape and
    /// a closed dialog included.
    #[test]
    fn quit_needs_the_quit_button() {
        let custom = |label: &str| MessageDialogResult::Custom(label.to_owned());
        for os in [Os::Mac, Os::Windows] {
            assert!(quit_chosen(&custom("Quit"), os), "{os:?}");
            for kept in [
                custom("Cancel"),
                MessageDialogResult::Cancel,
                MessageDialogResult::Ok,
                MessageDialogResult::Yes,
                MessageDialogResult::No,
            ] {
                assert!(!quit_chosen(&kept, os), "{os:?} {kept}");
            }
        }
        assert!(quit_chosen(&MessageDialogResult::Ok, Os::Linux));
        for kept in [
            MessageDialogResult::Cancel,
            custom("Quit"),
            custom("Cancel"),
            MessageDialogResult::Yes,
            MessageDialogResult::No,
        ] {
            assert!(!quit_chosen(&kept, Os::Linux), "{kept}");
        }
    }

    /// Cancel comes first, and is the default, on macOS and Windows;
    /// Quit takes the OK slot on Linux.
    #[test]
    fn cancel_comes_first_on_mac_and_windows() {
        assert_eq!(button_labels(Os::Mac), ("Cancel", "Quit"));
        assert_eq!(button_labels(Os::Windows), ("Cancel", "Quit"));
        assert_eq!(button_labels(Os::Linux), ("Quit", "Cancel"));
        assert!(matches!(
            buttons(Os::Mac),
            MessageButtons::OkCancelCustom(a, b) if a == "Cancel" && b == "Quit"
        ));
        assert!(matches!(
            buttons(Os::Linux),
            MessageButtons::OkCancelCustom(a, b) if a == "Quit" && b == "Cancel"
        ));
    }

    /// The title names the app, and an install is named.
    #[test]
    fn the_question_texts() {
        assert_eq!(
            question("Zoë's Dash", false),
            (
                "Close Zoë's Dash".to_owned(),
                "Are you sure you want to quit?".to_owned()
            )
        );
        assert_eq!(
            question("Zoë's Dash", true),
            (
                "Close Zoë's Dash".to_owned(),
                "Are you sure you want to quit? R packages are still being installed, \
                 and quitting stops the install."
                    .to_owned()
            )
        );
    }

    /// When each call of an `exit` closure came, oldest first.
    #[derive(Clone, Default)]
    struct Exits(Arc<Mutex<Vec<Instant>>>);

    impl Exits {
        /// An `exit` closure that records its call.
        fn exit(&self) -> impl FnOnce() + Send + 'static {
            let calls = Arc::clone(&self.0);
            move || calls.lock().unwrap().push(Instant::now())
        }

        fn calls(&self) -> Vec<Instant> {
            self.0.lock().unwrap().clone()
        }
    }

    /// The exit comes once, 700 ms after the stop has ended.
    #[tokio::test]
    async fn the_exit_follows_the_stop_by_700_ms() {
        let began = Instant::now();
        let run = QuitRun::new(began + Duration::from_secs(5), Handle::current());
        assert!(run.start_stop(tokio::time::sleep(Duration::from_millis(100))));
        let exits = Exits::default();

        Arc::clone(&run).exit_when_done(exits.exit()).await;

        let calls = exits.calls();
        assert_eq!(calls.len(), 1);
        let after = calls[0] - began;
        assert!(after >= Duration::from_millis(800), "{after:?}");
        assert!(after < Duration::from_millis(1300), "{after:?}");
        assert!(run.stop_finished());
    }

    /// One stop per quit; a second one is dropped unrun.
    #[tokio::test]
    async fn the_stop_starts_once() {
        let run = QuitRun::new(Instant::now() + Duration::from_secs(5), Handle::current());
        assert!(!run.stop_started());
        assert!(run.start_stop(async {}));
        assert!(run.stop_started());
        let second = Arc::new(AtomicBool::new(false));
        let ran = Arc::clone(&second);

        assert!(!run.start_stop(async move { ran.store(true, SeqCst) }));

        assert!(run.wait_finished().await);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!second.load(SeqCst));
    }

    /// The exit's `shutdown()` starts a stop only when the quit has
    /// not started one.
    #[tokio::test]
    async fn shutdown_after_a_quit_starts_no_second_stop() {
        let calls = AtomicUsize::new(0);
        let count = || {
            calls.fetch_add(1, SeqCst);
            async {}
        };
        let run = QuitRun::new(Instant::now() + Duration::from_secs(5), Handle::current());
        assert!(run.start_stop(async {}));
        finish_after_quit(&run, count).await;
        assert_eq!(calls.load(SeqCst), 0);
        assert!(run.stop_finished());

        let run = QuitRun::new(Instant::now() + Duration::from_secs(5), Handle::current());
        finish_after_quit(&run, count).await;
        assert_eq!(calls.load(SeqCst), 1);
        assert!(run.stop_started());
        assert!(run.stop_finished());
        assert!(!run.start_stop(async {}));
    }

    /// A Quit answered once the quit or the exit has begun,
    /// as after Cmd+Q, a quit signal or a second close, does nothing.
    #[test]
    fn an_answer_after_the_exit_began_does_nothing() {
        assert_eq!(answer_step(true, false, true), AnswerStep::Nothing);
        assert_eq!(answer_step(true, true, false), AnswerStep::Nothing);
        assert_eq!(answer_step(false, false, false), AnswerStep::Nothing);
        assert_eq!(answer_step(true, false, false), AnswerStep::Quit);
    }

    /// The parts of a single app's quit with `backend`, a fresh session and
    /// a fresh log.
    fn single_parts(backend: Option<Arc<Backend>>, installing: bool) -> QuitParts {
        QuitParts {
            session: Session::new(),
            backend,
            suite: None,
            log: StatusLog::new(),
            shutdown_timeout: Duration::from_secs(5),
            installing,
            rt: Handle::current(),
        }
    }

    /// With nothing to stop the exit comes at once, with no
    /// screen and no status.
    #[tokio::test]
    async fn nothing_to_stop_exits_at_once() {
        let parts = single_parts(None, false);
        let log = Arc::clone(&parts.log);
        let exits = Exits::default();
        let began = Instant::now();

        let run = run_quit(parts, Arc::new(Notify::new()), exits.exit());

        assert!(run.is_none());
        let calls = exits.calls();
        assert_eq!(calls.len(), 1);
        assert!(calls[0] - began < Duration::from_millis(100));
        let pushed = log.next(None, Duration::ZERO).await.items;
        assert!(
            pushed.iter().all(|s| s.phase != Phase::ShuttingDown),
            "{pushed:?}"
        );
    }

    /// The shutdown screen starts with its message, on a log that the screen
    /// reads from there.
    #[tokio::test(start_paused = true)]
    async fn the_shutdown_screen_gets_its_message() {
        let log = StatusLog::new();
        log.push(Status::bare(Phase::ServerReady));
        show_shutdown(&Session::new(), None, &log, "Installing the update...");
        let pushed = log.next(None, Duration::ZERO).await.items;
        assert_eq!(
            pushed,
            [Status::new(Phase::ShuttingDown, "Installing the update...")]
        );

        let shown = Notify::new();
        let began = tokio::time::Instant::now();
        screen_shown(&shown).await;
        assert_eq!(began.elapsed(), STOP_START_LIMIT);
        shown.notify_one();
        screen_shown(&shown).await;
        assert_eq!(began.elapsed(), STOP_START_LIMIT);
    }

    /// A single app has something to stop while its
    /// server runs or an install does.
    #[tokio::test]
    async fn a_single_app_stops_its_server_or_its_install() {
        let site = tempfile::tempdir().expect("a temporary folder");
        let backend = Arc::new(Backend::Shinylive(Shinylive::new(site.path().to_owned())));
        let parts = single_parts(Some(backend), false);
        assert!(!parts.runs_anything());
        parts
            .session
            .status_pushed(&Status::bare(Phase::ServerReady));
        assert!(parts.runs_anything());
        parts
            .session
            .status_pushed(&Status::bare(Phase::StoppingServer));
        assert!(!parts.runs_anything());
        assert!(single_parts(None, true).runs_anything());
    }

    /// The stop runs on the runtime it is given, from a
    /// thread outside any runtime, as the main thread is.
    #[test]
    fn start_stop_works_from_outside_a_runtime() {
        let rt = tauri::async_runtime::handle().inner().clone();
        let run = QuitRun::new(Instant::now() + Duration::from_secs(1), rt);

        assert!(run.start_stop(async {}));

        let limit = Instant::now() + Duration::from_secs(1);
        while !run.stop_finished() {
            assert!(Instant::now() < limit, "the stop never finished");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The debug line.
    #[test]
    fn the_answer_line() {
        assert_eq!(
            quit_answer_line(QuitAnswer::Quit),
            "quit question answered from SHINYTAURI_QUIT_ANSWER: quit"
        );
        assert_eq!(
            quit_answer_line(QuitAnswer::Cancel),
            "quit question answered from SHINYTAURI_QUIT_ANSWER: cancel"
        );
    }
}
