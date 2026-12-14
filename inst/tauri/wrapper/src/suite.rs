//! The suite controller: a suite's picks,
//! Back to Launcher, Retry, the prompts, the preset answers, the stops
//! between picks and the exit. It holds no tauri types: it drives the window
//! through [`SuiteShell`] and runs its work on the runtime it is given.
//!
//! Locks: the state lock is held only to read and change the
//! state, never across a shell call, a start or a stop, and the controller
//! takes `nav` only under it. Each change of page or app is made under a
//! second, async lock, after a check that its turn is still current, so the
//! shell calls follow the order of the actions that caused them.

use std::future::{Future, poll_fn};
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::task::Poll;
use std::time::Duration;

use serde_json::json;
use tokio::runtime::Handle;
use tokio::sync::{oneshot, watch};
use tokio::task::JoinError;
use tokio::time::timeout;
use url::Url;

use crate::app::{START_PANICKED, failure_text, start_line, stop_limit_line};
use crate::apps_manifest::{AppsManifest, DEFAULT_SITE, Serve, SuiteApp, resource_folder};
use crate::backend::container::{AppSource, Container, ContainerSettings, app_line_sink};
use crate::backend::shinylive::Shinylive;
use crate::backend::{self, Backend, Discoveries, StartError, UsageTarget};
use crate::config::ShellConfig;
use crate::debug::{self, Level, mark};
use crate::instance::InstanceTag;
use crate::process::lock;
use crate::prompt::{Delivery, LifecycleAction, Presets, PromptKind, Source};
use crate::readiness::format_seconds;
use crate::shell::LAUNCHER_PAGE;
use crate::status::{Phase, Status, StatusLog};
use crate::urls::NavPolicy;

/// The window, as the controller drives it.
pub trait SuiteShell: Send + Sync + 'static {
    /// Permits the shell page `page`, then navigates there.
    fn show_page(&self, page: &'static str);
    /// Permits the startup page of the app `app_id`,
    /// `lifecycle.html?app=<id>`, then navigates there.
    fn show_startup(&self, app_id: &str);
    /// Permits the lifecycle page, as the startup page of the app `app_id`
    /// when one is given, then navigates there, and gives the navigation's
    /// error: the screen a crash or a quit shows.
    fn show_screen(&self, app_id: Option<&str>) -> Result<(), String>;
    /// Navigates to an app URL whose origin the controller has already set.
    fn load_app(&self, url: &Url);
}

/// Where a lifecycle action came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sender {
    /// The launcher page.
    Launcher,
    /// Another shell page.
    OtherPage,
    /// The Apps menu.
    Menu,
    /// A preset answer taken at its point.
    Preset,
}

/// What the main window shows once a page has finished loading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Launcher,
    /// A shell page other than the launcher.
    Shell,
    App,
}

/// What a suite controller is made from.
pub struct SuiteParts {
    pub manifest: AppsManifest,
    /// The suite's own `shinytauri.json`.
    pub config: ShellConfig,
    pub resources: PathBuf,
    /// The wrapper home.
    pub home: PathBuf,
    /// The statuses the shell pages read.
    pub log: Arc<StatusLog>,
    pub nav: Arc<Mutex<NavPolicy>>,
    /// The run's one preset list.
    pub presets: Presets,
    pub discoveries: Discoveries,
    /// Where the controller's work runs.
    pub runtime: Handle,
    /// For tests only: every line the controller logs, as `<LEVEL> <text>`. The app passes `None`.
    pub lines: Option<Arc<Mutex<Vec<String>>>>,
    /// The run's instance, which the shared container backend takes. Tests pass `None`.
    pub instance: Option<InstanceTag>,
}

/// `select_app is taken from the launcher only; ignored`.
pub fn not_from_launcher_line() -> String {
    "select_app is taken from the launcher only; ignored".to_string()
}

/// `select_app: no app <id> in apps-manifest.json`, with `(none)` for a
/// missing `appId`.
pub fn unknown_app_line(id: Option<&str>) -> String {
    format!(
        "select_app: no app {} in apps-manifest.json",
        id.unwrap_or("(none)")
    )
}

/// `Dropped the result of a superseded start of <id>`.
pub fn superseded_line(id: &str) -> String {
    format!("Dropped the result of a superseded start of {id}")
}

/// `The previous app has not stopped after <N>; starting <id> anyway`, with
/// `<N>` from [`format_seconds`].
pub fn not_stopped_line(limit_ms: u64, id: &str) -> String {
    format!(
        "The previous app has not stopped after {}; starting {id} anyway",
        format_seconds(limit_ms)
    )
}

/// `Shinylive server start failed: <message>`, for the shared shinylive
/// server's failed start.
pub fn shinylive_failed_line(message: &str) -> String {
    format!("Shinylive server start failed: {message}")
}

/// The line for a launcher loaded again by [`Suite::app_load_refused`].
pub const LAUNCHER_AGAIN: &str = "The app's page was loading again; loading the launcher again";

