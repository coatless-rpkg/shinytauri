//! The native Python backend, run against the fake `python3`.

mod common;

use std::cell::Cell;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use shinytauri_wrapper::backend::native::{Limits, Settings};
use shinytauri_wrapper::backend::native_py::{NativePy, PyDiscovery};
use shinytauri_wrapper::backend::{self, Backend, Discoveries, StartError};
use shinytauri_wrapper::config::ShellConfig;
use shinytauri_wrapper::debug::set_quiet_stderr;
use shinytauri_wrapper::download::DownloadLimits;
use shinytauri_wrapper::ports::is_port_free;
use shinytauri_wrapper::prompt::{Delivery, LifecycleAction, Presets, PromptKind, Prompts, Source};
use shinytauri_wrapper::py_launch::{too_old_message, venv_python};
use shinytauri_wrapper::r_launch::Os;
use shinytauri_wrapper::runtimes::PythonRoots;
use shinytauri_wrapper::shell::LIFECYCLE_PAGE;
use shinytauri_wrapper::status::{Phase, Status, StatusLog};
use tempfile::TempDir;
use tokio::time::timeout;

use common::backend::{
    ONE_AT_A_TIME, detail, ends, free_port, kill, last_seq, last_status, says, statuses,
    statuses_after, wait_for_status, with_phase,
};
use common::http::{ok, serve, status};
use common::suite::{Shown, TestWindow, wait_for_shown};
use common::{
    PyCall, fake_py, home_runtime, manifest_json, pid_alive, py_calls, py_log_lines,
    python_runtime_bin, python_runtime_tarball, same_folder, sha256_hex, tilde_runtime, wait_until,
};

/// The startup timeout unless a test says otherwise.
const STARTUP: Duration = Duration::from_secs(20);

/// How long a test waits for a start or a process to finish.
const LIMIT: Duration = Duration::from_secs(30);

/// The downloaded Python of these tests' runtime manifests.
const PY_RUNTIME: &str = "Python-3.14.10";

/// The log every fake of a test writes to, in its temporary folder.
const LOG: &str = "fake-py.log";

/// The folders of the common locations a test can fill, under
/// `<tmp>/common`. Each name also selects a Windows Python folder.
const COMMON: [&str; 3] = ["Python311", "Python312", "Python313"];

/// A test's temporary folder: the app folder, the fake `python3` on the
/// PATH in `bin/` with its settings, the shared log, and the wrapper home. The temporary folder is also the resources folder, which holds
/// `runtime/` and `app/`.
struct Fixture {
    tmp: TempDir,
    app: PathBuf,
    bin: PathBuf,
    python: PathBuf,
    /// `<tmp>/home`, so no test writes into the user's `~/.shinytauri`.
    home: PathBuf,
}

impl Fixture {
    /// The app in `<tmp>/app` and a fake with these settings.
    fn new(cfg: Value) -> Fixture {
        Fixture::with_app(&["app"], cfg)
    }

    /// The app in `<tmp>/<parts...>` and a fake with these settings.
    fn with_app(parts: &[&str], cfg: Value) -> Fixture {
        let tmp = tempfile::tempdir().expect("a temporary folder");
        let app = parts
            .iter()
            .fold(tmp.path().to_path_buf(), |path, part| path.join(part));
        std::fs::create_dir_all(&app).expect("the app folder");
        let bin = tmp.path().join("bin");
        std::fs::create_dir_all(&bin).expect("the fake's folder");
        let python = fake_py(&bin, logging_to(&tmp.path().join(LOG), cfg));
        let home = tmp.path().join("home");
        Fixture {
            tmp,
            app,
            bin,
            python,
            home,
        }
    }

    /// The test's log, where every fake it makes writes.
    fn log_file(&self) -> PathBuf {
        self.tmp.path().join(LOG)
    }

    /// `cfg`, logging to the test's log.
    fn settings(&self, cfg: Value) -> Value {
        logging_to(&self.log_file(), cfg)
    }

    /// A fake with these settings in `dir`, logging to the test's log.
    fn fake_in(&self, dir: &Path, cfg: Value) -> PathBuf {
        std::fs::create_dir_all(dir).expect("the fake's folder");
        fake_py(dir, self.settings(cfg))
    }

    fn empty_roots(&self) -> PythonRoots {
        PythonRoots {
            windows_store: None,
            windows_dirs: Vec::new(),
            mac_fixed: Vec::new(),
            linux_fixed: Vec::new(),
        }
    }

    /// The fake as the `python3` on the PATH, nothing in the common
    /// locations, and a fallback that does not exist.
    fn discovery(&self) -> PyDiscovery {
        PyDiscovery {
            commands: vec![self.python.clone().into_os_string()],
            roots: self.empty_roots(),
            fallback: self.missing_python().into_os_string(),
            os: Os::current(),
        }
    }

    fn native_py(&self, port: u16) -> NativePy {
        self.backend(port, STARTUP, self.discovery())
    }

    /// A backend for the app with this home, start-up limit and discovery.
    fn backend(&self, port: u16, startup: Duration, discovery: PyDiscovery) -> NativePy {
        NativePy::new(self.app.clone(), port, startup, discovery).with_home(self.home.clone())
    }

    /// A `python3` path that does not exist.
    fn missing_python(&self) -> PathBuf {
        self.tmp.path().join("no-such").join("python3")
    }

    fn common_dir(&self) -> PathBuf {
        self.tmp.path().join("common")
    }

    /// The common locations of [`COMMON`]: fixed paths on macOS and Linux,
    /// one install folder on Windows.
    fn common_roots(&self) -> PythonRoots {
        let fixed: Vec<PathBuf> = COMMON
            .iter()
            .map(|name| self.common_dir().join(name).join("python3"))
            .collect();
        PythonRoots {
            windows_store: None,
            windows_dirs: vec![self.common_dir()],
            mac_fixed: fixed.clone(),
            linux_fixed: fixed,
        }
    }

    /// A fake with these settings in the common location `name`, one of
    /// [`COMMON`].
    fn common_python(&self, name: &str, cfg: Value) -> PathBuf {
        self.fake_in(&self.common_dir().join(name), cfg)
    }

    /// No Python on the PATH, the common locations of
    /// [`Fixture::common_roots`], and a fallback that does not exist.
    fn no_path_discovery(&self) -> PyDiscovery {
        PyDiscovery {
            commands: vec![self.missing_python().into_os_string()],
            roots: self.common_roots(),
            fallback: self.missing_python().into_os_string(),
            os: Os::current(),
        }
    }

    /// The app's venv, `<home>/.shinytauri/venvs/default`.
    fn venv_dir(&self) -> PathBuf {
        self.home.join(".shinytauri").join("venvs").join("default")
    }

    fn venv_python(&self) -> PathBuf {
        venv_python(&self.venv_dir(), Os::current())
    }

    /// The working folder of every Python process but the launch.
    fn app_folder(&self) -> PathBuf {
        self.app_folder_of("default")
    }

    /// The folder of the app whose slug is `slug`,
    /// `<home>/.shinytauri/apps/<slug>`.
    fn app_folder_of(&self, slug: &str) -> PathBuf {
        self.home.join(".shinytauri").join("apps").join(slug)
    }

    /// The saved preferences, or `null` when there is no file.
    fn prefs(&self) -> Value {
        self.prefs_of("default")
    }

    /// The saved preferences of the slug `slug`, or `null` when there is no
    /// file.
    fn prefs_of(&self, slug: &str) -> Value {
        let path = self.app_folder_of(slug).join("preferences.json");
        std::fs::read_to_string(path).map_or(Value::Null, |text| {
            serde_json::from_str(&text).expect("preferences.json as JSON")
        })
    }

    /// Writes the app's `preferences.json`.
    fn save_prefs(&self, prefs: Value) {
        self.save_prefs_of("default", prefs);
    }

    /// Writes the `preferences.json` of the slug `slug`.
    fn save_prefs_of(&self, slug: &str, prefs: Value) {
        let folder = self.app_folder_of(slug);
        std::fs::create_dir_all(&folder).expect("the app's folder");
        let text = serde_json::to_string_pretty(&prefs).expect("the preferences as JSON");
        std::fs::write(folder.join("preferences.json"), text).expect("write preferences.json");
    }

    /// Writes the app's `dependencies.json`.
    fn dependencies(&self, manifest: Value) {
        let text = serde_json::to_string_pretty(&manifest).expect("the manifest as JSON");
        std::fs::write(self.app.join("dependencies.json"), text).expect("write dependencies.json");
    }

    /// The app-local library, `<home>/.shinytauri/libraries/default`.
    fn app_local(&self) -> PathBuf {
        self.library("default")
    }

    /// The library folder `<home>/.shinytauri/libraries/<name>`.
    fn library(&self, name: &str) -> PathBuf {
        self.home.join(".shinytauri").join("libraries").join(name)
    }

    /// A backend for the PATH fake with these settings, whose prompts these
    /// preset answers answer in turn.
    fn answered(&self, settings: Settings, answers: Vec<LifecycleAction>) -> NativePy {
        self.native_py(free_port())
            .with_settings(settings)
            .with_prompts(Prompts::new(answers))
    }

    /// Replaces the settings of the PATH fake and of the venv's fake, if
    /// there is one. Their programs stay, so this works while they run, on
    /// Windows too.
    fn set(&self, cfg: Value) {
        let text = serde_json::to_string_pretty(&self.settings(cfg)).expect("the settings");
        let venv_bin = self.venv_python().parent().expect("a folder").to_owned();
        for dir in [self.bin.clone(), venv_bin] {
            if dir.is_dir() {
                std::fs::write(dir.join("fake-py.json"), &text).expect("write fake-py.json");
            }
        }
    }

    /// Where the runtime manifests of these tests put Python, which they
    /// name as `~/.shinytauri/runtimes/Python-3.14.10`:
    /// `<home>/.shinytauri/runtimes/Python-3.14.10`.
    fn install_path(&self) -> PathBuf {
        home_runtime(&self.home, PY_RUNTIME)
    }

    /// Writes the app's `runtime-manifest.json`.
    fn runtime_manifest(&self, manifest: Value) {
        let text = serde_json::to_string_pretty(&manifest).expect("the manifest as JSON");
        std::fs::write(self.app.join("runtime-manifest.json"), text)
            .expect("write runtime-manifest.json");
    }

    fn log(&self) -> Vec<String> {
        py_log_lines(&self.log_file())
    }

    /// The rest of each line of the log that starts with `prefix`.
    fn logged(&self, prefix: &str) -> Vec<String> {
        self.log()
            .iter()
            .filter_map(|line| line.strip_prefix(prefix).map(str::to_owned))
            .collect()
    }

