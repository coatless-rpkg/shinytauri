//! The main window: its pages, navigation rules and visibility.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use tauri::utils::config::BackgroundThrottlingPolicy;
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::{
    AppHandle, LogicalPosition, LogicalSize, Manager, PhysicalPosition, Position, Runtime, Theme,
    WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};
use url::Url;

use crate::app::AppState;
use crate::config::WindowTheme;
use crate::crash;
use crate::debug::{self, Level, mark};
use crate::permissions::permission_answer;
use crate::process::{apply_env, user_env_changes};
use crate::r_launch::Os;
use crate::relay::RELAY_JS;
use crate::session::Session;
use crate::suite::{Page, Suite, SuiteShell};
use crate::urls::{NavDecision, NavPolicy, shell_page_url, shorten_for_log, with_app};
use crate::usage_window;
#[cfg(not(windows))]
use crate::web_downloads::{self, DownloadPaths};
use crate::window_state::Placement;

/// The link script every frame in the main window gets on Linux and
/// Windows. macOS's proxy navigation
/// delegate tells a frame from a link, so it needs none there.
pub const OUTSIDE_LINKS_JS: &str = include_str!("outside_links.js");

/// Runs shinylive's R on the page's thread, which has the stack that a
/// worker lacks from macOS 27 on.
#[cfg(target_os = "macos")]
const R_ON_PAGE_JS: &str = include_str!("r_on_page.js");

/// Whether a worker has too little stack for an R plot on the macOS with
/// this kernel release, such as "27.2.0". macOS 27 has kernel 27. The kernel
/// is asked because macOS can tell an app that was built on an older system
/// an older version of its own.
#[cfg(target_os = "macos")]
fn needs_r_on_page(kernel_release: &str) -> bool {
    kernel_release
        .split('.')
        .next()
        .and_then(|major| major.parse::<u32>().ok())
        .is_some_and(|major| major >= 27)
}

/// The release of the running kernel, or nothing when it cannot be read.
#[cfg(target_os = "macos")]
fn kernel_release() -> String {
    // SAFETY: all zeros is a valid `utsname`, and `uname` fills it with text
    // that ends in a zero.
    unsafe {
        let mut names: libc::utsname = std::mem::zeroed();
        if libc::uname(&mut names) != 0 {
            return String::new();
        }
        std::ffi::CStr::from_ptr(names.release.as_ptr())
            .to_string_lossy()
            .into_owned()
    }
}

/// The main window's label, the only one the capability names.
pub const MAIN_LABEL: &str = "main";
/// The shell page that follows the app's start.
pub const LIFECYCLE_PAGE: &str = "lifecycle.html";
/// A suite's first page, which lists its apps.
pub const LAUNCHER_PAGE: &str = "launcher.html";
/// How long the hidden window waits for a page to finish loading before it
/// shows anyway.
pub const SHOW_AFTER: Duration = Duration::from_secs(5);

/// Builds the hidden main window on the shell page `first_page`, the
/// lifecycle page or a suite's launcher, with the navigation,
/// new-window, page-load and title handlers. Each main-frame
/// commit goes to the session as the page it shows and
/// starts the console relay's page count again, a shell
/// page that finishes loading ends the recovery screen's load,
/// and the lifecycle page that finishes loading while the app quits starts
/// the quit's stop. The console relay listens from here. On Linux and Windows the window's page process is watched from
/// here; macOS watches it through the builder (`app::run`). On macOS the
/// proxy navigation delegate decides the frames' navigations; on
/// Linux an outside page is stopped in the main frame when its answer
/// comes, and failed loads are logged. Only while the window shows the app
/// page does a permission request get the engine's prompt, and a download is
/// let through only from there, into `downloads`, the system's Downloads
/// folder. The window opens as `placement` says, in the theme
/// `SHINYTAURI_THEME` names, if it names one. On Windows the menu's keys work
/// in a focused page, and WebView2's own, such as F5, do not.
pub fn create_main_window(
    app: &AppHandle,
    placement: &Placement,
    state: &AppState,
    first_page: &'static str,
    downloads: Option<PathBuf>,
) -> tauri::Result<WebviewWindow> {
    let no_open = state.no_open;
    let open_devtools = state.open_devtools;
    let shown = Arc::new(AtomicBool::new(false));
    let navigation = Arc::clone(&state.nav);
    let new_window = Arc::clone(&state.nav);
    let page_nav = Arc::clone(&state.nav);
    let page_shown = Arc::clone(&shown);
    let session = Arc::clone(&state.session);
    let quit_shown = Arc::clone(&state.quit_shown);
    let page_relay = Arc::clone(&state.relay);
    let permission_session = Arc::clone(&state.session);
    let permission_nav = Arc::clone(&state.nav);
    let suite = state.suite.clone();
    let refusing = state.suite.clone();
    let loads = PageLoads::default();

    let mut builder =
        WebviewWindowBuilder::new(app, MAIN_LABEL, WebviewUrl::App(first_page.into()))
            .inner_size(placement.width, placement.height)
            .theme(state.window_theme.map(|theme| match theme {
                WindowTheme::Light => Theme::Light,
                WindowTheme::Dark => Theme::Dark,
            }))
            .visible(false)
            .disable_drag_drop_handler()
            // WebView2 would reload a shell page on F5 or Ctrl+R, and zoom
            // out of step with the menu. Editing keys stay.
            .browser_accelerator_keys(false)
            // DevTools only in a build with the feature, which
            // `menu.show_dev_tools` or `run_tauri_app()` selects.
            .devtools(cfg!(feature = "devtools"))
            .on_navigation(move |url| {
                allow_navigation(&navigation, no_open, refusing.as_ref(), url)
            })
            .on_new_window(move |url, _features| handle_new_window(&new_window, no_open, &url))
            .on_permission_request(move |_, kind| {
                permission_answer(
                    &kind,
                    permission_session.top_page().as_ref(),
                    lock(&permission_nav).app_origin(),
                )
            })
            .on_page_load(move |window, payload| {
                let url = payload.url();
                match payload.event() {
                    PageLoadEvent::Started => {
                        mark("page_started", Some(url.as_str()));
                        loads.started();
                        session.page_committed(url, &lock(&page_nav), cfg!(windows));
                        page_relay.page_loaded();
                    }
                    PageLoadEvent::Finished => {
                        mark("page_finished", Some(url.as_str()));
                        show_once(&window, &page_shown, open_devtools);
                        if is_any_shell_page(url, cfg!(windows)) {
                            session.set_recovery_loading(false);
                            // The shutdown screen has loaded: the quit's
                            // stop starts. The permit waits for a
                            // stop task that is not waiting yet.
                            if session.quitting()
                                && is_shell_page(url, LIFECYCLE_PAGE, cfg!(windows))
                            {
                                quit_shown.notify_one();
                            }
                        }
                        if let Some(suite) = &suite {
                            finish_for_suite(suite, &loads, &page_nav, url, cfg!(windows));
                        }
                    }
                }
            })
            .on_document_title_changed(|window, title| {
                debug::debug(&format!("title {title}"));
                if let Err(e) = window.set_title(&title) {
                    debug::log(Level::Error, &format!("Could not set the title: {e}"));
                }
            });
    if placement.position.is_none() {
        builder = builder.center();
    }
    // macOS stops the page of a window that is covered, minimized or in the
    // tray within seconds, and shinylive's R with it. So a hidden app goes on
    // using the processor, and the battery, while its page has work to do.
    // This has no effect before macOS 14, or on Windows and Linux.
    builder = builder.background_throttling(BackgroundThrottlingPolicy::Disabled);
    // The link script runs in every frame on Linux and Windows, where the
    // navigation hook cannot judge a frame's link; macOS's
    // proxy navigation delegate tells a frame from a link. The relay runs in the main frame only, on macOS and Linux;
    // Windows would add it to frames too, and reads the console through
    // the DevTools protocol.
    if cfg!(any(target_os = "linux", windows)) {
        builder = builder.initialization_script_for_all_frames(OUTSIDE_LINKS_JS);
    }
    if cfg!(not(windows)) {
        builder = builder.initialization_script(RELAY_JS);
    }
    #[cfg(target_os = "macos")]
    if state.r_on_page || needs_r_on_page(&kernel_release()) {
        builder = builder.initialization_script(R_ON_PAGE_JS);
    }
    // macOS and Linux decide downloads in Tauri's hook, which macOS needs,
    // as wry cancels every download without one. Windows sets none, so
    // WebView2's own download screen runs.
    #[cfg(not(windows))]
    {
        let session = Arc::clone(&state.session);
        let nav = Arc::clone(&state.nav);
        let paths = Mutex::new(DownloadPaths::new());
        builder = builder.on_download(move |_, event| {
            web_downloads::on_download(&session, &nav, downloads.as_deref(), &paths, event)
        });
    }

    lock(&state.nav).permit_shell(shell_page_url(first_page, cfg!(windows)));
    mark("first_navigation", None);
    let window = builder.build()?;
    place(&window, placement)?;
    #[cfg(target_os = "macos")]
    crate::frames_macos::install(&window, Arc::clone(&state.nav), no_open);
    #[cfg(target_os = "linux")]
    crate::frames_linux::install(&window, Arc::clone(&state.nav), no_open);
    let console = Arc::clone(&state.relay);
    if let Err(e) = window.with_webview(move |webview| console_relay::listen(webview, console)) {
        debug::log(
            Level::Warn,
            &format!("Could not relay the page's console: {e}"),
        );
    }
    #[cfg(any(target_os = "linux", windows))]
    watch_page_process(&window);
    #[cfg(windows)]
    {
        let session = Arc::clone(&state.session);
        let nav = Arc::clone(&state.nav);
        if let Err(e) = window
            .with_webview(move |webview| download_watch::watch(webview, session, nav, downloads))
        {
            debug::log(
                Level::Warn,
                &format!("Could not watch the window's downloads: {e}"),
            );
        }
        let app = app.clone();
        if let Err(e) = window.with_webview(move |webview| page_keys::watch(webview, app)) {
            debug::log(Level::Warn, &page_keys::not_watched_line(&e));
        }
    }

    let late = window.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(SHOW_AFTER).await;
        if show_once(&late, &shown, open_devtools) {
            debug::log(
                Level::Warn,
                &format!(
                    "No page finished loading within {} s; showing the window",
                    SHOW_AFTER.as_secs()
                ),
            );
        }
    });
    Ok(window)
}