/// `answer <json> for <point>`, for a preset taken at the launcher or an
/// app page.
pub fn answer_line(action: &LifecycleAction, point: &str) -> String {
    format!("answer {} for {point}", action.to_json())
}

/// The settings of the suite's app `app`: the suite's, with the backend its
/// kind gives and its own `runtime_strategy` and `app_type`. The slug, the
/// port and every other member stay the suite's.
pub fn app_config(suite: &ShellConfig, app: &SuiteApp) -> ShellConfig {
    let mut cfg = suite.clone();
    cfg.backend = app.backend_kind();
    cfg.backend_config.runtime_strategy = app.strategy.clone();
    cfg.backend_config.app_type = app.app_type.clone();
    cfg
}

/// The prefix of the shared shinylive server's file lines.
const SHINYLIVE_PREFIX: &str = "shinylive";

/// Held by a start from its turn check until it has taken its attempt, and
/// taken by a stop before it begins: a native or container stop supersedes
/// only a start that has begun, so a stop must not fall between the two.
type Gate = Arc<tokio::sync::Mutex<()>>;

/// A server a pick starts and Back stops.
#[derive(Clone)]
enum Server {
    /// The pick's own native backend.
    Native(Arc<Backend>),
    /// The suite's one container backend, and the app this pick starts in
    /// it.
    Container {
        container: Arc<Container>,
        source: AppSource,
    },
}

/// A native or container pick's server, with its gate.
#[derive(Clone)]
struct Own {
    server: Server,
    gate: Gate,
}

impl Own {
    /// The start of the pick's app, as a future that owns what it needs.
    fn starting(
        &self,
        log: Arc<StatusLog>,
    ) -> impl Future<Output = Result<u16, StartError>> + Send + 'static {
        let server = self.server.clone();
        async move {
            match server {
                Server::Native(backend) => backend.start(log).await,
                Server::Container { container, source } => container.start_app(log, source).await,
            }
        }
    }

    async fn stop(&self, log: &Arc<StatusLog>) {
        match &self.server {
            Server::Native(backend) => backend.stop(log).await,
            Server::Container { container, .. } => container.stop(log).await,
        }
    }

    /// Whether the server runs: an R or Python process, or a container with
    /// an ID.
    fn is_running(&self) -> bool {
        match &self.server {
            Server::Native(backend) => backend.is_running(),
            Server::Container { container, .. } => container.is_running(),
        }
    }

    /// What Resource Usage reads of the server.
    fn usage_target(&self) -> UsageTarget {
        match &self.server {
            Server::Native(backend) => backend.usage_target(),
            Server::Container { container, .. } => container.usage_target(),
        }
    }
}

/// The work a pick runs, again at each Retry.
#[derive(Clone)]
enum Work {
    /// A native or container start.
    Own(Own),
    /// The app `subdir` of the shared shinylive server, which Back never
    /// stops.
    Shinylive { subdir: String },
}

/// The current pick.
struct Pick {
    id: String,
    turn: u64,
    work: Work,
}

impl Pick {
    /// The pick's own server, which a shinylive pick does not have.
    fn into_own(self) -> Option<Own> {
        match self.work {
            Work::Own(own) => Some(own),
            Work::Shinylive { .. } => None,
        }
    }
}

/// What the state lock guards.
struct State {
    /// Bumped by every pick and every Back. Work whose turn has passed makes
    /// no shell call.
    turn: u64,
    /// The current pick, which is also the last pick: a pick sets both and
    /// Back clears both.
    current: Option<Pick>,
    /// One sender per stop still running, set to `true` when the stop ends,
    /// just before its [`StopEntry`] removes it.
    stops: Vec<watch::Sender<bool>>,
    /// The shared shinylive server, made at the first shinylive pick.
    shinylive: Option<Arc<Shinylive>>,
    /// The shared container backend and its gate, made at the first
    /// container pick.
    container: Option<(Arc<Container>, Gate)>,
    /// Whether the last page to finish loading was the launcher.
    at_launcher: bool,
    /// Whether [`Suite::app_load_refused`] has loaded the launcher again
    /// since the last Back.
    launcher_again: bool,
    /// Whether the service-worker clear has answered or `CLEAR_LIMIT` has
    /// passed.
    cleared: watch::Sender<bool>,
}

impl State {
    /// Whether the pick made at `turn` is still the current one.
    fn holds_pick(&self, turn: u64) -> bool {
        self.current.as_ref().is_some_and(|pick| pick.turn == turn)
    }
}

/// A stop on [`State::stops`], held by its stop task. However the
/// task ends, a panic included, dropping the entry sends `true` and takes
/// the stop off the list, so no wait for the stops lasts until its limit
/// on a stop that has gone.
struct StopEntry {
    suite: Arc<Suite>,
    done: watch::Sender<bool>,
}

impl Drop for StopEntry {
    fn drop(&mut self) {
        let mut state = self.suite.state();
        self.done.send_replace(true);
        state.stops.retain(|stop| !stop.same_channel(&self.done));
    }
}