    /// Every run of every fake, in the order they began.
    fn calls(&self) -> Vec<PyCall> {
        py_calls(&self.log())
    }

    /// The runs that checked the packages.
    fn check_calls(&self) -> Vec<PyCall> {
        self.calls().into_iter().filter(PyCall::is_check).collect()
    }

    /// The runs that installed packages.
    fn pip_calls(&self) -> Vec<PyCall> {
        self.calls().into_iter().filter(PyCall::is_pip).collect()
    }

    /// The runs that made a venv.
    fn venv_calls(&self) -> Vec<PyCall> {
        self.calls().into_iter().filter(PyCall::is_venv).collect()
    }

    /// The runs that started the app.
    fn launches(&self) -> Vec<PyCall> {
        self.calls().into_iter().filter(PyCall::is_launch).collect()
    }

    /// Each `run <pid> <port> <app>` line of the log.
    fn runs(&self) -> Vec<Run> {
        self.log()
            .iter()
            .filter_map(|line| {
                let mut parts = line.strip_prefix("run ")?.splitn(3, ' ');
                Some(Run {
                    pid: parts.next()?.parse().ok()?,
                    port: parts.next()?.parse().ok()?,
                    app: parts.next()?.to_owned(),
                })
            })
            .collect()
    }

    /// Waits until a fake has started the app `n` times, and gives the last
    /// start.
    async fn run_number(&self, n: usize) -> Run {
        assert!(
            wait_until(|| self.runs().len() >= n, LIMIT).await,
            "the fake never started the app {n} times: {:?}",
            self.log()
        );
        self.runs().swap_remove(n - 1)
    }
}

/// `cfg` with `log` set to `log`.
fn logging_to(log: &Path, mut cfg: Value) -> Value {
    cfg["log"] = Value::from(log.to_string_lossy().into_owned());
    cfg
}

/// One start of the app, as the fake logged it.
#[derive(Debug)]
struct Run {
    pid: u32,
    port: u16,
    app: String,
}

async fn start(py: &NativePy, log: &Arc<StatusLog>) -> Result<u16, StartError> {
    timeout(LIMIT, py.start(log.clone()))
        .await
        .expect("the start ends")
}

fn is_starting_python(status: &Status) -> bool {
    status.phase == Phase::StartingServer && says(status, "Starting Python Shiny server...")
}

fn found(path: &Path) -> Status {
    Status::new(
        Phase::RuntimeFound,
        format!("Found Python: {}", path.display()),
    )
}

fn stopping_python() -> Status {
    Status::new(Phase::StoppingServer, "Stopping Python Shiny server...")
}

/// The arguments of the launch on `port` for the app in `app`.
fn launch_args(port: u16, app: &Path) -> String {
    format!(
        "-m shiny run --host 127.0.0.1 --port {port} --app-dir {} --no-dev-mode app:app",
        app.to_string_lossy()
    )
}

#[tokio::test]
async fn starts_and_reports_each_phase() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let preferred = free_port();
    let py = fx.native_py(preferred);
    let log = StatusLog::new();

    assert_eq!(start(&py, &log).await, Ok(preferred));
    assert_eq!(
        statuses(&log).await,
        [
            Status::new(Phase::FindingRuntime, "Looking for Python..."),
            found(&fx.python),
            Status::new(
                Phase::CheckingPackages,
                "Creating Python virtual environment..."
            ),
            Status::new(Phase::CheckingPackages, "Python environment ready"),
            Status::new(
                Phase::RuntimeFound,
                format!("Using Python venv: {}", fx.venv_dir().display())
            ),
            Status::new(Phase::StartingServer, "Starting Python Shiny server...")
                .with_port(preferred),
            Status::new(Phase::ServerReady, "Python Shiny server ready").with_port(preferred),
        ]
    );
    let requests: Vec<String> = fx
        .log()
        .into_iter()
        .filter(|line| line.starts_with("request "))
        .collect();
    assert!(!requests.is_empty(), "the server was never asked");
    assert!(
        requests
            .iter()
            .all(|line| line == "request GET /__shinytauri_ready__ HTTP/1.1"),
        "{requests:?}"
    );
    py.stop(&log).await;
}

#[tokio::test]
async fn passes_the_exact_launch_command() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    let port = start(&py, &log).await.expect("Python starts");
    let launches = fx.launches();
    assert_eq!(launches.len(), 1, "{launches:#?}");
    assert!(
        launches[0].is(&fx.venv_python(), &launch_args(port, &fx.app)),
        "{launches:#?}"
    );
    assert!(same_folder(&launches[0].cwd, &fx.app), "{launches:#?}");
    py.stop(&log).await;
}

#[tokio::test]
async fn starts_an_app_whose_path_has_spaces_apostrophes_and_accents() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::with_app(&["Bob's Café", "app dir"], json!({"mode": "serve"}));
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    assert!(
        start(&py, &log).await.is_ok(),
        "{:#?}",
        statuses(&log).await
    );
    assert_eq!(fx.run_number(1).await.app, fx.app.to_string_lossy());
    py.stop(&log).await;
}

#[tokio::test]
async fn stops_when_python_is_too_old() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"version": "3.8.10", "mode": "serve"}));
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    assert_eq!(start(&py, &log).await, Err(StartError::Reported));
    assert_eq!(
        last_status(&log).await,
        Status::new(Phase::Error, too_old_message("3.8.10"))
            .with_detail(json!({"found": "3.8.10", "required": "3.9.0"}))
    );
    assert!(fx.runs().is_empty(), "Python was started: {:?}", fx.log());
    assert!(!fx.venv_dir().exists(), "a venv was made");
}

#[tokio::test]
async fn an_inconclusive_version_probe_continues() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"version_fails": true, "mode": "serve"}));
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    assert!(
        start(&py, &log).await.is_ok(),
        "{:#?}",
        statuses(&log).await
    );
    py.stop(&log).await;
}

#[tokio::test]
async fn a_hung_version_probe_continues() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"version_hangs": true, "mode": "serve"}));
    let py = fx
        .native_py(free_port())
        .with_command_limit(Duration::from_secs(1));
    let log = StatusLog::new();

    let started = timeout(Duration::from_secs(5), py.start(log.clone())).await;
    assert!(
        matches!(started, Ok(Ok(_))),
        "{started:?}: {:#?}",
        statuses(&log).await
    );
    py.stop(&log).await;
}

#[tokio::test]
async fn reports_a_port_conflict_with_numbers() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let held = TcpListener::bind("127.0.0.1:0").expect("a listener");
    let preferred = held.local_addr().expect("its address").port();
    let py = fx.native_py(preferred);
    let log = StatusLog::new();

    let port = start(&py, &log).await.expect("Python starts");
    let next = u32::from(preferred) + 1;
    assert_eq!(
        with_phase(&log, Phase::PortConflict).await,
        [
            Status::new(
                Phase::PortConflict,
                format!("Port {preferred} in use, trying {next}...")
            )
            .with_conflict(preferred, next),
            Status::new(
                Phase::PortConflict,
                format!("Port {preferred} in use, trying {port}...")
            )
            .with_conflict(preferred, port.into()),
        ]
    );
    assert_eq!(fx.run_number(1).await.port, port);
    py.stop(&log).await;
    drop(held);
}

#[tokio::test]
async fn a_crash_before_ready_is_server_crashed() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "crash"}));
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    assert_eq!(start(&py, &log).await, Err(StartError::Reported));
    let crashed = last_status(&log).await;
    assert_eq!(crashed.phase, Phase::ServerCrashed, "{crashed:?}");
    assert_eq!(
        crashed.message.as_deref(),
        Some("Python process exited unexpectedly (code 1)")
    );
    let detail = detail(&crashed);
    let keys: Vec<&str> = detail.keys().map(String::as_str).collect();
    assert_eq!(keys, ["code", "signal", "stderr"]);
    assert_eq!(detail["code"], json!(1));
    assert_eq!(detail["signal"], Value::Null);
    let stderr = detail["stderr"].as_str().expect("stderr as text");
    assert!(stderr.contains("No module named 'shiny'"), "{stderr:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn a_signal_before_ready_is_server_crashed() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "signal"}));
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    assert_eq!(start(&py, &log).await, Err(StartError::Reported));
    let crashed = last_status(&log).await;
    assert_eq!(crashed.phase, Phase::ServerCrashed, "{crashed:?}");
    assert_eq!(
        crashed.message.as_deref(),
        Some("Python process exited unexpectedly (signal SIGKILL)")
    );
    assert_eq!(detail(&crashed)["signal"], json!("SIGKILL"));
    assert_eq!(detail(&crashed)["code"], Value::Null);
}

#[tokio::test]
async fn a_clean_exit_before_ready_is_an_error() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "exit0"}));
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    assert_eq!(start(&py, &log).await, Err(StartError::Reported));
    let error = last_status(&log).await;
    assert_eq!(error.phase, Phase::Error, "{error:?}");
    assert_eq!(
        error.message.as_deref(),
        Some("Python exited before the Shiny server was ready.")
    );
    assert!(detail(&error).contains_key("stderr"), "{error:?}");
}

#[tokio::test]
async fn a_missing_python_is_reported() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let fallback = fx.tmp.path().join("no-such-python");
    let discovery = PyDiscovery {
        commands: Vec::new(),
        roots: fx.empty_roots(),
        fallback: fallback.clone().into_os_string(),
        os: Os::current(),
    };
    let py = fx.backend(free_port(), STARTUP, discovery);
    let log = StatusLog::new();

    assert_eq!(start(&py, &log).await, Err(StartError::Reported));
    let all = statuses(&log).await;
    assert_eq!(all[1], found(&fallback), "{all:#?}");
    let error = all.last().expect("a status");
    assert_eq!(error.phase, Phase::Error, "{all:#?}");
    let message = error.message.as_deref().expect("a message");
    assert!(
        message.starts_with("Failed to start Python: "),
        "{message:?}"
    );
    assert!(
        message.ends_with("\n\nIs Python installed and on your PATH?"),
        "{message:?}"
    );
    assert_eq!(error.detail, Some(json!({"stderr": ""})));
}

#[tokio::test]
async fn stderr_lines_update_the_status() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({
        "mode": "serve",
        "stderr": [
            "INFO:     Waiting for application startup.",
            "INFO:     Application startup complete.",
            "INFO:     Uvicorn running on http://127.0.0.1:8000 (Press CTRL+C to quit)",
        ],
    }));
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    assert!(
        start(&py, &log).await.is_ok(),
        "{:#?}",
        statuses(&log).await
    );
    for text in [
        "Starting Shiny application...",
        "Application startup complete, waiting for first response...",
        "Python server listening, loading app...",
    ] {
        let wanted = Status::new(Phase::StartingServer, text);
        assert!(
            wait_for_status(&log, Duration::from_secs(2), |s| *s == wanted).await,
            "no {text:?}: {:#?}",
            statuses(&log).await
        );
    }
    py.stop(&log).await;
}