/// Finishes `placement` on the built window, which is still hidden.
fn place(window: &WebviewWindow, placement: &Placement) -> tauri::Result<()> {
    if let Some((x, y)) = placement.position {
        // tao turns a physical position into macOS's logical one with the
        // factor of the screen the new window is on, which need not be the
        // screen the position is on.
        let position: Position = if cfg!(target_os = "macos") {
            LogicalPosition::new(
                f64::from(x) / placement.scale,
                f64::from(y) / placement.scale,
            )
            .into()
        } else {
            PhysicalPosition::new(x, y).into()
        };
        window.set_position(position)?;
    }
    // Windows takes the menu bar's height from the page area when it adds
    // the menu to the built window, and the saved size is the page area's:
    // without this each run would open one menu bar shorter than the last.
    if cfg!(windows) {
        window.set_size(LogicalSize::new(placement.width, placement.height))?;
    }
    if placement.maximized {
        window.maximize()?;
    }
    Ok(())
}

/// The page process of the window `label` has ended, for `reason`, or for a
/// reason the system does not give, as on macOS. The main window
/// gets the crash screen, as the startup page of a suite's current pick
/// ([`crash::window_crashed`]); the Resource Usage window closes.
/// Each system's hook calls this on the main thread.
pub fn page_process_gone(app: &AppHandle, label: &str, reason: Option<&str>) {
    if label == usage_window::LABEL {
        usage_window::page_process_gone(app, reason);
        return;
    }
    let state = app.state::<AppState>();
    let pick = state.suite.as_deref().and_then(Suite::current);
    crash::window_crashed(
        &state.session,
        &state.log,
        &state.nav,
        pick.as_deref(),
        reason,
    );
}

/// Linux and Windows: has [`page_process_gone`] called when `window`'s page
/// process ends. macOS watches every window through the builder
/// (`app::run`).
#[cfg(any(target_os = "linux", windows))]
pub(crate) fn watch_page_process(window: &WebviewWindow) {
    let (app, label) = (window.app_handle().clone(), window.label().to_owned());
    if let Err(e) = window.with_webview(move |webview| page_process::watch(webview, app, label)) {
        debug::log(
            Level::Warn,
            &format!("Could not watch the window's page process: {e}"),
        );
    }
}

/// Linux: WebKitGTK's `web-process-terminated`, which needs webkit2gtk's
/// `v2_20`.
#[cfg(target_os = "linux")]
mod page_process {
    use tauri::AppHandle;
    use tauri::webview::PlatformWebview;
    use webkit2gtk::WebViewExt;
    use webkit2gtk::glib::translate::IntoGlib;

    use crate::crash::linux_reason;

    /// Connects the signal, which GTK raises on the main thread, with the
    /// reason in Electron's words.
    pub(super) fn watch(webview: PlatformWebview, app: AppHandle, label: String) {
        webview
            .inner()
            .connect_web_process_terminated(move |_, reason| {
                super::page_process_gone(&app, &label, Some(linux_reason(reason.into_glib())));
            });
    }
}

/// Windows: WebView2's `ProcessFailed`.
#[cfg(windows)]
mod page_process {
    use tauri::AppHandle;
    use tauri::webview::PlatformWebview;
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_PROCESS_FAILED_KIND, COREWEBVIEW2_PROCESS_FAILED_REASON,
        ICoreWebView2ProcessFailedEventArgs, ICoreWebView2ProcessFailedEventArgs2,
    };
    use webview2_com::ProcessFailedEventHandler;
    use windows::core::Interface;

    use crate::crash::{self, WindowsFailure};
    use crate::debug::{self, Level};

    /// Adds the handler, which WebView2 calls on the UI thread. The render
    /// process's end is the window's crash; a helper's is a WARN; the
    /// browser process's cannot be recovered in this window, so the app
    /// exits with status 1, through `RunEvent::ExitRequested`, whose
    /// `shutdown` stops the backend; an unresponsive page is left alone.
    /// The helpers and the browser process serve every window, and each
    /// window hears of their end, so only the main window acts on it.
    pub(super) fn watch(webview: PlatformWebview, app: AppHandle, label: String) {
        let main = label == super::MAIN_LABEL;
        let handler = ProcessFailedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else {
                return Ok(());
            };
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            // SAFETY: a COM call on the UI thread, where WebView2 raises the
            // event.
            unsafe { args.ProcessFailedKind(&mut kind)? };
            match crash::windows_failure(kind.0) {
                WindowsFailure::Renderer => {
                    super::page_process_gone(&app, &label, render_reason(&args));
                }
                WindowsFailure::Helper(name) if main => {
                    debug::log(Level::Warn, &crash::helper_line(name));
                }
                WindowsFailure::Browser if main => {
                    debug::log(Level::Error, &crash::gone_line(crash::BROWSER_GONE));
                    debug::log(Level::Error, crash::CANNOT_RECOVER);
                    app.exit(1);
                }
                WindowsFailure::Helper(_) | WindowsFailure::Browser | WindowsFailure::Ignored => {}
            }
            Ok(())
        }));
        let mut token = 0i64;
        // SAFETY: COM calls on the UI thread, where `with_webview` runs this.
        let added = unsafe {
            webview
                .controller()
                .CoreWebView2()
                .and_then(|core| core.add_ProcessFailed(&handler, &mut token))
        };
        if let Err(e) = added {
            debug::log(
                Level::Warn,
                &format!("Could not watch the window's page process: {e}"),
            );
        }
    }

    /// The render process's reason in Electron's words, from
    /// `ICoreWebView2ProcessFailedEventArgs2`; none from a WebView2 runtime
    /// too old to give one.
    fn render_reason(args: &ICoreWebView2ProcessFailedEventArgs) -> Option<&'static str> {
        let args = args.cast::<ICoreWebView2ProcessFailedEventArgs2>().ok()?;
        let mut reason = COREWEBVIEW2_PROCESS_FAILED_REASON::default();
        // SAFETY: as in `watch`'s handler.
        unsafe { args.Reason(&mut reason) }.ok()?;
        Some(crash::windows_reason(reason.0))
    }
}

