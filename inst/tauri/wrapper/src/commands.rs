//! The two commands the shell pages call: `lifecycle_next`, the long
//! poll for statuses, and `lifecycle_action`, the pages' buttons, whose
//! prompt answers go to the backend and whose picks, Back and Retry go
//! to a suite's controller. After a window crash, Retry first tries
//! the crashed app page. And the one the Resource Usage page calls:
//! `usage_next`, the long poll for readings.

use std::sync::Arc;
use std::time::{Duration, Instant};

use tauri::{Manager, State, Webview, Wry};
use url::Url;

use crate::app::{self, AppState};
use crate::backend::{self, Backend};
use crate::crash::{RetryStep, retry_crashed};
use crate::debug::{self, Level};
use crate::prompt::{Delivery, Source};
use crate::shell::{self, LAUNCHER_PAGE, LIFECYCLE_PAGE, MAIN_LABEL};
use crate::status::{Batch, LONG_POLL, Phase, Status};
use crate::suite::{Sender, Suite};
use crate::urls::{is_trusted_sender, shorten_for_log};
use crate::usage_window::{self, Readings};

/// A button on a shell page; it lives with the prompt code.
pub use crate::prompt::LifecycleAction;

/// The answer to a call from a page that may not make it.
pub const NOT_ALLOWED: &str = "not allowed";

/// The statuses after `after`, or the replay when it is `None`; waits up to
/// [`LONG_POLL`] for one.
#[tauri::command]
pub async fn lifecycle_next(
    webview: Webview,
    state: State<'_, AppState>,
    after: Option<u64>,
) -> Result<Batch, String> {
    let url = trusted_sender(&webview, &state)?;
    let began = Instant::now();
    let batch = state.log.next(after, LONG_POLL).await;
    debug::debug(&ipc_line(after, &batch, began.elapsed(), url.as_str()));
    Ok(batch)
}

/// Acts on a button. A failure writes ERROR `IPC action failed: <msg>`,
/// pushes `error` `Internal error handling action: <msg>` and is returned too.
#[tauri::command]
pub async fn lifecycle_action(
    webview: Webview,
    state: State<'_, AppState>,
    action: LifecycleAction,
) -> Result<(), String> {
    let url = trusted_sender(&webview, &state)?;
    // The servers stay stopped while an update installs.
    if state.install_gate.closed() && action != LifecycleAction::Quit {
        return Ok(());
    }
    act(&webview, &state, &url, action).inspect_err(|msg| action_failed(&state, msg))
}

/// The newest reading after `after`, or the newest of all when it is `None`;
/// waits up to [`LONG_POLL`] for one. Only the Resource Usage
/// window's own page gets an answer.
#[tauri::command]
pub async fn usage_next(
    webview: Webview,
    state: State<'_, AppState>,
    after: Option<u64>,
) -> Result<Readings, String> {
    let url = webview.url().ok();
    let allowed = |url: &Url| may_read_usage(webview.label(), url, cfg!(windows));
    if !url.as_ref().is_some_and(allowed) {
        shell::warn_and_debug(&ignored_line(url.as_ref()));
        return Err(NOT_ALLOWED.to_string());
    }
    Ok(state.usage.next(after).await)
}

/// Whether the page at `url` in the window `label` may ask for readings: the
/// Resource Usage window's own page, query and fragment aside.
fn may_read_usage(label: &str, url: &Url, windows: bool) -> bool {
    label == usage_window::LABEL && shell::is_shell_page(url, usage_window::PAGE, windows)
}

/// Reports an action that failed with `msg`: ERROR `IPC action failed:
/// <msg>`, and `error` `Internal error handling action: <msg>` pushed.
fn action_failed(state: &AppState, msg: &str) {
    debug::log(Level::Error, &action_failed_line(msg));
    state.log.push(Status::new(
        Phase::Error,
        format!("Internal error handling action: {msg}"),
    ));
}

/// The WARN line for a control action from a page that may not send one,
/// its address cut.
pub fn ignored_line(from: Option<&Url>) -> String {
    match from {
        Some(url) => format!(
            "Ignored a control action from {}",
            shorten_for_log(url.as_str())
        ),
        None => "Ignored a control action from an unknown page".to_owned(),
    }
}

/// The ERROR line for an action that failed.
pub fn action_failed_line(msg: &str) -> String {
    format!("IPC action failed: {msg}")
}

/// The debug line for one `lifecycle_next` reply, such as `ipc lifecycle_next
/// after=null seq=3 items=2 waited=12ms phases=finding_runtime,error from
/// tauri://localhost/lifecycle.html`.
pub fn ipc_line(after: Option<u64>, batch: &Batch, waited: Duration, url: &str) -> String {
    let after = after.map_or_else(|| "null".to_string(), |a| a.to_string());
    let phases: Vec<&str> = batch.items.iter().map(|s| s.phase.as_str()).collect();
    format!(
        "ipc lifecycle_next after={after} seq={} items={} waited={}ms phases={} from {url}",
        batch.seq,
        batch.items.len(),
        waited.as_millis(),
        phases.join(",")
    )
}

