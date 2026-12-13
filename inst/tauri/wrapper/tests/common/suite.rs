//! Helpers for the suite controller's tests (`tests/suite.rs`): a
//! suite's resources folder with its `apps-manifest.json`, the fakes as the
//! controller's discoveries, a shell that records what the controller shows,
//! the main window as the crash tests see it, and the fake
//! `Rscript`'s `run` lines.
//!
//! There is one fake `Rscript` and one `fake-r.json` for every native app,
//! so a test that needs another mode for its next pick rewrites the file
//! first ([`SuiteFixture::set_fake`]), and a process is told apart by the app
//! folder its `run` line names ([`Run::app_id`]).

use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use shinytauri_wrapper::apps_manifest::{APPS_MANIFEST_FILE, read_apps_manifest};
use shinytauri_wrapper::backend::Discoveries;
use shinytauri_wrapper::backend::native_py::PyDiscovery;
use shinytauri_wrapper::backend::native_r::RDiscovery;
use shinytauri_wrapper::config::ShellConfig;
use shinytauri_wrapper::crash::crash_observer;
use shinytauri_wrapper::engine::EngineDiscovery;
use shinytauri_wrapper::instance::InstanceTag;
use shinytauri_wrapper::process::kill_registered_groups;
use shinytauri_wrapper::prompt::{LifecycleAction, Presets};
use shinytauri_wrapper::r_launch::{Os, SearchRoots};
use shinytauri_wrapper::runtimes::PythonRoots;
use shinytauri_wrapper::session::Session;
use shinytauri_wrapper::shell::{LAUNCHER_PAGE, LIFECYCLE_PAGE};
use shinytauri_wrapper::status::{Status, StatusLog};
use shinytauri_wrapper::suite::{Page, Sender, Suite, SuiteParts, SuiteShell};
use shinytauri_wrapper::urls::{NavPolicy, shell_page_url};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use url::Url;

use super::backend::free_port;
use super::engine::FakeEngine;
use super::{fake_r, log_lines, pid_alive, wait_until};

/// The fixture's Dockerfile, as `tests/container.rs` writes it.
const DOCKERFILE: &[u8] = b"FROM fake\n";

/// The page of the shinylive app `a`.
pub const A_INDEX: &str = "<!doctype html>\n<title>A</title>\n";

/// How often the polling helpers look again.
const POLL: Duration = Duration::from_millis(10);

/// A shinylive app `id` in the suite's site, as R writes it.
pub fn shinylive_app(id: &str) -> Value {
    json!({
        "id": id,
        "name": id.to_uppercase(),
        "description": "",
        "type": "r-shiny",
        "runtime_strategy": "shinylive",
        "icon": null,
        "serve": {"kind": "shinylive", "site": "src/shinylive-site", "subdir": id}
    })
}

/// An R app `id` under `strategy`, run outside a container from
/// `<resources>/apps/<id>`, as R writes it.
pub fn native_app(id: &str, strategy: &str) -> Value {
    json!({
        "id": id,
        "name": id.to_uppercase(),
        "description": "",
        "type": "r-shiny",
        "runtime_strategy": strategy,
        "icon": null,
        "serve": {"kind": "native", "path": format!("src/apps/{id}"), "runtime_strategy": strategy}
    })
}

/// A container app `id` of type `app_type`, copied from
/// `<resources>/apps/<id>`, as R writes it.
pub fn container_app(id: &str, app_type: &str) -> Value {
    json!({
        "id": id,
        "name": id.to_uppercase(),
        "description": "",
        "type": app_type,
        "runtime_strategy": "container",
        "icon": null,
        "serve": {"kind": "container", "path": format!("src/apps/{id}")}
    })
}

/// The suite most tests use: the shinylive apps `a` and `b` (only `a` has
/// its `index.html`) and the R apps `dash` and `native2` under `system`.
pub fn standard_apps() -> Vec<Value> {
    vec![
        shinylive_app("a"),
        shinylive_app("b"),
        native_app("dash", "system"),
        native_app("native2", "system"),
    ]
}

