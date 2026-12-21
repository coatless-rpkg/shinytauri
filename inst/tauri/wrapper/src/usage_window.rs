//! The Resource Usage window: the one small window Help > Resource
//! Usage opens, the readings its page pulls through
//! [`crate::commands::usage_next`], and the task that takes them while the
//! window is open. [`crate::usage`] works out what they show.

use std::convert::Infallible;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::Duration;

use serde::Serialize;
use tauri::async_runtime;
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tokio::sync::watch;
use tokio::time::{sleep, timeout};
use url::Url;

use crate::app::AppState;
use crate::backend::UsageTarget;
use crate::crash::UNKNOWN_REASON;
use crate::debug::{self, Level};
use crate::process::{lock, started_pids};
use crate::shell::{self, MAIN_LABEL, SHOW_AFTER};
use crate::status::LONG_POLL;
use crate::urls::shorten_for_log;
use crate::usage::{
    Reading, Sampler, ServerReading, View, next_wait_ms, now_ms, read_serving, shell_pids, sum,
    uptime_s,
};
use crate::usage_procs::read_table;

/// The window's label, the only one the `usage-page` capability names.
pub const LABEL: &str = "usage";
/// The window's page, one of the files in `ui/`.
pub const PAGE: &str = "usage.html";

// --- The readings ---

/// The answer to one `usage_next` call: at most one view, and the cursor to
/// send next time.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Readings {
    pub seq: u64,
    pub items: Vec<View>,
}

/// What [`Feed`] holds.
#[derive(Debug, Default)]
struct Newest {
    /// How many views there have been, the newest one's number.
    seq: u64,
    view: Option<View>,
}

/// The newest view, which the page waits for. An older one is worth nothing,
/// so a page that falls behind skips it.
#[derive(Debug, Default)]
pub struct Feed {
    newest: watch::Sender<Newest>,
}

impl Feed {
    /// Puts `view` in the place of the one before and wakes every
    /// [`Feed::next`].
    pub fn publish(&self, view: View) {
        self.newest.send_modify(|newest| {
            newest.seq += 1;
            newest.view = Some(view);
        });
    }

    /// Forgets the view, so a window opened again does not start with what
    /// the one before it showed last.
    fn clear(&self) {
        self.newest.send_modify(|newest| newest.view = None);
    }

    /// The newest view when it came after `after`, or whichever it is when
    /// `after` is `None`, the page's first call. Without one it waits up to
    /// [`LONG_POLL`], then answers with none and a cursor that still takes
    /// the next.
    pub async fn next(&self, after: Option<u64>) -> Readings {
        let due =
            |newest: &Newest| newest.view.is_some() && after.is_none_or(|after| newest.seq > after);
        let mut changes = self.newest.subscribe();
        // Whether a view came or the time passed, the look below tells. The
        // wait's own error needs a sender that has gone, and `self` has it.
        let _ = timeout(LONG_POLL, changes.wait_for(due)).await;
        let newest = self.newest.borrow();
        match &newest.view {
            Some(view) if due(&newest) => Readings {
                seq: newest.seq,
                items: vec![view.clone()],
            },
            _ => Readings {
                seq: after.unwrap_or(newest.seq),
                items: Vec::new(),
            },
        }
    }
}

/// Takes one reading after another and publishes the view of each, about
/// every two seconds, until the task that runs this is aborted. `window` reads
/// the app window's processes and `target` names the server to read. The first
/// reading that fails is a WARN; a later one is only shown.
async fn take_readings<F>(
    feed: &Feed,
    window: impl Fn() -> F,
    target: impl Fn() -> UsageTarget,
) -> Infallible
where
    F: Future<Output = io::Result<Reading>>,
{
    let mut sampler = Sampler::default();
    let mut warned = false;
    loop {
        let started_ms = now_ms();
        let window = window().await;
        let server = read_serving(&target).await;
        let failure = match (&window, &server) {
            (Err(err), _) => Some(err.to_string()),
            (Ok(_), ServerReading::Unavailable { reason, .. }) => Some(reason.clone()),
            (Ok(_), _) => None,
        };
        if let Some(reason) = failure
            && !warned
        {
            warned = true;
            debug::log(Level::Warn, &unreadable_line(&reason));
        }
        feed.publish(sampler.view(uptime_s(), window.ok(), server));
        let wait_ms = next_wait_ms(started_ms as u64, now_ms() as u64);
        sleep(Duration::from_millis(wait_ms)).await;
    }
}

