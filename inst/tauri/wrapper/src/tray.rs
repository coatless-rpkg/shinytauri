//! The tray: its texts, icon and tooltip, the statuses that
//! reach it, and the tray itself, which only a build with the `tray` feature
//! has.

use std::sync::Arc;

use tokio::sync::watch;

use crate::app::node_platform;
use crate::config::TraySettings;
use crate::status::{Phase, Status, StatusObserver};

/// The tray's id, under which Tauri keeps it.
pub const ID: &str = "main";

/// The libraries that can show a tray on Linux, in the order
/// libappindicator-sys tries them; it panics when none opens.
pub const LINUX_LIBRARIES: [&str; 4] = [
    "libayatana-appindicator3.so.1",
    "libappindicator3.so.1",
    "libayatana-appindicator3.so",
    "libappindicator3.so",
];

/// Upstream's default icon, a 32x32 PNG of a window outline.
pub const DEFAULT_ICON: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x20, 0x00, 0x00, 0x00, 0x20, 0x08, 0x06, 0x00, 0x00, 0x00, 0x73, 0x7a, 0x7a,
    0xf4, 0x00, 0x00, 0x00, 0x82, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0xed, 0xd7, 0x31, 0x0e, 0x80,
    0x20, 0x0c, 0x85, 0xe1, 0x1e, 0x82, 0x2b, 0x98, 0x70, 0x2f, 0x8f, 0xe7, 0xd8, 0x63, 0x39, 0x32,
    0x74, 0x44, 0x4c, 0x68, 0x42, 0x08, 0x38, 0x59, 0xca, 0xf0, 0x86, 0x7f, 0xd1, 0x84, 0x7e, 0x8b,
    0xa1, 0xd2, 0x71, 0xde, 0xe4, 0x19, 0x01, 0x00, 0x40, 0xf7, 0x20, 0x96, 0xb8, 0x24, 0xa5, 0xfc,
    0x73, 0x52, 0xcf, 0x8e, 0x33, 0xc0, 0xfb, 0x22, 0x19, 0x0c, 0xee, 0x4b, 0x2d, 0xa2, 0x05, 0xf0,
    0x82, 0xe1, 0x1a, 0x8f, 0x00, 0xb2, 0x10, 0x20, 0x23, 0x40, 0x5e, 0xdc, 0xbe, 0x00, 0xeb, 0x4f,
    0x0f, 0x00, 0x00, 0x00, 0x00, 0x00, 0x80, 0x7d, 0x01, 0x7a, 0x1d, 0x07, 0xc3, 0xe1, 0xe1, 0xeb,
    0x3a, 0xd6, 0x85, 0xe4, 0x32, 0x42, 0x84, 0x7a, 0xf6, 0x74, 0x21, 0x71, 0x5f, 0xc9, 0xdc, 0x97,
    0x52, 0xfc, 0x17, 0x00, 0xe0, 0xd2, 0x03, 0xae, 0xd5, 0xd7, 0x65, 0x84, 0x0a, 0x54, 0x62, 0x00,
    0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// The tray's text for `phase`. `install_error` and
/// `window_crashed` show an error screen, beside which upstream's tray says
/// "Starting...".
pub fn text(phase: Phase) -> &'static str {
    match phase {
        Phase::ServerReady => "Running",
        Phase::Error | Phase::InstallError | Phase::ServerCrashed | Phase::WindowCrashed => "Error",
        Phase::ShuttingDown => "Shutting down...",
        Phase::FindingRuntime => "Finding runtime...",
        Phase::InstallingPackages => "Installing packages...",
        Phase::CheckingPackages => "Checking packages...",
        Phase::RuntimeFound
        | Phase::RuntimeVersionsFound
        | Phase::DownloadingRuntime
        | Phase::AwaitingInstallConfirmation
        | Phase::PortConflict
        | Phase::StartingServer
        | Phase::StoppingServer
        | Phase::Cleanup
        | Phase::AppExit => "Starting...",
    }
}

/// What the tray hears of the run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Heard {
    /// The newest status, if any since the start or the last reopening.
    phase: Option<Phase>,
    /// How often the app has stayed open after "Shutting down...".
    reopened: u32,
}

/// The run's texts, in turn.
#[derive(Debug, Default)]
pub struct Texts {
    /// Whether "Shutting down..." has shown.
    closing: bool,
    reopened: u32,
}

