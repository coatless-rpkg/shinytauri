//! The wrapper app: reads the settings, starts a single app's backend
//! before the window exists or makes a suite's controller, gives
//! the app its menu and its tray, shows the app once
//! it answers, and stops every server on every way out.

use std::env;
use std::io::{self, Write};
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use tauri::async_runtime::{self, JoinHandle};
use tauri::menu::Menu;
use tauri::{
    AppHandle, LogicalSize, Manager, PackageInfo, RESTART_EXIT_CODE, RunEvent, WebviewWindow,
    Window, WindowEvent,
};
use tokio::sync::{Notify, watch};
use tokio::time::timeout;
use url::Url;

use crate::about::{self, AboutInput, panel_metadata};
use crate::apps_manifest::{AppsManifest, read_apps_manifest, refusal_text};
use crate::backend::{self, Backend, Discoveries, StartError};
use crate::commands;
use crate::config::{
    self, ANSWERS_ENV, ConfigError, DEVTOOLS_ENV, HOME_ENV, NO_OPEN_ENV, QUIT_ANSWER_ENV,
    QuitAnswer, R_ON_PAGE_ENV, RESOURCES_ENV, ShellConfig, ShellSettings, THEME_ENV,
    UPDATE_FEED_ENV, WindowSize, WindowTheme, load_config, resolve_resources_dir,
};
use crate::crash::crash_observer;
use crate::debug::{self, Level, mark};
use crate::download;
use crate::instance::{self, FocusTarget, InstanceLock, InstanceTag, LockOutcome};
use crate::logfile;
use crate::menus::{self, Entry, MenuAction, MenuInput, ZOOM_STEP};
use crate::preferences::slug_or_default;
use crate::process::{kill_registered_groups, lock};
use crate::prompt::{LifecycleAction, Presets, preset_answers};
use crate::quit::{self, AnswerStep, CloseStep, QuitParts, QuitRun, TrayClose};
use crate::r_install;
use crate::r_launch::Os;
use crate::relay::Relay;
use crate::session::Session;
use crate::shell::{self, LAUNCHER_PAGE, LIFECYCLE_PAGE, MAIN_LABEL, WindowShell};
use crate::status::{Phase, Status, StatusLog};
use crate::suite::{Sender, Suite, SuiteParts};
use crate::tray::{self, Heard, TrayFeed};
use crate::updater::{self, ThisApp};
use crate::updates::{INSTALL_WAIT, InstallGate, Running, Updates};
use crate::urls::{NavPolicy, shell_page_url};
use crate::usage;
use crate::usage_window::{self, Feed};
use crate::webdata::{self, CLEAR_LIMIT};
use crate::window_state::{self, Observed, Rect, Saver};

/// What a start whose task panicked reports.
pub const START_PANICKED: &str = "The app's server stopped unexpectedly while starting.";

/// A backend start running in its own task.
pub(crate) type StartTask = JoinHandle<Result<u16, StartError>>;

/// The wrapper's state, managed by Tauri and shared with the commands.
pub struct AppState {
    /// The statuses the shell page pulls.
    pub(crate) log: Arc<StatusLog>,
    /// A single app's server; `None` in a suite, and when the settings, the
    /// preset answers or the suite's manifest could not be read.
    pub(crate) backend: Option<Arc<Backend>>,
    /// A suite's controller, set in place of `backend`. At most one of the two is set.
    pub(crate) suite: Option<Arc<Suite>>,
    /// The `error` text pushed when the settings, the preset answers or the
    /// suite's manifest could not be read.
    pub(crate) settings_error: Option<String>,
    /// The main window's navigation rules.
    pub(crate) nav: Arc<Mutex<NavPolicy>>,
    /// The run's session: the page the window shows, whether the server
    /// runs, the quit and crash state, and the window's shell.
    pub(crate) session: Arc<Session>,
    /// The shell pages, for the commands' sender check.
    pub(crate) shell_urls: Vec<Url>,
    /// Print outside URLs instead of opening the browser.
    pub(crate) no_open: bool,
    /// Open DevTools when the window first shows, from
    /// `SHINYTAURI_DEVTOOLS` in a `run_tauri_app()` build; only a build
    /// with the `devtools` feature acts on it.
    pub(crate) open_devtools: bool,
    /// The main window's theme from `SHINYTAURI_THEME`, else the system's.
    pub(crate) window_theme: Option<WindowTheme>,
    /// Run shinylive's R on the page's thread on any macOS.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(crate) r_on_page: bool,
    /// Saves the main window's size and place. Set just before
    /// the window is built; never when the settings were refused.
    pub(crate) window_saver: OnceLock<Arc<Saver>>,
    /// The app's name, which the quit question's title gives.
    pub(crate) app_name: String,
    /// The app's version, which About gives.
    pub(crate) app_version: String,
    /// The menu, tray and About settings.
    pub(crate) settings: ShellSettings,
    /// The menu the run was given, which the keys pressed in a focused page
    /// are looked up in on Windows; empty with no menu.
    #[cfg_attr(
        not(windows),
        expect(dead_code, reason = "only Windows looks keys up in it")
    )]
    pub(crate) menu_entries: Vec<Entry>,
    /// The main window's zoom level, which View's zoom items move.
    pub(crate) zoom: Mutex<f64>,
    /// The folder of the run's log, which Help > View Logs opens;
    /// `None` when the settings were refused.
    pub(crate) log_dir: Option<PathBuf>,
    /// What the tray makes of a close of the main window; `None`
    /// until the tray is built, and for the whole run when it is not.
    pub(crate) tray_close: Mutex<TrayClose>,
    /// Where the tray hears of the run; nothing reads it without one.
    pub(crate) tray_feed: Arc<TrayFeed>,
    /// The readings the Resource Usage page pulls.
    pub(crate) usage: Arc<Feed>,
    /// The task that takes them, while the Resource Usage window is open;
    /// nothing waits for it. Set and taken on the main thread.
    pub(crate) usage_sampler: Mutex<Option<JoinHandle<()>>>,
    /// The quit question's answer from `SHINYTAURI_QUIT_ANSWER`, which is
    /// then not shown.
    pub(crate) quit_answer: Option<QuitAnswer>,
    /// How long the exit waits for the backend to stop.
    pub(crate) shutdown_timeout: Duration,
    /// Set by the first shutdown, so the backend is stopped once.
    pub(crate) shut_down: AtomicBool,
    /// The quit after the question's Quit, which `shutdown()` waits for.
    pub(crate) quit_run: Mutex<Option<Arc<QuitRun>>>,
    /// Notified when the shutdown screen has loaded, which starts the
    /// quit's stop.
    pub(crate) quit_shown: Arc<Notify>,
    /// The app's updates. Set in `setup`, and never when updates are
    /// off.
    pub(crate) updates: OnceLock<Arc<Updates<ThisApp>>>,
    /// Holds closes and exits while the app hands over to an update.
    pub(crate) install_gate: InstallGate,
    /// The lock that makes this the only running copy; `None` when it could
    /// not be taken, and once the next copy may have it.
    pub(crate) instance_lock: Mutex<Option<InstanceLock>>,
    /// The console relay's caps, shared by the window's page loads and the
    /// page's messages.
    pub(crate) relay: Arc<Relay>,
}

/// What a run starts from.
#[derive(Debug)]
pub(crate) enum Startup {
    /// A single app: a resources folder with no `apps-manifest.json`.
    Single {
        cfg: ShellConfig,
        resources: PathBuf,
        answers: Vec<LifecycleAction>,
    },
    /// A suite: a resources folder that holds `apps-manifest.json`.
    Suite {
        cfg: ShellConfig,
        resources: PathBuf,
        manifest: AppsManifest,
        answers: Vec<LifecycleAction>,
    },
    /// The settings, the preset answers or the manifest could not be read:
    /// the `error` text, which takes the backend's place.
    Refused(String),
}

impl Startup {
    /// The settings, or `None` when they were refused.
    fn config(&self) -> Option<&ShellConfig> {
        match self {
            Startup::Single { cfg, .. } | Startup::Suite { cfg, .. } => Some(cfg),
            Startup::Refused(_) => None,
        }
    }

    /// The resources folder, or `None` when the settings were refused.
    fn resources(&self) -> Option<&Path> {
        match self {
            Startup::Single { resources, .. } | Startup::Suite { resources, .. } => Some(resources),
            Startup::Refused(_) => None,
        }
    }