/// The suite controller.
pub struct Suite {
    manifest: AppsManifest,
    config: ShellConfig,
    resources: PathBuf,
    home: PathBuf,
    /// The shinylive apps' one site.
    site: PathBuf,
    log: Arc<StatusLog>,
    nav: Arc<Mutex<NavPolicy>>,
    presets: Presets,
    discoveries: Discoveries,
    runtime: Handle,
    lines: Option<Arc<Mutex<Vec<String>>>>,
    instance: Option<InstanceTag>,
    state: Mutex<State>,
    /// Held around each turn check and the shell call that follows it.
    order: tokio::sync::Mutex<()>,
    shell: OnceLock<Arc<dyn SuiteShell>>,
}

impl Suite {
    /// A controller with no pick, no server and no shell yet.
    pub fn new(parts: SuiteParts) -> Arc<Suite> {
        // A manifest names a site whenever it has a shinylive app; the
        // default stands in for one that has none, which no pick reads.
        let site = parts
            .manifest
            .site
            .clone()
            .or_else(|| resource_folder(DEFAULT_SITE, &parts.resources))
            .unwrap_or_default();
        Arc::new(Suite {
            manifest: parts.manifest,
            config: parts.config,
            resources: parts.resources,
            home: parts.home,
            site,
            log: parts.log,
            nav: parts.nav,
            presets: parts.presets,
            discoveries: parts.discoveries,
            runtime: parts.runtime,
            lines: parts.lines,
            instance: parts.instance,
            state: Mutex::new(State {
                turn: 0,
                current: None,
                stops: Vec::new(),
                shinylive: None,
                container: None,
                at_launcher: false,
                launcher_again: false,
                cleared: watch::Sender::new(false),
            }),
            order: tokio::sync::Mutex::new(()),
            shell: OnceLock::new(),
        })
    }

    /// Gives the controller the window it drives. The first shell attached
    /// stays.
    pub fn attach(&self, shell: Arc<dyn SuiteShell>) {
        let _ = self.shell.set(shell);
    }

    /// Takes `select_app`, `back_to_launcher` and `retry`. It changes the state at once and returns; the work runs on
    /// the runtime.
    pub fn act(self: &Arc<Self>, action: LifecycleAction, sender: Sender) {
        match action {
            LifecycleAction::SelectApp { app_id } => self.select(app_id, sender),
            LifecycleAction::BackToLauncher => self.back(),
            LifecycleAction::Retry => self.retry(),
            // Not the controller's: `quit` is routed past it, and the prompt
            // answers reach [`Suite::answer`] (`commands::route`).
            LifecycleAction::Quit
            | LifecycleAction::Install { .. }
            | LifecycleAction::SkipInstall
            | LifecycleAction::SelectRuntime { .. } => {}
        }
    }

    /// Notes the page that has finished loading, and takes the next preset
    /// answer when it fits that page: `select_app` at the launcher,
    /// `back_to_launcher` on an app page. A preset that fits neither is left
    /// for a later point.
    pub fn page_finished(self: &Arc<Self>, page: Page) {
        self.state().at_launcher = page == Page::Launcher;
        let (preset, point) = match page {
            Page::Launcher => (
                self.presets
                    .next_if(|action| matches!(action, LifecycleAction::SelectApp { .. })),
                "launcher",
            ),
            Page::App => (
                self.presets
                    .next_if(|action| *action == LifecycleAction::BackToLauncher),
                "app",
            ),
            Page::Shell => return,
        };
        if let Some(action) = preset {
            self.say(Level::Info, &answer_line(&action, point));
            self.act(action, Sender::Preset);
        }
    }

    /// Notes that the window refused to load a page of a closed app. A page
    /// that loads itself again just as Back leaves it, as shinylive does once
    /// its service worker is ready, cancels the launcher's load, so a
    /// launcher that has not loaded yet is loaded once more.
    pub fn app_load_refused(self: &Arc<Self>) {
        let turn = {
            let mut state = self.state();
            if state.current.is_some() || state.at_launcher || state.launcher_again {
                return;
            }
            state.launcher_again = true;
            state.turn
        };
        self.say(Level::Info, LAUNCHER_AGAIN);
        self.show_later(turn, LAUNCHER_PAGE);
    }

    /// Hands a prompt answer to the current pick's backend. With no
    /// pick, or a pick with no prompt (shinylive, container), it is dropped
    /// as [`Delivery::NoPrompt`].
    pub fn answer(&self, action: LifecycleAction, source: Source) -> Delivery {
        match self.current_backend() {
            Some(backend) => backend.answer(action, source),
            None => Delivery::NoPrompt,
        }
    }

    /// The kind and start generation of the prompt the current pick's
    /// backend waits on, if any.
    pub fn pending(&self) -> Option<(PromptKind, u64)> {
        self.current_backend()?.pending()
    }

