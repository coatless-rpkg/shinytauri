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
#[path = "unit_tests/quit.rs"]
mod tests;