/// How a refused call is logged: WARN, unless the window's address is
/// read and the main window's last committed page, `committed`, is still a
/// shell page. Then the call is that page's own, sent while the window
/// moves on to the app page, whose address `webview.url()` already gives
/// before the app page commits; the shell page's last `lifecycle_next` meets
/// this at every such move. Tauri lets only the bundled shell pages call
/// these commands (`capabilities/shell-pages.json`), so no other page can
/// send it. It is refused all the same, with the debug line only.
pub fn refusal_level(
    label: &str,
    window_url: Option<&Url>,
    committed: Option<&Url>,
    shell_urls: &[Url],
) -> Level {
    match (window_url, committed) {
        (Some(_), Some(page)) if is_trusted_sender(label, page, shell_urls) => Level::Debug,
        _ => Level::Warn,
    }
}

/// The sender's URL when the call comes from a shell page in the main window. Anything else, a URL that cannot be read included, is logged and
/// refused: at WARN, or at DEBUG only for the shell page the window is
/// leaving ([`refusal_level`]).
fn trusted_sender(webview: &Webview, state: &AppState) -> Result<Url, String> {
    let url = webview.url().ok();
    if let Some(url) = &url
        && is_trusted_sender(webview.label(), url, &state.shell_urls)
    {
        return Ok(url.clone());
    }
    let line = ignored_line(url.as_ref());
    let committed = state.session.top_page();
    if refusal_level(
        webview.label(),
        url.as_ref(),
        committed.as_ref(),
        &state.shell_urls,
    ) == Level::Warn
    {
        debug::log(Level::Warn, &line);
    }
    debug::debug(&line);
    Err(NOT_ALLOWED.to_string())
}