/// A test's suite: its resources folder, with `apps-manifest.json`, the
/// shinylive site (`shinylive/x.js` and `a/index.html`) and a folder holding
/// `app.R` for each native or container app; the wrapper home; the fake
/// `Rscript` in `<tmp>/bin`; and the parts the controller is made from,
/// with `lines` as the sink the test reads.
pub struct SuiteFixture {
    tmp: TempDir,
    pub resources: PathBuf,
    /// `<tmp>/home`. A test may point it elsewhere before
    /// [`SuiteFixture::suite`].
    pub home: PathBuf,
    /// The fake `Rscript`'s folder, which holds `fake-r.json` and
    /// `fake-r.log`.
    pub bin: PathBuf,
    rscript: PathBuf,
    /// The suite's own `shinytauri.json`: slug `suite`, a free
    /// `server_port` and a 2 s `shutdown_timeout`. A test may change it
    /// before [`SuiteFixture::suite`].
    pub config: ShellConfig,
    pub log: Arc<StatusLog>,
    pub nav: Arc<Mutex<NavPolicy>>,
    pub presets: Presets,
    pub lines: Arc<Mutex<Vec<String>>>,
    /// The fake container engine, once [`SuiteFixture::with_engine`] has
    /// made it.
    pub engine: Option<FakeEngine>,
    /// The run's instance, `None` unless a test sets it before
    /// [`SuiteFixture::suite`].
    pub instance: Option<InstanceTag>,
}

impl SuiteFixture {
    /// The [`standard_apps`] under `<tmp>/resources`, and the fake `Rscript`
    /// with the settings `fake`.
    pub fn new(fake: Value) -> SuiteFixture {
        SuiteFixture::with_apps(&["resources"], standard_apps(), fake)
    }

    /// The suite `apps` in the resources folder `<tmp>/<parts...>`, and the
    /// fake `Rscript` with the settings `fake`.
    pub fn with_apps(parts: &[&str], apps: Vec<Value>, fake: Value) -> SuiteFixture {
        let tmp = tempfile::tempdir().expect("a temporary folder");
        let resources = parts
            .iter()
            .fold(tmp.path().to_path_buf(), |path, part| path.join(part));
        let site = resources.join("shinylive-site");
        for folder in [site.join("shinylive"), site.join("a")] {
            std::fs::create_dir_all(&folder).expect("a site folder");
        }
        std::fs::write(site.join("shinylive").join("x.js"), "x").expect("write shinylive/x.js");
        std::fs::write(site.join("a").join("index.html"), A_INDEX).expect("write a/index.html");
        for app in &apps {
            if let Some(path) = app["serve"]["path"].as_str() {
                let folder = path
                    .split('/')
                    .skip(1)
                    .fold(resources.clone(), |folder, part| folder.join(part));
                std::fs::create_dir_all(&folder).expect("an app folder");
                std::fs::write(folder.join("app.R"), "library(shiny)\n").expect("write app.R");
            }
        }
        let manifest = json!({
            "schema_version": "2",
            "apps": apps,
            "default_type": "r-shiny",
            "runtime_strategy": "system"
        });
        let text = serde_json::to_string_pretty(&manifest).expect("the manifest as JSON");
        std::fs::write(resources.join(APPS_MANIFEST_FILE), text).expect("write the manifest");

        let bin = tmp.path().join("bin");
        std::fs::create_dir_all(&bin).expect("the fake's folder");
        let rscript = fake_r(&bin, fake);
        let config = serde_json::from_value(json!({
            "app_name": "Suite",
            "app_slug": "suite",
            "backend": "native-r",
            "backend_config": {
                "runtime_strategy": "system",
                "app_type": "r-shiny",
                "app_slug": "suite"
            },
            "server_port": free_port(),
            "shutdown_timeout": 2000
        }))
        .expect("the suite's settings");
        let shell_urls = vec![
            shell_page_url(LIFECYCLE_PAGE, false),
            shell_page_url(LAUNCHER_PAGE, false),
        ];
        SuiteFixture {
            home: tmp.path().join("home"),
            tmp,
            resources,
            bin,
            rscript,
            config,
            log: StatusLog::new(),
            nav: Arc::new(Mutex::new(NavPolicy::new(shell_urls, true))),
            presets: Presets::new(Vec::new()),
            lines: Arc::default(),
            engine: None,
            instance: None,
        }
    }

