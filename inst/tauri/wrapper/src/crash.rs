//! The crash screens. A server that ends after the app
//! page shows, whatever its exit code, brings up the lifecycle page, which
//! shows "Application crashed" with Retry and Quit. The window's own page
//! process ending brings it up with "The window stopped unexpectedly", and
//! Retry then brings back the crashed app page while its server answers.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::Duration;

use url::Url;

use crate::debug::{self, Level};
use crate::logfile;
use crate::readiness::{Readiness, wait_for_server};
use crate::session::Session;
use crate::status::{Phase, Status, StatusLog, StatusObserver};
use crate::suite::{Suite, SuiteShell};
use crate::urls::NavPolicy;

/// The reason the log gives for a window crash when the system names none,
/// as macOS does.
pub const UNKNOWN_REASON: &str = "unknown";

/// Electron's reason for a page process that ended normally, which shows
/// no screen.
pub const CLEAN_EXIT: &str = "clean-exit";

/// The ERROR when a crash comes while the recovery screen itself loads.
pub const RECOVERY_NOT_SHOWN: &str = "[renderer] The recovery screen could not be shown";

/// The second ERROR when WebView2's browser process ends.
pub const CANNOT_RECOVER: &str = "The window cannot be recovered; quitting";

/// The reason a WebView2 browser process's end is logged with.
pub const BROWSER_GONE: &str = "browser-process-exited";

/// How long Retry waits for the crashed page's server to answer.
pub const RETRY_WAIT: Duration = Duration::from_millis(2000);

/// The pause between Retry's attempts.
pub const RETRY_INTERVAL: Duration = Duration::from_millis(200);

/// Whether a status of `phase` brings up the crash screen: a
/// `server_crashed` while the window shows the app page, unless the app is
/// quitting.
pub fn server_crash_due(phase: Phase, on_app_page: bool, quitting: bool) -> bool {
    phase == Phase::ServerCrashed && on_app_page && !quitting
}

/// Shows the crash screen for `status` through `shell`: marks
/// the log, so the screen replays nothing older; loads the startup page of
/// the pick `pick`, or the lifecycle page with none; then pushes `status`
/// with no file line: a `server_crashed` again, so the file keeps its one
/// line, as upstream's, or the window's `window_crashed`, which
/// upstream sends to the page alone. The status is pushed even
/// when the page could not be loaded, so the next shell page still has it.
/// Gives the navigation's error.
pub fn show_crash_screen(
    shell: &dyn SuiteShell,
    log: &StatusLog,
    pick: Option<&str>,
    status: Status,
) -> Result<(), String> {
    log.mark_shell_load();
    let shown = shell.show_screen(pick);
    log.replay(status);
    shown
}

/// The observer `app::run` sets on the run's log before the backend starts. It follows every status in `server_running`. When
/// [`server_crash_due`] holds, it leaves the app page, so that its own
/// replay of the status does not bring the screen up again, and shows the
/// crash screen through the session's shell, as the startup page of the
/// suite's current pick when there is one.
///
/// The check and the leave are made under `nav`'s lock, which the window
/// holds while it records a commit, so a crash is handled once. The screen
/// itself comes in a thread of its own: the backend that pushed holds its
/// lock, which a thread holding the suite's state lock, the lock
/// [`Suite::current`] takes, may be waiting for ([`StatusObserver`]). That
/// thread shows nothing once the app has begun quitting, or once the app
/// origin has changed, as it does at Back, a pick or Retry. A screen that
/// cannot be loaded is logged as any shell page that cannot be shown is.
pub fn crash_observer(
    session: Arc<Session>,
    log: Weak<StatusLog>,
    nav: Arc<Mutex<NavPolicy>>,
    suite: Option<Arc<Suite>>,
) -> StatusObserver {
    Arc::new(move |status: &Status| {
        session.status_pushed(status);
        let origin = {
            let nav = lock(&nav);
            let due = server_crash_due(status.phase, session.on_app_page(&nav), session.quitting());
            if !due {
                return;
            }
            session.leave_page();
            nav.app_origin().map(str::to_owned)
        };
        let (session, log, nav, suite) = (
            Arc::clone(&session),
            log.clone(),
            Arc::clone(&nav),
            suite.clone(),
        );
        let status = status.clone();
        thread::spawn(move || {
            // Read before the origin, which Back clears under the same
            // state lock: a pick read after Back sees no origin.
            let pick = suite.as_deref().and_then(Suite::current);
            if session.quitting() || lock(&nav).app_origin() != origin.as_deref() {
                return;
            }
            let (Some(shell), Some(log)) = (session.shell(), log.upgrade()) else {
                return;
            };
            if let Err(e) = show_crash_screen(shell.as_ref(), &log, pick.as_deref(), status) {
                debug::log(Level::Error, &format!("Could not show the shell page: {e}"));
            }
        });
    })
}