#[tokio::test]
async fn a_startup_timeout_ends_on_error_and_stops_python() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "hang", "stderr": ["WARNING: slow"]}));
    let py = fx.backend(free_port(), Duration::from_secs(2), fx.discovery());
    let log = StatusLog::new();

    assert_eq!(start(&py, &log).await, Err(StartError::Reported));
    let error = last_status(&log).await;
    assert_eq!(error.phase, Phase::Error, "{error:?}");
    assert_eq!(
        error.message.as_deref(),
        Some("Python Shiny server failed to start within 2 seconds.")
    );
    let stderr = detail(&error)["stderr"].as_str().expect("stderr as text");
    assert!(stderr.contains("WARNING: slow"), "{stderr:?}");
    let pid = fx.run_number(1).await.pid;
    assert!(ends(pid).await, "{pid} is still alive");
}

#[tokio::test]
async fn quit_while_python_is_still_starting() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "hang"}));
    let py = Arc::new(fx.native_py(free_port()));
    let log = StatusLog::new();
    let starting = tokio::spawn({
        let (py, log) = (py.clone(), log.clone());
        async move { py.start(log).await }
    });

    assert!(wait_for_status(&log, LIMIT, is_starting_python).await);
    // Python is running, not only about to start.
    let pid = fx.run_number(1).await.pid;
    let before = last_seq(&log).await;
    timeout(LIMIT, py.stop(&log)).await.expect("the stop ends");
    let result = timeout(LIMIT, starting)
        .await
        .expect("the start ends")
        .expect("the start task");
    assert_eq!(result, Err(StartError::Superseded));
    assert_eq!(
        statuses_after(&log, before).await,
        [stopping_python(), Status::bare(Phase::AppExit)]
    );
    assert!(ends(pid).await, "{pid} is still alive");
}

/// As `tests/native_r.rs`'s row for R: the hook holds the start just after
/// Python has started, so a stop that could not see that Python would
/// return while it runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_while_python_is_being_started_waits_for_that_python() {
    let _serial = ONE_AT_A_TIME.lock().await;
    const HOLD: Duration = Duration::from_secs(1);
    let fx = Fixture::new(json!({"mode": "hang"}));
    let (started_tx, mut started_rx) = tokio::sync::mpsc::unbounded_channel();
    let (stopped_tx, stopped_rx) = std::sync::mpsc::channel::<()>();
    let stopped_rx = Mutex::new(stopped_rx);
    let py = fx.native_py(free_port()).with_py_started_hook(move |pid| {
        let _ = started_tx.send(pid);
        let stopped = stopped_rx.lock().expect("the stop's signal");
        let _ = stopped.recv_timeout(HOLD);
    });
    let py = Arc::new(py);
    let log = StatusLog::new();
    let starting = tokio::spawn({
        let (py, log) = (py.clone(), log.clone());
        async move { py.start(log).await }
    });

    let pid = timeout(LIMIT, started_rx.recv())
        .await
        .expect("Python starts")
        .expect("the hook's pid");
    let before = last_seq(&log).await;
    timeout(LIMIT, py.stop(&log)).await.expect("the stop ends");
    let alive = pid_alive(pid);
    let _ = stopped_tx.send(());
    let result = timeout(LIMIT, starting)
        .await
        .expect("the start ends")
        .expect("the start task");

    assert!(!alive, "the stop returned while Python ({pid}) ran");
    assert_eq!(result, Err(StartError::Superseded));
    assert_eq!(
        statuses_after(&log, before).await,
        [stopping_python(), Status::bare(Phase::AppExit)]
    );
}

/// A stop cancels the start, which stops the venv's process group rather than
/// leaving `-m venv` to run.
#[tokio::test]
async fn a_stop_while_the_venv_is_made_ends_it() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"venv": "hang", "mode": "serve"}));
    let py = Arc::new(fx.native_py(free_port()));
    let log = StatusLog::new();
    let starting = tokio::spawn({
        let (py, log) = (py.clone(), log.clone());
        async move { py.start(log).await }
    });
    assert!(
        wait_until(|| !fx.venv_calls().is_empty(), LIMIT).await,
        "{:?}",
        fx.log()
    );
    let pid = fx.venv_calls()[0].pid;

    let before = last_seq(&log).await;
    let began = Instant::now();
    timeout(LIMIT, py.stop(&log)).await.expect("the stop ends");
    let took = began.elapsed();
    let result = timeout(LIMIT, starting)
        .await
        .expect("the start ends")
        .expect("the start task");

    assert!(took < Duration::from_secs(5), "the stop took {took:?}");
    assert_eq!(result, Err(StartError::Superseded));
    // No Python serves yet, so no `stopping_server`.
    assert_eq!(
        statuses_after(&log, before).await,
        [Status::bare(Phase::AppExit)]
    );
    assert!(ends(pid).await, "the venv's {pid} is still alive");
    assert!(fx.runs().is_empty(), "Python was started: {:?}", fx.log());
}

/// A stop after `-m venv` has placed the interpreter, but before pip is
/// in, leaves no venv that later starts would take for a made one. The next
/// start makes it again.
#[tokio::test]
async fn a_stop_during_the_venv_leaves_no_half_made_venv() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"venv": "half", "mode": "serve"}));
    let py = Arc::new(fx.native_py(free_port()));
    let log = StatusLog::new();
    let starting = tokio::spawn({
        let (py, log) = (py.clone(), log.clone());
        async move { py.start(log).await }
    });
    assert!(
        wait_until(|| fx.venv_python().exists(), LIMIT).await,
        "{:?}",
        fx.log()
    );
    let pid = fx.venv_calls()[0].pid;

    timeout(LIMIT, py.stop(&log)).await.expect("the stop ends");
    let result = timeout(LIMIT, starting)
        .await
        .expect("the start ends")
        .expect("the start task");
    assert_eq!(result, Err(StartError::Superseded));
    assert!(ends(pid).await, "the venv's {pid} is still alive");
    assert!(!fx.venv_dir().exists(), "the half-made venv was left");

    fx.set(json!({"mode": "serve"}));
    let started = start(&py, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    let args = format!(
        "-m venv --system-site-packages {}",
        fx.venv_dir().to_string_lossy()
    );
    let venv = fx.venv_calls();
    assert!(
        venv.len() == 2 && venv[1].is(&fx.python, &args),
        "{venv:#?}"
    );
    let launches = fx.launches();
    assert!(
        launches.len() == 1 && launches[0].by(&fx.venv_python()),
        "{launches:#?}"
    );
    py.stop(&log).await;
}

/// A newer start waits until the start it supersedes has stopped its
/// `-m venv` and removed what that left, rather than take the half-made venv
/// for a made one. The old run ignores SIGTERM, so it ends only once its
/// grace has passed, long after the newer start reaches its venv step.
#[cfg(unix)]
#[tokio::test]
async fn a_newer_start_waits_for_the_half_made_venv_to_go() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"venv": "half-ignore-term", "mode": "serve"}));
    let py = Arc::new(fx.native_py(free_port()));
    let log = StatusLog::new();
    let first = tokio::spawn({
        let (py, log) = (py.clone(), log.clone());
        async move { py.start(log).await }
    });
    assert!(
        wait_until(|| fx.venv_python().exists(), LIMIT).await,
        "{:?}",
        fx.log()
    );
    let old = fx.venv_calls()[0].pid;
    fx.set(json!({"mode": "serve"}));

    let second = start(&py, &log).await;
    assert!(second.is_ok(), "{second:?}: {:#?}", statuses(&log).await);
    let result = timeout(LIMIT, first)
        .await
        .expect("the first start ends")
        .expect("the start task");
    assert_eq!(result, Err(StartError::Superseded));
    assert!(ends(old).await, "the old venv's {old} is still alive");
    let args = format!(
        "-m venv --system-site-packages {}",
        fx.venv_dir().to_string_lossy()
    );
    let venv = fx.venv_calls();
    assert!(
        venv.len() == 2 && venv[1].is(&fx.python, &args),
        "{venv:#?}"
    );
    let launches = fx.launches();
    assert!(
        launches.len() == 1 && launches[0].by(&fx.venv_python()),
        "{launches:#?}"
    );
    py.stop(&log).await;
}

#[tokio::test]
async fn stop_after_ready_ends_python() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    let port = start(&py, &log).await.expect("Python starts");
    assert!(py.is_running());
    let pid = fx.run_number(1).await.pid;
    assert_eq!(py.current_pid(), Some(pid));
    timeout(LIMIT, py.stop(&log)).await.expect("the stop ends");

    let all = statuses(&log).await;
    assert_eq!(
        all[all.len() - 2..],
        [stopping_python(), Status::bare(Phase::AppExit)]
    );
    assert!(ends(pid).await, "{pid} is still alive");
    assert!(is_port_free(port));
    assert!(!py.is_running());
}

#[tokio::test]
async fn a_newer_start_supersedes_the_old_one() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "hang"}));
    let py = Arc::new(fx.native_py(free_port()));
    let log = StatusLog::new();
    let first = tokio::spawn({
        let (py, log) = (py.clone(), log.clone());
        async move { py.start(log).await }
    });
    assert!(wait_for_status(&log, LIMIT, is_starting_python).await);
    // The first Python has read its settings before they change.
    let old = fx.run_number(1).await.pid;
    fx.set(json!({"mode": "serve"}));

    let before = last_seq(&log).await;
    let second = start(&py, &log).await;
    let after = statuses_after(&log, before).await;
    assert!(second.is_ok(), "{second:?}: {after:#?}");
    assert_eq!(after.first().map(|s| s.phase), Some(Phase::FindingRuntime));
    let unwanted = [Phase::ServerCrashed, Phase::Error, Phase::PortConflict];
    assert!(
        after.iter().all(|s| !unwanted.contains(&s.phase)),
        "{after:#?}"
    );

    let result = timeout(LIMIT, first)
        .await
        .expect("the first start ends")
        .expect("the start task");
    assert_eq!(result, Err(StartError::Superseded));
    assert!(ends(old).await, "{old} is still alive");
    let new = fx.run_number(2).await.pid;
    assert!(pid_alive(new), "the second Python is gone");
    assert_eq!(py.current_pid(), Some(new));
    py.stop(&log).await;
}