    /// The app's name in a second launch's line: the settings' `app_name`,
    /// or Tauri's `product_name` when the settings were refused.
    pub(crate) fn app_name<'a>(&'a self, product_name: &'a str) -> &'a str {
        self.config().map_or(product_name, |cfg| &cfg.app_name)
    }

    /// The app's version: the settings' `app_version`, or Tauri's
    /// `package_version` when the settings were refused.
    fn app_version<'a>(&'a self, package_version: &'a str) -> &'a str {
        self.config()
            .map_or(package_version, |cfg| &cfg.app_version)
    }

    /// The main window's state file; `None` when the settings were
    /// refused, as they name the app's folder.
    fn window_file(&self, home: &Path) -> Option<PathBuf> {
        let slug = slug_or_default(Some(&self.config()?.app_slug));
        Some(window_state::path(home, &slug))
    }

    /// The menu, tray, About and update settings and their WARN texts;
    /// upstream's defaults when the settings were refused.
    fn shell_settings(&self) -> (ShellSettings, Vec<String>) {
        self.config()
            .map(config::shell_settings)
            .unwrap_or_default()
    }
}

/// What a run starts from, given what [`read_start`] read. Once the settings
/// are read, the resources folder's `apps-manifest.json` makes the run a
/// suite, and a manifest that cannot be read or breaks a rule
/// refuses the run as unreadable settings do, with `apps-manifest.json:
/// <reason>` as the error.
pub(crate) fn startup(
    read: Result<(ShellConfig, PathBuf, Vec<LifecycleAction>), String>,
) -> Startup {
    let (cfg, resources, answers) = match read {
        Ok(read) => read,
        Err(text) => return Startup::Refused(text),
    };
    match read_apps_manifest(&resources) {
        Ok(None) => Startup::Single {
            cfg,
            resources,
            answers,
        },
        Ok(Some(manifest)) => Startup::Suite {
            cfg,
            resources,
            manifest,
            answers,
        },
        Err(reason) => Startup::Refused(refusal_text(&reason)),
    }
}

/// The shell pages: the lifecycle page, and in a suite the launcher too.
pub(crate) fn shell_urls(suite: bool, windows: bool) -> Vec<Url> {
    let mut urls = vec![shell_page_url(LIFECYCLE_PAGE, windows)];
    if suite {
        urls.push(shell_page_url(LAUNCHER_PAGE, windows));
    }
    urls
}

/// The page the main window opens on: the launcher in a suite, else the
/// lifecycle page.
pub(crate) fn first_page(suite: bool) -> &'static str {
    if suite { LAUNCHER_PAGE } else { LIFECYCLE_PAGE }
}