    /// The same fixture with `<resources>/dockerfiles` holding the
    /// Dockerfile and `entrypoint.sh`, and a fake engine with the settings
    /// `cfg` and its daemon running, for container apps.
    pub fn with_engine(mut self, cfg: Value) -> SuiteFixture {
        let dockerfiles = self.resources.join("dockerfiles");
        std::fs::create_dir_all(&dockerfiles).expect("the dockerfiles folder");
        std::fs::write(dockerfiles.join("Dockerfile"), DOCKERFILE).expect("write the Dockerfile");
        std::fs::write(dockerfiles.join("entrypoint.sh"), "#!/bin/sh\n")
            .expect("write entrypoint.sh");
        self.engine = Some(FakeEngine::new(cfg));
        self
    }

    /// `<tmp>`.
    pub fn tmp(&self) -> &Path {
        self.tmp.path()
    }

    /// The suite's shinylive site, `<resources>/shinylive-site`.
    pub fn site(&self) -> PathBuf {
        self.resources.join("shinylive-site")
    }

    /// Writes `<resources>/apps/<id>/dependencies.json` for the native app
    /// `id`, listing `packages` from CRAN, so its start checks them.
    pub fn dependencies(&self, id: &str, packages: &[&str]) {
        let manifest = json!({
            "schema_version": "2",
            "language": "r",
            "packages": packages,
            "repos": ["https://cloud.r-project.org"]
        });
        let path = self
            .resources
            .join("apps")
            .join(id)
            .join("dependencies.json");
        std::fs::write(&path, manifest.to_string()).expect("write dependencies.json");
    }

    /// The fake's settings for its next run.
    pub fn set_fake(&self, cfg: Value) {
        let text = serde_json::to_string_pretty(&cfg).expect("the fake's settings as JSON");
        std::fs::write(self.bin.join("fake-r.json"), text).expect("write fake-r.json");
    }

    /// A fake bundled R with the settings `cfg`, laid out as
    /// `tests/native_r.rs` lays it out: `<resources>/runtime/R/
    /// portable-r-4.6.2/bin` and the library `<resources>/runtime/R/library`.
    pub fn bundled_r(&self, cfg: Value) -> PathBuf {
        let runtime = self.resources.join("runtime").join("R");
        let bin = runtime.join("portable-r-4.6.2").join("bin");
        std::fs::create_dir_all(&bin).expect("the bundled R folder");
        std::fs::create_dir_all(runtime.join("library")).expect("the bundled library");
        fake_r(&bin, cfg)
    }

    /// The fake `Rscript` on the PATH and nothing in the common R and
    /// Python locations, which are folders in `<tmp>` that do not exist; no
    /// Python; and the fake engine, when there is one, as the only engine.
    pub fn discoveries(&self) -> Discoveries {
        let os = Os::current();
        let tmp = self.tmp.path();
        let missing = tmp.join("no-such").join("program").into_os_string();
        Discoveries {
            r: RDiscovery {
                command: self.rscript.clone().into_os_string(),
                roots: SearchRoots {
                    windows_r_dirs: vec![tmp.join("no-program-files")],
                    mac_versions_dir: tmp.join("no-versions"),
                    mac_fixed: Vec::new(),
                    linux_opt_r: tmp.join("no-opt-r"),
                    linux_fixed: Vec::new(),
                },
                os,
            },
            py: PyDiscovery {
                commands: vec![missing.clone()],
                roots: PythonRoots {
                    windows_store: None,
                    windows_dirs: Vec::new(),
                    mac_fixed: Vec::new(),
                    linux_fixed: Vec::new(),
                },
                fallback: missing,
                os,
            },
            engine: EngineDiscovery {
                os,
                path: Some(self.engine.as_ref().map_or_else(
                    || tmp.join("no-engine").into_os_string(),
                    |engine| engine.bin().as_os_str().to_owned(),
                )),
                fixed_dirs: false,
                home: tmp.join("real-home"),
                docker_host: None,
                system_sockets: Vec::new(),
            },
        }
    }