impl Texts {
    /// The text `heard` changes the tray to. An app that has stayed open
    /// after all follows its statuses again, from the text it began with.
    pub fn hear(&mut self, heard: Heard) -> Option<&'static str> {
        if heard.reopened != self.reopened {
            self.closing = false;
            self.reopened = heard.reopened;
            return self.next(heard.phase.unwrap_or(Phase::StartingServer));
        }
        self.next(heard.phase?)
    }

    /// The text `phase` changes the tray to, or `None` once
    /// "Shutting down..." has shown: the app ends there, and the stop's own
    /// statuses would read "Starting...".
    pub fn next(&mut self, phase: Phase) -> Option<&'static str> {
        if self.closing {
            return None;
        }
        self.closing = phase == Phase::ShuttingDown;
        Some(text(phase))
    }
}

/// The tooltip that goes with `text`; `name` is the app's, or in a suite the
/// current pick's.
pub fn tooltip(name: &str, text: &str) -> String {
    format!("{name} - {text}")
}

/// The tooltip until the first status: the setting, or the app's name.
pub fn initial_tooltip(settings: &TraySettings, app_name: &str) -> String {
    settings
        .tooltip
        .clone()
        .unwrap_or_else(|| app_name.to_owned())
}

/// The WARN for a named icon `file` that could not be read on `os`, Rust's
/// name of the system.
pub fn unreadable_icon_line(file: &str, os: &str) -> String {
    format!(
        "Cannot read the tray icon {file} on {}; showing the default icon",
        node_platform(os)
    )
}

/// Where the run's statuses are left for the tray. Only the newest is
/// kept, so one pushed before the tray exists still reaches it.
pub struct TrayFeed(watch::Sender<Heard>);

/// A feed with no status yet, and where the tray reads it.
pub fn feed() -> (Arc<TrayFeed>, watch::Receiver<Heard>) {
    let (tx, rx) = watch::channel(Heard::default());
    (Arc::new(TrayFeed(tx)), rx)
}

impl TrayFeed {
    /// The log's one observer: calls `then`, then leaves the status for the
    /// tray. It waits for nothing, as [`StatusObserver`] asks.
    pub fn observer(self: &Arc<Self>, then: StatusObserver) -> StatusObserver {
        let feed = Arc::clone(self);
        Arc::new(move |status: &Status| {
            then(status);
            feed.0.send_modify(|heard| heard.phase = Some(status.phase));
        })
    }

    /// The app stays open although it was shutting down, as after an update
    /// that could not be installed.
    pub fn reopened(&self) {
        self.0.send_modify(|heard| {
            heard.phase = None;
            heard.reopened += 1;
        });
    }
}

/// A PNG file's pixels as RGBA with 8 bits each, its width and its height;
/// `None` when it is not a PNG or is damaged.
#[cfg(feature = "tray")]
pub fn decode_png(bytes: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    use png::{ColorType, Transformations};

    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(Transformations::normalize_to_color8() | Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let mut pixels = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut pixels).ok()?;
    pixels.truncate(frame.buffer_size());
    let rgba = match frame.color_type {
        ColorType::Rgba => pixels,
        ColorType::GrayscaleAlpha => {
            let (pixels, _) = pixels.as_chunks::<2>();
            pixels
                .iter()
                .flat_map(|&[gray, alpha]| [gray, gray, gray, alpha])
                .collect()
        }
        // The transformations leave no other.
        _ => return None,
    };
    Some((rgba, frame.width, frame.height))
}

#[cfg(feature = "tray")]
pub use shown::build;

#[cfg(all(feature = "tray", target_os = "macos"))]
pub use minimize::hide_when_minimized;

/// What a build without the `tray` feature does in the place of
/// `shown::build`: a WARN, and no tray.
#[cfg(not(feature = "tray"))]
pub fn build(
    _app: &tauri::AppHandle,
    _settings: &TraySettings,
    _name: &str,
    _resources: &std::path::Path,
    _phases: watch::Receiver<Heard>,
) -> bool {
    warn_not_shown("this app was built without it");
    false
}

/// The WARN that the tray is not shown, and why.
fn warn_not_shown(reason: &str) {
    crate::debug::log(
        crate::debug::Level::Warn,
        &format!("Could not show the tray: {reason}"),
    );
}