/// Windows: downloads through WebView2's own download screen, with the
/// wrapper's rules applied in `DownloadStarting`. Tauri's `on_download` is not set: with it, wry would hide that
/// screen and save silently (`wry-0.58.2/src/webview2/mod.rs:964-979`).
#[cfg(windows)]
mod download_watch {
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use tauri::webview::PlatformWebview;
    use url::Url;
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_DOWNLOAD_STATE, COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED,
        COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED, ICoreWebView2_4,
    };
    use webview2_com::{DownloadStartingEventHandler, StateChangedEventHandler, take_pwstr};
    use windows::core::{Interface, PWSTR};

    use crate::debug::{self, Level};
    use crate::permissions::page_allows;
    use crate::session::Session;
    use crate::urls::NavPolicy;
    use crate::web_downloads::{
        DownloadStep, download_step, failed_line, failed_text, finished_line,
    };

    /// Adds the handler, which WebView2 calls on the UI thread. A download
    /// is cancelled unless the window shows the app page and its
    /// `ResultFilePath` sits directly in `downloads`; otherwise `Handled`
    /// stays false, so WebView2's screen runs, and the operation's end is
    /// logged.
    pub(super) fn watch(
        webview: PlatformWebview,
        session: Arc<Session>,
        nav: Arc<Mutex<NavPolicy>>,
        downloads: Option<PathBuf>,
    ) {
        let handler = DownloadStartingEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else {
                return Ok(());
            };
            // SAFETY: COM calls on the UI thread, where WebView2 raises the
            // event; `take_pwstr` frees each string.
            let (operation, address, result) = unsafe {
                let operation = args.DownloadOperation()?;
                let mut address = PWSTR::null();
                operation.Uri(&mut address)?;
                let mut result = PWSTR::null();
                args.ResultFilePath(&mut result)?;
                (
                    operation,
                    take_pwstr(address),
                    PathBuf::from(take_pwstr(result)),
                )
            };
            let page_ok = page_allows(session.top_page().as_ref(), super::lock(&nav).app_origin());
            let step = download_step(page_ok, downloads.as_deref(), &result);
            let url = match (Url::parse(&address), step) {
                (Ok(url), DownloadStep::Save(_)) => url,
                (url, _) => {
                    // SAFETY: as above.
                    unsafe { args.SetCancel(true)? };
                    let line = url.map_or_else(|_| failed_text(&address), |url| failed_line(&url));
                    debug::log(Level::Warn, &line);
                    return Ok(());
                }
            };
            let ended = StateChangedEventHandler::create(Box::new(move |operation, _| {
                let Some(operation) = operation else {
                    return Ok(());
                };
                let mut state = COREWEBVIEW2_DOWNLOAD_STATE::default();
                // SAFETY: as above, on the UI thread, where WebView2 raises
                // the operation's events.
                unsafe { operation.State(&mut state)? };
                if state == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED {
                    let mut path = PWSTR::null();
                    // SAFETY: as above.
                    unsafe { operation.ResultFilePath(&mut path)? };
                    let path = PathBuf::from(take_pwstr(path));
                    debug::log(Level::Info, &finished_line(&url, Some(&path)));
                } else if state == COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED {
                    debug::log(Level::Warn, &failed_line(&url));
                }
                Ok(())
            }));
            let mut token = 0i64;
            // SAFETY: as above.
            unsafe { operation.add_StateChanged(&ended, &mut token)? };
            Ok(())
        }));
        let mut token = 0i64;
        // SAFETY: COM calls on the UI thread, where `with_webview` runs this.
        let added = unsafe {
            webview
                .controller()
                .CoreWebView2()
                .and_then(|core| core.cast::<ICoreWebView2_4>())
                .and_then(|core| core.add_DownloadStarting(&handler, &mut token))
        };
        if let Err(e) = added {
            debug::log(
                Level::Warn,
                &format!("Could not watch the window's downloads: {e}"),
            );
        }
    }
}

/// The accelerator, as [`menus::spec`](crate::menus::spec) spells it, of a
/// key pressed in a focused page on Windows, or `None` for a key
/// that is no menu's. `key` is the virtual-key code, which for a letter or a
/// digit is its ASCII code. A key held down counts once, and Alt is in none
/// of them, as AltGr comes as Ctrl and Alt.
pub fn page_accel(
    key: u32,
    ctrl: bool,
    shift: bool,
    alt: bool,
    repeat: bool,
) -> Option<&'static str> {
    /// `VK_F11`, `VK_OEM_PLUS` (the `=` key) and `VK_OEM_MINUS`.
    const F11: u32 = 0x7A;
    const EQUALS: u32 = 0xBB;
    const MINUS: u32 = 0xBD;

    if alt || repeat {
        return None;
    }
    Some(match (key, ctrl, shift) {
        (F11, false, false) => "F11",
        (EQUALS, true, false) => "CmdOrCtrl+=",
        (MINUS, true, false) => "CmdOrCtrl+-",
        // 0, I, L, M, R and W.
        (0x30, true, false) => "CmdOrCtrl+0",
        (0x49, true, true) => "Ctrl+Shift+I",
        (0x4C, true, false) => "CmdOrCtrl+L",
        (0x4D, true, false) => "CmdOrCtrl+M",
        (0x52, true, false) => "CmdOrCtrl+R",
        (0x52, true, true) => "Shift+CmdOrCtrl+R",
        (0x57, true, false) => "Ctrl+W",
        _ => return None,
    })
}

/// Windows: the menu's keys pressed in a focused page. Tauri
/// translates accelerators in the event loop's message hook, which keys
/// typed into WebView2 do not reach.
#[cfg(windows)]
mod page_keys {
    use std::fmt::Display;

    use tauri::webview::PlatformWebview;
    use tauri::{AppHandle, Manager};
    use webview2_com::AcceleratorKeyPressedEventHandler;
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_KEY_EVENT_KIND, COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN,
        COREWEBVIEW2_PHYSICAL_KEY_STATUS,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyState, VIRTUAL_KEY, VK_CONTROL, VK_MENU, VK_SHIFT,
    };

    use crate::app::{self, AppState};
    use crate::debug::{self, Level};
    use crate::menus::id_for_accel;

    /// Adds the handler, which WebView2 calls on the UI thread. A key of a
    /// menu item is marked handled and does what the item does; any other
    /// goes on to the page.
    pub(super) fn watch(webview: PlatformWebview, app: AppHandle) {
        let handler = AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else {
                return Ok(());
            };
            let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
            let mut key = 0u32;
            let mut status = COREWEBVIEW2_PHYSICAL_KEY_STATUS::default();
            // SAFETY: COM calls on the UI thread, where WebView2 raises the
            // event.
            unsafe {
                args.KeyEventKind(&mut kind)?;
                args.VirtualKey(&mut key)?;
                args.PhysicalKeyStatus(&mut status)?;
            }
            if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN {
                return Ok(());
            }
            let repeat = status.WasKeyDown.as_bool();
            let accel = super::page_accel(
                key,
                is_down(VK_CONTROL),
                is_down(VK_SHIFT),
                is_down(VK_MENU),
                repeat,
            );
            let entries = &app.state::<AppState>().menu_entries;
            if let Some(id) = accel.and_then(|accel| id_for_accel(entries, accel)) {
                // SAFETY: as above.
                unsafe { args.SetHandled(true)? };
                app::on_menu_id(&app, id);
            }
            Ok(())
        }));
        let mut token = 0i64;
        // SAFETY: a COM call on the UI thread, where `with_webview` runs
        // this.
        let added = unsafe {
            webview
                .controller()
                .add_AcceleratorKeyPressed(&handler, &mut token)
        };
        if let Err(e) = added {
            debug::log(Level::Warn, &not_watched_line(&e));
        }
    }

    /// The WARN when the handler could not be added.
    pub(super) fn not_watched_line(error: &dyn Display) -> String {
        format!("Could not watch the window's keys: {error}")
    }

    /// Whether `key` was down when the key event now handled was sent.
    fn is_down(key: VIRTUAL_KEY) -> bool {
        // SAFETY: reads this thread's key state and has no preconditions.
        unsafe { GetKeyState(i32::from(key.0)) < 0 }
    }
}

/// macOS: the console relay's `WKScriptMessageHandler` of the wrapper's
/// own, which takes only the main frame's messages.
#[cfg(target_os = "macos")]
mod console_relay {
    use std::sync::Arc;

    use objc2::rc::Retained;
    use objc2::runtime::{NSObject, ProtocolObject};
    use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
    use objc2_foundation::{NSObjectProtocol, NSString};
    use objc2_web_kit::{WKScriptMessage, WKScriptMessageHandler, WKUserContentController};
    use tauri::webview::PlatformWebview;

    use crate::debug::{self, Level};
    use crate::relay::{HANDLER, Relay, parse_message};

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[ivars = Arc<Relay>]
        struct ShinytauriConsoleHandler;

        unsafe impl NSObjectProtocol for ShinytauriConsoleHandler {}

        unsafe impl WKScriptMessageHandler for ShinytauriConsoleHandler {
            #[unsafe(method(userContentController:didReceiveScriptMessage:))]
            fn did_receive(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
                // SAFETY: WebKit calls this on the main thread with a live
                // message.
                let (main_frame, body) =
                    unsafe { (message.frameInfo().isMainFrame(), message.body()) };
                if !main_frame {
                    return;
                }
                let text = body.downcast::<NSString>().ok().map(|text| text.to_string());
                self.ivars().take(text.as_deref().and_then(parse_message));
            }
        }
    );

    /// Adds the handler under [`HANDLER`], on the main thread, where
    /// `with_webview` runs this. The web view's content controller keeps it
    /// from then on.
    pub(super) fn listen(webview: PlatformWebview, relay: Arc<Relay>) {
        let Some(mtm) = MainThreadMarker::new() else {
            debug::log(
                Level::Warn,
                "Could not relay the page's console: not on the main thread",
            );
            return;
        };
        // SAFETY: `controller` is the window's WKUserContentController,
        // alive while `with_webview` runs this on the main thread.
        let controller =
            unsafe { Retained::retain(webview.controller().cast::<WKUserContentController>()) };
        let Some(controller) = controller else {
            debug::log(
                Level::Warn,
                "Could not relay the page's console: the web view has no content controller",
            );
            return;
        };
        let handler = mtm.alloc::<ShinytauriConsoleHandler>().set_ivars(relay);
        // SAFETY: NSObject's `init` on a fresh allocation.
        let handler: Retained<ShinytauriConsoleHandler> =
            unsafe { msg_send![super(handler), init] };
        // SAFETY: on the main thread, as above; no other handler has this
        // name, so WebKit raises no exception.
        unsafe {
            controller.addScriptMessageHandler_name(
                ProtocolObject::from_ref(&*handler),
                &NSString::from_str(HANDLER),
            );
        }
    }
}