/// Whether a window crash for `reason` brings up the recovery screen, as
/// upstream's `shouldShowWindowCrash`: not while the app
/// quits, not while the recovery screen itself loads, and not for a page
/// process that ended normally.
pub fn should_show_window_crash(reason: &str, quitting: bool, recovery_loading: bool) -> bool {
    !quitting && !recovery_loading && reason != CLEAN_EXIT
}

/// Electron's word for WebKitGTK's `WebKitWebProcessTerminationReason`
/// (`webkit2gtk-sys-3.1.0/src/lib.rs:297-299`): `crashed`, `oom`,
/// `killed`, and `abnormal-exit` for any other.
pub fn linux_reason(raw: i32) -> &'static str {
    match raw {
        0 => "crashed",
        1 => "oom",
        2 => "killed",
        _ => "abnormal-exit",
    }
}

/// Electron's word for WebView2's `COREWEBVIEW2_PROCESS_FAILED_REASON`
/// (`webview2-com-sys-0.39.1/src/bindings.rs:722-735`):
/// `crashed`, `oom`, `killed`, `launch-failed`, and `abnormal-exit` for
/// any other, `UNEXPECTED` and `PROFILE_DELETED` among them.
pub fn windows_reason(raw: i32) -> &'static str {
    match raw {
        3 => "crashed",
        5 => "oom",
        2 => "killed",
        4 => "launch-failed",
        _ => "abnormal-exit",
    }
}

/// What a WebView2 `ProcessFailed` event means for the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowsFailure {
    /// The page's render process ended: the window crashed.
    Renderer,
    /// A helper process ended, named as its kind: WARN only.
    Helper(&'static str),
    /// The browser process ended: the window cannot come back.
    Browser,
    /// The page stopped answering, which upstream does not watch.
    Ignored,
}

/// What WebView2's `COREWEBVIEW2_PROCESS_FAILED_KIND` `kind` means (`webview2-com-sys-0.39.1/src/bindings.rs:703-721`). A
/// helper is named as its kind in lower case with `-` for `_`, and an
/// unlisted kind as an unknown process.
pub fn windows_failure(kind: i32) -> WindowsFailure {
    match kind {
        0 => WindowsFailure::Browser,
        1 => WindowsFailure::Renderer,
        2 => WindowsFailure::Ignored,
        3 => WindowsFailure::Helper("frame-render-process-exited"),
        4 => WindowsFailure::Helper("utility-process-exited"),
        5 => WindowsFailure::Helper("sandbox-helper-process-exited"),
        6 => WindowsFailure::Helper("gpu-process-exited"),
        7 => WindowsFailure::Helper("ppapi-plugin-process-exited"),
        8 => WindowsFailure::Helper("ppapi-broker-process-exited"),
        _ => WindowsFailure::Helper("unknown-process-exited"),
    }
}

/// The ERROR for a page process that has gone.
pub fn gone_line(reason: &str) -> String {
    format!("[renderer] process gone: {reason}")
}

/// The WARN for a recovery screen that could not be loaded, its error escaped to one line.
pub fn recovery_failed_line(error: &str) -> String {
    format!(
        "[renderer] Could not load the recovery screen: {}",
        logfile::escape_controls(error)
    )
}

/// The WARN for a WebView2 helper process of kind `kind` that ended.
pub fn helper_line(kind: &str) -> String {
    format!("[renderer] A helper process of the web view ended: {kind}")
}