/// Runs the wrapper until it exits.
pub fn run() {
    // SAFETY: first of all, so no other thread exists.
    #[cfg(target_os = "linux")]
    unsafe {
        crate::wasm_compiler::wait_for_an_old_compiler();
    }
    // Resource Usage's uptime counts from here.
    usage::start_clock();
    // Before any download client exists: without a provider reqwest panics.
    download::install_crypto_provider();
    mark("main_start", None);
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log_panic(info);
        kill_registered_groups();
        backend::container::remove_recorded_container();
        previous(info);
    }));
    // Before R can start: until a handler is installed, a quit signal ends
    // the wrapper without stopping R.
    #[cfg(unix)]
    let signals = QuitSignals::listen();

    let mut ctx = tauri::generate_context!();
    let exe_dir = tauri::utils::platform::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let from_cargo = exe_dir.as_deref().is_some_and(config::is_cargo_output_dir);
    let no_open = config::opener_disabled(env::var(NO_OPEN_ENV).ok().as_deref(), from_cargo);
    let quit_answer = config::quit_answer(env::var(QUIT_ANSWER_ENV).ok().as_deref(), from_cargo);
    let open_devtools =
        config::devtools_requested(env::var(DEVTOOLS_ENV).ok().as_deref(), from_cargo);
    let window_theme = config::window_theme(env::var(THEME_ENV).ok().as_deref(), from_cargo);
    let r_on_page = config::r_on_page(env::var(R_ON_PAGE_ENV).ok().as_deref(), from_cargo);
    let home = config::wrapper_home(env::var_os(HOME_ENV).as_deref(), from_cargo);

    let log = StatusLog::new();
    let session = Session::new();
    let started = startup(read_start(
        ctx.package_info(),
        exe_dir.as_deref(),
        from_cargo,
    ));
    // Before the log file and the backend: a second launch exits here.
    let focus = FocusTarget::new();
    let product_name = ctx
        .config()
        .product_name
        .as_deref()
        .unwrap_or(&ctx.package_info().name);
    let app_name = started.app_name(product_name).to_owned();
    let (instance_lock, instance, instance_warning) =
        single_instance(&ctx.config().identifier, &home, &app_name, &focus);
    let log_dir = open_log(&started, &home);
    // Read before `started` gives its settings to the backend or the suite.
    let app_version = started
        .app_version(&ctx.package_info().version.to_string())
        .to_owned();
    let window_file = started.window_file(&home);
    let resources = started.resources().map(Path::to_path_buf);
    let (settings, settings_warnings) = started.shell_settings();
    // Under the threshold the settings set, after the start-up lines.
    for warning in instance_warning.iter().chain(&settings_warnings) {
        debug::log(Level::Warn, warning);
    }
    let feed = config::update_feed(env::var(UPDATE_FEED_ENV).ok().as_deref(), from_cargo);
    let plugins = &mut ctx.config_mut().plugins.0;
    let update_plugin = updater::plugin_settings(
        settings.updates,
        plugins.get(updater::PLUGIN),
        feed.as_ref(),
    )
    .unwrap_or_else(|warning| {
        debug::log(Level::Warn, &warning);
        None
    });
    let updates_on = update_plugin.is_some();
    if let Some(update_plugin) = update_plugin {
        plugins.insert(updater::PLUGIN.to_owned(), update_plugin);
    }
    let running = Running::of(from_cargo, feed.is_some(), updater::runs_packaged());
    let in_suite = matches!(started, Startup::Suite { .. });
    let menu_input = MenuInput {
        os: Os::current(),
        name: app_name.clone(),
        menu: settings.menu.clone(),
        suite: in_suite,
        devtools_built: cfg!(feature = "devtools"),
        updates: updates_on,
        refused: matches!(started, Startup::Refused(_)),
    };
    let menu_entries = menus::spec(&menu_input).unwrap_or_default();
    let about = panel_metadata(&AboutInput {
        name: app_name.clone(),
        version: app_version.clone(),
        about: settings.about.clone(),
    });
    let shell_urls = shell_urls(in_suite, cfg!(windows));
    // macOS's frames go to the proxy navigation delegate, not to Tauri's
    // navigation hook.
    let nav = Arc::new(Mutex::new(NavPolicy::new(
        shell_urls.clone(),
        cfg!(target_os = "linux"),
    )));
    let (backend, suite, settings_error, window_size, shutdown_timeout) = match started {
        Startup::Single {
            cfg,
            resources,
            answers,
        } => (
            Some(Arc::new(
                Backend::new(&cfg, &resources, &home)
                    .with_answers(answers)
                    .with_app_output()
                    .with_instance(Some(instance)),
            )),
            None,
            None,
            cfg.window,
            Duration::from_millis(cfg.shutdown_timeout),
        ),
        // No backend starts before a pick.
        Startup::Suite {
            cfg,
            resources,
            manifest,
            answers,
        } => {
            let (window_size, limit) = (cfg.window.clone(), cfg.shutdown_timeout);
            let suite = Suite::new(SuiteParts {
                manifest,
                config: cfg,
                resources,
                home: home.clone(),
                log: Arc::clone(&log),
                nav: Arc::clone(&nav),
                presets: Presets::new(answers),
                discoveries: Discoveries::system(),
                // Page loads and menu events come on the main thread,
                // outside the runtime.
                runtime: async_runtime::handle().inner().clone(),
                lines: None,
                instance: Some(instance),
            });
            (
                None,
                Some(suite),
                None,
                window_size,
                Duration::from_millis(limit),
            )
        }
        Startup::Refused(text) => {
            debug::log(Level::Error, &text);
            log.push(Status::new(Phase::Error, text.clone()));
            (
                None,
                None,
                Some(text),
                WindowSize::default(),
                Duration::ZERO,
            )
        }
    };
    // Set before the backend starts, so no `server_ready` or
    // `server_crashed` goes unseen. The log takes one observer, so
    // the tray's statuses come through it too.
    let (tray_feed, tray_phases) = tray::feed();
    log.set_observer(tray_feed.observer(crash_observer(
        Arc::clone(&session),
        Arc::downgrade(&log),
        Arc::clone(&nav),
        suite.clone(),
    )));
    // Started before the builder, so the Linux start-up stall overlaps R's
    // start.
    let start: Option<StartTask> = backend.as_ref().map(|backend| {
        let (backend, log) = (Arc::clone(backend), Arc::clone(&log));
        async_runtime::spawn(async move { backend.start(log).await })
    });
    #[cfg(unix)]
    let app_handle_tx = signals.map(|signals| {
        quit_on_signals(
            signals,
            backend.clone(),
            suite.clone(),
            Arc::clone(&log),
            shutdown_timeout,
        )
    });

    let state = AppState {
        log,
        backend,
        suite,
        settings_error,
        nav,
        session,
        shell_urls,
        no_open,
        open_devtools,
        window_theme,
        r_on_page,
        window_saver: OnceLock::new(),
        app_name,
        app_version,
        settings,
        menu_entries: menu_entries.clone(),
        zoom: Mutex::new(0.0),
        log_dir,
        tray_close: Mutex::new(TrayClose::None),
        tray_feed,
        usage: Arc::new(Feed::default()),
        usage_sampler: Mutex::new(None),
        quit_answer,
        shutdown_timeout,
        shut_down: AtomicBool::new(false),
        quit_run: Mutex::new(None),
        quit_shown: Arc::new(Notify::new()),
        updates: OnceLock::new(),
        install_gate: InstallGate::default(),
        instance_lock: Mutex::new(instance_lock),
        relay: Relay::new(),
    };

    let mut builder = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            commands::lifecycle_action,
            commands::lifecycle_next,
            commands::usage_next
        ])
        .manage(state);
    if updates_on {
        builder = builder.plugin(updater::plugin());
    }
    // Windows and Linux may have no menu; macOS always has one, so it never
    // gets Tauri's default, whose failure would end the app.
    if !menu_entries.is_empty() {
        let off = menus::menus_off(&menu_input).unwrap_or_default();
        let menu = move |handle: &AppHandle| {
            menus::with_fallback(
                || menus::build(handle, &menu_entries, about.clone()),
                || menus::build(handle, &off, about.clone()),
                || Menu::new(handle),
            )
        };
        builder = builder
            .menu(menu)
            .on_menu_event(|app, event| on_menu_id(app, event.id().as_ref()));
    }
    // A close of the main window asks first while the app's server runs or R
    // packages install, and is held while the question is open; with a tray it
    // hides the window or asks less. Any other close goes ahead, and the app
    // quits as before. Its moves and sizes are saved once it is still, and at
    // once on a close, held or not. Once it has gone the Resource Usage window
    // closes too.
    builder = builder.on_window_event(|window, event| {
        if matches!(event, WindowEvent::Destroyed) {
            usage_window::window_destroyed(window.app_handle(), window.label());
        }
        if window.label() != MAIN_LABEL {
            return;
        }
        match event {
            WindowEvent::Moved(_) => note_window_state(window),
            WindowEvent::Resized(_) => {
                note_window_state(window);
                hide_if_minimized(window);
            }
            WindowEvent::CloseRequested { api, .. } => {
                let app = window.app_handle();
                note_window_state(window);
                flush_window_state(app);
                match close_step_now(app) {
                    CloseStep::GoAhead => {}
                    CloseStep::Hold => api.prevent_close(),
                    CloseStep::Ask { install } => {
                        api.prevent_close();
                        ask_to_quit(app, install);
                    }
                    CloseStep::Hide => {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                }
            }
            _ => {}
        }
    });
    // macOS: a window's page process ended, which names no reason. Setting
    // the hook replaces Tauri's own reload. Linux and Windows watch each
    // window from where it is built.
    #[cfg(target_os = "macos")]
    {
        builder = builder.on_web_content_process_terminate(|webview| {
            shell::page_process_gone(webview.app_handle(), webview.label(), None);
        });
    }
    let app = builder
        .setup(move |app| {
            mark("setup_enter", None);
            // The event loop runs now, so a quit signal exits through it.
            #[cfg(unix)]
            if let Some(tx) = app_handle_tx {
                let _ = tx.send(app.handle().clone());
            }
            let state = app.state::<AppState>();
            // Read once: the folder downloads may go to, none without one.
            let downloads = app.path().download_dir().ok();
            // The saver is there before the window's first move.
            let saved = window_file.as_deref().and_then(window_state::load);
            let placement =
                window_state::placement(saved.as_ref(), &window_size, &work_areas(app.handle()));
            debug::debug(placement.line);
            if let Some(file) = window_file {
                let rt = async_runtime::handle().inner().clone();
                let _ = state.window_saver.set(Saver::new(file, saved, rt));
            }
            let window = shell::create_main_window(
                app.handle(),
                &placement,
                &state,
                first_page(state.suite.is_some()),
                downloads,
            )?;
            mark("window_built", None);
            // macOS raises no move or resize for a window left as it opened,
            // which the next run restores all the same, as upstream does.
            // Linux raises both when it shows the window, and does not know
            // its place before that.
            if cfg!(not(target_os = "linux")) {
                note_window_state(&window.as_ref().window());
            }
            if let Some(resources) = &resources {
                show_tray(&window, resources, tray_phases);
            }
            if updates_on && let Some(settings) = state.settings.updates {
                let version = app.package_info().version.to_string();
                let outside = ThisApp::new(app.handle().clone());
                let updates = Arc::new(Updates::new(outside, settings, running, version));
                let _ = state.updates.set(Arc::clone(&updates));
                async_runtime::spawn(async move { updates.check_at_start().await });
            }
            // From now on a second launch brings the window forward.
            focus.set(bring_forward(app.handle()));
            let clear = async_runtime::spawn(clear_with_limit(window.clone()));
            // A single app's crash screen uses it too.
            let shell = Arc::new(WindowShell::new(
                window.clone(),
                Arc::clone(&state.nav),
                Arc::clone(&state.session),
            ));
            state.session.attach_shell(shell.clone());
            match &state.suite {
                Some(suite) => {
                    // The window reports its page loads on this thread, so
                    // a preset pick at the launcher finds the shell attached.
                    suite.attach(shell);
                    let suite = Arc::clone(suite);
                    async_runtime::spawn(async move {
                        print_clear(clear).await;
                        suite.sw_cleared();
                    });
                }
                None => {
                    async_runtime::spawn(first_start(window, start, clear));
                }
            }
            Ok(())
        })
        .build(ctx)
        .expect("error while building the shinytauri wrapper");
    mark("builder_built", None);

    app.run(|handle, event| match event {
        // Closing the last window asks to exit on every OS; Cmd+Q on
        // macOS can go straight to `Exit`.
        RunEvent::ExitRequested { code, api, .. } => {
            let state = handle.state::<AppState>();
            if state.install_gate.hold_exit() {
                api.prevent_exit();
                return;
            }
            // After a failure the app only ends.
            if code.is_some_and(|code| code != 0 && code != RESTART_EXIT_CODE) {
                hold_update(&state);
            }
            shutdown(handle);
        }
        RunEvent::Exit => shutdown(handle),
        #[cfg(target_os = "macos")]
        RunEvent::Reopen {
            has_visible_windows,
            ..
        } => {
            let main = handle.get_webview_window(MAIN_LABEL);
            let main = main.map(|window| {
                let visible = window.is_visible().unwrap_or(true);
                visible || window.is_minimized().unwrap_or(false)
            });
            if dock_click_shows_main(has_visible_windows, main.unwrap_or(true)) {
                bring_forward(handle)();
            }
        }
        _ => {}
    });
}

/// The lock, taken once the settings are read. A second launch asks the first
/// copy for its window, prints the line to stdout and exits 0 here, before the
/// log file opens and before any backend starts. The first copy listens for
/// later launches, which reach `focus`. Gives the lock, which the run keeps
/// until it ends; the run's instance, whose key labels its containers and
/// which sweeps their leftovers only while the lock is held; and the WARN to
/// log once the log file opens: the lock's, or the channel's.
fn single_instance(
    identifier: &str,
    home: &Path,
    app_name: &str,
    focus: &Arc<FocusTarget>,
) -> (Option<InstanceLock>, InstanceTag, Option<String>) {
    let key = instance::instance_key(identifier, home);
    let at = instance::channel_address(home, &key);
    match instance::take_lock(home, &key) {
        LockOutcome::Held(lock) => {
            // From the main thread: `listen` binds inside the runtime it
            // is given.
            let listened =
                instance::listen(async_runtime::handle().inner(), &at, Arc::clone(focus));
            let warning = listened
                .err()
                .map(|e| instance::unreachable_line(&e.to_string()));
            let tag = InstanceTag { key, locked: true };
            (Some(lock), tag, warning)
        }
        LockOutcome::Taken => {
            if let Err(e) = async_runtime::block_on(instance::ask_first_copy(&at)) {
                debug::debug(&format!("Could not reach the running copy: {e}"));
            }
            let _ = writeln!(io::stdout(), "{}", instance::already_running_line(app_name));
            std::process::exit(0);
        }
        LockOutcome::Unavailable { path, error } => {
            let tag = InstanceTag { key, locked: false };
            (None, tag, Some(instance::unavailable_line(&path, &error)))
        }
    }
}