    /// Retry, under a new turn. A native or container pick is stopped
    /// when it runs, with a log no page reads, and started again as a pick
    /// is: the log marked, the lifecycle page, the wait for the stops, the
    /// start. A shinylive pick starts the shared server again if it was
    /// forgotten, then checks its `index.html` and loads. With no pick, the
    /// launcher loads again, as Back does then.
    pub fn retry(self: &Arc<Self>) {
        let mut state = self.state();
        let Some(pick) = state.current.take() else {
            let turn = state.turn;
            drop(state);
            self.show_later(turn, LAUNCHER_PAGE);
            return;
        };
        state.turn += 1;
        let turn = state.turn;
        if let Work::Own(own) = &pick.work
            && own.is_running()
        {
            self.stop_later(&mut state, own.clone());
        }
        let (id, work) = (pick.id.clone(), pick.work.clone());
        state.current = Some(Pick { turn, ..pick });
        state.at_launcher = false;
        lock(&self.nav).set_app_origin(None);
        drop(state);
        self.spawn_work(turn, id, work);
    }

    /// Stops, together and within `limit`, the current pick's server,
    /// every stop still listed and the shared shinylive server. The current
    /// pick and the server stop with the shared log, as a single app's exit
    /// does, the server's statuses written as `[shinylive]`. When
    /// `limit` passes first, it warns as a single app's exit does.
    /// Work of an earlier turn makes no shell call once it has begun. The
    /// caller then kills the process groups still registered.
    pub async fn stop_all(&self, limit: Duration) {
        let (own, stops, server) = {
            let mut state = self.state();
            state.turn += 1;
            let own = state.current.take().and_then(Pick::into_own);
            (own, listed_stops(&state), state.shinylive.clone())
        };
        let current = async {
            if let Some(own) = own {
                // As in a stop task: a start past its turn check takes its
                // attempt first, so the stop supersedes it.
                drop(own.gate.lock().await);
                own.stop(&self.log).await;
            }
        };
        let server = async {
            if let Some(server) = server {
                server.stop(&self.log.with_prefix(SHINYLIVE_PREFIX)).await;
            }
        };
        let all = async { tokio::join!(current, all_ended(stops), server) };
        if timeout(limit, all).await.is_err() {
            self.say(Level::Warn, &stop_limit_line(limit));
        }
    }

    /// Lets the first app navigation go: the service-worker clear has
    /// answered or `CLEAR_LIMIT` has passed.
    pub fn sw_cleared(&self) {
        self.state().cleared.send_replace(true);
    }

    /// The current pick's id.
    pub fn current(&self) -> Option<String> {
        self.state().current.as_ref().map(|pick| pick.id.clone())
    }

    /// The current pick's name, which the tray's tooltip gives.
    pub fn current_name(&self) -> Option<String> {
        let id = self.current()?;
        self.manifest.get(&id).map(|app| app.name.clone())
    }

    /// Whether a quit has a server to stop: the current
    /// pick's own server runs, or the shared shinylive server does.
    pub fn runs_anything(&self) -> bool {
        let state = self.state();
        let own = state
            .current
            .as_ref()
            .is_some_and(|pick| matches!(&pick.work, Work::Own(own) if own.is_running()));
        own || state
            .shinylive
            .as_ref()
            .is_some_and(|server| server.is_running())
    }

    /// What Resource Usage reads: the current pick's own server.
    /// None at the launcher and for a shinylive pick.
    pub fn usage_target(&self) -> UsageTarget {
        let own = match self.state().current.as_ref().map(|pick| &pick.work) {
            Some(Work::Own(own)) => Some(own.clone()),
            Some(Work::Shinylive { .. }) | None => None,
        };
        // The state lock has gone: the backend takes a lock of its own.
        own.map_or(UsageTarget::None, |own| own.usage_target())
    }

    /// From the launcher, or a preset taken there, the app `app_id`.
    fn select(self: &Arc<Self>, app_id: Option<String>, sender: Sender) {
        let from_launcher = match sender {
            Sender::Launcher => true,
            Sender::Preset => self.state().at_launcher,
            Sender::OtherPage | Sender::Menu => false,
        };
        if !from_launcher {
            self.say(Level::Warn, &not_from_launcher_line());
            return;
        }
        let Some(app) = app_id.as_deref().and_then(|id| self.manifest.get(id)) else {
            self.say(Level::Warn, &unknown_app_line(app_id.as_deref()));
            let turn = self.state().turn;
            self.show_later(turn, LAUNCHER_PAGE);
            return;
        };
        let app = app.clone();

        let mut state = self.state();
        if let Some(own) = state.current.take().and_then(Pick::into_own) {
            self.stop_later(&mut state, own);
        }
        state.turn += 1;
        let turn = state.turn;
        let work = self.work_for(&mut state, &app);
        state.current = Some(Pick {
            id: app.id.clone(),
            turn,
            work: work.clone(),
        });
        state.at_launcher = false;
        lock(&self.nav).set_app_origin(None);
        drop(state);
        self.spawn_work(turn, app.id, work);
    }

    /// Runs `work`, the pick `id` made at `turn`, on the runtime.
    fn spawn_work(self: &Arc<Self>, turn: u64, id: String, work: Work) {
        let suite = Arc::clone(self);
        match work {
            Work::Own(own) => self.runtime.spawn(suite.run_own(turn, id, own)),
            Work::Shinylive { subdir } => self.runtime.spawn(suite.run_shinylive(turn, id, subdir)),
        };
    }