#[tokio::test]
async fn retry_after_an_error_starts_cleanly() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"version": "3.8.10", "mode": "serve"}));
    let preferred = free_port();
    let backend = Backend::NativePy(fx.native_py(preferred));
    let log = StatusLog::new();

    let first = timeout(LIMIT, backend.start(log.clone())).await;
    assert_eq!(first, Ok(Err(StartError::Reported)));
    assert_eq!(last_status(&log).await.phase, Phase::Error);
    fx.set(json!({"version": "3.12.7", "mode": "serve"}));

    let before = last_seq(&log).await;
    let shown = Cell::new(false);
    let result = timeout(
        LIMIT,
        backend::retry(&backend, log.clone(), || shown.set(true)),
    )
    .await
    .expect("the retry ends");
    assert_eq!(result, Ok(preferred));
    assert!(shown.get(), "the shell page was not shown");

    let replay = log.next(None, Duration::ZERO).await;
    // Nothing was pushed between the error and the mark, so no stop ran.
    assert_eq!(replay.seq - replay.items.len() as u64, before);
    assert_eq!(
        replay.items.first().map(|s| s.phase),
        Some(Phase::FindingRuntime)
    );
    let unwanted = [Phase::Error, Phase::StoppingServer, Phase::AppExit];
    assert!(
        replay.items.iter().all(|s| !unwanted.contains(&s.phase)),
        "{:#?}",
        replay.items
    );
    backend.stop(&log).await;
}

/// `stopping_server` only when a Python process exists.
#[tokio::test]
async fn stopping_is_sent_only_with_a_process() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    py.stop(&log).await;
    assert_eq!(statuses(&log).await, [Status::bare(Phase::AppExit)]);

    start(&py, &log).await.expect("Python starts");
    let before = last_seq(&log).await;
    py.stop(&log).await;
    assert_eq!(
        statuses_after(&log, before).await,
        [stopping_python(), Status::bare(Phase::AppExit)]
    );
}

#[tokio::test]
async fn a_crash_after_ready_is_reported() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    start(&py, &log).await.expect("Python starts");
    kill(fx.run_number(1).await.pid);
    assert!(
        wait_for_status(&log, Duration::from_secs(3), |s| s.phase
            == Phase::ServerCrashed)
        .await,
        "{:#?}",
        statuses(&log).await
    );
    assert!(!py.is_running());
}

/// The fake exits with code 0 once its lifetime has passed, which counts as
/// a crash after ready.
#[tokio::test]
async fn a_clean_exit_after_ready_is_reported_too() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve", "lifetime_ms": 6000}));
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    start(&py, &log).await.expect("Python starts");
    let ended = |s: &Status| {
        s.phase == Phase::ServerCrashed && says(s, "Python process exited unexpectedly (code 0)")
    };
    assert!(
        wait_for_status(&log, Duration::from_secs(15), ended).await,
        "{:#?}",
        statuses(&log).await
    );
    assert!(!py.is_running());
}

/// Python that ends after the app page shows, here with code
/// 0, brings up the crash screen, which replays its `server_crashed`.
#[tokio::test]
async fn a_crash_after_ready_brings_up_the_crash_screen() {
    let _serial = ONE_AT_A_TIME.lock().await;
    set_quiet_stderr(true);
    let fx = Fixture::new(json!({"mode": "serve", "lifetime_ms": 6000}));
    let py = fx.native_py(free_port());
    let log = StatusLog::new();
    let window = TestWindow::single(&log);

    let port = start(&py, &log).await.expect("Python starts");
    window.show_app(port);

    let shown = wait_for_shown(&window.shell, 1, Duration::from_secs(15)).await;
    let replay = log.next(None, LIMIT).await.items;
    assert_eq!(shown, [Shown::Page(LIFECYCLE_PAGE)]);
    assert_eq!(replay.len(), 1, "{replay:#?}");
    assert_eq!(replay[0].phase, Phase::ServerCrashed, "{replay:#?}");
}

/// Each common location is probed for its version, a probe that fails
/// leaves its Python out, and the newest comes first.
#[tokio::test]
async fn scans_common_locations_concurrently() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let p311 = fx.common_python("Python311", json!({"version": "3.11.9", "mode": "serve"}));
    let p312 = fx.common_python("Python312", json!({"version": "3.12.7", "mode": "serve"}));
    let broken = fx.common_python("Python313", json!({"version_fails": true, "mode": "serve"}));
    let py = fx.backend(free_port(), STARTUP, fx.no_path_discovery());
    let log = StatusLog::new();

    let started = start(&py, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    assert_eq!(
        all[..3],
        [
            Status::new(Phase::FindingRuntime, "Looking for Python..."),
            Status::new(
                Phase::RuntimeFound,
                "Found 2 Python installations, using Python 3.12.7"
            )
            .with_detail(json!({"versions": [
                {"version": "3.12.7", "path": p312.to_string_lossy()},
                {"version": "3.11.9", "path": p311.to_string_lossy()},
            ]})),
            found(&p312),
        ],
        "{all:#?}"
    );
    let calls = fx.calls();
    assert!(
        calls.iter().any(|call| call.by(&broken)),
        "the failing Python was never probed: {calls:#?}"
    );
    let venv = fx.venv_calls();
    assert!(
        venv.len() == 1 && venv[0].by(&p312),
        "the venv was not made by the newest: {venv:#?}"
    );
    py.stop(&log).await;
}

/// The common-location probes run at once. Two probes hang until the
/// 4 s limit; probed one after the other, the second would start only once
/// the first was stopped.
#[tokio::test]
async fn common_location_probes_run_at_once() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let hung: Vec<PathBuf> = ["Python311", "Python312"]
        .iter()
        .map(|name| fx.common_python(name, json!({"version_hangs": true, "mode": "serve"})))
        .collect();
    let good = fx.common_python("Python313", json!({"version": "3.13.1", "mode": "serve"}));
    let py = Arc::new(
        fx.backend(free_port(), STARTUP, fx.no_path_discovery())
            .with_command_limit(Duration::from_secs(4)),
    );
    let log = StatusLog::new();
    let starting = tokio::spawn({
        let (py, log) = (py.clone(), log.clone());
        async move { py.start(log).await }
    });

    let both_probed = || {
        let calls = fx.calls();
        hung.iter()
            .all(|python| calls.iter().any(|call| call.by(python)))
    };
    assert!(
        wait_until(both_probed, Duration::from_secs(3)).await,
        "the probes ran one at a time: {:?}",
        fx.log()
    );
    let result = timeout(LIMIT, starting)
        .await
        .expect("the start ends")
        .expect("the start task");
    let all = statuses(&log).await;
    assert!(result.is_ok(), "{result:?}: {all:#?}");
    assert_eq!(all[1], found(&good), "{all:#?}");
    py.stop(&log).await;
}

#[tokio::test]
async fn one_common_location_python_sends_only_found_python() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let only = fx.common_python("Python312", json!({"mode": "serve"}));
    let py = fx.backend(free_port(), STARTUP, fx.no_path_discovery());
    let log = StatusLog::new();

    let started = start(&py, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    assert_eq!(
        all[..2],
        [
            Status::new(Phase::FindingRuntime, "Looking for Python..."),
            found(&only),
        ],
        "{all:#?}"
    );
    let installations = |s: &Status| {
        s.message
            .as_deref()
            .is_some_and(|m| m.contains("installations"))
    };
    assert!(!all.iter().any(installations), "{all:#?}");
    py.stop(&log).await;
}

#[tokio::test]
async fn the_venv_is_reused() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let venv_bin = fx.venv_python().parent().expect("a folder").to_owned();
    let made = fx.fake_in(&venv_bin, json!({"mode": "serve"}));
    assert_eq!(made, fx.venv_python());
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    let started = start(&py, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    let using = Status::new(
        Phase::RuntimeFound,
        format!("Using Python venv: {}", fx.venv_dir().display()),
    );
    assert!(all.contains(&using), "{all:#?}");
    assert!(
        all.iter().all(|s| s.phase != Phase::CheckingPackages),
        "{all:#?}"
    );
    assert!(fx.venv_calls().is_empty(), "{:?}", fx.log());
    let launches = fx.launches();
    assert!(
        launches.len() == 1 && launches[0].by(&fx.venv_python()),
        "{launches:#?}"
    );
    py.stop(&log).await;
}

/// A folder that holds no interpreter, such as a half-made venv, is
/// made again with `--clear`.
#[tokio::test]
async fn a_venv_folder_without_an_interpreter_is_cleared() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    std::fs::create_dir_all(fx.venv_dir()).expect("an empty venv folder");
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    assert!(
        start(&py, &log).await.is_ok(),
        "{:#?}",
        statuses(&log).await
    );
    let args = format!(
        "-m venv --clear --system-site-packages {}",
        fx.venv_dir().to_string_lossy()
    );
    let venv = fx.venv_calls();
    assert!(
        venv.len() == 1 && venv[0].is(&fx.python, &args),
        "{venv:#?}"
    );
    assert!(fx.launches()[0].by(&fx.venv_python()));
    py.stop(&log).await;
}

#[tokio::test]
async fn a_new_venv_is_made_without_clear() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    assert!(
        start(&py, &log).await.is_ok(),
        "{:#?}",
        statuses(&log).await
    );
    let args = format!(
        "-m venv --system-site-packages {}",
        fx.venv_dir().to_string_lossy()
    );
    let venv = fx.venv_calls();
    assert!(
        venv.len() == 1 && venv[0].is(&fx.python, &args),
        "{venv:#?}"
    );
    assert!(
        fx.calls().iter().all(|call| !call.argv.contains("--clear")),
        "{:?}",
        fx.log()
    );
    py.stop(&log).await;
}

#[tokio::test]
async fn a_failed_venv_falls_back_to_the_base_interpreter() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({
        "mode": "serve",
        "venv": "fail",
        "venv_lines": ["The virtual environment was not created successfully because ensurepip is not available."],
    }));
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    let started = start(&py, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    let creating = Status::new(
        Phase::CheckingPackages,
        "Creating Python virtual environment...",
    );
    assert!(all.contains(&creating), "{all:#?}");
    let after_venv = |s: &Status| {
        says(s, "Python environment ready")
            || s.message
                .as_deref()
                .is_some_and(|m| m.starts_with("Using Python venv"))
    };
    assert!(!all.iter().any(after_venv), "{all:#?}");
    assert!(!fx.venv_dir().exists(), "the failed venv was left");
    let launches = fx.launches();
    assert!(
        launches.len() == 1 && launches[0].by(&fx.python),
        "{launches:#?}"
    );
    py.stop(&log).await;
}