/// Whether a Dock click brings the main window forward: when no window shows,
/// as after a close to the tray, and when only another one does, such as
/// Resource Usage. `main_shows` is also true of a minimized main window, which
/// macOS leaves in the Dock while another window shows.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn dock_click_shows_main(any_window_shows: bool, main_shows: bool) -> bool {
    !any_window_shows || !main_shows
}

/// The focus request, which the tray and a Dock click make too: on the main
/// thread, shows, unminimizes and focuses the main window, taken by its label
/// and never through `get_focused_window`. With no main window it does
/// nothing. On Linux it unminimizes first: GTK keeps a hidden window's
/// minimized state, and a window shown with it would go back to the tray.
pub(crate) fn bring_forward(app: &AppHandle) -> Box<dyn Fn() + Send + Sync> {
    let app = app.clone();
    Box::new(move || {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Some(window) = handle.get_webview_window(MAIN_LABEL) {
                if cfg!(target_os = "linux") {
                    let _ = window.unminimize();
                }
                let _ = window.show();
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        });
    })
}

/// Does what the menu item `id` does, on the main
/// thread: the menu's events come here, and on Windows the keys of its items
/// pressed in a focused page. An id that is not the menu's, as the
/// tray's are, does nothing.
pub fn on_menu_id(app: &AppHandle, id: &str) {
    let Some(action) = menus::action(id) else {
        return;
    };
    let state = app.state::<AppState>();
    match action {
        MenuAction::Back => go_back(&state, action),
        MenuAction::Documentation => open_documentation(&state),
        MenuAction::ViewLogs => {
            if let Some(dir) = &state.log_dir {
                shell::open_path(dir, state.no_open);
            }
        }
        MenuAction::ResourceUsage => usage_window::open(app),
        MenuAction::CheckForUpdates => {
            if let Some(updates) = state.updates.get().cloned() {
                async_runtime::spawn(async move { updates.check_now().await });
            }
        }
        MenuAction::About => about::show(app),
        // With no question, as the error screen's Quit.
        MenuAction::Quit => app.exit(0),
        _ => {
            if let Some(window) = app.get_webview_window(MAIN_LABEL)
                && let Err(e) = act_on_window(&window, &state, action)
            {
                debug::debug(&format!("The menu item {id} failed: {e}"));
            }
        }
    }
}

/// Apps > Back to Launcher acts as a shell page's Back button does, the
/// crashed app address forgotten included. It does nothing while an update
/// installs.
fn go_back(state: &AppState, action: MenuAction) {
    if let Some(action) = action.lifecycle()
        && let Some(suite) = &state.suite
        && !state.install_gate.closed()
    {
        if commands::forgets_crashed_address(&action) {
            state.session.clear_crashed_app_url();
        }
        suite.act(action, Sender::Menu);
    }
}

/// Help > Documentation.
fn open_documentation(state: &AppState) {
    if let Some(address) = &state.settings.menu.help_url {
        match menus::help_target(address) {
            Some(url) => shell::open_in_browser(&url, state.no_open),
            None => shell::log_bad_address(address),
        }
    }
}

/// Does what an item that acts on the main window does, and
/// nothing for any other, or for Toggle Developer Tools in a build without
/// them. A close raises `CloseRequested`, as the window's own button does.
fn act_on_window(
    window: &WebviewWindow,
    state: &AppState,
    action: MenuAction,
) -> tauri::Result<()> {
    match action {
        MenuAction::Reload => {
            // The reload asks the navigation hook, which takes `nav` itself,
            // so the guard goes first.
            let on_app_page = menus::may_reload(&state.session, &lock(&state.nav));
            if on_app_page {
                window.reload()?;
            }
            Ok(())
        }
        // Windows never says that DevTools are open, and cannot close them.
        #[cfg(feature = "devtools")]
        MenuAction::ToggleDevtools => {
            if window.is_devtools_open() {
                window.close_devtools();
            } else {
                window.open_devtools();
            }
            Ok(())
        }
        MenuAction::ResetZoom => zoom_to(window, state, |_| 0.0),
        MenuAction::ZoomIn => zoom_to(window, state, |level| menus::step_zoom(level, ZOOM_STEP)),
        MenuAction::ZoomOut => zoom_to(window, state, |level| menus::step_zoom(level, -ZOOM_STEP)),
        MenuAction::ToggleFullscreen => window.set_fullscreen(!window.is_fullscreen()?),
        MenuAction::Minimize => window.minimize(),
        MenuAction::Zoom => {
            if window.is_maximized()? {
                window.unmaximize()
            } else {
                window.maximize()
            }
        }
        MenuAction::Close => window.close(),
        _ => Ok(()),
    }
}

/// Moves the main window's zoom level to what `next` makes of it.
fn zoom_to(
    window: &WebviewWindow,
    state: &AppState,
    next: impl FnOnce(f64) -> f64,
) -> tauri::Result<()> {
    let level = {
        let mut level = lock(&state.zoom);
        *level = next(*level);
        *level
    };
    window.set_zoom(menus::zoom_scale(level))
}

/// Each monitor's work area and scale factor; none when the
/// system does not say, which centers the window as upstream does.
fn work_areas(app: &AppHandle) -> Vec<(Rect, f64)> {
    let monitors = app.available_monitors().unwrap_or_default();
    monitors
        .iter()
        .map(|monitor| {
            let area = monitor.work_area();
            let rect = Rect {
                x: area.position.x,
                y: area.position.y,
                width: i32::try_from(area.size.width).unwrap_or(i32::MAX),
                height: i32::try_from(area.size.height).unwrap_or(i32::MAX),
            };
            (rect, monitor.scale_factor())
        })
        .collect()
}

/// The main window's place, size and state now.
fn observe(window: &Window) -> tauri::Result<Observed> {
    let position = window.outer_position()?;
    let size = logical_size(window)?;
    Ok(Observed {
        x: position.x,
        y: position.y,
        width: size.width,
        height: size.height,
        minimized: window.is_minimized()?,
        maximized: window.is_maximized()?,
    })
}

/// `window`'s size in the terms its build takes one, logical pixels with no
/// title bar, so that the next run opens it just as large.
#[cfg(not(target_os = "linux"))]
fn logical_size(window: &Window) -> tauri::Result<LogicalSize<f64>> {
    Ok(window.inner_size()?.to_logical(window.scale_factor()?))
}

/// The same on Linux, from GTK. Where GTK draws the title bar itself, as on
/// GNOME under Wayland, tao's inner size counts the bar and the window's
/// shadow (`tao-0.38.0/src/platform_impl/linux/window.rs:334-341`), and GTK
/// adds both to the size a window is built with, so the window would grow at
/// each launch. `gtk_window_get_size` leaves out what GTK adds. The wrapper
/// has no `gtk` crate of its own, so the call is declared here; tao links
/// GTK. Main thread only.
#[cfg(target_os = "linux")]
fn logical_size(window: &Window) -> tauri::Result<LogicalSize<f64>> {
    use std::ffi::{c_int, c_void};

    use webkit2gtk::glib::object::ObjectType;

    unsafe extern "C" {
        fn gtk_window_get_size(window: *mut c_void, width: *mut c_int, height: *mut c_int);
    }

    let gtk_window = window.gtk_window()?;
    let (mut width, mut height): (c_int, c_int) = (0, 0);
    // SAFETY: `gtk_window` is a live `GtkWindow`, the call fills the two
    // integers, and the window's events, which lead here, come on the main
    // thread.
    unsafe {
        gtk_window_get_size(gtk_window.as_ptr().cast(), &raw mut width, &raw mut height);
    }
    Ok(LogicalSize::new(f64::from(width), f64::from(height)))
}