/// The processes of the App window row now, with `extra` added and
/// `leave_out` taken out, as [`shell_pids`] does. It blocks on the system.
fn read_app_window(extra: &[u32], leave_out: Option<u32>) -> io::Result<Reading> {
    // A child may start or end while the table is read, so those of both
    // moments are left out.
    let mut started = started_pids();
    let table = read_table()?;
    let at_ms = now_ms();
    started.extend(started_pids());
    let pids = shell_pids(&table, std::process::id(), &started, extra, leave_out);
    Ok(sum(&table, &pids, at_ms))
}

/// The app window's processes, read on tokio's blocking pool.
async fn read_window(app: &AppHandle) -> io::Result<Reading> {
    let (extra, leave_out) = page_processes(app).await;
    tokio::task::spawn_blocking(move || read_app_window(&extra, leave_out))
        .await
        .unwrap_or_else(|panicked| Err(io::Error::other(panicked)))
}

/// macOS: the main window's WebKit processes, which are not the wrapper's
/// children, and the usage page's own one. A window that has gone has
/// none.
#[cfg(target_os = "macos")]
async fn page_processes(app: &AppHandle) -> (Vec<u32>, Option<u32>) {
    let of = async |label| match app.get_webview_window(label) {
        Some(window) => crate::usage_procs::webkit_pids(&window).await,
        None => Vec::new(),
    };
    let (main, usage) = tokio::join!(of(MAIN_LABEL), of(LABEL));
    let own = own_page_process(&main, &usage);
    (main, own)
}

/// Linux and Windows: none to add, since every page's processes are the
/// wrapper's own children there. The usage page's is one of them and stays in
/// the row, as only macOS can tell it apart.
#[cfg(not(target_os = "macos"))]
async fn page_processes(_app: &AppHandle) -> (Vec<u32>, Option<u32>) {
    (Vec::new(), None)
}

/// The process of the usage page alone, from each window's
/// [`webkit_pids`](crate::usage_procs::webkit_pids): the one the main window
/// does not share, as it shares WebKit's GPU and network processes and may
/// share the page's too.
#[cfg(any(target_os = "macos", test))]
fn own_page_process(main: &[u32], usage: &[u32]) -> Option<u32> {
    usage.iter().copied().find(|pid| !main.contains(pid))
}

/// The server to read: a single app's, or the one of a suite's pick; none
/// after a refusal.
fn server_target(state: &AppState) -> UsageTarget {
    match (&state.backend, &state.suite) {
        (Some(backend), _) => backend.usage_target(),
        (None, Some(suite)) => suite.usage_target(),
        (None, None) => UsageTarget::None,
    }
}

// --- The window ---

/// The windows that close once the window `destroyed` has gone: with
/// the main window the usage window, which would keep the app running.
pub fn windows_to_close(destroyed: &str) -> &'static [&'static str] {
    if destroyed == MAIN_LABEL {
        &[LABEL]
    } else {
        &[]
    }
}

/// Whether the window is being built now.
static OPENING: AtomicBool = AtomicBool::new(false);

/// The one build of the window under way, over once this is dropped, also by
/// a build that panicked.
struct Opening;

impl Opening {
    /// Begins a build, or `None` while one is under way.
    fn begin() -> Option<Opening> {
        (!OPENING.swap(true, SeqCst)).then_some(Opening)
    }
}

impl Drop for Opening {
    fn drop(&mut self) {
        OPENING.store(false, SeqCst);
    }
}

/// Help > Resource Usage, on the main thread: brings the window
/// forward, or builds it in a task and returns, since on Windows a window
/// built in an event handler deadlocks. A click during that build does
/// nothing.
pub fn open(app: &AppHandle) {
    let Some(opening) = Opening::begin() else {
        return;
    };
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        return;
    }
    let app = app.clone();
    async_runtime::spawn(async move {
        let loaded = Arc::new(AtomicBool::new(false));
        if let Err(e) = build(&app, Arc::clone(&loaded)) {
            not_opened(&app, &e);
            return;
        }
        drop(opening);
        sleep(SHOW_AFTER).await;
        if !loaded.load(SeqCst) && app.get_webview_window(LABEL).is_some() {
            let late = format!("no page finished loading within {} s", SHOW_AFTER.as_secs());
            debug::log(Level::Warn, &not_loaded_line(&late));
        }
    });
}