/// A failed venv that cannot be deleted is not used. The start goes on
/// with the base interpreter, not with the interpreter the failed run left.
#[cfg(unix)]
#[tokio::test]
async fn a_failed_venv_that_cannot_be_deleted_is_not_used() {
    use std::os::unix::fs::PermissionsExt;
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({
        "mode": "serve",
        "venv": "fail-locked",
        "venv_lines": ["Error: Command '['python3', '-m', 'ensurepip']' returned non-zero exit status 1."],
    }));
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    let started = start(&py, &log).await;
    let all = statuses(&log).await;
    let left = fx.venv_python().exists();
    let venv_bin = fx.venv_python().parent().expect("a folder").to_owned();
    if venv_bin.exists() {
        // Writable again, so the temporary folder can be removed.
        std::fs::set_permissions(&venv_bin, std::fs::Permissions::from_mode(0o755))
            .expect("unlock the venv's folder");
    }
    // SAFETY: geteuid only reads this process's user id.
    let root = unsafe { libc::geteuid() } == 0;
    assert!(left || root, "the locked venv was deleted: {:?}", fx.log());
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    let using = |s: &Status| {
        s.message
            .as_deref()
            .is_some_and(|m| m.starts_with("Using Python venv"))
    };
    assert!(!all.iter().any(using), "{all:#?}");
    let launches = fx.launches();
    assert!(
        launches.len() == 1 && launches[0].by(&fx.python),
        "{launches:#?}"
    );
    py.stop(&log).await;
}

/// A bundled Python runs as it is, with no venv, its site-packages on
/// `PYTHONPATH`, and without writing bytecode or reading `PYTHONHOME`.
#[tokio::test]
async fn bundled_python_skips_the_venv() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let runtime = fx.tmp.path().join("runtime").join("Python");
    let site = runtime.join("lib").join("python").join("site-packages");
    std::fs::create_dir_all(&site).expect("the bundled site-packages");
    let bundled = fx.fake_in(&python_runtime_bin(&runtime), json!({"mode": "serve"}));
    let discovery = PyDiscovery {
        commands: vec![fx.missing_python().into_os_string()],
        ..fx.discovery()
    };
    let py = fx.backend(free_port(), STARTUP, discovery);
    let log = StatusLog::new();

    let started = start(&py, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    assert_eq!(
        all[..2],
        [
            Status::new(Phase::FindingRuntime, "Looking for Python..."),
            Status::new(Phase::RuntimeFound, "Found bundled Python"),
        ],
        "{all:#?}"
    );
    assert!(
        all.iter().all(|s| s.phase != Phase::CheckingPackages),
        "{all:#?}"
    );
    assert!(fx.venv_calls().is_empty(), "{:?}", fx.log());
    assert!(!fx.venv_dir().exists(), "a venv was made");
    let launches = fx.launches();
    assert!(
        launches.len() == 1 && launches[0].by(&bundled),
        "{launches:#?}"
    );
    let env = &launches[0].env;
    let site = format!("PYTHONPATH={}", site.to_string_lossy());
    assert!(env.starts_with(&site), "{env}");
    assert!(env.contains(" PYTHONHOME=unset "), "{env}");
    assert!(env.ends_with(" PYTHONDONTWRITEBYTECODE=1"), "{env}");
    // The version probe writes no bytecode into the bundle either: from 3.13
    // Python imports linecache for `-c`.
    let probes: Vec<_> = fx
        .calls()
        .into_iter()
        .filter(|call| call.by(&bundled) && call.argv.contains(" -c "))
        .collect();
    assert_eq!(probes.len(), 1, "{probes:#?}");
    assert!(
        probes[0].env.ends_with(" PYTHONDONTWRITEBYTECODE=1"),
        "{probes:#?}"
    );
    py.stop(&log).await;
}

/// Every Python process runs in a folder of its own choosing: the
/// launch in the app's folder, the rest in `<home>/.shinytauri/apps/<slug>`.
#[tokio::test]
async fn python_children_run_in_their_folders() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    assert!(
        start(&py, &log).await.is_ok(),
        "{:#?}",
        statuses(&log).await
    );
    let calls = fx.calls();
    assert_eq!(fx.venv_calls().len(), 1, "{calls:#?}");
    assert_eq!(fx.launches().len(), 1, "{calls:#?}");
    // The PATH probe, the version probe, the venv and the launch.
    assert_eq!(calls.len(), 4, "{calls:#?}");
    for call in &calls {
        let folder = if call.is_launch() {
            fx.app.clone()
        } else {
            fx.app_folder()
        };
        assert!(same_folder(&call.cwd, &folder), "{call:#?}");
    }
    py.stop(&log).await;
}

/// `runtime_strategy` `auto-download`.
fn auto_download() -> Settings {
    Settings {
        auto_download: true,
        system_strategy: false,
        ..Settings::default()
    }
}

/// The default limits with plain HTTP allowed, for the server on 127.0.0.1.
fn local_limits() -> Limits {
    Limits {
        download: DownloadLimits {
            allow_http: true,
            ..DownloadLimits::default()
        },
        ..Limits::default()
    }
}

/// The Python sequence: the opening status twice, a status each time the whole
/// percent changes, then the check, the extraction and the end; then
/// `runtime_found` for the downloaded Python. It is made into a venv like any
/// other and runs without `PYTHONHOME`.
#[tokio::test]
async fn auto_download_python() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let archive = python_runtime_tarball(fx.settings(json!({"mode": "serve"})));
    let server = serve(vec![status(200), ok(&archive)]);
    fx.runtime_manifest(manifest_json(
        "python",
        &server.url("/cpython-3.14.10.tar.gz"),
        &tilde_runtime(PY_RUNTIME),
        Some(&sha256_hex(&archive)),
    ));
    let py = fx
        .native_py(free_port())
        .with_settings(auto_download())
        .with_limits(local_limits());
    let log = StatusLog::new();

    let started = start(&py, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    let at = all
        .iter()
        .position(|s| s.phase == Phase::RuntimeFound)
        .unwrap_or_else(|| panic!("no runtime_found: {all:#?}"));
    let sequence = &all[..=at];
    let downloading = |text: &str, percent: i64| {
        Status::new(Phase::DownloadingRuntime, text).with_percent(percent)
    };
    assert_eq!(
        sequence[..3],
        [
            Status::new(Phase::FindingRuntime, "Looking for Python..."),
            downloading("Downloading Python runtime...", -1),
            downloading("Downloading Python runtime...", -1),
        ],
        "{all:#?}"
    );
    let python = python_runtime_bin(&fx.install_path()).join(if cfg!(windows) {
        "python.exe"
    } else {
        "python3"
    });
    let tail = sequence.len() - 4;
    assert_eq!(
        sequence[tail..],
        [
            downloading("Verifying download integrity...", -1),
            downloading("Extracting Python runtime...", -1),
            downloading("Python runtime ready", 100),
            found(&python),
        ],
        "{all:#?}"
    );
    let percents: Vec<i64> = sequence[3..tail]
        .iter()
        .map(|s| {
            let percent = s.percent.unwrap_or_else(|| panic!("no percent: {s:?}"));
            let text = format!("Downloading Python runtime... {percent}%");
            assert_eq!(*s, downloading(&text, percent));
            percent
        })
        .collect();
    assert_eq!(percents.last(), Some(&100), "{percents:?}");

    let venv = fx.venv_calls();
    assert!(venv.len() == 1 && venv[0].by(&python), "{venv:#?}");
    let launches = fx.launches();
    assert!(
        launches.len() == 1 && launches[0].by(&fx.venv_python()),
        "{launches:#?}"
    );
    for call in [&venv[0], &launches[0]] {
        assert!(call.env.contains(" PYTHONHOME=unset "), "{call:#?}");
    }
    py.stop(&log).await;
}

/// `select_runtime` with this path.
fn select(path: &Path) -> LifecycleAction {
    LifecycleAction::SelectRuntime {
        runtime_path: Some(path.to_string_lossy().into_owned()),
    }
}

/// The picker offers the probed common locations, newest first, and
/// the one selected is saved and used.
#[tokio::test]
async fn the_python_picker() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let p311 = fx.common_python("Python311", json!({"version": "3.11.9", "mode": "serve"}));
    let p312 = fx.common_python("Python312", json!({"version": "3.12.7", "mode": "serve"}));
    let py = fx
        .backend(free_port(), STARTUP, fx.no_path_discovery())
        .with_settings(Settings {
            prompt_runtime_version: true,
            ..Settings::default()
        })
        .with_prompts(Prompts::new(vec![select(&p311)]));
    let log = StatusLog::new();

    let started = start(&py, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    let offered = all
        .iter()
        .position(|s| s.phase == Phase::RuntimeVersionsFound)
        .unwrap_or_else(|| panic!("no picker: {all:#?}"));
    assert_eq!(
        all[offered],
        Status::new(Phase::RuntimeVersionsFound, "Found 2 Python installations").with_detail(
            json!({"versions": [
                {"version": "3.12.7", "path": p312.to_string_lossy()},
                {"version": "3.11.9", "path": p311.to_string_lossy()},
            ]})
        ),
    );
    assert_eq!(
        all[offered + 1],
        Status::new(
            Phase::RuntimeFound,
            format!("Selected Python: {}", p311.display())
        ),
        "{all:#?}"
    );
    assert_eq!(fx.prefs(), json!({"runtime_path": p311.to_string_lossy()}));
    let venv = fx.venv_calls();
    assert!(venv.len() == 1 && venv[0].by(&p311), "{venv:#?}");
    py.stop(&log).await;
}

// The Python package step, the R step's order without its system libraries.

/// A package that no index has.
const ABSENT: &str = "shinytauri-no-such-package";

/// A Python `dependencies.json` that lists `packages` with these
/// requirement specs.
fn needs(packages: &[&str], requirements: &[&str]) -> Value {
    json!({
        "schema_version": "2",
        "language": "python",
        "packages": packages,
        "requirements": requirements,
    })
}

/// shiny and pyjokes, each with its spec.
fn shiny_and_pyjokes() -> Value {
    needs(&["shiny", "pyjokes"], &["shiny>=1.8", "pyjokes==0.8.3"])
}

/// The default settings with `prompt_before_install`.
fn prompting() -> Settings {
    Settings {
        prompt_before_install: true,
        ..Settings::default()
    }
}

/// `install` with this library choice.
fn install(lib_path: Option<&str>) -> LifecycleAction {
    LifecycleAction::Install {
        lib_path: lib_path.map(str::to_owned),
    }
}

/// `checking_packages` `Checking Python packages...`.
fn checking_python_packages() -> Status {
    Status::new(Phase::CheckingPackages, "Checking Python packages...")
}