/// Linux: the console relay, through WebKitGTK's `script-message-received`
/// for [`HANDLER`](crate::relay::HANDLER). Any frame can post to
/// it, and the signal names no frame. wry's own handler, connected for
/// every name, gets each post too (`wry-0.58.2/src/webkitgtk/mod.rs:732`),
/// so Tauri's IPC refuses it, reaching no command, and answers it with one
/// `console.error` in the page, which [`RELAY_JS`] does not relay.
#[cfg(target_os = "linux")]
mod console_relay {
    use std::sync::Arc;

    use tauri::webview::PlatformWebview;
    use webkit2gtk::{UserContentManagerExt, WebViewExt};

    use crate::debug::{self, Level};
    use crate::relay::{HANDLER, Relay, parse_message};

    /// Connects the signal for [`HANDLER`] alone, then registers the
    /// handler, as WebKitGTK asks. GTK raises the signal on the main
    /// thread.
    pub(super) fn listen(webview: PlatformWebview, relay: Arc<Relay>) {
        let Some(manager) = webview.inner().user_content_manager() else {
            debug::log(
                Level::Warn,
                "Could not relay the page's console: the web view has no content manager",
            );
            return;
        };
        manager.connect_script_message_received(Some(HANDLER), move |_, result| {
            let text = result.js_value().map(|value| value.to_string());
            relay.take(text.as_deref().and_then(parse_message));
        });
        if !manager.register_script_message_handler(HANDLER) {
            debug::log(
                Level::Warn,
                "Could not relay the page's console: the handler could not be registered",
            );
        }
    }
}

/// Windows: the console relay through the DevTools protocol's
/// `Runtime.consoleAPICalled` and `Runtime.exceptionThrown` (no page script), and failed loads from `NavigationCompleted`. Which frame sent a Runtime event is not checked.
#[cfg(windows)]
mod console_relay {
    use std::sync::Arc;

    use tauri::webview::PlatformWebview;
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_WEB_ERROR_STATUS, COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED,
        ICoreWebView2,
    };
    use webview2_com::{
        CallDevToolsProtocolMethodCompletedHandler, DevToolsProtocolEventReceivedEventHandler,
        NavigationCompletedEventHandler, take_pwstr,
    };
    use windows::core::{BOOL, PCWSTR, PWSTR, w};

    use crate::debug::{self, Level};
    use crate::relay::{
        Relay, RelayMessage, WEBVIEW2_DESCRIPTION, from_console_api_called, from_exception_thrown,
        load_failure_line,
    };

    /// How a Runtime event's parameters become a message.
    type Reader = fn(&str) -> Option<RelayMessage>;

    /// Listens to both Runtime events, then enables the Runtime domain, and
    /// watches the window's loads, on the UI thread, where `with_webview`
    /// runs this.
    pub(super) fn listen(webview: PlatformWebview, relay: Arc<Relay>) {
        // SAFETY: COM calls on the UI thread, where `with_webview` runs this.
        let core = match unsafe { webview.controller().CoreWebView2() } {
            Ok(core) => core,
            Err(e) => {
                debug::log(
                    Level::Warn,
                    &format!("Could not relay the page's console: {e}"),
                );
                return;
            }
        };
        if let Err(e) = listen_to_runtime(&core, relay) {
            debug::log(
                Level::Warn,
                &format!("Could not relay the page's console: {e}"),
            );
        }
        if let Err(e) = watch_loads(&core) {
            debug::log(
                Level::Warn,
                &format!("Could not watch the window's loads: {e}"),
            );
        }
    }

    fn listen_to_runtime(core: &ICoreWebView2, relay: Arc<Relay>) -> windows::core::Result<()> {
        let events: [(PCWSTR, Reader); 2] = [
            (w!("Runtime.consoleAPICalled"), from_console_api_called),
            (w!("Runtime.exceptionThrown"), from_exception_thrown),
        ];
        for (event, read) in events {
            let relay = Arc::clone(&relay);
            let handler =
                DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else {
                        return Ok(());
                    };
                    let mut json = PWSTR::null();
                    // SAFETY: a COM call on the UI thread, where WebView2
                    // raises the event; `take_pwstr` frees the string.
                    unsafe { args.ParameterObjectAsJson(&mut json)? };
                    relay.take(read(&take_pwstr(json)));
                    Ok(())
                }));
            let mut token = 0i64;
            // SAFETY: COM calls on the UI thread, as above.
            unsafe {
                core.GetDevToolsProtocolEventReceiver(event)?
                    .add_DevToolsProtocolEventReceived(&handler, &mut token)?;
            }
        }
        let enabled = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(
            |result: windows::core::Result<()>, _| {
                if let Err(e) = result {
                    debug::log(
                        Level::Warn,
                        &format!("Could not relay the page's console: {e}"),
                    );
                }
                Ok(())
            },
        ));
        // SAFETY: a COM call on the UI thread, as above.
        unsafe { core.CallDevToolsProtocolMethod(w!("Runtime.enable"), w!("{}"), &enabled) }
    }

    /// Logs each main-frame load that failed, except a cancelled one, which
    /// is the wrapper's own refusal. The address is the
    /// web view's `Source`, as wry reads it for the same event
    /// (`wry-0.58.2/src/webview2/mod.rs:774-781`, `:1542-1545`).
    fn watch_loads(core: &ICoreWebView2) -> windows::core::Result<()> {
        let handler = NavigationCompletedEventHandler::create(Box::new(|webview, args| {
            let (Some(webview), Some(args)) = (webview, args) else {
                return Ok(());
            };
            let mut success = BOOL::default();
            let mut status = COREWEBVIEW2_WEB_ERROR_STATUS::default();
            // SAFETY: COM calls on the UI thread, where WebView2 raises the
            // event.
            unsafe {
                args.IsSuccess(&mut success)?;
                args.WebErrorStatus(&mut status)?;
            }
            if success.as_bool() || status == COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
                return Ok(());
            }
            let mut url = PWSTR::null();
            // SAFETY: as above; `take_pwstr` frees the string.
            unsafe { webview.Source(&mut url)? };
            debug::log(
                Level::Error,
                &load_failure_line(&take_pwstr(url), WEBVIEW2_DESCRIPTION, i64::from(status.0)),
            );
            Ok(())
        }));
        let mut token = 0i64;
        // SAFETY: a COM call on the UI thread, where `with_webview` runs
        // this.
        unsafe { core.add_NavigationCompleted(&handler, &mut token) }
    }
}

/// Loads a shell page: permits it, then navigates there. The caller marks
/// the log first (`backend::retry` does).
pub fn show_shell(window: &WebviewWindow, state: &AppState, page: &str) -> tauri::Result<()> {
    navigate_to_shell(window, &state.nav, shell_page_url(page, cfg!(windows)))
}

/// Loads the app from its server on `port`, which becomes the app origin
/// and, in the session, the address the app was last loaded from.
pub fn show_app(window: &WebviewWindow, state: &AppState, port: u16) -> tauri::Result<()> {
    lock(&state.nav).set_app_origin(Some(format!("http://127.0.0.1:{port}")));
    let url = app_url(port);
    state.session.app_loaded(&url);
    navigate_to_app(window, &url)
}

/// Permits the shell page at `url` in `nav`, then navigates there. When the
/// navigation cannot start, the permit is taken back.
fn navigate_to_shell(
    window: &WebviewWindow,
    nav: &Mutex<NavPolicy>,
    url: Url,
) -> tauri::Result<()> {
    lock(nav).permit_shell(url.clone());
    window
        .navigate(url.clone())
        .inspect_err(|_| lock(nav).withdraw_permit(&url))
}

/// Marks the app navigation, then navigates to `url`, whose origin is
/// already the app origin.
fn navigate_to_app(window: &WebviewWindow, url: &Url) -> tauri::Result<()> {
    mark("app_navigation", None);
    window.navigate(url.clone())
}