/// The window's page process has ended for `reason`, or for a reason the
/// system does not give, as on macOS. Logs ERROR
/// `[renderer] process gone: <reason>`. Unless [`should_show_window_crash`]
/// says not to, it then:
/// - records the crashed app address, the address the app was last loaded
///   from, when the window showed the app page; a crash elsewhere, such as
///   on the error screen, keeps the address it has;
/// - forgets the window's page, which is gone;
/// - marks the recovery screen as loading, until a shell page finishes;
/// - shows the startup page of the pick `pick`, or the lifecycle page with
///   none, with `window_crashed` (message `Reason: <reason>`, none without
///   a reason) as its one status ([`show_crash_screen`]).
///
/// A screen that cannot be loaded gives WARN [`recovery_failed_line`]. A
/// crash while the recovery screen loads gives ERROR
/// [`RECOVERY_NOT_SHOWN`] and leaves the window as it is.
pub fn window_crashed(
    session: &Session,
    log: &StatusLog,
    nav: &Mutex<NavPolicy>,
    pick: Option<&str>,
    reason: Option<&str>,
) {
    let named = reason.unwrap_or(UNKNOWN_REASON);
    debug::log(Level::Error, &gone_line(named));
    let loading = session.recovery_loading();
    if !should_show_window_crash(named, session.quitting(), loading) {
        if loading {
            debug::log(Level::Error, RECOVERY_NOT_SHOWN);
        }
        return;
    }
    let Some(shell) = session.shell() else {
        return;
    };
    {
        let nav = lock(nav);
        if session.on_app_page(&nav)
            && let Some(url) = session.last_app_url()
        {
            session.set_crashed_app_url(url);
        }
        session.leave_page();
    }
    session.set_recovery_loading(true);
    let status = match reason {
        Some(reason) => Status::new(Phase::WindowCrashed, format!("Reason: {reason}")),
        None => Status::bare(Phase::WindowCrashed),
    };
    if let Err(e) = show_crash_screen(shell.as_ref(), log, pick, status) {
        debug::log(Level::Warn, &recovery_failed_line(&e));
    }
}

/// What Retry does after a window crash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetryStep {
    /// The crashed page's server answers: load that page again.
    LoadCrashed,
    /// It does not: start again as Retry does with no crash.
    Restart,
    /// The app is quitting: nothing more.
    Nothing,
}

/// The step after Retry's wait for the crashed page's server ended as
/// `ready`.
pub fn retry_step(ready: Readiness, quitting: bool) -> RetryStep {
    match ready {
        _ if quitting => RetryStep::Nothing,
        Readiness::Ready => RetryStep::LoadCrashed,
        Readiness::TimedOut => RetryStep::Restart,
        Readiness::Canceled => RetryStep::Nothing,
    }
}

/// Waits up to [`RETRY_WAIT`] for the server of the crashed page `url` to
/// answer the readiness path, never `/`, which would run the app's UI on
/// each attempt. A quit ends the wait.
pub async fn check_crashed(url: &Url, quitting: impl Fn() -> bool) -> RetryStep {
    let ready = match url.port_or_known_default() {
        Some(port) => wait_for_server(port, RETRY_WAIT, RETRY_INTERVAL, &quitting).await,
        None => Readiness::TimedOut,
    };
    retry_step(ready, quitting())
}

/// Retry after a window crash: `None` when no crashed
/// address is recorded; otherwise [`check_crashed`] on it, with the address.
/// The address stays while its server answers, so a second click finds the
/// server too, and is forgotten before a restart.
pub async fn retry_crashed(
    session: &Session,
    quitting: impl Fn() -> bool,
) -> Option<(RetryStep, Url)> {
    let url = session.crashed_app_url()?;
    let step = check_crashed(&url, quitting).await;
    if step == RetryStep::Restart {
        session.clear_crashed_app_url();
    }
    Some((step, url))
}

fn lock(nav: &Mutex<NavPolicy>) -> MutexGuard<'_, NavPolicy> {
    nav.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
#[path = "unit_tests/crash.rs"]
mod tests;