/// The `PYTHONPATH` a Python that is not bundled gets with the user
/// library `folder`: the folder, then the test's own `PYTHONPATH`, if
/// it has one.
fn pythonpath_with(folder: &Path) -> String {
    let mut path = folder.to_string_lossy().into_owned();
    if let Some(existing) = std::env::var_os("PYTHONPATH").filter(|value| !value.is_empty()) {
        path.push(if cfg!(windows) { ';' } else { ':' });
        path.push_str(&existing.to_string_lossy());
    }
    path
}

/// The arguments of one pip install of `rest`.
fn pip_args(rest: &str) -> String {
    format!("-m pip install --only-binary :all: {rest}")
}

#[tokio::test]
async fn missing_python_packages_install_with_pip() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve", "missing": ["pyjokes"]}));
    fx.dependencies(shiny_and_pyjokes());
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    let started = start(&py, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    let installing = Status::new(Phase::InstallingPackages, "Installing pyjokes==0.8.3...")
        .with_detail(json!({"index": 0, "total": 1}));
    let using = all.iter().position(|s| {
        says(
            s,
            &format!("Using Python venv: {}", fx.venv_dir().display()),
        )
    });
    let checking = all.iter().position(|s| *s == checking_python_packages());
    let at = all.iter().position(|s| *s == installing);
    assert!(
        using.is_some() && using < checking && checking < at,
        "{all:#?}"
    );
    assert!(
        with_phase(&log, Phase::AwaitingInstallConfirmation)
            .await
            .is_empty()
    );
    assert_eq!(fx.logged("pip "), [pip_args("pyjokes==0.8.3")]);
    // Into the venv, from the app's own folder.
    let pip = fx.pip_calls();
    assert!(pip.len() == 1 && pip[0].by(&fx.venv_python()), "{pip:#?}");
    assert!(same_folder(&pip[0].cwd, &fx.app_folder()), "{pip:#?}");
    assert_eq!(fx.launches().len(), 1, "{:?}", fx.log());
    py.stop(&log).await;
}

#[tokio::test]
async fn index_urls_and_the_app_local_target() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve", "missing": ["pyjokes"]}));
    let mut manifest = shiny_and_pyjokes();
    manifest["index_urls"] = json!(["https://a.example/simple", "https://b.example/simple"]);
    fx.dependencies(manifest);
    let py = fx.answered(prompting(), vec![install(Some("app-local"))]);
    let log = StatusLog::new();

    let started = start(&py, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    let folder = fx.app_local();
    let rest = format!(
        "-i https://a.example/simple --extra-index-url https://b.example/simple --target {} pyjokes==0.8.3",
        folder.to_string_lossy()
    );
    assert_eq!(fx.logged("pip "), [pip_args(&rest)]);
    assert_eq!(fx.prefs(), json!({"lib_path": "app-local"}));
    let launches = fx.launches();
    assert_eq!(launches.len(), 1, "{launches:#?}");
    assert_eq!(launches[0].pythonpath(), pythonpath_with(&folder));
    py.stop(&log).await;
}

/// The check runs as `<python> <folder>/check.py` from a new private
/// folder in the system's temporary folder, deleted afterwards.
#[tokio::test]
async fn the_check_runs_from_a_private_folder() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve", "missing": []}));
    fx.dependencies(shiny_and_pyjokes());
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    let started = start(&py, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    let checks = fx.logged("check ");
    assert_eq!(checks.len(), 1, "{:?}", fx.log());
    let folder = Path::new(&checks[0]);
    let name = folder
        .file_name()
        .expect("a folder name")
        .to_string_lossy()
        .into_owned();
    assert!(name.starts_with("shinytauri-check-"), "{name}");
    let parent = folder.parent().expect("a parent folder");
    assert!(
        same_folder(&parent.to_string_lossy(), &std::env::temp_dir()),
        "{folder:?}"
    );
    #[cfg(unix)]
    assert_eq!(fx.logged("mode "), ["700"]);
    assert!(!folder.exists(), "the check's folder was left: {folder:?}");
    // The venv's interpreter ran the script in that folder.
    let calls = fx.check_calls();
    let sep = std::path::MAIN_SEPARATOR;
    assert!(
        calls.len() == 1
            && calls[0].by(&fx.venv_python())
            && calls[0]
                .argv
                .ends_with(&format!("{sep}{name}{sep}check.py")),
        "{calls:#?}"
    );
    assert!(fx.logged("pip ").is_empty(), "{:?}", fx.log());
    py.stop(&log).await;
}

/// The check gets the launch's `PYTHONPATH`, the user library
/// included, so packages installed with `--target` count; the launch gets
/// it too.
#[tokio::test]
async fn the_check_sees_the_user_library() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve", "missing": []}));
    fx.dependencies(shiny_and_pyjokes());
    fx.save_prefs(json!({"lib_path": "app-local"}));
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    let started = start(&py, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    let expected = pythonpath_with(&fx.app_local());
    let checks = fx.check_calls();
    assert_eq!(checks.len(), 1, "{:?}", fx.log());
    assert_eq!(checks[0].pythonpath(), expected);
    assert!(fx.logged("pip ").is_empty(), "{:?}", fx.log());
    let launches = fx.launches();
    assert!(
        launches.len() == 1 && launches[0].pythonpath() == expected,
        "{launches:#?}"
    );
    py.stop(&log).await;
}

/// A check that fails counts every package as missing, so pip gets
/// every requirement.
#[tokio::test]
async fn a_failed_check_counts_every_package() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve", "check": "fail"}));
    fx.dependencies(shiny_and_pyjokes());
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    let started = start(&py, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert_eq!(fx.logged("pip "), [pip_args("shiny>=1.8 pyjokes==0.8.3")]);
    assert_eq!(
        with_phase(&log, Phase::InstallingPackages).await,
        [
            Status::new(Phase::InstallingPackages, "Installing shiny>=1.8...")
                .with_detail(json!({"index": 0, "total": 2}))
        ]
    );
    py.stop(&log).await;
}

/// The last 15 lines of pip's output in the message, after its first
/// line, and nothing in the details box.
#[tokio::test]
async fn pip_failures_give_the_tail() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let lines: Vec<String> = (1..=20).map(|n| format!("ERROR: pip line {n}")).collect();
    let fx = Fixture::new(json!({
        "mode": "serve",
        "missing": ["pyjokes"],
        "pip": "fail",
        "pip_lines": lines,
    }));
    fx.dependencies(shiny_and_pyjokes());
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    assert_eq!(start(&py, &log).await, Err(StartError::Reported));
    assert_eq!(
        last_status(&log).await,
        Status::new(
            Phase::InstallError,
            format!("Failed to install packages:\n{}", lines[5..].join("\n"))
        )
    );
    assert!(fx.runs().is_empty(), "Python was started: {:?}", fx.log());
}

/// After a failed venv, its lines stay in the details box,
/// so the cause (`python3-venv`, `externally-managed-environment`) reaches
/// the user, and pip's lines are in the message.
#[tokio::test]
async fn a_failed_venv_comes_first_in_the_tail() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({
        "mode": "serve",
        "venv": "fail",
        "venv_lines": ["venv line 1", "venv line 2"],
        "missing": ["pyjokes"],
        "pip": "fail",
        "pip_lines": ["error: externally-managed-environment", "pip line 2"],
    }));
    fx.dependencies(shiny_and_pyjokes());
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    assert_eq!(start(&py, &log).await, Err(StartError::Reported));
    assert_eq!(
        last_status(&log).await,
        Status::new(
            Phase::InstallError,
            "Failed to install packages:\nerror: externally-managed-environment\npip line 2"
        )
        .with_detail(json!({
            "stderr": "Creating the virtual environment failed:\nvenv line 1\nvenv line 2"
        }))
    );
    // The venv failed, so the base interpreter ran pip.
    let pip = fx.pip_calls();
    assert!(pip.len() == 1 && pip[0].by(&fx.python), "{pip:#?}");
}

/// A pip that fails without printing a line gives how it ended on the
/// message's second line, as shinyelectron falls back to the error's
/// message (a947dca:inst/electron/backends/dependency-checker.js:959-961).
#[tokio::test]
async fn a_silent_pip_failure_says_how_it_ended() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve", "missing": ["pyjokes"], "pip": "fail"}));
    fx.dependencies(shiny_and_pyjokes());
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    assert_eq!(start(&py, &log).await, Err(StartError::Reported));
    assert_eq!(
        last_status(&log).await,
        Status::new(
            Phase::InstallError,
            "Failed to install packages:\nPython exited with status 1"
        )
    );
    assert_eq!(fx.pip_calls().len(), 1, "{:?}", fx.log());
    assert!(fx.runs().is_empty(), "Python was started: {:?}", fx.log());
}

/// A `:` would split `PYTHONPATH`, so a Python app refuses it.
#[cfg(unix)]
#[tokio::test]
async fn a_colon_in_a_custom_python_library_is_refused() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve", "missing": ["pyjokes"]}));
    fx.dependencies(shiny_and_pyjokes());
    let py = fx.answered(prompting(), vec![install(Some("/a:b"))]);
    let log = StatusLog::new();

    assert_eq!(start(&py, &log).await, Err(StartError::Reported));
    assert_eq!(
        last_status(&log).await,
        Status::new(
            Phase::InstallError,
            "The custom library folder must be a full path: /a:b"
        )
    );
    assert_eq!(fx.prefs(), Value::Null);
    assert!(fx.logged("pip ").is_empty(), "{:?}", fx.log());
}