    /// What picking `app` runs: a new native backend, the shared
    /// container backend with the app's own folder, type and id, made
    /// at its first pick, or an app of the shared shinylive server. Making
    /// one does no I/O.
    fn work_for(&self, state: &mut State, app: &SuiteApp) -> Work {
        match &app.serve {
            Serve::Native { folder } => Work::Own(Own {
                server: Server::Native(Arc::new(self.native_backend(app, folder))),
                gate: Gate::default(),
            }),
            Serve::Container { folder } => {
                let (container, gate) = state
                    .container
                    .get_or_insert_with(|| (Arc::new(self.shared_container()), Gate::default()))
                    .clone();
                let source = AppSource {
                    folder: folder.clone(),
                    app_type: app.app_type.clone(),
                    app_id: Some(app.id.clone()),
                };
                Work::Own(Own {
                    server: Server::Container { container, source },
                    gate,
                })
            }
            Serve::Shinylive { subdir } => Work::Shinylive {
                subdir: subdir.clone(),
            },
        }
    }

    /// Back to Launcher, from any page, the menu or a preset. With no
    /// pick, the window shows the launcher or is on its way there, and Back
    /// only loads it again: the turn stays, so a Back held down shows the
    /// launcher once per Back.
    fn back(self: &Arc<Self>) {
        let turn = {
            let mut state = self.state();
            if let Some(pick) = state.current.take() {
                state.turn += 1;
                if let Some(own) = pick.into_own() {
                    self.stop_later(&mut state, own);
                }
            }
            state.launcher_again = false;
            lock(&self.nav).set_app_origin(None);
            state.turn
        };
        self.show_later(turn, LAUNCHER_PAGE);
    }

    /// The native backend of the suite's app `app` in `folder`.
    fn native_backend(&self, app: &SuiteApp, folder: &Path) -> Backend {
        Backend::for_app(
            &app_config(&self.config, app),
            folder,
            &self.resources,
            &self.home,
            &self.discoveries,
            true,
        )
        .with_presets(self.presets.clone())
    }

    /// The suite's one container backend, from its own settings,
    /// whose containers' output goes to the log as `[app]` lines,
    /// for the run's instance: one backend per run, so its sweep
    /// runs once.
    fn shared_container(&self) -> Container {
        Container::new(
            self.resources.clone(),
            self.home.clone(),
            ContainerSettings::from_config(&self.config),
            self.discoveries.engine.clone(),
        )
        .with_line_sink(app_line_sink())
        .with_instance(self.instance.clone())
    }

    /// Puts `own` on the stops list and stops it in a task, with a log no
    /// page reads and whose statuses write no file line. Called under the state lock, which the task does not
    /// need until the stop has ended.
    fn stop_later(self: &Arc<Self>, state: &mut State, own: Own) {
        let done = watch::Sender::new(false);
        state.stops.push(done.clone());
        let suite = Arc::clone(self);
        self.runtime.spawn(async move {
            // Made in the task: a runtime that has shut down drops the task
            // inside `spawn`, under the caller's state lock, which the
            // entry's drop takes.
            let _entry = StopEntry { suite, done };
            // A start that has passed its turn check takes its attempt
            // first, so the stop supersedes it.
            drop(own.gate.lock().await);
            own.stop(&StatusLog::unlogged()).await;
        });
    }

    /// Shows `page` once the work before it has made its shell calls,
    /// unless another pick or Back has come since `turn`.
    fn show_later(self: &Arc<Self>, turn: u64, page: &'static str) {
        let suite = Arc::clone(self);
        self.runtime.spawn(async move {
            let _order = suite.order.lock().await;
            if suite.state().turn == turn {
                suite.show(page);
            }
        });
    }

    /// A native or container pick: the lifecycle page, the wait for the stops,
    /// the start, then the app or the failure, whose ERROR line a pick that
    /// still holds its turn writes; a start that gave a port writes none.
    async fn run_own(self: Arc<Self>, turn: u64, id: String, own: Own) {
        {
            let _order = self.order.lock().await;
            if !self.is_current_pick(turn) {
                return;
            }
            self.show_lifecycle(&id);
        }
        self.wait_for_stops(turn, &id).await;
        let Some(result) = self.launch(turn, &own).await else {
            return;
        };
        match result {
            Ok(port) => {
                self.wait_for_clear().await;
                let _order = self.order.lock().await;
                if self.claim(turn, &id, port) {
                    mark("backend_ready", None);
                    self.load(&app_url(port, ""));
                }
            }
            Err(e) => {
                let _order = self.order.lock().await;
                if !self.is_current_pick(turn) {
                    self.say(Level::Debug, &superseded_line(&id));
                    return;
                }
                if let Some(status) = backend::failure_status(&e) {
                    self.log.push(status);
                }
                let reported = self.log.last_terminal_message();
                if let Some((level, line)) = start_line(&Err(e), false, reported.as_deref()) {
                    self.say(level, &line);
                }
            }
        }
    }