/// The main window as a suite's controller and the session's screens
/// drive it.
pub struct WindowShell {
    window: WebviewWindow,
    nav: Arc<Mutex<NavPolicy>>,
    session: Arc<Session>,
}

impl WindowShell {
    /// The shell of `window`, whose navigation rules are `nav`, which
    /// tells `session` the address of each app it loads.
    pub fn new(
        window: WebviewWindow,
        nav: Arc<Mutex<NavPolicy>>,
        session: Arc<Session>,
    ) -> WindowShell {
        WindowShell {
            window,
            nav,
            session,
        }
    }
}

impl SuiteShell for WindowShell {
    fn show_page(&self, page: &'static str) {
        let url = shell_page_url(page, cfg!(windows));
        if let Err(e) = navigate_to_shell(&self.window, &self.nav, url) {
            debug::log(Level::Error, &format!("Could not show the shell page: {e}"));
        }
    }

    fn show_startup(&self, app_id: &str) {
        if let Err(e) = self.show_screen(Some(app_id)) {
            debug::log(Level::Error, &format!("Could not show the shell page: {e}"));
        }
    }

    fn show_screen(&self, app_id: Option<&str>) -> Result<(), String> {
        let page = shell_page_url(LIFECYCLE_PAGE, cfg!(windows));
        let url = match app_id {
            Some(id) => with_app(&page, id),
            None => page,
        };
        navigate_to_shell(&self.window, &self.nav, url).map_err(|e| e.to_string())
    }

    fn load_app(&self, url: &Url) {
        self.session.app_loaded(url);
        if let Err(e) = navigate_to_app(&self.window, url) {
            debug::log(Level::Error, &format!("Could not load the app: {e}"));
        }
    }
}

/// Whether `url` is the shell page `page`, query and fragment aside.
pub fn is_shell_page(url: &Url, page: &str, windows: bool) -> bool {
    let mut url = url.clone();
    url.set_query(None);
    url.set_fragment(None);
    url == shell_page_url(page, windows)
}

/// Whether `url` is one of the shell pages, the lifecycle page or the
/// launcher, query and fragment aside.
fn is_any_shell_page(url: &Url, windows: bool) -> bool {
    [LIFECYCLE_PAGE, LAUNCHER_PAGE]
        .iter()
        .any(|page| is_shell_page(url, page, windows))
}

/// The page a finished load shows, for a suite's controller:
/// the launcher, the suite's other shell page, an `http` page of the app
/// origin, or `None` for anything else, `about:blank` included, which `nav`
/// counts as the app's whatever its origin.
pub fn page_kind(nav: &NavPolicy, url: &Url, windows: bool) -> Option<Page> {
    if is_shell_page(url, LAUNCHER_PAGE, windows) {
        Some(Page::Launcher)
    } else if is_shell_page(url, LIFECYCLE_PAGE, windows) {
        Some(Page::Shell)
    } else if url.scheme() == "http" && nav.is_app_url(url) {
        Some(Page::App)
    } else {
        None
    }
}

/// Pairs the main window's finished loads with its started ones. Every
/// system reports a load as started once it commits. WebView2 also reports
/// a navigation that ended before it committed, a cancelled one, as
/// finished with no start before it, under the URL of the page still shown:
/// wry 0.58.2 raises `Finished` from `NavigationCompleted` whatever its
/// `IsSuccess`, and reads the URL from `Source()`
/// (`wry-0.58.2/src/webview2/mod.rs:774-781`, `:1542-1545`).
#[derive(Debug, Default)]
struct PageLoads {
    started: AtomicBool,
}

impl PageLoads {
    /// A load has started.
    fn started(&self) {
        self.started.store(true, SeqCst);
    }

    /// A load has finished: whether a started load was waiting for it,
    /// which it then ends.
    fn finished(&self) -> bool {
        self.started.swap(false, SeqCst)
    }
}

/// Hands a finished load to a suite's controller as the page `url` shows, unless no started load was waiting for it. On
/// Windows such a finish is a cancelled navigation that names the page
/// still shown. The first shinylive pick's lifecycle page, cancelled by the
/// app's navigation, would read as the launcher, and the launcher takes the
/// next preset `select_app`.
fn finish_for_suite(
    suite: &Arc<Suite>,
    loads: &PageLoads,
    nav: &Mutex<NavPolicy>,
    url: &Url,
    windows: bool,
) {
    if !loads.finished() {
        debug::debug(&format!(
            "No load started before this finish; the suite ignores it: {url}"
        ));
        return;
    }
    // The controller takes `nav` itself, so the guard goes before it is
    // called.
    let page = {
        let nav = lock(nav);
        page_kind(&nav, url, windows)
    };
    if let Some(page) = page {
        suite.page_finished(page);
    }
}

/// `http://127.0.0.1:<port>/`.
fn app_url(port: u16) -> Url {
    Url::parse(&format!("http://127.0.0.1:{port}/")).expect("a loopback URL with a port parses")
}

/// The navigation handler: whether the main window may load `url`. Its lines
/// cut the address. A suite hears of a closed app's page that it refused.
fn allow_navigation(
    nav: &Mutex<NavPolicy>,
    no_open: bool,
    suite: Option<&Arc<Suite>>,
    url: &Url,
) -> bool {
    let (decision, outside) = {
        let mut policy = lock(nav);
        let decision = policy.decide(url);
        (decision, policy.is_outside(url))
    };
    match decision {
        NavDecision::Allow => {
            if outside {
                debug::debug(&format!(
                    "Allowed outside navigation (may be a frame): {}",
                    shorten_for_log(url.as_str())
                ));
            }
            true
        }
        NavDecision::OpenExternal => {
            open_in_browser(url, no_open);
            false
        }
        NavDecision::Block => {
            warn_and_debug(&format!(
                "Blocked navigation to {}",
                shorten_for_log(url.as_str())
            ));
            false
        }
        NavDecision::NoAppOpen => {
            log_blocked(url);
            if let Some(suite) = suite {
                suite.app_load_refused();
            }
            false
        }
    }
}

/// The new-window handler: outside addresses open in the browser, and no
/// window is ever opened, the app's own address included. Any other refusal is upstream's WARN, its address cut.
fn handle_new_window<R: Runtime>(
    nav: &Mutex<NavPolicy>,
    no_open: bool,
    url: &Url,
) -> NewWindowResponse<R> {
    let decision = lock(nav).decide_new_window(url);
    match decision {
        NavDecision::OpenExternal => open_in_browser(url, no_open),
        NavDecision::NoAppOpen => log_blocked(url),
        NavDecision::Allow | NavDecision::Block => warn_and_debug(&format!(
            "Blocked a new window for {}",
            shorten_for_log(url.as_str())
        )),
    }
    NewWindowResponse::Deny
}

/// Logs `line` at WARN and as a debug line, which the smoke harness reads.
pub(crate) fn warn_and_debug(line: &str) {
    debug::log(Level::Warn, line);
    debug::debug(line);
}

/// Logs, at INFO and as a debug line, a loopback address refused while no app
/// is shown.
pub(crate) fn log_blocked(url: &Url) {
    log_refused(url.as_str(), "no app is open");
}

/// Logs, at INFO and as a debug line, a help address that is not opened, which
/// need not be an address at all.
pub(crate) fn log_bad_address(text: &str) {
    log_refused(text, "not a web or mail address");
}

fn log_refused(address: &str, why: &str) {
    let line = blocked_line(address, why);
    debug::log(Level::Info, &line);
    debug::debug(&line);
}

/// `Blocked <address>: <why>`, the address cut.
fn blocked_line(address: &str, why: &str) -> String {
    format!("Blocked {}: {why}", shorten_for_log(address))
}

/// Opens `url` in the browser or mail client, or only prints it when
/// `no_open` is set. The lines cut the address.
pub(crate) fn open_in_browser(url: &Url, no_open: bool) {
    let shown = shorten_for_log(url.as_str());
    if no_open {
        debug::debug(&format!("Would open in the browser: {shown}"));
        return;
    }
    debug::debug(&format!("Opening in the browser: {shown}"));
    open_off_thread(url.to_string(), open_as_user, debug::log);
}

/// Opens the folder `path` in the system's file manager, or only prints it
/// when `no_open` is set. A folder that does not open leaves
/// [`open_off_thread`]'s WARN.
pub fn open_path(path: &Path, no_open: bool) {
    if no_open {
        debug::debug(&format!("Would open the folder: {}", path.display()));
        return;
    }
    open_off_thread(path.to_path_buf(), open_as_user, debug::log);
}