/// The tray itself.
#[cfg(feature = "tray")]
mod shown {
    use std::env::consts::OS;
    use std::fs;
    use std::path::Path;

    use tauri::image::Image;
    use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
    use tauri::tray::{TrayIconBuilder, TrayIconEvent};
    use tauri::{AppHandle, Manager, Wry, async_runtime};
    use tokio::sync::watch;

    use super::{
        DEFAULT_ICON, Heard, ID, Texts, decode_png, initial_tooltip, text, tooltip,
        unreadable_icon_line, warn_not_shown,
    };
    use crate::app::{AppState, bring_forward};
    use crate::config::TraySettings;
    use crate::debug::{self, Level};
    use crate::menus::ids;
    use crate::status::Phase;
    use crate::suite::Suite;

    /// Shows the tray, on the main thread, and starts the task that
    /// follows `phases`; `name` is the app's. Whether it could: if not,
    /// a WARN says why, and the run goes on with no tray.
    pub fn build(
        app: &AppHandle,
        settings: &TraySettings,
        name: &str,
        resources: &Path,
        phases: watch::Receiver<Heard>,
    ) -> bool {
        #[cfg(target_os = "linux")]
        if !super::library::opens() {
            warn_not_shown(
                "no app indicator library (libayatana-appindicator3 or libappindicator3)",
            );
            return false;
        }
        match show(app, settings, name, resources) {
            Ok(status) => {
                async_runtime::spawn(follow(app.clone(), status, name.to_owned(), phases));
                true
            }
            Err(e) => {
                warn_not_shown(&e.to_string());
                false
            }
        }
    }

    /// Builds the tray, which Tauri keeps under [`ID`], and gives its Status
    /// item. The `TrayIcon` is dropped here, on the main thread: it is
    /// neither counted nor dropped safely on another.
    fn show(
        app: &AppHandle,
        settings: &TraySettings,
        name: &str,
        resources: &Path,
    ) -> tauri::Result<MenuItem<Wry>> {
        let status = MenuItem::with_id(
            app,
            ids::TRAY_STATUS,
            status_text(text(Phase::StartingServer)),
            false,
            None::<&str>,
        )?;
        let menu = Menu::with_items(
            app,
            &[
                &status,
                &PredefinedMenuItem::separator(app)?,
                &MenuItem::with_id(app, ids::TRAY_SHOW, "Show", true, None::<&str>)?,
                &PredefinedMenuItem::separator(app)?,
                &MenuItem::with_id(app, ids::TRAY_QUIT, "Quit", true, None::<&str>)?,
            ],
        )?;
        let builder = TrayIconBuilder::with_id(ID)
            .menu(&menu)
            .tooltip(initial_tooltip(settings, name))
            // Windows shows the window on a double click, whose first click
            // would open the menu.
            .show_menu_on_left_click(cfg!(not(windows)))
            .on_menu_event(|app, event| match event.id().as_ref() {
                ids::TRAY_SHOW => bring_forward(app)(),
                // With no question, as the error screen's Quit.
                ids::TRAY_QUIT => app.exit(0),
                // The app menu's events come here too.
                _ => {}
            })
            .on_tray_icon_event(|tray, event| {
                if let TrayIconEvent::DoubleClick { .. } = event {
                    bring_forward(tray.app_handle())();
                }
            });
        let builder = match named_icon(settings, resources) {
            Some(icon) => builder.icon(icon),
            None => match image(DEFAULT_ICON) {
                // macOS draws it in the menu bar's text color; elsewhere the
                // same as `icon`.
                Some(icon) => builder.icon_templated(icon),
                None => builder,
            },
        };
        builder.build(app)?;
        Ok(status)
    }