/// Builds the hidden window, which its page's first finished load shows, and
/// notes that load in `loaded`. It waits for the main thread, which never
/// waits for it.
fn build(app: &AppHandle, loaded: Arc<AtomicBool>) -> tauri::Result<()> {
    app.state::<AppState>().usage.clear();
    let builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App(PAGE.into()))
        .title("Resource Usage")
        .inner_size(360.0, 240.0)
        .resizable(false)
        .maximizable(false)
        .visible(false)
        // The main window's rules for both.
        .browser_accelerator_keys(false)
        .devtools(cfg!(feature = "devtools"))
        .on_navigation(allow_navigation)
        .on_new_window(|url, _features| {
            shell::warn_and_debug(&format!(
                "Blocked a new window for {}",
                shorten_for_log(url.as_str())
            ));
            NewWindowResponse::Deny
        })
        .on_page_load(move |window, payload| {
            if matches!(payload.event(), PageLoadEvent::Finished) && !loaded.swap(true, SeqCst) {
                page_loaded(&window);
            }
        });
    // Tauri's default style counts the title bar into the inner size, which
    // left the page 208 of its 240 points, and three rows need 212.
    #[cfg(target_os = "macos")]
    let builder = builder.title_bar_style(tauri::TitleBarStyle::Transparent);
    let window = builder.build()?;
    // The app's menu bar, which Tauri gives every new window there.
    #[cfg(not(target_os = "macos"))]
    window.remove_menu()?;
    #[cfg(any(target_os = "linux", windows))]
    shell::watch_page_process(&window);
    // The main window closed during the build, before this window was there
    // to close with it.
    if app.get_webview_window(MAIN_LABEL).is_none() {
        window.close()?;
    }
    Ok(())
}

/// Whether the window may load `url`: its own page, and nothing else.
fn allow_navigation(url: &Url) -> bool {
    let allowed = shell::is_shell_page(url, PAGE, cfg!(windows));
    if !allowed {
        shell::warn_and_debug(&format!(
            "Blocked navigation to {}",
            shorten_for_log(url.as_str())
        ));
    }
    allowed
}

/// The page has loaded for the first time: shows the window and starts its
/// readings. It runs on the main thread, as [`window_destroyed`] does, so
/// the window is still there.
fn page_loaded(window: &WebviewWindow) {
    let app = window.app_handle();
    if let Err(e) = window.show() {
        not_opened(app, &e);
        return;
    }
    let task = app.clone();
    let sampler = async_runtime::spawn(async move {
        let state = task.state::<AppState>();
        take_readings(
            &state.usage,
            || read_window(&task),
            || server_target(&state),
        )
        .await;
    });
    *lock(&app.state::<AppState>().usage_sampler) = Some(sampler);
}

/// Logs why the window did not open, and takes away one left half set up,
/// which the next click would bring up blank.
fn not_opened(app: &AppHandle, error: &tauri::Error) {
    debug::log(Level::Error, &not_opened_line(&error.to_string()));
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.destroy();
    }
}

/// The window `label` has gone: the usage window's readings stop with it,
/// and the windows of [`windows_to_close`] close. `app::run` calls this on
/// the main thread.
pub(crate) fn window_destroyed(app: &AppHandle, label: &str) {
    if label == LABEL
        && let Some(sampler) = lock(&app.state::<AppState>().usage_sampler).take()
    {
        sampler.abort();
    }
    for label in windows_to_close(label) {
        if let Some(window) = app.get_webview_window(label) {
            let _ = window.close();
        }
    }
}

/// The page's process has ended, for `reason` when the system gives one:
/// logs it and closes the window, which never shows the crash screen.
/// [`shell::page_process_gone`] calls this on the main thread.
pub(crate) fn page_process_gone(app: &AppHandle, reason: Option<&str>) {
    debug::log(Level::Warn, &gone_line(reason.unwrap_or(UNKNOWN_REASON)));
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.close();
    }
}

// --- The log lines ---

/// The WARN for a page process that has gone.
fn gone_line(reason: &str) -> String {
    format!("[usage] process gone: {reason}")
}

/// The ERROR for a window that could not be built or shown.
fn not_opened_line(error: &str) -> String {
    format!("Could not open Resource Usage: {error}")
}

/// The WARN for a page that did not load.
fn not_loaded_line(error: &str) -> String {
    format!("Could not load Resource Usage: {error}")
}

/// The WARN for a window's first reading that failed.
fn unreadable_line(reason: &str) -> String {
    format!("[usage] Could not read resource usage: {reason}")
}

#[cfg(test)]
#[path = "unit_tests/usage_window.rs"]
mod tests;