/// Reads the main window, on the event thread, and leaves what it found
/// with the saver, which writes it once the window is still.
fn note_window_state(window: &Window) {
    if let Some(saver) = window.state::<AppState>().window_saver.get()
        && let Ok(now) = observe(window)
    {
        saver.touch(now);
    }
}

/// Writes the window state that still waits, if one does. It
/// reads no window: at the exit after a close none is left.
pub(crate) fn flush_window_state(app: &AppHandle) {
    if let Some(saver) = app.state::<AppState>().window_saver.get() {
        saver.flush();
    }
}

/// Shows the tray when `tray.enabled` asks for one, and notes what
/// it makes of a close and of a minimize. When it cannot be shown the
/// window behaves as with no tray, so it never hides where nothing can bring
/// it back.
fn show_tray(window: &WebviewWindow, resources: &Path, phases: watch::Receiver<Heard>) {
    let app = window.app_handle();
    let state = app.state::<AppState>();
    let settings = &state.settings.tray;
    if !settings.enabled || !tray::build(app, settings, &state.app_name, resources, phases) {
        return;
    }
    *lock(&state.tray_close) = if settings.close_to_tray {
        TrayClose::Hide
    } else {
        TrayClose::Quit
    };
    #[cfg(all(feature = "tray", target_os = "macos"))]
    if settings.minimize_to_tray {
        tray::hide_when_minimized(window);
    }
}

/// Minimize to tray on Windows and Linux, where a minimize raises `Resized`
/// and nothing of its own. macOS's is `tray::hide_when_minimized`.
fn hide_if_minimized(window: &Window) {
    let state = window.state::<AppState>();
    let tray = *lock(&state.tray_close);
    if cfg!(not(target_os = "macos"))
        && tray != TrayClose::None
        && state.settings.tray.minimize_to_tray
        && window.is_minimized().unwrap_or(false)
    {
        let _ = window.hide();
    }
}

/// What a close of the main window does now, from
/// the session, the install locks this process holds and the tray. It is held
/// while the app hands over to an update, which shows that in the window.
fn close_step_now(app: &AppHandle) -> CloseStep {
    let state = app.state::<AppState>();
    if state.install_gate.closed() {
        return CloseStep::Hold;
    }
    let tray = *lock(&state.tray_close);
    quit::close_step(
        state.session.quitting(),
        state.session.question_open(),
        state.session.server_running(),
        r_install::installs_running(),
        tray,
    )
}

/// Opens the quit question, on the main thread; `install` names a running R
/// package install. `SHINYTAURI_QUIT_ANSWER` answers it with the debug line
/// and no dialog. Otherwise rfd's dialog is built here, with the main window
/// taken by its label as its parent, and its answer awaited in a task (rfd's
/// future is `Send` on desktop).
fn ask_to_quit(app: &AppHandle, install: bool) {
    let state = app.state::<AppState>();
    if !state.session.open_question() {
        return;
    }
    if let Some(answer) = state.quit_answer {
        debug::debug(&quit::quit_answer_line(answer));
        quit_answered(app, answer == QuitAnswer::Quit);
        return;
    }
    let Some(window) = app.get_webview_window(MAIN_LABEL) else {
        state.session.close_question();
        return;
    };
    let os = Os::current();
    let (title, description) = quit::question(&state.app_name, install);
    let shown = rfd::AsyncMessageDialog::new()
        .set_parent(&window)
        .set_level(rfd::MessageLevel::Info)
        .set_title(title)
        .set_description(description)
        .set_buttons(quit::buttons(os))
        .show();
    let app = app.clone();
    async_runtime::spawn(async move {
        let result = shown.await;
        quit_answered(&app, quit::quit_chosen(&result, os));
    });
}

/// The quit question's answer: Quit, when `chosen`, begins the quit, which
/// sets `quitting` before the question closes, so a close in between
/// still goes ahead with no second question; then the question
/// closes.
fn quit_answered(app: &AppHandle, chosen: bool) {
    if chosen {
        begin_quit(app);
    }
    app.state::<AppState>().session.close_question();
}

/// The question's Quit: unless the app already quits or
/// exits, runs the quit with the run's servers, whether R
/// packages install now, and `exit(0)` as its exit, and keeps it for
/// `shutdown()`. The quit's slot is held from the check until the run is
/// kept, so an exit that begins meanwhile either stops the quit from
/// starting or finds its run.
pub fn begin_quit(app: &AppHandle) {
    let state = app.state::<AppState>();
    let mut slot = lock(&state.quit_run);
    let exiting = state.shut_down.load(SeqCst);
    if quit::answer_step(true, state.session.quitting(), exiting) == AnswerStep::Nothing {
        return;
    }
    let parts = QuitParts {
        session: Arc::clone(&state.session),
        backend: state.backend.clone(),
        suite: state.suite.clone(),
        log: Arc::clone(&state.log),
        shutdown_timeout: state.shutdown_timeout,
        installing: r_install::installs_running(),
        rt: async_runtime::handle().inner().clone(),
    };
    let handle = app.clone();
    *slot = quit::run_quit(parts, Arc::clone(&state.quit_shown), move || {
        handle.exit(0);
    });
}

/// Once the settings are read, and before the backend starts: sets the log
/// threshold, opens the run's log file, and logs the start-up lines and then
/// the settings' warnings. Log files older than the settings allow go. Gives the log folder, also when its file could not
/// be opened. Refused settings give no folder and no file, so their lines go
/// to stderr only.
fn open_log(started: &Startup, home: &Path) -> Option<PathBuf> {
    let Some(cfg) = started.config() else {
        logfile::no_file();
        return None;
    };
    let (settings, warnings) = config::log_settings(cfg, home);
    debug::set_level(settings.level);
    let now = SystemTime::now();
    let opened = logfile::open(&settings.dir, now).is_some();
    for line in startup_lines(cfg, env::consts::OS, env::consts::ARCH) {
        debug::log(Level::Info, &line);
    }
    if opened {
        let removed = logfile::remove_old(&settings.dir, settings.keep_days, now);
        if removed > 0 {
            debug::log(Level::Info, &format!("Deleted old log files: {removed}"));
        }
    }
    for warning in &warnings {
        debug::log(Level::Warn, warning);
    }
    Some(settings.dir)
}

/// The start-up lines, in order, with the wrapper's own values and Node's
/// names for `os` and `arch`, Rust's `std::env::consts` values.
pub fn startup_lines(cfg: &ShellConfig, os: &str, arch: &str) -> [String; 6] {
    [
        "App starting".to_owned(),
        format!("Version: {}", cfg.app_version),
        format!("App type: {}", cfg.backend_config.app_type),
        format!("Backend: {}", cfg.backend.as_str()),
        format!("Platform: {} {}", node_platform(os), node_arch(arch)),
        format!("Preferred port: {}", cfg.server_port),
    ]
}

/// Node's `process.platform` for Rust's name of the system; a system Node
/// names as Rust does keeps its name.
pub fn node_platform(os: &str) -> &str {
    match os {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    }
}

/// Node's `process.arch` for Rust's name of the processor; any other keeps
/// Rust's name.
pub fn node_arch(arch: &str) -> &str {
    match arch {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    }
}

/// The panic line: `panic: <message> at <file>:<line>`, or without the
/// place when there is none.
pub fn panic_text(message: &str, location: Option<(&str, u32)>) -> String {
    match location {
        Some((file, line)) => format!("panic: {message} at {file}:{line}"),
        None => format!("panic: {message}"),
    }
}

/// Writes the panic line to the log file and to stderr. The message is the
/// payload's text, else std's own `Box<dyn Any>`. It never waits for the log
/// file's lock and never calls `debug::log`, which takes the watches' lock.
fn log_panic(info: &PanicHookInfo<'_>) {
    let message = info.payload_as_str().unwrap_or("Box<dyn Any>");
    let location = info.location().map(|at| (at.file(), at.line()));
    let line = debug::log_line(
        Level::Error,
        &panic_text(message, location),
        SystemTime::now(),
    );
    logfile::write_line_in_panic(&line);
    let _ = writeln!(io::stderr(), "{line}");
}

/// Hands the result of a start running in `task`, a Retry's when `retry`,
/// to the controller once the task ends.
pub(crate) fn follow_start(window: WebviewWindow, task: StartTask, retry: bool) {
    async_runtime::spawn(async move { handle_start(&window, start_outcome(task.await), retry) });
}