/// Opens `target` with the system's default handler, as `open::that` does.
///
/// On Linux, each launcher `open` tries (`xdg-open`, then `gio`, `gnome-open`
/// and the `kde-open`s) starts with the user's own environment, not the one an
/// AppImage's `AppRun` set, so neither it nor the browser it starts loads the
/// image's libraries. `open` leaves that to its caller (open 5.4.5
/// `src/unix.rs`:50-52). macOS and Windows keep `open::that`, which there
/// stops at the first launcher that fails.
fn open_as_user<T: AsRef<OsStr>>(target: &T) -> io::Result<()> {
    match Os::current() {
        Os::Linux => first_launcher_that_works(
            launchers_on(Os::Linux, target, |name| std::env::var_os(name)),
            Command::status,
        ),
        Os::Mac | Os::Windows => open::that(target),
    }
}

/// `open`'s launchers for `target` on this system, in its order, each with
/// stdin, stdout and stderr null, as `open::that` runs them, and with the
/// changes of [`user_env_changes`] for `os`, `var` reading the wrapper's
/// environment.
fn launchers_on(
    os: Os,
    target: impl AsRef<OsStr>,
    var: impl Fn(&str) -> Option<OsString>,
) -> Vec<Command> {
    let changes = user_env_changes(os, var);
    open::commands(target)
        .into_iter()
        .map(|mut launcher| {
            launcher
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            apply_env(&mut launcher, &changes);
            launcher
        })
        .collect()
}

/// Runs each of `launchers` with `run`, in turn, until one exits with
/// success, as `open::that` runs them on Linux, where a launcher that fails
/// or is not installed hands on to the next (open 5.4.5 `src/lib.rs`
/// `try_launchers`). When none works, the error is the first failed exit,
/// else the error of the last launcher that could not start.
fn first_launcher_that_works(
    launchers: Vec<Command>,
    mut run: impl FnMut(&mut Command) -> io::Result<ExitStatus>,
) -> io::Result<()> {
    let mut first_failure = None;
    let mut last_start_error = None;
    for mut launcher in launchers {
        match run(&mut launcher) {
            Ok(status) if status.success() => return Ok(()),
            Ok(status) => {
                first_failure.get_or_insert_with(|| {
                    let program = launcher.get_program().to_string_lossy();
                    io::Error::other(format!("{program} failed with {status}"))
                });
            }
            Err(e) => last_start_error = Some(e),
        }
    }
    Err(first_failure
        .or(last_start_error)
        .unwrap_or_else(|| io::Error::other("no launcher to open it with")))
}

/// Runs `opener` on `target`, an address or a folder, in a thread of its own
/// and logs its error as upstream's WARN `Could not open <url>: <message>`,
/// the target cut, so a failed launch leaves a trace.
/// The handlers run on the UI thread, and the opener waits for the launcher,
/// which can block. This is what `open::that_in_background` does, with the
/// result read, not dropped.
fn open_off_thread<T, O, L>(target: T, opener: O, log: L)
where
    T: AsRef<OsStr> + Send + 'static,
    O: FnOnce(&T) -> io::Result<()> + Send + 'static,
    L: FnOnce(Level, &str) + Send + 'static,
{
    thread::spawn(move || {
        if let Err(e) = opener(&target) {
            let shown = target.as_ref().to_string_lossy();
            log(
                Level::Warn,
                &format!("Could not open {}: {e}", shorten_for_log(&shown)),
            );
        }
    });
}

/// Shows the window the first time it is called, and says whether it did;
/// then opens DevTools when `open_devtools`.
fn show_once(window: &WebviewWindow, shown: &AtomicBool, open_devtools: bool) -> bool {
    if shown.swap(true, SeqCst) {
        return false;
    }
    if let Err(e) = window.show() {
        debug::log(Level::Error, &format!("Could not show the window: {e}"));
    }
    // A `run_tauri_app()` build asks for DevTools as the window first
    // shows; a build without the feature has none to open.
    #[cfg(feature = "devtools")]
    if open_devtools {
        window.open_devtools();
    }
    #[cfg(not(feature = "devtools"))]
    let _ = open_devtools;
    true
}