    /// The controller, made from the manifest in the resources folder and
    /// the fixture's parts, running its work on the test's runtime.
    pub fn suite(&self) -> Arc<Suite> {
        let manifest = read_apps_manifest(&self.resources)
            .expect("the manifest reads")
            .expect("the resources folder holds a manifest");
        Suite::new(SuiteParts {
            manifest,
            config: self.config.clone(),
            resources: self.resources.clone(),
            home: self.home.clone(),
            log: Arc::clone(&self.log),
            nav: Arc::clone(&self.nav),
            presets: self.presets.clone(),
            discoveries: self.discoveries(),
            runtime: tokio::runtime::Handle::current(),
            lines: Some(Arc::clone(&self.lines)),
            instance: self.instance.clone(),
        })
    }

    /// The controller with a [`RecordingShell`] attached, which has no hook
    /// and does not report its pages back.
    pub fn attached(&self) -> (Arc<Suite>, Arc<RecordingShell>) {
        let suite = self.suite();
        let shell = Arc::new(RecordingShell::new(Arc::clone(&self.nav)));
        suite.attach(shell.clone());
        (suite, shell)
    }

    /// Every line the controller has logged, as `<LEVEL> <text>`.
    pub fn lines(&self) -> Vec<String> {
        lock(&self.lines).clone()
    }

    /// Each `run` line in `fake-r.log` so far.
    pub fn runs(&self) -> Vec<Run> {
        log_lines(&self.bin)
            .iter()
            .filter_map(|line| Run::parse(line))
            .collect()
    }

    /// The `http://127.0.0.1:<server_port>` origin.
    pub fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.config.server_port)
    }
}

/// One start of an app's server, from a `run <pid> <port> <app>` line of
/// the fake's log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub pid: u32,
    pub port: u16,
    /// The app folder, as `runApp` was given it.
    pub app: String,
}

impl Run {
    fn parse(line: &str) -> Option<Run> {
        let mut parts = line.strip_prefix("run ")?.splitn(3, ' ');
        Some(Run {
            pid: parts.next()?.parse().ok()?,
            port: parts.next()?.parse().ok()?,
            app: parts.next()?.to_owned(),
        })
    }

    /// The app's id: the last folder of the app folder, which R gets with
    /// `/` separators.
    pub fn app_id(&self) -> &str {
        self.app.rsplit('/').next().unwrap_or_default()
    }
}

/// Polls `fake-r.log` every 10 ms until it holds `n` `run` lines, and gives
/// them. Panics with the log when `limit` passes first.
pub async fn wait_for_run_lines(fixture: &SuiteFixture, n: usize, limit: Duration) -> Vec<Run> {
    let deadline = Instant::now() + limit;
    loop {
        let runs = fixture.runs();
        if runs.len() >= n {
            return runs;
        }
        assert!(
            Instant::now() < deadline,
            "the fake never started {n} apps: {:#?}",
            log_lines(&fixture.bin)
        );
        tokio::time::sleep(POLL).await;
    }
}

/// What the controller showed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shown {
    /// A shell page, by name.
    Page(&'static str),
    /// The startup page, by the app id in its query.
    Startup(String),
    /// An app URL.
    App(Url),
}

/// What a [`RecordingShell`] runs after it records a `load_app`.
type LoadHook = Box<dyn Fn(&Url) + Send + Sync>;