    /// Starts `own` in a task of its own, unless another pick or Back has
    /// come since `turn`, and gives the start's result; a start that
    /// panicked has failed (as `app::start_outcome` counts it).
    ///
    /// The turn check and the start's first poll, in which a native or
    /// container start takes its attempt (`Shared::attempt`), both hold the
    /// gate that a stop takes before it begins. So a Back that comes after
    /// the check stops a start that has begun, which supersedes it, and
    /// never an idle backend that the start then brings up.
    async fn launch(&self, turn: u64, own: &Own) -> Option<Result<u16, StartError>> {
        let gate = own.gate.lock().await;
        if !self.is_current_pick(turn) {
            return None;
        }
        let start = own.starting(Arc::clone(&self.log));
        let (began, has_begun) = oneshot::channel();
        let task = self.runtime.spawn(async move {
            let mut start = pin!(start);
            let first = poll_fn(|cx| Poll::Ready(start.as_mut().poll(cx))).await;
            let _ = began.send(());
            match first {
                Poll::Ready(result) => result,
                Poll::Pending => start.await,
            }
        });
        // An error means the start panicked in its first poll.
        let _ = has_begun.await;
        drop(gate);
        Some(start_result(task.await))
    }

    /// A shinylive pick: with the shared server running, the app at once; else
    /// the lifecycle page and the server's start first. A missing `index.html`
    /// ends on the static server's own text.
    async fn run_shinylive(self: Arc<Self>, turn: u64, id: String, subdir: String) {
        let port = {
            // The server's start goes under the order lock too, so that its
            // statuses never follow a later pick's `mark_shell_load`. It
            // only binds a port.
            let _order = self.order.lock().await;
            if !self.is_current_pick(turn) {
                return;
            }
            // Taken here, under the order lock, so that a start that failed
            // and forgot its server before this one is never started again.
            let server = self.shared_server();
            let (port, shown) = match server.port() {
                Some(port) => (port, false),
                None => {
                    self.show_lifecycle(&id);
                    match self.serve_site(&server).await {
                        Ok(port) => (port, true),
                        Err(e) => {
                            self.shared_server_failed(&server, &e);
                            return;
                        }
                    }
                }
            };
            // A Back during the start leaves the server running for the
            // next pick, and this one ends here.
            if !self.is_current_pick(turn) {
                self.say(Level::Debug, &superseded_line(&id));
                return;
            }
            let folder = self.site.join(&subdir);
            if !folder.join("index.html").is_file() {
                if !shown {
                    self.show_lifecycle(&id);
                }
                self.log.push(missing_index(&folder));
                return;
            }
            port
        };
        self.wait_for_clear().await;
        let _order = self.order.lock().await;
        if self.claim(turn, &id, port) {
            self.load(&app_url(port, &format!("{subdir}/")));
        }
    }

    /// Starts the shared server in a task of its own and gives its port; a
    /// start that panicked has failed. Its statuses are written as
    /// `[shinylive]`.
    async fn serve_site(&self, server: &Arc<Shinylive>) -> Result<u16, StartError> {
        let (server, log) = (Arc::clone(server), self.log.with_prefix(SHINYLIVE_PREFIX));
        start_result(
            self.runtime
                .spawn(async move { server.start(log).await })
                .await,
        )
    }

    /// After the shared server's start failed with `e`: pushes `error` for
    /// a failure no status reported, writes ERROR `Shinylive server
    /// start failed: <text>` with [`failure_text`],
    /// and forgets the server.
    fn shared_server_failed(&self, server: &Arc<Shinylive>, e: &StartError) {
        if let Some(status) = backend::failure_status(e) {
            self.log.push(status);
        }
        let reported = self.log.last_terminal_message();
        if let Some(text) = failure_text(e, reported.as_deref()) {
            self.say(Level::Error, &shinylive_failed_line(&text));
        }
        self.forget_server(server);
    }

    /// The shared shinylive server, made at the first shinylive pick, or
    /// again after a start that failed.
    fn shared_server(&self) -> Arc<Shinylive> {
        let mut state = self.state();
        let server = state
            .shinylive
            .get_or_insert_with(|| Arc::new(Shinylive::suite_site(self.site.clone())));
        Arc::clone(server)
    }

    /// Forgets the shared server whose start failed, so the next shinylive
    /// pick starts a new one.
    fn forget_server(&self, server: &Arc<Shinylive>) {
        let mut state = self.state();
        if state
            .shinylive
            .as_ref()
            .is_some_and(|kept| Arc::ptr_eq(kept, server))
        {
            state.shinylive = None;
        }
    }

    /// Waits for every stop still running, up to `shutdown_timeout` in all;
    /// past that, warns that `id` starts anyway, unless another pick
    /// or Back has come since `turn`: a superseded pick starts nothing, so
    /// it says nothing.
    async fn wait_for_stops(&self, turn: u64, id: &str) {
        let stops = listed_stops(&self.state());
        let limit = Duration::from_millis(self.config.shutdown_timeout);
        if timeout(limit, all_ended(stops)).await.is_err() && self.is_current_pick(turn) {
            self.say(
                Level::Warn,
                &not_stopped_line(self.config.shutdown_timeout, id),
            );
        }
    }