/// What runs the app: a single app's backend, a suite's controller, or
/// nothing, after settings, preset answers or a manifest that could not be
/// read.
#[derive(Clone, Copy)]
pub enum Runner<'a> {
    /// A single app's backend.
    Single(&'a Backend),
    /// A suite's controller.
    Suite(&'a Arc<Suite>),
    /// Nothing: the settings error is shown.
    Refused,
}

impl<'a> Runner<'a> {
    /// The runner of `state`: its backend, else its suite.
    fn of(state: &'a AppState) -> Runner<'a> {
        match (&state.backend, &state.suite) {
            (Some(backend), _) => Runner::Single(backend),
            (None, Some(suite)) => Runner::Suite(suite),
            (None, None) => Runner::Refused,
        }
    }
}

/// Where a button goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Routed {
    /// Stop if running, show the shell page and start again; with no
    /// backend, show the settings error again.
    Retry,
    /// Exit the app.
    Quit,
    /// An answer to a prompt, handed to the backend, and what became of it.
    Answer(Delivery),
    /// A pick, Back or Retry, for the suite's controller.
    Suite,
    /// A suite's action in a single app, dropped.
    SuitesOnly,
    /// A suite's action after a refusal, when no controller runs, dropped.
    NoSuite,
}

/// Routes `action`: `install`, `skip_install` and
/// `select_runtime` go to the prompt of the backend, or of a suite's
/// current pick, which drops an answer that no prompt waits for, as it is
/// dropped when nothing runs. In a suite, `select_app`, `back_to_launcher`
/// and `retry` go to the controller; elsewhere `select_app` and
/// `back_to_launcher` are dropped. Needs no window, so tests can call it.
pub fn route(runner: Runner<'_>, action: &LifecycleAction) -> Routed {
    match action {
        LifecycleAction::Quit => Routed::Quit,
        LifecycleAction::Retry => match runner {
            Runner::Suite(_) => Routed::Suite,
            Runner::Single(_) | Runner::Refused => Routed::Retry,
        },
        LifecycleAction::SelectApp { .. } | LifecycleAction::BackToLauncher => match runner {
            Runner::Suite(_) => Routed::Suite,
            Runner::Single(_) => Routed::SuitesOnly,
            Runner::Refused => Routed::NoSuite,
        },
        LifecycleAction::Install { .. }
        | LifecycleAction::SkipInstall
        | LifecycleAction::SelectRuntime { .. } => Routed::Answer(match runner {
            Runner::Single(backend) => backend.answer(action.clone(), Source::Page),
            Runner::Suite(suite) => suite.answer(action.clone(), Source::Page),
            Runner::Refused => Delivery::NoPrompt,
        }),
    }
}

/// The INFO line for the action `name` routed as `routed`, when it changed
/// nothing: an answer no prompt took, or a suite's action in a single
/// app or after a refusal.
fn routed_line(name: &str, routed: Routed) -> Option<String> {
    match routed {
        Routed::Answer(Delivery::NoPrompt) => Some(format!(
            "lifecycle_action {name}: no prompt is waiting; ignored"
        )),
        Routed::Answer(Delivery::OtherKind) => Some(format!(
            "lifecycle_action {name}: the prompt waiting is for another step; ignored"
        )),
        Routed::SuitesOnly => Some(format!(
            "lifecycle action {name} applies to suites only; ignored"
        )),
        Routed::NoSuite => Some(format!(
            "lifecycle action {name}: no suite is running; ignored"
        )),
        Routed::Answer(Delivery::Delivered) | Routed::Retry | Routed::Quit | Routed::Suite => None,
    }
}

/// Where a call from the shell page at `url` comes from, for a suite's
/// controller: the launcher, or another shell page.
pub fn sender_of(url: &Url, windows: bool) -> Sender {
    if shell::is_shell_page(url, LAUNCHER_PAGE, windows) {
        Sender::Launcher
    } else {
        Sender::OtherPage
    }
}

/// Whether `action` forgets the crashed app address: a pick or Back leaves
/// the crashed app behind.
pub fn forgets_crashed_address(action: &LifecycleAction) -> bool {
    matches!(
        action,
        LifecycleAction::SelectApp { .. } | LifecycleAction::BackToLauncher
    )
}

/// Acts on `action`, sent from the shell page at `url`. A pick or Back
/// forgets the crashed app address first, and Retry with one recorded
/// tries the crashed page before it starts again.
fn act(
    webview: &Webview,
    state: &AppState,
    url: &Url,
    action: LifecycleAction,
) -> Result<(), String> {
    if forgets_crashed_address(&action) {
        state.session.clear_crashed_app_url();
    }
    let runner = Runner::of(state);
    let routed = route(runner, &action);
    if let Some(line) = routed_line(action.name(), routed) {
        debug::log(Level::Info, &line);
        debug::debug(&line);
    }
    let sender = sender_of(url, cfg!(windows));
    if action == LifecycleAction::Retry && state.session.crashed_app_url().is_some() {
        retry_after_crash(webview, state, sender);
        return Ok(());
    }
    follow_route(webview, state, sender, action, routed)
}

/// Does what `route` gave for `action`, sent by `sender`.
fn follow_route(
    webview: &Webview,
    state: &AppState,
    sender: Sender,
    action: LifecycleAction,
    routed: Routed,
) -> Result<(), String> {
    match routed {
        Routed::Retry => retry(webview, state),
        Routed::Quit => {
            webview.app_handle().exit(0);
            Ok(())
        }
        Routed::Suite => {
            if let Runner::Suite(suite) = Runner::of(state) {
                suite.act(action, sender);
            }
            Ok(())
        }
        Routed::Answer(_) | Routed::SuitesOnly | Routed::NoSuite => Ok(()),
    }
}

/// Retry after a window crash, in a task: when the crashed page's
/// server answers, the session's shell loads that page again and the
/// address stays; when it does not, the address is forgotten and Retry
/// runs as it does with no crash, for a single app or a suite, whose
/// shared shinylive server it leaves alone; while the app quits, nothing.
fn retry_after_crash(webview: &Webview, state: &AppState, sender: Sender) {
    let (webview, session) = (webview.clone(), Arc::clone(&state.session));
    tauri::async_runtime::spawn(async move {
        let quitting = || session.quitting();
        let Some((step, url)) = retry_crashed(&session, quitting).await else {
            return;
        };
        match step {
            RetryStep::LoadCrashed => {
                if let Some(shell) = session.shell() {
                    shell.load_app(&url);
                }
            }
            RetryStep::Restart => {
                // The task cannot borrow the command's state, so it asks the
                // app for its own.
                let state = webview.state::<AppState>();
                let action = LifecycleAction::Retry;
                let routed = route(Runner::of(&state), &action);
                if let Err(msg) = follow_route(&webview, &state, sender, action, routed) {
                    action_failed(&state, &msg);
                }
            }
            RetryStep::Nothing => {}
        }
    });
}

/// Retry. With a backend, a task stops it if it runs, shows
/// the shell page and starts again, and the controller handles the result.
/// Without one, the page loads again with the settings error.
pub(crate) fn retry(app: &impl Manager<Wry>, state: &AppState) -> Result<(), String> {
    let window = app
        .get_webview_window(MAIN_LABEL)
        .ok_or_else(|| "the main window is gone".to_string())?;
    let Some(backend) = &state.backend else {
        state.log.mark_shell_load();
        shell::show_shell(&window, state, LIFECYCLE_PAGE).map_err(|e| e.to_string())?;
        if let Some(error) = &state.settings_error {
            state.log.push(Status::new(Phase::Error, error.clone()));
        }
        return Ok(());
    };
    let backend = Arc::clone(backend);
    let log = Arc::clone(&state.log);
    let shell_window = window.clone();
    let task = tauri::async_runtime::spawn(async move {
        backend::retry(&backend, log, move || {
            // The task cannot borrow the command's state, so it asks the
            // app for its own.
            let state = shell_window.state::<AppState>();
            if let Err(e) = shell::show_shell(&shell_window, &state, LIFECYCLE_PAGE) {
                debug::log(Level::Error, &format!("Could not show the shell page: {e}"));
            }
        })
        .await
    });
    app::follow_start(window, task, true);
    Ok(())
}

#[cfg(test)]
#[path = "unit_tests/commands.rs"]
mod tests;