/// What a [`RecordingShell`] runs after it records a `show_page` or a
/// `show_startup`, given the page's name.
type ShowHook = Box<dyn Fn(&'static str) + Send + Sync>;

/// A [`SuiteShell`] that records each page and app URL it is given, and
/// for each `load_app` the app origin `nav` held at the call.
pub struct RecordingShell {
    nav: Arc<Mutex<NavPolicy>>,
    shown: Mutex<Vec<Shown>>,
    origins: Mutex<Vec<Option<String>>>,
    on_load: Option<LoadHook>,
    on_show: Option<ShowHook>,
    suite: Option<Weak<Suite>>,
    /// What each `show_screen` fails with, once [`RecordingShell::fail_screens`]
    /// has set it.
    screen_error: Mutex<Option<String>>,
}

impl RecordingShell {
    /// A shell that reads the app origin from `nav`, with no hooks.
    pub fn new(nav: Arc<Mutex<NavPolicy>>) -> RecordingShell {
        RecordingShell {
            nav,
            shown: Mutex::default(),
            origins: Mutex::default(),
            on_load: None,
            on_show: None,
            suite: None,
            screen_error: Mutex::default(),
        }
    }

    /// From now on each `show_screen` shows nothing and gives `Err(text)`,
    /// as a navigation that could not start does.
    pub fn fail_screens(&self, text: &str) {
        *lock(&self.screen_error) = Some(text.to_owned());
    }

    /// The same shell, which runs `hook` after it records each `load_app`.
    pub fn on_load(self, hook: impl Fn(&Url) + Send + Sync + 'static) -> RecordingShell {
        RecordingShell {
            on_load: Some(Box::new(hook)),
            ..self
        }
    }

    /// The same shell, which runs `hook` after it records each
    /// `show_page`, `show_startup` and `show_screen`, with
    /// [`LIFECYCLE_PAGE`] for the latter two.
    pub fn on_show(self, hook: impl Fn(&'static str) + Send + Sync + 'static) -> RecordingShell {
        RecordingShell {
            on_show: Some(Box::new(hook)),
            ..self
        }
    }

    /// The same shell, which reports each page it loads to `suite` as the
    /// window's page-load hook does: `page_finished(Page::Launcher)` after
    /// the launcher, `Page::Shell` after any other shell page and
    /// `Page::App` after an app URL.
    pub fn with_suite(self, suite: Weak<Suite>) -> RecordingShell {
        RecordingShell {
            suite: Some(suite),
            ..self
        }
    }

    /// Everything shown so far, in order.
    pub fn shown(&self) -> Vec<Shown> {
        lock(&self.shown).clone()
    }

    /// The app origin at each `load_app`, in order.
    pub fn origins_at_load(&self) -> Vec<Option<String>> {
        lock(&self.origins).clone()
    }

    fn report(&self, page: Page) {
        if let Some(suite) = self.suite.as_ref().and_then(Weak::upgrade) {
            suite.page_finished(page);
        }
    }
}

impl SuiteShell for RecordingShell {
    fn show_page(&self, page: &'static str) {
        lock(&self.shown).push(Shown::Page(page));
        if let Some(hook) = &self.on_show {
            hook(page);
        }
        self.report(if page == LAUNCHER_PAGE {
            Page::Launcher
        } else {
            Page::Shell
        });
    }

    fn show_startup(&self, app_id: &str) {
        lock(&self.shown).push(Shown::Startup(app_id.to_string()));
        if let Some(hook) = &self.on_show {
            hook(LIFECYCLE_PAGE);
        }
        self.report(Page::Shell);
    }

    /// Records the startup page of `app_id`, or the lifecycle page with
    /// none, then runs the hook and reports the page as `show_startup`
    /// does. After [`RecordingShell::fail_screens`] it does none of this
    /// and gives that error.
    fn show_screen(&self, app_id: Option<&str>) -> Result<(), String> {
        if let Some(error) = lock(&self.screen_error).clone() {
            return Err(error);
        }
        lock(&self.shown).push(match app_id {
            Some(id) => Shown::Startup(id.to_string()),
            None => Shown::Page(LIFECYCLE_PAGE),
        });
        if let Some(hook) = &self.on_show {
            hook(LIFECYCLE_PAGE);
        }
        self.report(Page::Shell);
        Ok(())
    }

    fn load_app(&self, url: &Url) {
        let origin = lock(&self.nav).app_origin().map(str::to_owned);
        lock(&self.origins).push(origin);
        lock(&self.shown).push(Shown::App(url.clone()));
        if let Some(hook) = &self.on_load {
            hook(url);
        }
        self.report(Page::App);
    }
}

/// The main window as the crash tests see it: its navigation
/// rules, a [`RecordingShell`], and the run's session with that shell
/// attached and the crash observer set on the log, as `app::run` and its
/// setup make them. Dropping it puts a no-op observer on the log in its
/// place: a suite's observer holds the suite, which holds the log.
pub struct TestWindow {
    pub nav: Arc<Mutex<NavPolicy>>,
    pub shell: Arc<RecordingShell>,
    pub session: Arc<Session>,
    log: Weak<StatusLog>,
}

impl TestWindow {
    /// A single app's window, with the crash observer on `log`.
    pub fn single(log: &Arc<StatusLog>) -> TestWindow {
        let shell_urls = vec![shell_page_url(LIFECYCLE_PAGE, false)];
        let nav = Arc::new(Mutex::new(NavPolicy::new(shell_urls, true)));
        TestWindow::made(log, nav, None)
    }

    /// The window of `fixture`'s suite `suite`, which drives the same
    /// shell, with the crash observer on the fixture's log.
    pub fn suite(fixture: &SuiteFixture, suite: &Arc<Suite>) -> TestWindow {
        let window = TestWindow::made(
            &fixture.log,
            Arc::clone(&fixture.nav),
            Some(Arc::clone(suite)),
        );
        suite.attach(window.shell.clone());
        window
    }

    fn made(
        log: &Arc<StatusLog>,
        nav: Arc<Mutex<NavPolicy>>,
        suite: Option<Arc<Suite>>,
    ) -> TestWindow {
        let shell = Arc::new(RecordingShell::new(Arc::clone(&nav)));
        let session = Session::new();
        session.attach_shell(shell.clone());
        log.set_observer(crash_observer(
            Arc::clone(&session),
            Arc::downgrade(log),
            Arc::clone(&nav),
            suite,
        ));
        TestWindow {
            nav,
            shell,
            session,
            log: Arc::downgrade(log),
        }
    }

    /// The window shows the app from its server on `port`, as a single
    /// app's `show_app` loads it: the app origin is set, and the app's
    /// page commits.
    pub fn show_app(&self, port: u16) {
        lock(&self.nav).set_app_origin(Some(format!("http://127.0.0.1:{port}")));
        self.commit(&app_url(port, ""));
    }

    /// The main frame commits `url`.
    pub fn commit(&self, url: &Url) {
        self.session.page_committed(url, &lock(&self.nav), false);
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        if let Some(log) = self.log.upgrade() {
            log.set_observer(Arc::new(|_: &Status| {}));
        }
    }
}

/// Polls `shell` every 10 ms until it has shown `n` things or `limit` has
/// passed, and gives what it has shown.
pub async fn wait_for_shown(shell: &RecordingShell, n: usize, limit: Duration) -> Vec<Shown> {
    wait_until(|| shell.shown().len() >= n, limit).await;
    shell.shown()
}

/// `{"type":"select_app","appId":"<id>"}`.
pub fn select(id: &str) -> LifecycleAction {
    LifecycleAction::SelectApp {
        app_id: Some(id.to_owned()),
    }
}

/// `http://127.0.0.1:<port>/<path>`.
pub fn app_url(port: u16, path: &str) -> Url {
    Url::parse(&format!("http://127.0.0.1:{port}/{path}")).expect("an app URL")
}

/// The status code of `GET <path>` on `127.0.0.1:<port>`, or `None` when
/// nothing answers.
pub async fn http_status(port: u16, path: &str) -> Option<u16> {
    let mut stream = tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .await
        .ok()?;
    let request = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.ok()?;
    let mut bytes = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut bytes))
        .await
        .ok()?
        .ok()?;
    String::from_utf8_lossy(&bytes)
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()
}

/// Ends what a test left running: Back to Launcher, which stops the
/// current pick, then a wait of up to 5 s for each app the fake started,
/// then a kill of every process group still registered. The tests of this
/// binary run one at a time, so those groups are this test's.
pub async fn finish(suite: &Arc<Suite>, fixture: &SuiteFixture) {
    suite.act(LifecycleAction::BackToLauncher, Sender::Menu);
    for run in fixture.runs() {
        wait_until(|| !pid_alive(run.pid), Duration::from_secs(5)).await;
    }
    kill_registered_groups();
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