    /// Waits until [`Suite::sw_cleared`] has been called.
    async fn wait_for_clear(&self) {
        let mut cleared = self.state().cleared.subscribe();
        // The sender lives as long as the controller, which this task holds.
        let _ = cleared.wait_for(|cleared| *cleared).await;
    }

    /// Sets the app origin to the server on `port` when the pick made at
    /// `turn` is still current, in the same hold of the state lock as the
    /// check, which Back also takes to clear it. Otherwise drops the
    /// result with the DEBUG line.
    fn claim(&self, turn: u64, id: &str, port: u16) -> bool {
        let claimed = {
            let state = self.state();
            let current = state.holds_pick(turn);
            if current {
                lock(&self.nav).set_app_origin(Some(format!("http://127.0.0.1:{port}")));
            }
            current
        };
        if !claimed {
            self.say(Level::Debug, &superseded_line(id));
        }
        claimed
    }

    /// Whether the pick made at `turn` is still the current one.
    fn is_current_pick(&self, turn: u64) -> bool {
        self.state().holds_pick(turn)
    }

    /// The current pick's native backend, which holds its prompt; a
    /// shinylive or container pick has none.
    fn current_backend(&self) -> Option<Arc<Backend>> {
        match &self.state().current.as_ref()?.work {
            Work::Own(Own {
                server: Server::Native(backend),
                ..
            }) => Some(Arc::clone(backend)),
            Work::Own(_) | Work::Shinylive { .. } => None,
        }
    }

    /// Marks the log for a new page, then shows the startup page of the
    /// app `app_id`.
    fn show_lifecycle(&self, app_id: &str) {
        self.log.mark_shell_load();
        if let Some(shell) = self.shell.get() {
            shell.show_startup(app_id);
        }
    }

    fn show(&self, page: &'static str) {
        if let Some(shell) = self.shell.get() {
            shell.show_page(page);
        }
    }

    fn load(&self, url: &Url) {
        if let Some(shell) = self.shell.get() {
            shell.load_app(url);
        }
    }