/// The settings, the resources folder that holds them and the preset
/// answers, or the `error` text that takes the backend's place.
fn read_start(
    package: &PackageInfo,
    exe_dir: Option<&Path>,
    from_cargo: bool,
) -> Result<(ShellConfig, PathBuf, Vec<LifecycleAction>), String> {
    let (cfg, resources) =
        read_settings(package, exe_dir).map_err(|err| settings_error_text(&err))?;
    let answers = preset_answers(env::var(ANSWERS_ENV).ok().as_deref(), from_cargo)
        .map_err(|err| answers_error_text(&err))?;
    Ok((cfg, resources, answers))
}

/// The settings and the resources folder that holds them.
fn read_settings(
    package: &PackageInfo,
    exe_dir: Option<&Path>,
) -> Result<(ShellConfig, PathBuf), ConfigError> {
    let bundled = tauri::utils::platform::resource_dir(package, &tauri::Env::default()).ok();
    let resources = resolve_resources_dir(
        env::var_os(RESOURCES_ENV).as_deref(),
        bundled.as_deref(),
        exe_dir,
    )?;
    let cfg = load_config(&resources)?;
    Ok((cfg, resources))
}

/// The `error` status text for settings that could not be read.
fn settings_error_text(err: &ConfigError) -> String {
    format!("Could not read the app settings: {err}")
}

/// The `error` status text for a `SHINYTAURI_ANSWERS` that could not be
/// read.
fn answers_error_text(err: &str) -> String {
    format!("{ANSWERS_ENV} is not a JSON list of actions: {err}")
}

/// The controller for the first start. A failure is reported at once; the
/// app loads only after the service-worker clear has answered or
/// [`CLEAR_LIMIT`] has passed, and a failed or late clear still loads it.
async fn first_start(window: WebviewWindow, start: Option<StartTask>, clear: JoinHandle<Cleared>) {
    let result = match start {
        Some(task) => Some(start_outcome(task.await)),
        None => None,
    };
    if let Some(Err(e)) = &result {
        report_failure(&window, e, false);
    }
    print_clear(clear).await;
    if let Some(Ok(port)) = result {
        handle_start(&window, Ok(port), false);
    }
}

/// What the controller does with a start's result, a Retry's when `retry`:
/// write its line and load the app, or push the failure when no terminal
/// status was pushed yet and write its line.
fn handle_start(window: &WebviewWindow, result: Result<u16, StartError>, retry: bool) {
    match result {
        Ok(port) => {
            mark("backend_ready", None);
            log_start_line(&Ok(port), retry, None);
            if let Err(e) = shell::show_app(window, &window.state::<AppState>(), port) {
                debug::log(Level::Error, &format!("Could not load the app: {e}"));
            }
        }
        Err(e) => report_failure(window, &e, retry),
    }
}

/// Pushes `error` for a start that failed without saying so, then
/// writes the failure's ERROR line.
fn report_failure(window: &WebviewWindow, e: &StartError, retry: bool) {
    let log = &window.state::<AppState>().log;
    if let Some(status) = backend::failure_status(e) {
        log.push(status);
    }
    let failed = Err(e.clone());
    log_start_line(&failed, retry, log.last_terminal_message().as_deref());
}

/// Writes [`start_line`]'s line, when there is one.
fn log_start_line(result: &Result<u16, StartError>, retry: bool, reported: Option<&str>) {
    if let Some((level, line)) = start_line(result, retry, reported) {
        debug::log(level, &line);
    }
}

/// The line for a single app's start, a Retry's when `retry`: INFO
/// `Server ready on port <port>` for a first start that gave a port, and none
/// for a Retry that did, as upstream's; ERROR `Backend start failed: <text>`,
/// or `Backend retry failed: <text>`, with [`failure_text`]; and none for a
/// superseded start or a reported one with no `reported` text.
pub fn start_line(
    result: &Result<u16, StartError>,
    retry: bool,
    reported: Option<&str>,
) -> Option<(Level, String)> {
    match result {
        Ok(port) => (!retry).then(|| (Level::Info, format!("Server ready on port {port}"))),
        Err(e) => {
            let text = failure_text(e, reported)?;
            let what = if retry {
                "Backend retry failed"
            } else {
                "Backend start failed"
            };
            Some((Level::Error, format!("{what}: {text}")))
        }
    }
}

/// What a failed start failed with, for its log line: a
/// [`StartError::Failed`]'s own text with control characters escaped, as
/// its status's file line has it, or for [`StartError::Reported`] the
/// `reported` text, the file text of the terminal status the start pushed
/// ([`StatusLog::last_terminal_message`]). A superseded start has none.
pub fn failure_text(e: &StartError, reported: Option<&str>) -> Option<String> {
    match e {
        StartError::Failed(message) => Some(logfile::escape_controls(message)),
        StartError::Reported => reported.map(str::to_owned),
        StartError::Superseded => None,
    }
}

/// A start's result, with a task that panicked counted as a failure.
fn start_outcome<E>(joined: Result<Result<u16, StartError>, E>) -> Result<u16, StartError> {
    joined.unwrap_or_else(|_| Err(StartError::Failed(START_PANICKED.to_string())))
}

/// How long the clear took, or why it failed.
type Cleared = Result<Duration, String>;

/// Waits for the clear running in `clear` and prints its debug line, which
/// the smoke test looks for before the first app navigation.
async fn print_clear(clear: JoinHandle<Cleared>) {
    let cleared = clear.await.unwrap_or_else(|e| Err(e.to_string()));
    debug::debug(&clear_line(&cleared));
}

/// Clears the service workers, giving up after [`CLEAR_LIMIT`].
async fn clear_with_limit(window: WebviewWindow) -> Cleared {
    let began = Instant::now();
    match timeout(CLEAR_LIMIT, webdata::clear_service_workers(&window)).await {
        Ok(Ok(())) => Ok(began.elapsed()),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(no_answer()),
    }
}

/// Why a clear that passed [`CLEAR_LIMIT`] failed.
fn no_answer() -> String {
    format!("no answer within {} s", CLEAR_LIMIT.as_secs())
}

/// The clear's debug line, which the smoke test reads.
fn clear_line(cleared: &Cleared) -> String {
    match cleared {
        Ok(took) => format!("service workers cleared in {}ms", took.as_millis()),
        Err(e) => format!("service worker clear failed: {e}"),
    }
}

/// Stops the backend or the suite's servers, once, and then installs the
/// update that waits for the quit. The window state that still waits is
/// written first. While the app already hands over to an update, which only
/// an exit that macOS does not ask about can meet, the servers stop there, and
/// the exit waits for the install's end. Only here, once an exit is under
/// way, does the event-loop thread block.
fn shutdown(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.shut_down.swap(true, SeqCst) {
        return;
    }
    flush_window_state(app);
    let run = lock(&state.quit_run).clone();
    if state.install_gate.closed() {
        let limit = state.shutdown_timeout + INSTALL_WAIT;
        async_runtime::block_on(state.install_gate.wait(limit));
        kill_registered_groups();
        return;
    }
    stop_at_exit(&state, run.as_ref());
    if let Some(updates) = state.updates.get() {
        updater::install_at_exit(app, updates);
    }
}

/// The exit's stop. With no quit under way it stops the servers as every exit
/// without a question does, waiting up to the shutdown timeout. After the
/// question's Quit it starts no second stop: it starts the quit's one stop if
/// the quit has not, waits for it until the quit's deadline, kills every
/// process group still registered, and asks for the recorded container's
/// removal when the stop has not finished.
fn stop_at_exit(state: &AppState, run: Option<&Arc<QuitRun>>) {
    let Some(run) = run else {
        // `timeout` needs the runtime's timer when it is called, so it is
        // called inside `block_on`, not before.
        async_runtime::block_on(quit::stop_servers(
            state.backend.as_deref(),
            state.suite.as_deref(),
            &state.log,
            state.shutdown_timeout,
        ));
        return;
    };
    let (backend, suite, log) = (
        state.backend.clone(),
        state.suite.clone(),
        Arc::clone(&state.log),
    );
    let deadline = run.deadline();
    async_runtime::block_on(quit::finish_after_quit(run, move || {
        quit::stop_until(deadline, backend, suite, log)
    }));
    kill_registered_groups();
    if !run.stop_finished() {
        backend::container::remove_recorded_container();
    }
}

/// Keeps the exit that follows from installing an update.
fn hold_update(state: &AppState) {
    if let Some(updates) = state.updates.get() {
        updates.hold();
    }
}

/// `The app's server did not stop within <N> ms`: the exit's WARN when its
/// stops outlast `limit`, a single app's or a suite's.
pub fn stop_limit_line(limit: Duration) -> String {
    format!(
        "The app's server did not stop within {} ms",
        limit.as_millis()
    )
}

