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
mod tests {
    use std::cell::Cell;
    use std::pin::pin;

    use super::*;
    use crate::urls::shell_page_url;

    /// A view that nothing but its uptime tells from another.
    fn view(uptime: &str) -> View {
        View {
            uptime: uptime.to_owned(),
            rows: Vec::new(),
        }
    }

    /// The uptimes of `readings`' views.
    fn uptimes(readings: &Readings) -> Vec<&str> {
        readings.items.iter().map(|v| v.uptime.as_str()).collect()
    }

    /// The page gets the newest view only, at once on its first call,
    /// and waits for the one after it.
    #[tokio::test(start_paused = true)]
    async fn usage_next_answers_the_newest_view_only() {
        let feed = Feed::default();
        for uptime in ["1 s", "2 s", "3 s"] {
            feed.publish(view(uptime));
        }
        let first = timeout(Duration::ZERO, feed.next(None)).await;
        let first = first.expect("the newest view comes at once");
        assert_eq!(uptimes(&first), ["3 s"]);

        let mut next = pin!(feed.next(Some(first.seq)));
        assert!(
            timeout(LONG_POLL / 2, &mut next).await.is_err(),
            "a view came twice"
        );
        feed.publish(view("4 s"));
        let next = timeout(Duration::ZERO, next).await;
        let next = next.expect("the fourth view ends the wait");
        assert_eq!(uptimes(&next), ["4 s"]);
        assert!(next.seq > first.seq, "{next:?} after {first:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn usage_next_waits_for_a_view() {
        let feed = Feed::default();
        let mut first = pin!(feed.next(None));
        assert!(
            timeout(LONG_POLL / 2, &mut first).await.is_err(),
            "an empty feed answered"
        );
        feed.publish(view("1 s"));
        let first = timeout(Duration::ZERO, first).await;
        assert_eq!(
            uptimes(&first.expect("the first view ends the wait")),
            ["1 s"]
        );
    }

    /// With nothing new the long poll answers empty, and its cursor still
    /// takes the next view, whatever the page had before.
    #[tokio::test(start_paused = true)]
    async fn a_poll_with_nothing_new_keeps_its_place() {
        let feed = Feed::default();
        for after in [None, Some(0)] {
            let empty = feed.next(after).await;
            assert_eq!(
                empty,
                Readings {
                    seq: 0,
                    items: Vec::new()
                }
            );
        }
        feed.publish(view("1 s"));
        assert_eq!(uptimes(&feed.next(Some(0)).await), ["1 s"]);
        let empty = feed.next(Some(1)).await;
        assert_eq!(
            empty,
            Readings {
                seq: 1,
                items: Vec::new()
            }
        );
    }

    /// A window opened again starts with no view of the one before.
    #[tokio::test(start_paused = true)]
    async fn a_new_window_gets_no_old_view() {
        let feed = Feed::default();
        feed.publish(view("1 s"));
        feed.clear();
        let empty = feed.next(None).await;
        assert_eq!(uptimes(&empty), Vec::<&str>::new());
        feed.publish(view("9 s"));
        assert_eq!(uptimes(&feed.next(Some(empty.seq)).await), ["9 s"]);
    }

    /// The app ends once no window is left, so the
    /// usage window goes with the main one.
    #[test]
    fn the_usage_window_closes_with_the_main_window() {
        assert_eq!(windows_to_close("main"), ["usage"]);
        assert!(windows_to_close("usage").is_empty());
    }

    #[test]
    fn the_usage_window_loads_its_own_page_only() {
        debug::set_quiet_stderr(true);
        let own = shell_page_url(PAGE, cfg!(windows));
        assert!(allow_navigation(&own));
        let watch = debug::watch_log();
        for other in [
            shell_page_url(shell::LIFECYCLE_PAGE, cfg!(windows)).as_str(),
            "https://usage-page.shinytauri.invalid/usage.html",
        ] {
            let url = Url::parse(other).expect("an address");
            assert!(!allow_navigation(&url), "{other}");
            let line = format!("WARN Blocked navigation to {other}");
            assert!(watch.lines().contains(&line), "{:#?}", watch.lines());
        }
    }

    #[test]
    fn the_lines_are_d24s() {
        assert_eq!(gone_line("crashed"), "[usage] process gone: crashed");
        assert_eq!(not_opened_line("x"), "Could not open Resource Usage: x");
        assert_eq!(not_loaded_line("x"), "Could not load Resource Usage: x");
        assert_eq!(
            unreadable_line("x"),
            "[usage] Could not read resource usage: x"
        );
    }

    /// Each cell of the row `key`, or `None` without that row.
    fn row(readings: &Readings, key: &str) -> Option<[String; 3]> {
        let rows = readings.items.iter().flat_map(|view| &view.rows);
        rows.filter(|row| row.key == key)
            .map(|row| [&row.label, &row.cpu, &row.memory].map(String::clone))
            .next()
    }

    /// A reading of one process that has used `cpu_seconds`.
    fn reading(cpu_seconds: f64) -> Reading {
        Reading {
            at_ms: now_ms(),
            cpu_seconds: [("1".to_owned(), cpu_seconds)].into(),
            cpu_percent: None,
            memory_bytes: 10.0 * 1024.0 * 1024.0,
        }
    }

    /// The readings go on, one view each, with the first view's CPU
    /// unknown.
    #[tokio::test(start_paused = true)]
    async fn the_sampler_publishes_a_view_for_each_reading() {
        let feed = Feed::default();
        let taken = Cell::new(0.0);
        let window = || {
            taken.set(taken.get() + 1.0);
            let reading = reading(taken.get());
            async { Ok(reading) }
        };
        let target = || UsageTarget::NotServing("R server");
        let page = async {
            let first = feed.next(None).await;
            (first.clone(), feed.next(Some(first.seq)).await)
        };
        let (first, second) = tokio::select! {
            _ = take_readings(&feed, window, target) => unreachable!("the readings ended"),
            both = page => both,
        };
        let text = |cells: [&str; 3]| Some(cells.map(str::to_owned));
        assert_eq!(row(&first, "window"), text(["App window", "...", "10 MB"]));
        assert_eq!(row(&first, "server"), text(["R server", "not running", ""]));
        let second = row(&second, "window").expect("the window's row");
        assert!(second[1].ends_with(" %"), "{second:?}");
    }

    /// A failed reading is a WARN once per window, shows no numbers,
    /// and the readings go on.
    #[tokio::test(start_paused = true)]
    async fn a_failed_reading_warns_once() {
        debug::set_quiet_stderr(true);
        let watch = debug::watch_log();
        let feed = Feed::default();
        let failing = || async { Err(io::Error::other("no table in this test")) };
        let page = async {
            let mut after = None;
            for _ in 0..3 {
                let next = feed.next(after).await;
                assert_eq!(
                    row(&next, "window"),
                    Some(["App window", "...", ""].map(str::to_owned))
                );
                after = Some(next.seq);
            }
        };
        tokio::select! {
            _ = take_readings(&feed, failing, || UsageTarget::None) => unreachable!("the readings ended"),
            () = page => {}
        }
        let lines = watch.lines();
        let warned = lines
            .iter()
            .filter(|line| line.contains("no table in this test"))
            .collect::<Vec<_>>();
        assert_eq!(
            warned,
            ["WARN [usage] Could not read resource usage: no table in this test"]
        );
    }

    /// The wrapper itself is in the App window row, and a process
    /// counted as the main window's is added to its tree.
    #[test]
    fn the_app_window_row_counts_the_wrapper() {
        let own = std::process::id().to_string();
        let reading = read_app_window(&[], None).expect("a reading");
        assert!(reading.cpu_seconds.contains_key(&own), "{reading:?}");
        assert!(reading.memory_bytes > 0.0, "{reading:?}");

        let left_out = read_app_window(&[], Some(std::process::id())).expect("a reading");
        assert!(!left_out.cpu_seconds.contains_key(&own), "{left_out:?}");
    }

    /// The usage page's own process, unless the main page
    /// runs in it too.
    #[test]
    fn only_a_page_process_of_its_own_is_left_out() {
        assert_eq!(own_page_process(&[10, 20, 30], &[11, 20, 30]), Some(11));
        assert_eq!(own_page_process(&[10, 20, 30], &[10, 20, 30]), None);
        assert_eq!(own_page_process(&[10, 20, 30], &[]), None);
    }
}