    /// Logs `text` at `level`, as a debug line too, and hands it to the
    /// test sink when there is one.
    fn say(&self, level: Level, text: &str) {
        debug::log(level, text);
        debug::debug(text);
        if let Some(lines) = &self.lines {
            lock(lines).push(format!("{level} {text}"));
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }
}

/// A receiver for each stop still listed, to wait on once the state lock
/// has gone.
fn listed_stops(state: &State) -> Vec<watch::Receiver<bool>> {
    state.stops.iter().map(watch::Sender::subscribe).collect()
}

/// Waits until each of `stops` has ended.
async fn all_ended(stops: Vec<watch::Receiver<bool>>) {
    for mut stop in stops {
        // An error means the stop's sender has gone: it has ended.
        let _ = stop.wait_for(|ended| *ended).await;
    }
}

/// A start task's result, with a task that panicked counted as a failure.
fn start_result(joined: Result<Result<u16, StartError>, JoinError>) -> Result<u16, StartError> {
    joined.unwrap_or_else(|_| Err(StartError::Failed(START_PANICKED.to_string())))
}

/// `http://127.0.0.1:<port>/<path>`: always `127.0.0.1`, and ending in `/`.
fn app_url(port: u16, path: &str) -> Url {
    Url::parse(&format!("http://127.0.0.1:{port}/{path}"))
        .expect("a loopback URL with a port and an app id parses")
}

/// The static server's own `error` for an app folder with no `index.html`,
/// with the text in `detail.error` too, as `Shinylive::start` pushes it.
fn missing_index(folder: &Path) -> Status {
    let text = format!("Could not find index.html in {}", folder.display());
    Status::new(Phase::Error, text.clone()).with_detail(json!({ "error": text }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::BackendKind;

    fn select_app(id: &str) -> LifecycleAction {
        LifecycleAction::SelectApp {
            app_id: Some(id.to_string()),
        }
    }

    #[test]
    fn suite_lines_are_exact() {
        assert_eq!(
            not_from_launcher_line(),
            "select_app is taken from the launcher only; ignored"
        );
        assert_eq!(
            unknown_app_line(Some("nope")),
            "select_app: no app nope in apps-manifest.json"
        );
        assert_eq!(
            unknown_app_line(None),
            "select_app: no app (none) in apps-manifest.json"
        );
        assert_eq!(
            superseded_line("dash"),
            "Dropped the result of a superseded start of dash"
        );
        assert_eq!(
            not_stopped_line(300, "native2"),
            "The previous app has not stopped after 0.3 seconds; starting native2 anyway"
        );
        assert_eq!(
            not_stopped_line(10_000, "dash"),
            "The previous app has not stopped after 10 seconds; starting dash anyway"
        );
        assert_eq!(
            answer_line(&select_app("dash"), "launcher"),
            r#"answer {"type":"select_app","appId":"dash"} for launcher"#
        );
        assert_eq!(
            answer_line(&LifecycleAction::BackToLauncher, "app"),
            r#"answer {"type":"back_to_launcher"} for app"#
        );
        assert_eq!(
            shinylive_failed_line("x"),
            "Shinylive server start failed: x"
        );
    }

    /// A suite of one shinylive app in `resources`, whose lines go to
    /// `lines`. Nothing starts.
    fn shinylive_suite(resources: &Path, lines: &Arc<Mutex<Vec<String>>>) -> Arc<Suite> {
        let manifest = crate::apps_manifest::parse_apps_manifest(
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
            nav: Arc::new(Mutex::new(NavPolicy::new(Vec::new(), true))),
            presets: Presets::new(Vec::new()),
            discoveries: Discoveries::system(),
            runtime: Handle::current(),
            lines: Some(Arc::clone(lines)),
            instance: None,
        })
    }

    /// The shared server's failed start is written
    /// with the text of the `error` its start pushed, or with a failure's
    /// own text, which is pushed too; a superseded start writes nothing,
    /// and the server is forgotten each time. Only a panic or a refused
    /// bind on port 0 makes the real start fail, so the result is handed
    /// in here.
    #[tokio::test]
    async fn a_failed_shared_server_start_is_written() {
        debug::set_quiet_stderr(true);
        let resources = tempfile::tempdir().expect("a temporary folder");
        let lines = Arc::default();
        let suite = shinylive_suite(resources.path(), &lines);
        let said = || lock(&lines).clone();

        let server = suite.shared_server();
        let refused = "Address already in use (os error 48)";
        suite
            .log
            .with_prefix("shinylive")
            .push(Status::new(Phase::Error, refused));
        suite.shared_server_failed(&server, &StartError::Reported);
        assert_eq!(
            said(),
            [format!("ERROR Shinylive server start failed: {refused}")]
        );
        assert!(suite.state().shinylive.is_none());

        let server = suite.shared_server();
        suite.shared_server_failed(&server, &StartError::Failed(START_PANICKED.to_owned()));
        assert_eq!(
            said().last().map(String::as_str),
            Some(
                "ERROR Shinylive server start failed: The app's server stopped unexpectedly \
                 while starting."
            )
        );
        assert_eq!(
            suite.log.last_terminal_message().as_deref(),
            Some(START_PANICKED)
        );
        assert!(suite.state().shinylive.is_none());

        let server = suite.shared_server();
        suite.shared_server_failed(&server, &StartError::Superseded);
        assert_eq!(said().len(), 2, "{:?}", said());
        assert!(suite.state().shinylive.is_none());
    }

    /// A stop task that ends by a panic still sends
    /// `true` and leaves the stops list, so no wait for the stops lasts
    /// until its limit. The unwind is raised without the panic hook, which
    /// would print it.
    #[tokio::test]
    async fn a_stop_task_that_panics_leaves_no_entry() {
        let resources = tempfile::tempdir().expect("a temporary folder");
        let suite = shinylive_suite(resources.path(), &Arc::default());
        let done = watch::Sender::new(false);
        suite.state().stops.push(done.clone());
        let mut ended = done.subscribe();
        let entry = StopEntry {
            suite: Arc::clone(&suite),
            done,
        };

        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _entry = entry;
            std::panic::resume_unwind(Box::new("the stop panicked"));
        }));
        assert!(unwound.is_err());
        assert!(suite.state().stops.is_empty());
        assert!(*ended.borrow_and_update());
    }

    /// On a quit signal, the exit runs in a task of its own.
    #[test]
    fn the_exit_can_move_between_tasks() {
        fn send<T: Send>(_: &T) {}
        fn exit_is_send(suite: &Suite) {
            send(&suite.stop_all(Duration::ZERO));
        }
        let _ = exit_is_send;
    }

    #[test]
    fn each_app_gets_its_own_settings() {
        let suite: ShellConfig = serde_json::from_value(json!({
            "app_name": "Suite",
            "app_slug": "suite",
            "backend": "shinylive",
            "backend_config": {
                "runtime_strategy": "shinylive",
                "app_type": "r-shiny",
                "app_slug": "suite"
            },
            "server_port": 4321,
            "shutdown_timeout": 2500
        }))
        .expect("a settings file");
        let app = SuiteApp {
            id: "py".to_string(),
            name: "Py".to_string(),
            app_type: "py-shiny".to_string(),
            strategy: "system".to_string(),
            serve: Serve::Native {
                folder: PathBuf::from("apps").join("py"),
            },
        };

        let cfg = app_config(&suite, &app);
        assert_eq!(cfg.backend, BackendKind::NativePy);
        assert_eq!(cfg.backend_config.runtime_strategy, "system");
        assert_eq!(cfg.backend_config.app_type, "py-shiny");
        assert_eq!(cfg.app_slug, "suite");
        assert_eq!(cfg.backend_config.app_slug.as_deref(), Some("suite"));
        assert_eq!(cfg.server_port, 4321);
        assert_eq!(cfg.shutdown_timeout, 2500);
        assert_eq!(cfg.app_name, "Suite");
    }
}