/// SIGTERM, SIGINT and SIGHUP, listened for from the start of [`run`].
#[cfg(unix)]
struct QuitSignals {
    term: tokio::signal::unix::Signal,
    int: tokio::signal::unix::Signal,
    hup: tokio::signal::unix::Signal,
}

#[cfg(unix)]
impl QuitSignals {
    /// Installs the handlers before this returns, so a signal that comes
    /// before anything waits for it is kept, not lost. `None`, with a
    /// warning, when a handler cannot be installed.
    fn listen() -> Option<QuitSignals> {
        use tokio::signal::unix::{SignalKind, signal};
        // `signal` needs the runtime, which `block_on` provides.
        let made = async_runtime::block_on(async {
            (
                signal(SignalKind::terminate()),
                signal(SignalKind::interrupt()),
                signal(SignalKind::hangup()),
            )
        });
        match made {
            (Ok(term), Ok(int), Ok(hup)) => Some(QuitSignals { term, int, hup }),
            _ => {
                debug::log(Level::Warn, "Could not listen for quit signals");
                None
            }
        }
    }

    /// Waits for the first quit signal and gives its name.
    async fn recv(&mut self) -> &'static str {
        tokio::select! {
            _ = self.term.recv() => "SIGTERM",
            _ = self.int.recv() => "SIGINT",
            _ = self.hup.recv() => "SIGHUP",
        }
    }
}