/// As the `skip_goes_on_without_installing_or_saving` and
/// `a_saved_library_skips_the_prompt` for R.
#[tokio::test]
async fn skip_and_saved_choices_as_for_r() {
    let _serial = ONE_AT_A_TIME.lock().await;
    // Skip saves nothing and installs nothing.
    let fx = Fixture::new(json!({"mode": "serve", "missing": ["pyjokes"]}));
    fx.dependencies(shiny_and_pyjokes());
    let py = fx.answered(prompting(), vec![LifecycleAction::SkipInstall]);
    let log = StatusLog::new();

    let started = start(&py, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert_eq!(
        with_phase(&log, Phase::AwaitingInstallConfirmation).await,
        [Status::new(
            Phase::AwaitingInstallConfirmation,
            "1 packages need to be installed"
        )
        .with_detail(
            json!({"missing": ["pyjokes"], "all": ["shiny", "pyjokes"], "system_deps": []})
        )]
    );
    assert!(with_phase(&log, Phase::InstallingPackages).await.is_empty());
    assert!(fx.logged("pip ").is_empty(), "{:?}", fx.log());
    assert_eq!(fx.prefs(), Value::Null);
    assert_eq!(fx.launches().len(), 1, "{:?}", fx.log());
    py.stop(&log).await;

    // A saved library skips the prompt, which would take this Skip.
    let fx = Fixture::new(json!({"mode": "serve", "missing": ["pyjokes"]}));
    fx.dependencies(shiny_and_pyjokes());
    fx.save_prefs(json!({"lib_path": "app-local"}));
    let py = fx.answered(prompting(), vec![LifecycleAction::SkipInstall]);
    let log = StatusLog::new();

    let started = start(&py, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert!(
        with_phase(&log, Phase::AwaitingInstallConfirmation)
            .await
            .is_empty()
    );
    let folder = fx.app_local();
    let rest = format!("--target {} pyjokes==0.8.3", folder.to_string_lossy());
    assert_eq!(fx.logged("pip "), [pip_args(&rest)]);
    let launches = fx.launches();
    assert!(
        launches.len() == 1 && launches[0].pythonpath() == pythonpath_with(&folder),
        "{launches:#?}"
    );
    py.stop(&log).await;
}

// In a suite, a Python app keeps its own saved runtime, library choice and
// app-local library; R apps and single apps keep theirs.

/// The slug of these tests' suite.
const SUITE_SLUG: &str = "s";

/// Pythons 3.11 and 3.12 in the common locations, each with these package
/// names missing; gives the 3.11 one, which the tests pick.
fn two_pythons(fx: &Fixture, missing: &[&str]) -> PathBuf {
    let cfg = |version: &str| json!({"version": version, "mode": "serve", "missing": missing});
    fx.common_python("Python312", cfg("3.12.7"));
    fx.common_python("Python311", cfg("3.11.9"))
}

#[tokio::test]
async fn a_suite_python_app_saves_its_own_keys() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let p311 = two_pythons(&fx, &[]);
    let py = fx
        .backend(free_port(), STARTUP, fx.no_path_discovery())
        .with_settings(Settings {
            suite: true,
            slug: SUITE_SLUG.to_owned(),
            prompt_runtime_version: true,
            ..Settings::default()
        })
        .with_prompts(Prompts::new(vec![select(&p311)]));
    let log = StatusLog::new();

    let started = start(&py, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert_eq!(
        fx.prefs_of(SUITE_SLUG),
        json!({"python_runtime_path": p311.to_string_lossy()})
    );
    py.stop(&log).await;
}

/// The R keys name an `Rscript` that exists and a library: read, they would
/// skip both the picker and the install prompt.
#[tokio::test]
async fn a_suite_python_app_reads_only_its_own_keys() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    fx.dependencies(shiny_and_pyjokes());
    let p311 = two_pythons(&fx, &["pyjokes"]);
    let rscript = fx.tmp.path().join("R").join("bin").join("Rscript");
    std::fs::create_dir_all(rscript.parent().expect("a folder")).expect("R's folder");
    std::fs::write(&rscript, "").expect("an Rscript");
    let r_prefs = json!({"runtime_path": rscript.to_string_lossy(), "lib_path": "app-local"});
    fx.save_prefs_of(SUITE_SLUG, r_prefs.clone());
    let py = fx
        .backend(free_port(), STARTUP, fx.no_path_discovery())
        .with_settings(Settings {
            suite: true,
            slug: SUITE_SLUG.to_owned(),
            prompt_runtime_version: true,
            ..prompting()
        })
        .with_prompts(Prompts::new(vec![
            select(&p311),
            LifecycleAction::SkipInstall,
        ]));
    let log = StatusLog::new();

    let started = start(&py, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    for phase in [
        Phase::RuntimeVersionsFound,
        Phase::AwaitingInstallConfirmation,
    ] {
        let shown = all.iter().filter(|s| s.phase == phase).count();
        assert_eq!(shown, 1, "{phase:?}: {all:#?}");
    }
    // R's keys stay as they were.
    let mut expected = r_prefs;
    expected["python_runtime_path"] = Value::from(p311.to_string_lossy().into_owned());
    assert_eq!(fx.prefs_of(SUITE_SLUG), expected);
    py.stop(&log).await;
}

#[tokio::test]
async fn a_suite_python_app_local_library_has_its_own_folder() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve", "missing": ["pyjokes"]}));
    fx.dependencies(shiny_and_pyjokes());
    let settings = Settings {
        suite: true,
        slug: SUITE_SLUG.to_owned(),
        ..prompting()
    };
    let py = fx.answered(settings, vec![install(Some("app-local"))]);
    let log = StatusLog::new();

    let started = start(&py, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    let folder = fx.library("s.python");
    let rest = format!("--target {} pyjokes==0.8.3", folder.to_string_lossy());
    assert_eq!(fx.logged("pip "), [pip_args(&rest)]);
    assert_eq!(
        fx.prefs_of(SUITE_SLUG),
        json!({"python_lib_path": "app-local"})
    );
    let launches = fx.launches();
    assert!(
        launches.len() == 1 && launches[0].pythonpath() == pythonpath_with(&folder),
        "{launches:#?}"
    );
    py.stop(&log).await;
}

#[tokio::test]
async fn a_single_python_app_keeps_its_keys() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    fx.dependencies(shiny_and_pyjokes());
    let p311 = two_pythons(&fx, &["pyjokes"]);
    let py = fx
        .backend(free_port(), STARTUP, fx.no_path_discovery())
        .with_settings(Settings {
            suite: false,
            slug: SUITE_SLUG.to_owned(),
            prompt_runtime_version: true,
            ..prompting()
        })
        .with_prompts(Prompts::new(vec![
            select(&p311),
            install(Some("app-local")),
        ]));
    let log = StatusLog::new();

    let started = start(&py, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert_eq!(
        fx.prefs_of(SUITE_SLUG),
        json!({"runtime_path": p311.to_string_lossy(), "lib_path": "app-local"})
    );
    let folder = fx.library(SUITE_SLUG);
    let rest = format!("--target {} pyjokes==0.8.3", folder.to_string_lossy());
    assert_eq!(fx.logged("pip "), [pip_args(&rest)]);
    py.stop(&log).await;
}

/// `Backend::for_app` builds a suite's Python app from its folder,
/// with the injected discovery, and marks it as in a suite.
#[tokio::test]
async fn for_app_marks_a_python_app_as_in_a_suite() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::with_app(&["apps", "py"], json!({"mode": "serve"}));
    let p311 = two_pythons(&fx, &[]);
    let cfg: ShellConfig = serde_json::from_value(json!({
        "app_name": "Suite",
        "app_slug": "suite",
        "backend": "native-py",
        "backend_config": {
            "runtime_strategy": "system",
            "app_type": "py-shiny",
            "prompt_runtime_version": true
        },
        "server_port": free_port()
    }))
    .expect("a settings file");
    let discoveries = Discoveries {
        py: fx.no_path_discovery(),
        ..Discoveries::system()
    };
    let backend = Backend::for_app(&cfg, &fx.app, fx.tmp.path(), &fx.home, &discoveries, true)
        .with_presets(Presets::new(vec![select(&p311)]));
    let log = StatusLog::new();

    let started = timeout(LIMIT, backend.start(log.clone()))
        .await
        .expect("the start ends");
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert_eq!(
        fx.prefs(),
        json!({"python_runtime_path": p311.to_string_lossy()})
    );
    let launches = fx.launches();
    assert!(
        launches.len() == 1 && same_folder(&launches[0].cwd, &fx.app),
        "{launches:#?}"
    );
    backend.stop(&log).await;
}

// The three prompt rows of afb9f1e:tests/testthat/js/backend-lifecycle.js, ported for Python.

/// A fake whose check finds pyjokes missing, an app that needs it, and a
/// backend that asks before installing, with no preset answer.
fn waits_to_install() -> (Fixture, Arc<NativePy>) {
    let fx = Fixture::new(json!({"mode": "serve", "missing": ["pyjokes"]}));
    fx.dependencies(shiny_and_pyjokes());
    let py = Arc::new(fx.answered(prompting(), Vec::new()));
    (fx, py)
}

/// Starts `py` in its own task and waits until the start waits at the
/// install prompt, as `promptStart` does
/// (afb9f1e:tests/testthat/js/backend-lifecycle.js:374-386).
async fn start_at_the_install_prompt(
    py: &Arc<NativePy>,
    log: &Arc<StatusLog>,
) -> tokio::task::JoinHandle<Result<u16, StartError>> {
    let starting = tokio::spawn({
        let (py, log) = (py.clone(), log.clone());
        async move { py.start(log).await }
    });
    let waiting = || {
        py.pending()
            .is_some_and(|(kind, _)| kind == PromptKind::Install)
    };
    assert!(
        wait_until(waiting, LIMIT).await,
        "{:#?}",
        statuses(log).await
    );
    assert_eq!(
        with_phase(log, Phase::AwaitingInstallConfirmation)
            .await
            .len(),
        1
    );
    starting
}

/// afb9f1e:tests/testthat/js/backend-lifecycle.js:390-398: a stop drops the
/// prompt, and the waiting start settles as superseded within 2 s, with no
/// status of its own. No Python process runs, so the stop sends no
/// `stopping_server`.
#[tokio::test]
async fn stop_settles_a_start_waiting_at_the_install_prompt() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let (fx, py) = waits_to_install();
    let log = StatusLog::new();
    let starting = start_at_the_install_prompt(&py, &log).await;

    let before = last_seq(&log).await;
    let stopping = tokio::spawn({
        let (py, log) = (py.clone(), log.clone());
        async move { py.stop(&log).await }
    });
    let result = timeout(Duration::from_secs(2), starting)
        .await
        .expect("the start settles within 2 s")
        .expect("the start task");
    timeout(LIMIT, stopping)
        .await
        .expect("the stop ends")
        .expect("the stop task");

    assert_eq!(result, Err(StartError::Superseded));
    assert_eq!(
        statuses_after(&log, before).await,
        [Status::bare(Phase::AppExit)]
    );
    assert!(with_phase(&log, Phase::Error).await.is_empty());
    assert_eq!(py.pending(), None);
    assert!(fx.pip_calls().is_empty(), "{:?}", fx.log());
    assert!(fx.launches().is_empty(), "{:?}", fx.log());
}