    /// The icon the settings name, from the resources' `assets` folder, with
    /// a WARN when it cannot be read.
    fn named_icon(settings: &TraySettings, resources: &Path) -> Option<Image<'static>> {
        let file = settings.icon.as_deref()?;
        let icon = fs::read(resources.join("assets").join(file))
            .ok()
            .and_then(|bytes| image(&bytes));
        if icon.is_none() {
            debug::log(Level::Warn, &unreadable_icon_line(file, OS));
        }
        icon
    }

    fn image(png: &[u8]) -> Option<Image<'static>> {
        decode_png(png).map(|(rgba, width, height)| Image::new_owned(rgba, width, height))
    }

    /// Follows the run's statuses until the app ends. It holds
    /// no `TrayIcon`, which only the main thread may drop, and waits for
    /// nothing it hands over.
    async fn follow(
        app: AppHandle,
        status: MenuItem<Wry>,
        app_name: String,
        mut phases: watch::Receiver<Heard>,
    ) {
        let mut texts = Texts::default();
        loop {
            let heard = *phases.borrow_and_update();
            if let Some(text) = texts.hear(heard) {
                let suite = app.state::<AppState>().suite.clone();
                let pick = suite.as_deref().and_then(Suite::current_name);
                let tip = tooltip(pick.as_deref().unwrap_or(&app_name), text);
                let (handle, item) = (app.clone(), status.clone());
                let _ = app.run_on_main_thread(move || {
                    let _ = item.set_text(status_text(text));
                    if let Some(tray) = handle.tray_by_id(ID) {
                        let _ = tray.set_tooltip(Some(tip));
                    }
                });
                debug::debug(&format!("tray {text}"));
            }
            if phases.changed().await.is_err() {
                return;
            }
        }
    }

    /// The Status item's label.
    fn status_text(text: &str) -> String {
        format!("Status: {text}")
    }
}

/// Linux: whether a library that can show a tray is there.
#[cfg(all(feature = "tray", target_os = "linux"))]
mod library {
    use std::ffi::CString;

    /// Opens and closes each of [`super::LINUX_LIBRARIES`] until one opens.
    pub(super) fn opens() -> bool {
        super::LINUX_LIBRARIES.iter().any(|name| {
            let Ok(name) = CString::new(*name) else {
                return false;
            };
            // SAFETY: a valid C string; the app uses these libraries the
            // same way right after.
            let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_LAZY) };
            if handle.is_null() {
                return false;
            }
            // SAFETY: the handle `dlopen` just gave, closed once.
            unsafe { libc::dlclose(handle) };
            true
        })
    }
}

/// macOS: minimize to tray. tao reports no minimize there, and a
/// minimized window keeps its frame, so AppKit's own notifications are
/// watched.
///
/// AppKit does not hide a minimized window: `orderOut:` leaves its tile in
/// the Dock (seen on macOS 27.2). So the window is first brought back unseen,
/// which takes the tile away, and hidden once it is back.
#[cfg(all(feature = "tray", target_os = "macos"))]
mod minimize {
    use std::cell::Cell;
    use std::ffi::c_void;