/// Turns the first quit signal into a normal exit, which stops the backend
/// or the suite's servers, and gives the sender that `setup`
/// hands the app to.
///
/// Tauri runs `setup` only once its event loop is ready, and on Linux that
/// can take many seconds, while R starts before it. A signal
/// that comes before the app is handed over stops them here, up to
/// `limit`, and ends the process.
#[cfg(unix)]
fn quit_on_signals(
    mut signals: QuitSignals,
    backend: Option<Arc<Backend>>,
    suite: Option<Arc<Suite>>,
    log: Arc<StatusLog>,
    limit: Duration,
) -> tokio::sync::oneshot::Sender<AppHandle> {
    let (tx, mut rx) = tokio::sync::oneshot::channel::<AppHandle>();
    async_runtime::spawn(async move {
        let name = signals.recv().await;
        if let Ok(app) = rx.try_recv() {
            debug::log(Level::Info, &format!("{name} received; quitting"));
            // Who sends a signal may not wait for an install.
            hold_update(&app.state::<AppState>());
            app.exit(0);
            return;
        }
        debug::log(
            Level::Info,
            &format!("{name} received before the window; quitting"),
        );
        quit::stop_servers(backend.as_deref(), suite.as_deref(), &log, limit).await;
        std::process::exit(0);
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps_manifest::APPS_MANIFEST_FILE;
    use crate::backend::shinylive::Shinylive;

    #[test]
    fn a_start_that_panicked_failed() {
        assert_eq!(
            START_PANICKED,
            "The app's server stopped unexpectedly while starting."
        );
        assert_eq!(
            start_outcome(Err("the task panicked")),
            Err(StartError::Failed(START_PANICKED.to_string()))
        );
        assert_eq!(start_outcome::<()>(Ok(Ok(3838))), Ok(3838));
        assert_eq!(
            start_outcome::<()>(Ok(Err(StartError::Reported))),
            Err(StartError::Reported)
        );
    }

    #[test]
    fn clear_lines() {
        assert_eq!(
            clear_line(&Ok(Duration::from_millis(41))),
            "service workers cleared in 41ms"
        );
        assert_eq!(
            clear_line(&Err("not implemented yet".to_string())),
            "service worker clear failed: not implemented yet"
        );
        assert_eq!(
            clear_line(&Err(no_answer())),
            "service worker clear failed: no answer within 20 s"
        );
    }

    /// The exit runs on the event-loop thread, outside the runtime.
    #[test]
    fn the_exit_stops_the_backend_from_outside_the_runtime() {
        let site = tempfile::tempdir().unwrap();
        let backend = Backend::Shinylive(Shinylive::new(site.path().to_path_buf()));
        let log = StatusLog::new();
        async_runtime::block_on(quit::stop_servers(
            Some(&backend),
            None,
            &log,
            Duration::from_secs(5),
        ));
        let batch = async_runtime::block_on(log.next(None, Duration::ZERO));
        let phases: Vec<_> = batch.items.iter().map(|s| s.phase).collect();
        assert_eq!(phases, [Phase::StoppingServer, Phase::AppExit]);
    }

    /// The exit stops a suite's shared shinylive server too, with
    /// the shared log, from outside the runtime.
    #[test]
    fn the_exit_stops_a_suite_from_outside_the_runtime() {
        let manifest = r#"{
            "schema_version": "2",
            "apps": [{
                "id": "a",
                "name": "A",
                "runtime_strategy": "shinylive",
                "serve": {"kind": "shinylive", "subdir": "a"}
            }]
        }"#;
        let dir = resources_with(Some(manifest));
        let app = dir.path().join("shinylive-site").join("a");
        std::fs::create_dir_all(&app).expect("the app's folder");
        std::fs::write(app.join("index.html"), "<!doctype html>\n").expect("write index.html");
        let Startup::Suite {
            cfg,
            resources,
            manifest,
            answers,
        } = startup(read(dir.path()))
        else {
            panic!("not a suite");
        };
        let log = StatusLog::new();
        let suite = Suite::new(SuiteParts {
            manifest,
            config: cfg,
            home: resources.join("home"),
            resources,
            log: Arc::clone(&log),
            nav: Arc::new(Mutex::new(NavPolicy::new(shell_urls(true, false), true))),
            presets: Presets::new(answers),
            discoveries: Discoveries::system(),
            runtime: async_runtime::handle().inner().clone(),
            lines: None,
            instance: None,
        });
        suite.act(
            LifecycleAction::SelectApp {
                app_id: Some("a".to_string()),
            },
            crate::suite::Sender::Launcher,
        );
        // `timeout` needs the runtime's timer, so it is made inside
        // `block_on`.
        let ready = async_runtime::block_on(async {
            timeout(Duration::from_secs(10), async {
                let mut after = None;
                loop {
                    let batch = log.next(after, Duration::from_secs(1)).await;
                    if batch.items.iter().any(|s| s.phase == Phase::ServerReady) {
                        return batch.seq;
                    }
                    after = Some(batch.seq);
                }
            })
            .await
        })
        .expect("the shared server starts");

        async_runtime::block_on(quit::stop_servers(
            None,
            Some(&suite),
            &log,
            Duration::from_secs(5),
        ));
        let batch = async_runtime::block_on(log.next(Some(ready), Duration::ZERO));
        let phases: Vec<_> = batch.items.iter().map(|s| s.phase).collect();
        assert_eq!(phases, [Phase::StoppingServer, Phase::AppExit]);
    }

    /// No other unit test starts a process, so the kill reaches only this
    /// one.
    #[cfg(unix)]
    #[test]
    fn the_exit_kills_a_group_that_no_stop_ended() {
        use crate::process::{ChildSpec, start_group};

        let (child, _pipes) =
            async_runtime::block_on(async { start_group(&ChildSpec::new("sleep").arg("30")) })
                .expect("sleep starts");
        let log = StatusLog::new();
        async_runtime::block_on(quit::stop_servers(None, None, &log, Duration::ZERO));
        let exit = async_runtime::block_on(async {
            timeout(Duration::from_secs(5), child.exited()).await
        })
        .expect("the group is killed");
        assert_eq!(exit.signal.as_deref(), Some("SIGKILL"));
    }

    #[test]
    fn answers_errors_name_the_reason() {
        let err = preset_answers(Some(r#"{"type":"skip_install"}"#), true)
            .expect_err("an object is not a list");
        assert_eq!(
            answers_error_text(&err),
            format!("SHINYTAURI_ANSWERS is not a JSON list of actions: {err}")
        );
        assert_eq!(
            answers_error_text("EOF while parsing a list at line 1 column 1"),
            "SHINYTAURI_ANSWERS is not a JSON list of actions: EOF while parsing a list at line 1 column 1"
        );
    }

    #[test]
    fn settings_errors_name_the_reason() {
        let err = ConfigError::Invalid(PathBuf::from("/r/shinytauri.json"), "eof".to_string());
        assert_eq!(
            settings_error_text(&err),
            "Could not read the app settings: /r/shinytauri.json is not valid: eof"
        );
    }

    /// A resources folder holding a `shinytauri.json`, and `manifest` as its
    /// `apps-manifest.json` when one is given.
    fn resources_with(manifest: Option<&str>) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a temporary folder");
        let settings = r#"{"app_name": "Suite", "app_slug": "suite", "backend": "native-r"}"#;
        std::fs::write(dir.path().join(config::CONFIG_FILE), settings)
            .expect("write shinytauri.json");
        if let Some(text) = manifest {
            std::fs::write(dir.path().join(APPS_MANIFEST_FILE), text)
                .expect("write apps-manifest.json");
        }
        dir
    }

    /// What `run()` reads from `resources`, with no preset answers.
    fn read(resources: &Path) -> Result<(ShellConfig, PathBuf, Vec<LifecycleAction>), String> {
        let cfg = load_config(resources).map_err(|err| settings_error_text(&err))?;
        Ok((cfg, resources.to_path_buf(), Vec::new()))
    }

    #[test]
    fn a_folder_with_a_manifest_starts_a_suite() {
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/apps-manifest-suite.json");
        let text = std::fs::read_to_string(fixture).expect("the R fixture manifest");
        let dir = resources_with(Some(&text));

        let started = startup(read(dir.path()));
        let Startup::Suite {
            cfg,
            resources,
            manifest,
            answers,
        } = &started
        else {
            panic!("not a suite: {started:?}");
        };
        assert_eq!(cfg.app_slug, "suite");
        assert_eq!(resources, dir.path());
        let ids: Vec<_> = manifest.apps.iter().map(|app| app.id.as_str()).collect();
        assert_eq!(ids, ["live", "dash", "box"]);
        assert!(answers.is_empty());
    }

    #[test]
    fn a_refused_manifest_is_a_settings_error() {
        let dir = resources_with(Some(r#"{"apps": []}"#));
        let started = startup(read(dir.path()));
        assert!(
            matches!(
                &started,
                Startup::Refused(text)
                    if text == "apps-manifest.json: apps must be a list of one or more apps"
            ),
            "{started:?}"
        );

        // Settings that cannot be read keep their error, and no manifest is
        // read.
        let started = startup(Err("Could not read the app settings: x".to_string()));
        assert!(
            matches!(&started, Startup::Refused(text) if text == "Could not read the app settings: x"),
            "{started:?}"
        );
    }

    #[test]
    fn no_manifest_is_a_single_app() {
        let dir = resources_with(None);
        let started = startup(read(dir.path()));
        let Startup::Single { cfg, resources, .. } = &started else {
            panic!("not a single app: {started:?}");
        };
        assert_eq!(cfg.app_slug, "suite");
        assert_eq!(resources, dir.path());
    }

    /// A second launch names the app from its settings, or by Tauri's
    /// product name when they were refused.
    #[test]
    fn a_second_launch_names_the_app() {
        let dir = resources_with(None);
        assert_eq!(startup(read(dir.path())).app_name("Product"), "Suite");
        let refused = startup(Err("Could not read the app settings: x".to_string()));
        assert_eq!(refused.app_name("Product"), "Product");
    }

    /// A suite takes its own sections, as a single app does, and a
    /// refused run upstream's defaults, with no warning, and Tauri's version.
    #[test]
    fn a_run_takes_its_files_shell_settings() {
        let dir = resources_with(None);
        let settings = r#"{"app_name": "A", "app_slug": "a", "app_version": "2.1.0",
            "backend": "native-r", "menu": {"show_dev_tools": true}, "tray": 3}"#;
        std::fs::write(dir.path().join(config::CONFIG_FILE), settings)
            .expect("write shinytauri.json");
        let manifest = r#"{"schema_version": "2", "apps": [{"id": "a", "name": "A",
            "runtime_strategy": "shinylive", "serve": {"kind": "shinylive", "subdir": "a"}}]}"#;
        for suite in [false, true] {
            if suite {
                std::fs::write(dir.path().join(APPS_MANIFEST_FILE), manifest)
                    .expect("write apps-manifest.json");
            }
            let started = startup(read(dir.path()));
            assert_eq!(matches!(started, Startup::Suite { .. }), suite);
            let (settings, warnings) = started.shell_settings();
            assert!(settings.menu.show_dev_tools);
            assert!(!settings.tray.enabled);
            assert_eq!(warnings.len(), 1, "{warnings:?}");
            assert_eq!(started.app_version("9.9.9"), "2.1.0");
        }
        let refused = startup(Err("Could not read the app settings: x".to_string()));
        assert_eq!(
            refused.shell_settings(),
            (ShellSettings::default(), Vec::new())
        );
        assert_eq!(refused.app_version("9.9.9"), "9.9.9");
    }

    /// Upstream's six lines, with Node's platform names.
    #[test]
    fn startup_lines_are_upstreams() {
        let cfg: ShellConfig = serde_json::from_str(
            r#"{
                "app_name": "Demo App",
                "app_slug": "demo-app",
                "app_version": "1.0.0",
                "backend": "native-r",
                "backend_config": {"app_type": "r-shiny"},
                "server_port": 3838
            }"#,
        )
        .expect("the settings read");
        assert_eq!(
            startup_lines(&cfg, "macos", "aarch64"),
            [
                "App starting",
                "Version: 1.0.0",
                "App type: r-shiny",
                "Backend: native-r",
                "Platform: darwin arm64",
                "Preferred port: 3838",
            ]
        );
        assert_eq!(node_platform("macos"), "darwin");
        assert_eq!(node_platform("windows"), "win32");
        assert_eq!(node_platform("linux"), "linux");
        assert_eq!(node_arch("x86_64"), "x64");
        assert_eq!(node_arch("aarch64"), "arm64");
        assert_eq!(node_arch("riscv64"), "riscv64");
    }

    /// Upstream's lines for a single app's start, none
    /// for a superseded start or a reported one with no message, and none
    /// for a Retry that starts, as upstream's.
    #[test]
    fn start_lines() {
        use Level::{Error, Info};
        let line = |level: Level, text: &str| Some((level, text.to_owned()));
        assert_eq!(
            start_line(&Ok(4321), false, None),
            line(Info, "Server ready on port 4321")
        );
        assert_eq!(start_line(&Ok(4321), true, None), None);
        let failed = Err(StartError::Failed("boom".to_owned()));
        assert_eq!(
            start_line(&failed, false, None),
            line(Error, "Backend start failed: boom")
        );
        assert_eq!(
            start_line(&failed, true, Some("other")),
            line(Error, "Backend retry failed: boom")
        );
        let exited = "R exited before the Shiny server was ready.";
        assert_eq!(
            start_line(&Err(StartError::Reported), false, Some(exited)),
            line(
                Error,
                "Backend start failed: R exited before the Shiny server was ready."
            )
        );
        assert_eq!(start_line(&Err(StartError::Reported), false, None), None);
        assert_eq!(start_line(&Err(StartError::Reported), true, None), None);
        assert_eq!(
            start_line(&Err(StartError::Superseded), false, Some(exited)),
            None
        );
        // A failure's own text is one line, as its status's file line is.
        let two_lines = Err(StartError::Failed("Could not create /a\nb".to_owned()));
        assert_eq!(
            start_line(&two_lines, false, None),
            line(Error, "Backend start failed: Could not create /a\\u{a}b")
        );
    }

    /// A panic line names the place of the panic.
    #[test]
    fn panic_lines_name_the_place() {
        assert_eq!(
            panic_text("boom", Some(("src/app.rs", 12))),
            "panic: boom at src/app.rs:12"
        );
        assert_eq!(panic_text("boom", None), "panic: boom");
    }

    /// A main window hidden in the tray comes back although Resource Usage
    /// shows; one that shows, or is minimized while another shows, is left.
    #[test]
    fn a_dock_click_shows_a_hidden_main_window() {
        assert!(dock_click_shows_main(false, false));
        assert!(dock_click_shows_main(false, true));
        assert!(dock_click_shows_main(true, false));
        assert!(!dock_click_shows_main(true, true));
    }

    #[test]
    fn a_suite_starts_on_the_launcher() {
        assert_eq!(first_page(true), "launcher.html");
        assert_eq!(first_page(false), LIFECYCLE_PAGE);
        for windows in [false, true] {
            assert_eq!(
                shell_urls(true, windows),
                [
                    shell_page_url(LIFECYCLE_PAGE, windows),
                    shell_page_url(LAUNCHER_PAGE, windows)
                ]
            );
            assert_eq!(
                shell_urls(false, windows),
                [shell_page_url(LIFECYCLE_PAGE, windows)]
            );
        }
    }
}