fn lock(nav: &Mutex<NavPolicy>) -> MutexGuard<'_, NavPolicy> {
    nav.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps_manifest::parse_apps_manifest;
    use crate::backend::Discoveries;
    use crate::prompt::{LifecycleAction, Presets};
    use crate::status::StatusLog;
    use crate::suite::SuiteParts;
    use serde_json::json;
    use std::sync::mpsc;

    /// Workers of macOS 15 (kernel 24) and 26 (kernel 25) have the room.
    #[cfg(target_os = "macos")]
    #[test]
    fn r_runs_on_the_page_from_macos_27_on() {
        for release in ["24.6.0", "25.0.0", "25.6.1", "", "x"] {
            assert!(!needs_r_on_page(release), "{release}");
        }
        for release in ["27.0.0", "27.2.0", "28.0.0", "100.1"] {
            assert!(needs_r_on_page(release), "{release}");
        }
        let major = kernel_release().split('.').next().map(str::parse::<u32>);
        assert!(matches!(major, Some(Ok(20..))), "{}", kernel_release());
    }

    /// How long a test waits for the launcher's thread.
    const WAIT: Duration = Duration::from_secs(10);

    /// A log function that sends each line it gets to `tx`.
    fn log_to(tx: mpsc::Sender<(Level, String)>) -> impl FnOnce(Level, &str) + Send + 'static {
        move |level, line: &str| tx.send((level, line.to_string())).unwrap()
    }

    #[test]
    fn a_failed_browser_launch_is_logged_as_a_warning() {
        let (tx, rx) = mpsc::channel();
        open_off_thread(
            "https://example.org/".to_string(),
            |target| Err(io::Error::other(format!("no handler for {target}"))),
            log_to(tx),
        );
        assert_eq!(
            rx.recv_timeout(WAIT).unwrap(),
            (
                Level::Warn,
                "Could not open https://example.org/: no handler for https://example.org/"
                    .to_string()
            )
        );
    }

    /// The line cuts a long address; the opener gets it whole.
    #[test]
    fn a_failed_launch_cuts_a_long_address() {
        let long = format!("https://example.org/{}", "a".repeat(300));
        let (tx, rx) = mpsc::channel();
        open_off_thread(
            long.clone(),
            |target| Err(io::Error::other(format!("{} characters", target.len()))),
            log_to(tx),
        );
        assert_eq!(
            rx.recv_timeout(WAIT).unwrap(),
            (
                Level::Warn,
                format!("Could not open {}: 320 characters", shorten_for_log(&long))
            )
        );
    }

    /// `SHINYTAURI_NO_OPEN` prints the folder instead of opening it.
    #[test]
    fn open_path_prints_under_no_open() {
        debug::set_quiet_stderr(true);
        let watch = debug::watch_log();
        let folder = Path::new("open-path-test").join("logs");
        open_path(&folder, true);
        let line = format!("DEBUG Would open the folder: {}", folder.display());
        let lines = watch.lines();
        assert!(lines.contains(&line), "{lines:#?}");
    }

    /// A folder that does not open leaves the opener's WARN.
    #[test]
    fn open_path_warns_of_a_folder_that_does_not_open() {
        let folder = Path::new("open-path-test").join("gone");
        let (tx, rx) = mpsc::channel();
        open_off_thread(
            folder.clone(),
            |target| Err(io::Error::other(format!("no folder {}", target.display()))),
            log_to(tx),
        );
        let shown = folder.display();
        assert_eq!(
            rx.recv_timeout(WAIT).unwrap(),
            (
                Level::Warn,
                format!("Could not open {shown}: no folder {shown}")
            )
        );
    }

    /// A new window is never opened. One for the app's own
    /// address, or one that is neither the app's nor outside, is refused
    /// with upstream's WARN, its address cut.
    #[test]
    fn new_window_refusals_are_warned() {
        debug::set_quiet_stderr(true);
        let watch = debug::watch_log();
        let nav = Mutex::new(NavPolicy::new(
            vec![shell_page_url(LIFECYCLE_PAGE, false)],
            true,
        ));
        lock(&nav).set_app_origin(Some("http://127.0.0.1:3838".to_string()));
        let long = format!("tel:{}", "1".repeat(300));
        for target in ["http://127.0.0.1:3838/x", "tel:1", &long] {
            let response =
                handle_new_window::<tauri::Wry>(&nav, true, &Url::parse(target).unwrap());
            assert!(matches!(response, NewWindowResponse::Deny), "{target}");
        }
        let lines = watch.lines();
        for target in ["http://127.0.0.1:3838/x", "tel:1", &shorten_for_log(&long)] {
            let line = format!("WARN Blocked a new window for {target}");
            assert!(lines.contains(&line), "{line} in {lines:#?}");
        }
    }

    #[test]
    fn the_caller_does_not_wait_for_the_launcher() {
        let (release, released) = mpsc::channel::<()>();
        let (tx, rx) = mpsc::channel();
        open_off_thread(
            "https://example.org/".to_string(),
            move |_| {
                released
                    .recv_timeout(WAIT)
                    .map_err(|_| io::Error::other("the caller waited for the launcher"))
            },
            log_to(tx),
        );
        // A caller that waited would get here only after the launcher gave
        // up, and this send would then fail.
        release.send(()).unwrap();
        // A launch that works logs nothing: the thread ends and drops the log
        // function unused.
        assert_eq!(
            rx.recv_timeout(WAIT),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }

    /// The wrapper's environment in an AppImage mounted at
    /// `/tmp/.mount_abc`, whose `AppRun` put its folders in front of `PATH`
    /// and `LD_LIBRARY_PATH` and set `PYTHONHOME`.
    fn appimage_env(name: &str) -> Option<OsString> {
        match name {
            "APPDIR" => Some("/tmp/.mount_abc"),
            "PATH" => Some("/tmp/.mount_abc/usr/bin/:/usr/local/bin:/usr/bin"),
            "LD_LIBRARY_PATH" => Some("/tmp/.mount_abc/usr/lib/:/opt/mine:"),
            "PYTHONHOME" => Some("/tmp/.mount_abc/usr/"),
            "HOME" => Some("/home/u"),
            _ => None,
        }
        .map(OsString::from)
    }

    /// The changes `command` makes to the inherited environment, by name.
    fn env_changes(command: &Command) -> Vec<(String, Option<String>)> {
        let text = |s: &std::ffi::OsStr| s.to_string_lossy().into_owned();
        let mut changes: Vec<_> = command
            .get_envs()
            .map(|(name, value)| (text(name), value.map(text)))
            .collect();
        changes.sort();
        changes
    }

    /// On Linux, each launcher that opens a link in the browser, and so the
    /// browser it starts, gets the user's own search paths and no `PYTHONHOME`
    /// under APPDIR. On macOS and Windows, and on Linux outside an AppImage,
    /// the launchers start as `open` builds them. They are `open`'s, in its
    /// order, with its arguments.
    #[test]
    fn the_browser_launchers_get_the_users_environment_on_linux_only() {
        let target = "https://example.org/";
        let opens = open::commands(target);
        assert!(!opens.is_empty());
        let scrub = [
            ("LD_LIBRARY_PATH".to_string(), Some("/opt/mine".to_string())),
            (
                "PATH".to_string(),
                Some("/usr/local/bin:/usr/bin".to_string()),
            ),
            ("PYTHONHOME".to_string(), None),
        ];
        let outside_an_image = |name: &str| appimage_env(name).filter(|_| name != "APPDIR");
        for os in [Os::Windows, Os::Mac, Os::Linux] {
            let launchers = launchers_on(os, target, appimage_env);
            assert_eq!(launchers.len(), opens.len(), "{os:?}");
            for (launcher, opener) in launchers.iter().zip(&opens) {
                assert_eq!(launcher.get_program(), opener.get_program(), "{os:?}");
                assert!(launcher.get_args().eq(opener.get_args()), "{os:?}");
                let mut expected = env_changes(opener);
                if os == Os::Linux {
                    expected.extend(scrub.clone());
                    expected.sort();
                }
                assert_eq!(env_changes(launcher), expected, "{os:?}: {launcher:?}");
            }
            for (launcher, opener) in launchers_on(os, target, outside_an_image)
                .iter()
                .zip(&opens)
            {
                assert_eq!(env_changes(launcher), env_changes(opener), "{os:?}");
            }
        }
    }

    /// An exit with `code`. A Unix wait status holds the code in its
    /// second byte.
    fn exit(code: i32) -> ExitStatus {
        #[cfg(unix)]
        use std::os::unix::process::ExitStatusExt;
        #[cfg(windows)]
        use std::os::windows::process::ExitStatusExt;
        #[cfg(unix)]
        let raw = code << 8;
        #[cfg(windows)]
        let raw = code as u32;
        ExitStatus::from_raw(raw)
    }

    /// Runs launchers named as in `outcomes`, each with its outcome: an exit
    /// code, or `None` for a launcher that is not installed. Gives the
    /// result and the launchers that ran, in order.
    fn run_launchers(outcomes: &[(&str, Option<i32>)]) -> (io::Result<()>, Vec<String>) {
        let launchers = outcomes.iter().map(|(name, _)| Command::new(name));
        let mut ran = Vec::new();
        let result = first_launcher_that_works(launchers.collect(), |launcher| {
            let name = launcher.get_program().to_string_lossy().into_owned();
            let outcome = outcomes.iter().find(|(n, _)| *n == name).unwrap().1;
            ran.push(name.clone());
            match outcome {
                Some(code) => Ok(exit(code)),
                None => Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("no {name}"),
                )),
            }
        });
        (result, ran)
    }

    /// The launchers run in turn until one exits with success, as
    /// `open::that` runs them on Linux (open 5.4.5 `try_launchers`). When
    /// none works, the error is the first failed exit, else the last
    /// launcher that could not start.
    #[test]
    fn launchers_run_in_turn_until_one_works() {
        let (result, ran) = run_launchers(&[
            ("xdg-open", Some(4)),
            ("gio", None),
            ("gnome-open", Some(0)),
            ("kde-open6", Some(0)),
        ]);
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(ran, ["xdg-open", "gio", "gnome-open"]);

        let (result, ran) = run_launchers(&[
            ("xdg-open", None),
            ("gio", Some(2)),
            ("gnome-open", Some(1)),
            ("kde-open", None),
        ]);
        assert_eq!(
            result.unwrap_err().to_string(),
            format!("gio failed with {}", exit(2))
        );
        assert_eq!(ran, ["xdg-open", "gio", "gnome-open", "kde-open"]);

        let (result, ran) = run_launchers(&[("xdg-open", None), ("gio", None)]);
        let err = result.unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert_eq!(err.to_string(), "no gio");
        assert_eq!(ran, ["xdg-open", "gio"]);

        let (result, ran) = run_launchers(&[]);
        assert_eq!(
            result.unwrap_err().to_string(),
            "no launcher to open it with"
        );
        assert!(ran.is_empty());
    }

    #[test]
    fn the_link_script_is_an_iife_without_tauri_calls() {
        let code = OUTSIDE_LINKS_JS
            .lines()
            .skip_while(|l| l.trim().is_empty() || l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(code.starts_with("(function () {"));
        assert!(code.trim_end().ends_with("})();"));
        assert!(!OUTSIDE_LINKS_JS.contains("__TAURI"));
    }

    #[test]
    fn pinned_values() {
        assert_eq!(MAIN_LABEL, "main");
        assert_eq!(LIFECYCLE_PAGE, "lifecycle.html");
        assert_eq!(LAUNCHER_PAGE, "launcher.html");
        assert_eq!(SHOW_AFTER, Duration::from_secs(5));
    }

    /// A key pressed in a focused page on Windows, by its virtual-key code,
    /// gives the accelerator as the menu spells it.
    #[test]
    fn page_keys_name_the_menus_accelerators() {
        let ctrl = |key| page_accel(key, true, false, false, false);
        let ctrl_shift = |key| page_accel(key, true, true, false, false);
        assert_eq!(ctrl(0x52), Some("CmdOrCtrl+R"));
        assert_eq!(ctrl_shift(0x52), Some("Shift+CmdOrCtrl+R"));
        assert_eq!(ctrl(0x30), Some("CmdOrCtrl+0"));
        assert_eq!(ctrl(0xBB), Some("CmdOrCtrl+="));
        assert_eq!(ctrl(0xBD), Some("CmdOrCtrl+-"));
        assert_eq!(page_accel(0x7A, false, false, false, false), Some("F11"));
        assert_eq!(ctrl(0x4D), Some("CmdOrCtrl+M"));
        assert_eq!(ctrl(0x57), Some("Ctrl+W"));
        assert_eq!(ctrl_shift(0x49), Some("Ctrl+Shift+I"));
        assert_eq!(ctrl(0x4C), Some("CmdOrCtrl+L"));

        for key in [
            0x52, 0x30, 0xBB, 0xBD, 0x7A, 0x4D, 0x57, 0x49, 0x4C, 0x74, 0x50,
        ] {
            for shift in [false, true] {
                // A key held down, and Alt, which is also how AltGr comes.
                for with_ctrl in [false, true] {
                    assert_eq!(page_accel(key, with_ctrl, shift, false, true), None);
                    assert_eq!(page_accel(key, with_ctrl, shift, true, false), None);
                }
                if key != 0x7A {
                    assert_eq!(
                        page_accel(key, false, shift, false, false),
                        None,
                        "{key:#x}"
                    );
                }
            }
        }
        // Keys of WebView2's own that no menu has: F5, Ctrl+P.
        assert_eq!(page_accel(0x74, false, false, false, false), None);
        assert_eq!(ctrl(0x50), None);
        // A menu key with one modifier more or less is another key.
        assert_eq!(ctrl_shift(0x4C), None);
        assert_eq!(ctrl(0x49), None);
        assert_eq!(ctrl(0x7A), None);
    }

    /// The page a finished load shows, as the suite
    /// controller takes it. `about:blank` and outside URLs are none of the
    /// three.
    #[test]
    fn page_kind_names_the_three_pages() {
        let url = |s: &str| Url::parse(s).unwrap();
        for windows in [false, true] {
            let mut nav = NavPolicy::new(crate::app::shell_urls(true, windows), !windows);
            nav.set_app_origin(Some("http://127.0.0.1:3838".to_string()));
            let kind = |u: &Url| page_kind(&nav, u, windows);
            assert_eq!(
                kind(&shell_page_url(LAUNCHER_PAGE, windows)),
                Some(Page::Launcher)
            );
            assert_eq!(
                kind(&shell_page_url(LIFECYCLE_PAGE, windows)),
                Some(Page::Shell)
            );
            assert_eq!(
                kind(&with_app(
                    &shell_page_url(LIFECYCLE_PAGE, windows),
                    "native"
                )),
                Some(Page::Shell)
            );
            assert_eq!(kind(&url("http://127.0.0.1:3838/a/")), Some(Page::App));
            for other in [
                "about:blank",
                "https://example.org/",
                "http://127.0.0.1:4000/",
            ] {
                assert_eq!(kind(&url(other)), None, "{other} with windows {windows}");
            }

            nav.set_app_origin(None);
            assert_eq!(
                page_kind(&nav, &url("http://127.0.0.1:3838/"), windows),
                None
            );
        }
    }

    /// A finish counts only when a started load waits for it. The event
    /// orders come from a green run 47683744363 on windows-latest, where
    /// WebView2 reports a navigation that ended before it committed as a
    /// finish with no start before it.
    #[test]
    fn each_started_load_finishes_once() {
        enum Event {
            Started,
            Finished,
        }
        use Event::{Finished, Started};
        let replay = |events: &[Event]| -> Vec<bool> {
            let loads = PageLoads::default();
            events
                .iter()
                .filter_map(|event| match event {
                    Started => {
                        loads.started();
                        None
                    }
                    Finished => Some(loads.finished()),
                })
                .collect()
        };
        // win-ipc-probe-system-run.log: the cancelled lifecycle page as
        // about:blank, the app, then the app again after an outside link
        // and after the blocked lifecycle page.
        assert_eq!(
            replay(&[Finished, Started, Finished, Finished, Finished]),
            [false, true, false, false]
        );
        // win-demo-single-shinylive-run-1.log: the app's navigation ends the
        // started lifecycle page, which never finishes.
        assert_eq!(replay(&[Started, Started, Finished]), [true]);
        // win-demo-single-shinylive-run-2.log: the lifecycle page, the app,
        // and the app once more.
        assert_eq!(
            replay(&[Started, Finished, Started, Finished, Started, Finished]),
            [true, true, true]
        );
    }

    /// On Windows, the first shinylive pick shows the lifecycle page and loads
    /// the app at once. When the app's navigation cancels the lifecycle page
    /// before it commits, WebView2 reports a finish that names the launcher,
    /// the page still shown, with no start before it. That finish is not the
    /// launcher's, so the second preset `select_app` keeps waiting for the
    /// launcher.
    #[tokio::test]
    async fn a_finish_with_no_start_takes_no_preset() {
        for windows in [false, true] {
            let resources = tempfile::tempdir().expect("a temporary folder");
            let nav = Arc::new(Mutex::new(NavPolicy::new(
                crate::app::shell_urls(true, windows),
                !windows,
            )));
            let presets = Presets::new(vec![select_app("a"), select_app("a")]);
            let lines = Arc::new(Mutex::new(Vec::new()));
            let suite = suite_in(resources.path(), &nav, &presets, &lines);
            let loads = PageLoads::default();
            let finish = |url: &Url| finish_for_suite(&suite, &loads, &nav, url, windows);
            let launcher = shell_page_url(LAUNCHER_PAGE, windows);

            loads.started();
            finish(&launcher);
            assert_eq!(suite.current().as_deref(), Some("a"));
            assert_eq!(presets.len(), 1);

            // The lifecycle page the app's navigation cancelled.
            finish(&launcher);
            assert_eq!(presets.len(), 1, "with windows {windows}");

            // The app's own load, once the controller has set its origin.
            lock(&nav).set_app_origin(Some("http://127.0.0.1:3838".to_string()));
            loads.started();
            finish(&Url::parse("http://127.0.0.1:3838/a/").unwrap());
            assert_eq!(presets.len(), 1);
            assert_eq!(
                lines.lock().unwrap().as_slice(),
                [r#"INFO answer {"type":"select_app","appId":"a"} for launcher"#]
            );
        }
    }

    fn select_app(id: &str) -> LifecycleAction {
        LifecycleAction::SelectApp {
            app_id: Some(id.to_string()),
        }
    }

    /// A suite of one shinylive app, `a`, in `resources`, that drives `nav`,
    /// takes `presets` and writes its lines to `lines`. Its work runs only
    /// when the test awaits, which these tests never do.
    fn suite_in(
        resources: &std::path::Path,
        nav: &Arc<Mutex<NavPolicy>>,
        presets: &Presets,
        lines: &Arc<Mutex<Vec<String>>>,
    ) -> Arc<Suite> {
        let manifest = parse_apps_manifest(
            &json!({
                "schema_version": "2",
                "apps": [{
                    "id": "a",
                    "name": "A",
                    "runtime_strategy": "shinylive",
                    "serve": {"kind": "shinylive", "subdir": "a"}
                }]
            })
            .to_string(),
            resources,
            "apps-manifest.json",
        )
        .expect("a valid manifest");
        let config = serde_json::from_value(json!({
            "app_name": "Suite",
            "app_slug": "suite",
            "backend": "shinylive"
        }))
        .expect("the suite's settings");
        Suite::new(SuiteParts {
            manifest,
            config,
            resources: resources.to_path_buf(),
            home: resources.join("home"),
            log: StatusLog::new(),
            nav: Arc::clone(nav),
            presets: presets.clone(),
            discoveries: Discoveries::system(),
            runtime: tokio::runtime::Handle::current(),
            lines: Some(Arc::clone(lines)),
            instance: None,
        })
    }

    #[test]
    fn the_blocked_line_names_the_url() {
        assert_eq!(
            blocked_line("http://127.0.0.1:3838/", "no app is open"),
            "Blocked http://127.0.0.1:3838/: no app is open"
        );
        let long = format!("http://127.0.0.1:3838/{}", "y".repeat(300));
        assert_eq!(
            blocked_line(&long, "no app is open"),
            format!("Blocked {}: no app is open", shorten_for_log(&long))
        );
        assert_eq!(
            blocked_line("not an address", "not a web or mail address"),
            "Blocked not an address: not a web or mail address"
        );
    }

    /// A refused navigation is upstream's WARN, its address cut.
    #[test]
    fn a_refused_navigation_is_warned_with_its_address_cut() {
        debug::set_quiet_stderr(true);
        let watch = debug::watch_log();
        let nav = Mutex::new(NavPolicy::new(
            vec![shell_page_url(LIFECYCLE_PAGE, false)],
            true,
        ));
        let long = format!("data:text/html,{}", "x".repeat(5000));
        assert!(!allow_navigation(
            &nav,
            true,
            None,
            &Url::parse(&long).unwrap()
        ));
        let line = format!("WARN Blocked navigation to {}", shorten_for_log(&long));
        assert!(line.ends_with("... (cut from 5015 characters)"));
        let lines = watch.lines();
        assert!(lines.contains(&line), "{lines:#?}");
    }

    #[test]
    fn the_app_loads_from_the_loopback_root() {
        assert_eq!(app_url(3838).as_str(), "http://127.0.0.1:3838/");
    }

    #[test]
    fn navigations_load_only_what_the_policy_allows() {
        let url = |s: &str| Url::parse(s).unwrap();
        let shell = shell_page_url(LIFECYCLE_PAGE, false);
        for reports_frames in [false, true] {
            let nav = Mutex::new(NavPolicy::new(vec![shell.clone()], reports_frames));
            lock(&nav).set_app_origin(Some("http://127.0.0.1:3838".to_string()));
            let allow = |u: &Url| allow_navigation(&nav, true, None, u);
            assert!(allow(&url("http://127.0.0.1:3838/x")));
            assert!(!allow(&url("file:///etc/passwd")));
            assert!(!allow(&url("mailto:a@b.example")));
            assert!(!allow(&shell));
            lock(&nav).permit_shell(shell.clone());
            assert!(allow(&shell));
            assert_eq!(allow(&url("https://example.org/")), reports_frames);
            lock(&nav).set_app_origin(None);
            assert!(!allow(&url("http://127.0.0.1:3838/x")));
        }
    }
}