    use objc2::ffi::{OBJC_ASSOCIATION_RETAIN_NONATOMIC, objc_setAssociatedObject};
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject};
    use objc2::{
        DefinedClass, MainThreadMarker, MainThreadOnly, class, define_class, msg_send, sel,
    };
    use objc2_foundation::ns_string;
    use tauri::{AppHandle, Manager, WebviewWindow};

    use crate::debug::{self, Level};
    use crate::shell::MAIN_LABEL;

    /// The key the window keeps its observer under: the notification center
    /// holds an observer weakly.
    static OBSERVER_KEY: u8 = 0;

    struct ObserverIvars {
        app: AppHandle,
        /// Whether the window is on its way back unseen, to be hidden.
        hiding: Cell<bool>,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[ivars = ObserverIvars]
        struct ShinytauriMinimizeObserver;

        /// AppKit posts a window's notifications on the main thread.
        impl ShinytauriMinimizeObserver {
            #[unsafe(method(windowDidMiniaturize:))]
            fn did_miniaturize(&self, notification: &AnyObject) {
                let Some(window) = window_of(notification) else {
                    return;
                };
                self.ivars().hiding.set(true);
                set_alpha(&window, 0.0);
                // SAFETY: NSWindow's method, whose sender may be nil.
                let _: () = unsafe { msg_send![&window, deminiaturize: None::<&AnyObject>] };
            }

            #[unsafe(method(windowDidDeminiaturize:))]
            fn did_deminiaturize(&self, notification: &AnyObject) {
                if !self.ivars().hiding.replace(false) {
                    return;
                }
                if let Some(window) = self.ivars().app.get_webview_window(MAIN_LABEL) {
                    let _ = window.hide();
                }
                if let Some(window) = window_of(notification) {
                    set_alpha(&window, 1.0);
                }
            }
        }
    );

    /// The window a window's `notification` is about.
    fn window_of(notification: &AnyObject) -> Option<Retained<AnyObject>> {
        // SAFETY: NSNotification's `object`, which may be nil.
        unsafe { msg_send![notification, object] }
    }

    fn set_alpha(window: &AnyObject, alpha: f64) {
        // SAFETY: NSWindow's method, on the main thread, where its
        // notifications come.
        unsafe { msg_send![window, setAlphaValue: alpha] }
    }

    /// Hides the main window `window` whenever it has been minimized, from
    /// the main thread. A failure is a WARN, and the window then stays in
    /// the Dock.
    pub fn hide_when_minimized(window: &WebviewWindow) {
        if let Err(why) = observe(window) {
            debug::log(
                Level::Warn,
                &format!("Could not watch the window for a minimize: {why}"),
            );
        }
    }

    fn observe(window: &WebviewWindow) -> Result<(), String> {
        let mtm = MainThreadMarker::new().ok_or("not on the main thread")?;
        let ns_window = window.ns_window().map_err(|e| e.to_string())?;
        let ns_window = ns_window.cast::<AnyObject>();
        let observer = mtm
            .alloc::<ShinytauriMinimizeObserver>()
            .set_ivars(ObserverIvars {
                app: window.app_handle().clone(),
                hiding: Cell::new(false),
            });
        // SAFETY: NSObject's `init` on a fresh allocation.
        let observer: Retained<ShinytauriMinimizeObserver> =
            unsafe { msg_send![super(observer), init] };
        // SAFETY: on the main thread, where the window lives; it retains the
        // observer under the address of a static of this module, a key no
        // one else uses.
        unsafe {
            objc_setAssociatedObject(
                ns_window,
                (&raw const OBSERVER_KEY).cast::<c_void>(),
                Retained::as_ptr(&observer).cast::<AnyObject>().cast_mut(),
                OBJC_ASSOCIATION_RETAIN_NONATOMIC,
            );
        }
        // SAFETY: every app has the default center.
        let center: Retained<AnyObject> =
            unsafe { msg_send![class!(NSNotificationCenter), defaultCenter] };
        for (name, method) in [
            (
                ns_string!("NSWindowDidMiniaturizeNotification"),
                sel!(windowDidMiniaturize:),
            ),
            (
                ns_string!("NSWindowDidDeminiaturizeNotification"),
                sel!(windowDidDeminiaturize:),
            ),
        ] {
            // SAFETY: the observer has both methods, which take the
            // notification, and the center forgets it once it is gone.
            let _: () = unsafe {
                msg_send![
                    &center,
                    addObserver: &*observer,
                    selector: method,
                    name: name,
                    object: ns_window,
                ]
            };
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    use sha2::{Digest, Sha256};

    use crate::crash::crash_observer;
    use crate::session::Session;
    use crate::shell::LIFECYCLE_PAGE;
    use crate::status::StatusLog;
    use crate::urls::{NavPolicy, shell_page_url};

    /// Upstream's texts, with `install_error` and `window_crashed` as
    /// errors.
    #[test]
    fn every_phase_has_upstreams_text() {
        let starting = [
            Phase::RuntimeFound,
            Phase::RuntimeVersionsFound,
            Phase::DownloadingRuntime,
            Phase::AwaitingInstallConfirmation,
            Phase::PortConflict,
            Phase::StartingServer,
            Phase::StoppingServer,
            Phase::Cleanup,
            Phase::AppExit,
        ];
        let others = [
            (Phase::FindingRuntime, "Finding runtime..."),
            (Phase::CheckingPackages, "Checking packages..."),
            (Phase::InstallingPackages, "Installing packages..."),
            (Phase::InstallError, "Error"),
            (Phase::ServerReady, "Running"),
            (Phase::ServerCrashed, "Error"),
            (Phase::WindowCrashed, "Error"),
            (Phase::Error, "Error"),
            (Phase::ShuttingDown, "Shutting down..."),
        ];
        let table: Vec<_> = starting
            .map(|phase| (phase, "Starting..."))
            .into_iter()
            .chain(others)
            .collect();
        assert_eq!(table.len(), 18);
        for (phase, expected) in table {
            assert_eq!(text(phase), expected, "{phase:?}");
            assert_eq!(Texts::default().next(phase), Some(expected), "{phase:?}");
        }
    }

    /// Upstream says "Starting..." beside these two error screens.
    #[test]
    fn install_error_and_window_crashed_read_error() {
        let mut texts = Texts::default();
        for phase in [Phase::InstallError, Phase::WindowCrashed] {
            assert_eq!(texts.next(phase), Some("Error"), "{phase:?}");
        }
        assert_eq!(texts.next(Phase::ServerReady), Some("Running"));
    }

    /// Upstream goes back to "Starting..." at `stopping_server`.
    #[test]
    fn nothing_changes_after_shutting_down() {
        let mut texts = Texts::default();
        assert_eq!(texts.next(Phase::ServerReady), Some("Running"));
        assert_eq!(texts.next(Phase::ShuttingDown), Some("Shutting down..."));
        assert_eq!(texts.next(Phase::StoppingServer), None);
        assert_eq!(texts.next(Phase::AppExit), None);
    }

    /// In a suite, an app that was still starting can say that its server
    /// runs after the quit has begun.
    #[test]
    fn a_server_that_still_starts_does_not_end_shutting_down() {
        let mut texts = Texts::default();
        texts.next(Phase::ShuttingDown);
        assert_eq!(texts.next(Phase::ServerReady), None);
        assert_eq!(texts.next(Phase::StoppingServer), None);
    }

    /// After an update that could not be installed the tray follows the app
    /// again, also when its server does not come back, and only the newest
    /// status is there to read.
    #[test]
    fn an_app_that_stays_open_is_followed_again() {
        let mut texts = Texts::default();
        let (feed, phases) = feed();
        let status = feed.observer(Arc::new(|_| {}));
        let mut push = |phase| {
            status(&Status::bare(phase));
            texts.hear(*phases.borrow())
        };
        assert_eq!(push(Phase::ShuttingDown), Some("Shutting down..."));
        assert_eq!(push(Phase::AppExit), None);
        feed.reopened();
        assert_eq!(push(Phase::Error), Some("Error"));
        assert_eq!(push(Phase::ServerReady), Some("Running"));
        assert_eq!(push(Phase::ShuttingDown), Some("Shutting down..."));
        assert_eq!(push(Phase::ServerReady), None);
    }

    /// With no server to stop, as after a crash or at a suite's launcher,
    /// "Shutting down..." is the newest status. The tray then says what it
    /// does before the first one.
    #[test]
    fn an_app_that_stays_open_with_no_server_is_not_shutting_down() {
        let mut texts = Texts::default();
        let (feed, phases) = feed();
        let status = feed.observer(Arc::new(|_| {}));
        status(&Status::bare(Phase::ShuttingDown));
        assert_eq!(texts.hear(*phases.borrow()), Some("Shutting down..."));
        feed.reopened();
        assert_eq!(texts.hear(*phases.borrow()), Some("Starting..."));
        status(&Status::bare(Phase::Error));
        assert_eq!(texts.hear(*phases.borrow()), Some("Error"));
    }

    /// The name is kept as written.
    #[test]
    fn the_tooltip_is_name_dash_text() {
        assert_eq!(tooltip("Demo", text(Phase::ServerReady)), "Demo - Running");
        assert_eq!(
            tooltip(r#"R&D "Zoë" \ 1"#, "Error"),
            r#"R&D "Zoë" \ 1 - Error"#
        );
    }

    #[test]
    fn the_initial_tooltip_is_the_setting_or_the_name() {
        let mut settings = TraySettings::default();
        assert_eq!(initial_tooltip(&settings, "Demo"), "Demo");
        settings.tooltip = Some("My dashboard".to_owned());
        assert_eq!(initial_tooltip(&settings, "Demo"), "My dashboard");
    }

    #[test]
    fn the_default_icon_is_upstreams() {
        let sum: String = Sha256::digest(DEFAULT_ICON)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(
            sum,
            "099564f7f1543ca63b1c02c7960b3bb889277c61cf383a4ea4abac23bae7aa8e"
        );
        assert_eq!(DEFAULT_ICON.len(), 187);
        #[cfg(feature = "tray")]
        {
            let (rgba, width, height) = decode_png(DEFAULT_ICON).expect("the icon decodes");
            assert_eq!((width, height, rgba.len()), (32, 32, 4096));
        }
    }

    /// An ICO, a JPEG or a cut PNG shows the default icon.
    #[cfg(feature = "tray")]
    #[test]
    fn a_file_that_is_not_png_does_not_decode() {
        let ico = include_bytes!("../icons/icon.ico");
        let jpeg = [0xff, 0xd8, 0xff, 0xe0, 0, 16, b'J', b'F', b'I', b'F'];
        for bytes in [&b""[..], b"not an image", ico, &jpeg, &DEFAULT_ICON[..100]] {
            assert!(decode_png(bytes).is_none(), "{} bytes", bytes.len());
        }
    }

    /// Every kind of PNG gives RGBA, which the tray takes.
    #[cfg(feature = "tray")]
    #[test]
    fn every_kind_of_png_decodes_to_rgba() {
        use png::{BitDepth, ColorType};

        let encode = |color, depth, data: &[u8]| {
            let mut file = Vec::new();
            let mut encoder = png::Encoder::new(&mut file, 1, 1);
            encoder.set_color(color);
            encoder.set_depth(depth);
            if color == ColorType::Indexed {
                encoder.set_palette(vec![9, 8, 7]);
            }
            let mut writer = encoder.write_header().expect("the header");
            writer.write_image_data(data).expect("the pixels");
            drop(writer);
            file
        };
        for (color, depth, data, rgba) in [
            (
                ColorType::Grayscale,
                BitDepth::Eight,
                &[5][..],
                [5, 5, 5, 255],
            ),
            (
                ColorType::GrayscaleAlpha,
                BitDepth::Eight,
                &[5, 6],
                [5, 5, 5, 6],
            ),
            (ColorType::Indexed, BitDepth::Eight, &[0], [9, 8, 7, 255]),
            (ColorType::Rgb, BitDepth::Eight, &[1, 2, 3], [1, 2, 3, 255]),
            (
                ColorType::Rgba,
                BitDepth::Sixteen,
                &[1, 0, 2, 0, 3, 0, 4, 0],
                [1, 2, 3, 4],
            ),
        ] {
            assert_eq!(
                decode_png(&encode(color, depth, data)),
                Some((rgba.to_vec(), 1, 1)),
                "{color:?}"
            );
        }
    }

    /// The WARN, with Node's platform names.
    #[test]
    fn the_icon_warning_is_upstreams() {
        assert_eq!(
            unreadable_icon_line("tray.png", "macos"),
            "Cannot read the tray icon tray.png on darwin; showing the default icon"
        );
    }

    /// `libappindicator-sys-0.10.0/src/lib.rs:13-53`.
    #[test]
    fn the_library_names_follow_libappindicator_sys() {
        assert_eq!(
            LINUX_LIBRARIES,
            [
                "libayatana-appindicator3.so.1",
                "libappindicator3.so.1",
                "libayatana-appindicator3.so",
                "libappindicator3.so"
            ]
        );
    }

    /// The run's one observer calls the crash observer first, then
    /// leaves the status for the tray, which may not be there yet.
    #[test]
    fn the_observer_feeds_the_tray_after_the_crash_observer() {
        crate::debug::set_quiet_stderr(true);
        let session = Session::new();
        let log = StatusLog::new();
        let pages = vec![shell_page_url(LIFECYCLE_PAGE, false)];
        let nav = Arc::new(Mutex::new(NavPolicy::new(pages, false)));
        let crash = crash_observer(Arc::clone(&session), Arc::downgrade(&log), nav, None);
        let (feed, phases) = feed();
        let held = phases.clone();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let before = Arc::clone(&seen);
        log.set_observer(feed.observer(Arc::new(move |status| {
            crash(status);
            before.lock().unwrap().push(held.borrow().phase);
        })));
        assert_eq!(phases.borrow().phase, None);

        log.push(Status::bare(Phase::StartingServer));
        log.push(Status::bare(Phase::ServerReady));

        assert!(session.server_running());
        assert_eq!(phases.borrow().phase, Some(Phase::ServerReady));
        assert_eq!(*seen.lock().unwrap(), [None, Some(Phase::StartingServer)]);
    }
}