/// afb9f1e:tests/testthat/js/backend-lifecycle.js:400-409: a newer start
/// settles the start waiting at the prompt as superseded within 2 s,
/// starts no server for it, and serves. The newer start finds nothing
/// missing, so it asks nothing.
#[tokio::test]
async fn a_newer_start_settles_a_start_waiting_at_the_install_prompt() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let (fx, py) = waits_to_install();
    let log = StatusLog::new();
    let first = start_at_the_install_prompt(&py, &log).await;
    fx.set(json!({"mode": "serve", "missing": []}));

    let second = start(&py, &log).await;
    assert!(second.is_ok(), "{second:?}: {:#?}", statuses(&log).await);
    let result = timeout(Duration::from_secs(2), first)
        .await
        .expect("the first start settles within 2 s")
        .expect("the start task");

    assert_eq!(result, Err(StartError::Superseded));
    let runs = fx.runs();
    assert_eq!(
        runs.len(),
        1,
        "a server started for the first start: {runs:?}"
    );
    assert!(pid_alive(runs[0].pid), "the newer Python is gone");
    assert_eq!(py.current_pid(), Some(runs[0].pid));
    assert_eq!(py.pending(), None);
    assert!(fx.pip_calls().is_empty(), "{:?}", fx.log());
    py.stop(&log).await;
}

/// afb9f1e:tests/testthat/js/backend-lifecycle.js:411-419: Skip from the
/// page, while the start waits, lets it go on and serve.
#[tokio::test]
async fn skipping_the_install_prompt_lets_the_start_go_on() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let (fx, py) = waits_to_install();
    let log = StatusLog::new();
    let starting = start_at_the_install_prompt(&py, &log).await;

    assert_eq!(
        py.answer(LifecycleAction::SkipInstall, Source::Page),
        Delivery::Delivered
    );
    let result = timeout(LIMIT, starting)
        .await
        .expect("the start ends")
        .expect("the start task");

    assert!(result.is_ok(), "{result:?}: {:#?}", statuses(&log).await);
    assert_eq!(py.pending(), None);
    assert!(fx.pip_calls().is_empty(), "{:?}", fx.log());
    assert_eq!(fx.launches().len(), 1, "{:?}", fx.log());
    py.stop(&log).await;
}

/// A bundled Python runs with the packages bundled with it.
#[tokio::test]
async fn bundled_python_checks_nothing() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve", "missing": ["pyjokes"]}));
    fx.dependencies(shiny_and_pyjokes());
    let runtime = fx.tmp.path().join("runtime").join("Python");
    let cfg = json!({"mode": "serve", "missing": ["pyjokes"]});
    let bundled = fx.fake_in(&python_runtime_bin(&runtime), cfg);
    let discovery = PyDiscovery {
        commands: vec![fx.missing_python().into_os_string()],
        ..fx.discovery()
    };
    let py = fx.backend(free_port(), STARTUP, discovery);
    let log = StatusLog::new();

    let started = start(&py, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    assert!(
        all.iter().all(|s| s.phase != Phase::CheckingPackages),
        "{all:#?}"
    );
    assert!(fx.check_calls().is_empty(), "{:?}", fx.log());
    assert!(fx.pip_calls().is_empty(), "{:?}", fx.log());
    let launches = fx.launches();
    assert!(
        launches.len() == 1 && launches[0].by(&bundled),
        "{launches:#?}"
    );
    py.stop(&log).await;
}

/// afb9f1e:inst/electron/backends/native-py.js:402: no packages, no check.
#[tokio::test]
async fn an_empty_package_list_checks_nothing() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve", "missing": ["pyjokes"]}));
    fx.dependencies(needs(&[], &[]));
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    let started = start(&py, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    assert!(!all.contains(&checking_python_packages()), "{all:#?}");
    assert!(fx.logged("check ").is_empty(), "{:?}", fx.log());
    assert!(fx.check_calls().is_empty(), "{:?}", fx.log());
    py.stop(&log).await;
}

/// A saved folder is made again before pip runs, as shinyelectron
/// makes it before every install.
#[tokio::test]
async fn a_saved_library_folder_that_was_deleted_is_made_again() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve", "missing": ["pyjokes"]}));
    fx.dependencies(shiny_and_pyjokes());
    fx.save_prefs(json!({"lib_path": "app-local"}));
    let folder = fx.app_local();
    assert!(!folder.exists());
    let py = fx.native_py(free_port());
    let log = StatusLog::new();

    let started = start(&py, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    let rest = format!("--target {} pyjokes==0.8.3", folder.to_string_lossy());
    assert_eq!(fx.logged("pip "), [pip_args(&rest)]);
    assert_eq!(fx.logged("target "), ["exists"]);
    assert!(folder.is_dir());
    py.stop(&log).await;
}

/// A stop cancels the start, which ends the check's process group and removes
/// its folder.
#[tokio::test]
async fn a_stop_during_the_check_ends_it() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve", "check": "hang"}));
    fx.dependencies(shiny_and_pyjokes());
    let py = Arc::new(fx.native_py(free_port()));
    let log = StatusLog::new();
    let starting = tokio::spawn({
        let (py, log) = (py.clone(), log.clone());
        async move { py.start(log).await }
    });
    assert!(
        wait_until(|| !fx.check_calls().is_empty(), LIMIT).await,
        "{:?}",
        fx.log()
    );
    let pid = fx.check_calls()[0].pid;

    timeout(LIMIT, py.stop(&log)).await.expect("the stop ends");
    let result = timeout(LIMIT, starting)
        .await
        .expect("the start ends")
        .expect("the start task");
    assert_eq!(result, Err(StartError::Superseded));
    assert!(ends(pid).await, "the check's {pid} is still alive");
    // The folder comes from the header, which holds the pid in the same
    // write; the `check` line is a later write the stop may come before.
    let folder = PathBuf::from(&fx.check_calls()[0].cwd);
    assert!(!folder.exists(), "the check's folder was left: {folder:?}");
    assert!(fx.runs().is_empty(), "Python was started: {:?}", fx.log());
}

/// A stop cancels the start, which ends pip's process group rather than leave
/// it to run.
#[tokio::test]
async fn a_stop_during_pip_ends_it() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve", "missing": ["pyjokes"], "pip": "hang"}));
    fx.dependencies(shiny_and_pyjokes());
    let py = Arc::new(fx.native_py(free_port()));
    let log = StatusLog::new();
    let starting = tokio::spawn({
        let (py, log) = (py.clone(), log.clone());
        async move { py.start(log).await }
    });
    assert!(
        wait_until(|| !fx.pip_calls().is_empty(), LIMIT).await,
        "{:?}",
        fx.log()
    );
    let pid = fx.pip_calls()[0].pid;

    let before = last_seq(&log).await;
    timeout(LIMIT, py.stop(&log)).await.expect("the stop ends");
    let result = timeout(LIMIT, starting)
        .await
        .expect("the start ends")
        .expect("the start task");
    assert_eq!(result, Err(StartError::Superseded));
    assert_eq!(
        statuses_after(&log, before).await,
        [Status::bare(Phase::AppExit)]
    );
    assert!(ends(pid).await, "pip's {pid} is still alive");
    assert!(fx.runs().is_empty(), "Python was started: {:?}", fx.log());
}

/// Whether `python3 -m pip` runs here. The tests that run the real check
/// skip without it, as afb9f1e:tests/js/dependency-checker.test.js:62-92
/// does.
fn python3_with_pip() -> bool {
    Command::new("python3")
        .args(["-m", "pip", "--version"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// A test whose venv the real `python3` has made without pip but with the
/// system's packages, pip among them. A start uses it as made, so it
/// never waits for the many seconds ensurepip takes. `None`, after a note
/// on stderr, without `python3 -m pip`.
fn real_venv() -> Option<Fixture> {
    if !python3_with_pip() {
        eprintln!("skipped: no python3 with pip");
        return None;
    }
    let fx = Fixture::new(json!({}));
    let made = Command::new("python3")
        .args(["-m", "venv", "--without-pip", "--system-site-packages"])
        .arg(fx.venv_dir())
        .status()
        .expect("run python3 -m venv");
    assert!(made.success(), "python3 -m venv: {made}");
    Some(fx)
}

/// What the real check finds missing for an app that needs `packages`
/// with `requirements`: the install prompt's `detail.missing`, or none
/// when no prompt shows. Skip answers the prompt, so nothing is installed;
/// the launch then fails for want of shiny or of an app, which does not
/// matter here.
async fn really_missing(fx: &Fixture, packages: &[&str], requirements: &[&str]) -> Vec<String> {
    fx.dependencies(needs(packages, requirements));
    let discovery = PyDiscovery {
        commands: vec!["python3".into()],
        ..fx.discovery()
    };
    let py = fx
        .backend(free_port(), STARTUP, discovery)
        .with_settings(prompting())
        .with_prompts(Prompts::new(vec![LifecycleAction::SkipInstall]));
    let log = StatusLog::new();
    let _ = start(&py, &log).await;
    py.stop(&log).await;
    let all = statuses(&log).await;
    let using = format!("Using Python venv: {}", fx.venv_dir().display());
    assert!(all.iter().any(|s| says(s, &using)), "{all:#?}");
    assert!(all.contains(&checking_python_packages()), "{all:#?}");
    let asked = with_phase(&log, Phase::AwaitingInstallConfirmation).await;
    asked.first().map_or_else(Vec::new, |status| {
        let missing = detail(status)["missing"].as_array().expect("a list");
        missing
            .iter()
            .map(|name| name.as_str().expect("a name").to_owned())
            .collect()
    })
}

/// The real check script, run by a real Python, reads markers as
/// pip does (afb9f1e:tests/js/dependency-checker.test.js:72-92).
#[tokio::test]
async fn real_python_check_script() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let Some(fx) = real_venv() else {
        return;
    };
    let spec = format!("{ABSENT}==1.0");
    assert_eq!(really_missing(&fx, &[ABSENT], &[&spec]).await, [ABSENT]);
    let elsewhere = format!("{ABSENT}==1.0 ; sys_platform == 'no-such-platform'");
    assert!(
        really_missing(&fx, &[ABSENT], &[&elsewhere])
            .await
            .is_empty()
    );
    let here = format!("{ABSENT}==2.0 ; sys_platform != 'no-such-platform'");
    assert_eq!(
        really_missing(&fx, &[ABSENT], &[&elsewhere, &here]).await,
        [ABSENT]
    );
}

/// The check's `-m pip show` runs from the check's own folder, so
/// a `pip.py` in the app's folder or in the wrapper's folder for the app
/// never runs. Were it run, `pip show pip` would exit 3, and pip would
/// count as missing.
#[tokio::test]
async fn a_planted_pip_py_does_not_break_the_real_check() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let Some(fx) = real_venv() else {
        return;
    };
    for folder in [fx.app.clone(), fx.app_folder()] {
        std::fs::create_dir_all(&folder).expect("the folder");
        std::fs::write(folder.join("pip.py"), "raise SystemExit(3)\n").expect("a planted pip.py");
    }
    assert_eq!(really_missing(&fx, &["pip", ABSENT], &[]).await, [ABSENT]);
}
