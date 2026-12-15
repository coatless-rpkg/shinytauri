//! The native R backend, run against the fake `Rscript`.

mod common;

use std::cell::Cell;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};
use shinytauri_wrapper::backend::native::{Limits, Settings};
use shinytauri_wrapper::backend::native_r::{NativeR, RDiscovery};
use shinytauri_wrapper::backend::{self, Backend, Discoveries, StartError, UsageTarget};
use shinytauri_wrapper::bioc::{bioc_repos, no_release_message};
use shinytauri_wrapper::config::ShellConfig;
use shinytauri_wrapper::debug::{set_quiet_stderr, watch_log};
use shinytauri_wrapper::download::DownloadLimits;
use shinytauri_wrapper::ports::is_port_free;
use shinytauri_wrapper::process::started_pids;
use shinytauri_wrapper::prompt::{Delivery, LifecycleAction, PromptKind, Prompts, Source};
use shinytauri_wrapper::quit::{QuitParts, run_quit};
use shinytauri_wrapper::r_install::{LockLimits, lock_place, lock_text};
use shinytauri_wrapper::r_launch::{
    Os, SearchRoots, biocversion_code, launch_code, r_path_literal, too_old_message,
};
use shinytauri_wrapper::shell::LIFECYCLE_PAGE;
use shinytauri_wrapper::status::{Phase, Status, StatusLog};
use shinytauri_wrapper::usage::{ServerReading, read_server, read_serving};
use tempfile::TempDir;
use tokio::runtime::Handle;
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio::time::timeout;

use common::backend::{
    Exits, ONE_AT_A_TIME, detail, ends, free_port, kill, last_seq, last_status, statuses,
    statuses_after, wait_for_status, with_phase,
};
use common::http::{Reply, ok, serve, status};
use common::suite::{Shown, TestWindow, wait_for_shown};
use common::{
    Release, StandIn, fake_r, home_runtime, log_lines, manifest_json, part_siblings, pid_alive,
    same_folder, sha256_hex, tarball, tilde_runtime, wait_until,
};

/// The startup timeout unless a test says otherwise.
const STARTUP: Duration = Duration::from_secs(20);

/// The downloaded R of these tests' runtime manifests.
const R_RUNTIME: &str = "R-4.6.2";

/// How long a test waits for a start or a process to finish.
const LIMIT: Duration = Duration::from_secs(30);

/// How long a test watches a start wait before it lets the wait end.
const WATCH: Duration = Duration::from_millis(300);

/// A test's temporary folder: the app folder, the fake `Rscript` in `bin/`
/// with its settings and log, and the wrapper home. The temporary
/// folder is also the resources folder, which holds `runtime/` and `app/`.
struct Fixture {
    tmp: TempDir,
    app: PathBuf,
    bin: PathBuf,
    rscript: PathBuf,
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
        let rscript = fake_r(&bin, cfg);
        let home = tmp.path().join("home");
        Fixture {
            tmp,
            app,
            bin,
            rscript,
            home,
        }
    }

    /// Search roots that point at folders in the temporary folder that do
    /// not exist.
    fn empty_roots(&self) -> SearchRoots {
        let tmp = self.tmp.path();
        SearchRoots {
            windows_r_dirs: vec![tmp.join("no-program-files")],
            mac_versions_dir: tmp.join("no-versions"),
            mac_fixed: Vec::new(),
            linux_opt_r: tmp.join("no-opt-r"),
            linux_fixed: Vec::new(),
        }
    }

    /// The fake as the `Rscript` on the PATH, with nothing in the common
    /// install locations.
    fn discovery(&self) -> RDiscovery {
        RDiscovery {
            command: self.rscript.clone().into_os_string(),
            roots: self.empty_roots(),
            os: Os::current(),
        }
    }

    /// The fake on the PATH, nothing in the common install locations, and
    /// R as the language.
    fn native_r(&self, port: u16) -> NativeR {
        self.backend(port, STARTUP, self.discovery())
    }

    /// A backend for the app with this home, start-up limit and discovery,
    /// which makes its install folders in the temporary folder.
    fn backend(&self, port: u16, startup: Duration, discovery: RDiscovery) -> NativeR {
        NativeR::new(self.app.clone(), port, startup, discovery)
            .with_home(self.home.clone())
            .with_temp_dir(self.tmp.path().to_path_buf())
    }

    /// Search roots in the temporary folder, under which
    /// [`Fixture::common_install`] puts fakes.
    fn common_roots(&self) -> SearchRoots {
        let base = self.tmp.path();
        SearchRoots {
            windows_r_dirs: vec![base.join("R")],
            mac_versions_dir: base.join("Versions"),
            mac_fixed: Vec::new(),
            linux_opt_r: base.join("opt").join("R"),
            linux_fixed: Vec::new(),
        }
    }

    /// A fake with these settings as R `version` in the common install
    /// locations of this system.
    fn common_install(&self, version: &str, cfg: Value) -> PathBuf {
        let bin = install_bin(self.tmp.path(), Os::current(), version);
        std::fs::create_dir_all(&bin).expect("the install folder");
        fake_r(&bin, cfg)
    }

    /// No `Rscript` on the PATH, and the common install locations of
    /// [`Fixture::common_roots`].
    fn no_path_discovery(&self) -> RDiscovery {
        RDiscovery {
            command: self.missing_rscript().into_os_string(),
            roots: self.common_roots(),
            os: Os::current(),
        }
    }

    /// An `Rscript` path that does not exist.
    fn missing_rscript(&self) -> PathBuf {
        self.tmp.path().join("no-such").join("Rscript")
    }

    /// A fake bundled R with these settings, in
    /// `<tmp>/runtime/R/portable-r-4.6.2/bin`, and the bundled library folder
    /// `<tmp>/runtime/R/library`.
    fn bundled_r(&self, cfg: Value) -> PathBuf {
        let runtime = self.tmp.path().join("runtime").join("R");
        let bin = runtime.join("portable-r-4.6.2").join("bin");
        std::fs::create_dir_all(&bin).expect("the bundled R folder");
        std::fs::create_dir_all(self.bundled_library()).expect("the bundled library");
        fake_r(&bin, cfg)
    }

    fn bundled_library(&self) -> PathBuf {
        self.tmp.path().join("runtime").join("R").join("library")
    }

    /// Where the runtime manifests of these tests put R, which they name as
    /// `~/.shinytauri/runtimes/R-4.6.2`: `<home>/.shinytauri/runtimes/R-4.6.2`.
    fn install_path(&self) -> PathBuf {
        home_runtime(&self.home, R_RUNTIME)
    }

    /// Writes the app's `runtime-manifest.json`.
    fn runtime_manifest(&self, manifest: Value) {
        let text = serde_json::to_string_pretty(&manifest).expect("the manifest as JSON");
        std::fs::write(self.app.join("runtime-manifest.json"), text)
            .expect("write runtime-manifest.json");
    }

    /// The app's working folder for a bundled or downloaded R, which
    /// holds its preferences.
    fn app_folder(&self) -> PathBuf {
        self.home.join(".shinytauri").join("apps").join("default")
    }

    fn prefs_path(&self) -> PathBuf {
        self.app_folder().join("preferences.json")
    }

    /// Writes the app's `preferences.json`.
    fn save_prefs(&self, prefs: Value) {
        std::fs::create_dir_all(self.app_folder()).expect("the app's folder");
        let text = serde_json::to_string_pretty(&prefs).expect("the preferences as JSON");
        std::fs::write(self.prefs_path(), text).expect("write preferences.json");
    }

    /// The saved preferences, or `null` when there is no file.
    fn prefs(&self) -> Value {
        std::fs::read_to_string(self.prefs_path()).map_or(Value::Null, |text| {
            serde_json::from_str(&text).expect("preferences.json as JSON")
        })
    }

    /// Replaces the fake's settings. Its program stays, so this works while
    /// it runs, on Windows too.
    fn set(&self, cfg: Value) {
        let text = serde_json::to_string_pretty(&cfg).expect("the settings as JSON");
        std::fs::write(self.bin.join("fake-r.json"), text).expect("write fake-r.json");
    }

    /// Writes the app's `dependencies.json`.
    fn dependencies(&self, manifest: Value) {
        let text = serde_json::to_string_pretty(&manifest).expect("the manifest as JSON");
        std::fs::write(self.app.join("dependencies.json"), text).expect("write dependencies.json");
    }

    fn log(&self) -> Vec<String> {
        log_lines(&self.bin)
    }

    /// The rest of each line of the fake's log that starts with `prefix`.
    fn logged(&self, prefix: &str) -> Vec<String> {
        self.log()
            .iter()
            .filter_map(|line| line.strip_prefix(prefix).map(str::to_owned))
            .collect()
    }

    /// Each installer run of the fake, as it logged it.
    fn installs(&self) -> Vec<Installed> {
        installs_in(&self.log())
    }

    /// The index in the fake's log of each line that starts with `prefix`.
    fn positions(&self, prefix: &str) -> Vec<usize> {
        self.log()
            .iter()
            .enumerate()
            .filter(|(_, line)| line.starts_with(prefix))
            .map(|(index, _)| index)
            .collect()
    }

    /// Waits until the fake has gated its install of `package`.
    async fn gated(&self, package: &str) {
        let line = format!("gate {package}");
        let seen = wait_until(|| self.log().contains(&line), LIMIT).await;
        assert!(seen, "no {line:?} in {:?}", self.log());
    }

    /// The pid of the fake's last run, from its last `pid` line.
    fn last_pid(&self) -> u32 {
        let log = self.log();
        log.iter()
            .rev()
            .find_map(|line| line.strip_prefix("pid "))
            .and_then(|pid| pid.parse().ok())
            .unwrap_or_else(|| panic!("no pid line in {log:?}"))
    }

    /// The packages the fake's installer has installed, from
    /// `fake-r-installed.txt`.
    fn installed(&self) -> Vec<String> {
        std::fs::read_to_string(self.bin.join("fake-r-installed.txt"))
            .map(|text| text.lines().map(str::to_owned).collect())
            .unwrap_or_default()
    }

    /// Each package check the fake ran: its code and its library argument.
    fn checks(&self) -> Vec<(String, Option<String>)> {
        with_library_in(&self.log(), "check")
    }

    /// Each BiocVersion probe the fake ran: its code and its library
    /// argument.
    fn probes(&self) -> Vec<(String, Option<String>)> {
        with_library_in(&self.log(), "biocversion")
    }

    /// The app-local library, `<home>/.shinytauri/libraries/default`.
    fn app_local(&self) -> PathBuf {
        self.home
            .join(".shinytauri")
            .join("libraries")
            .join("default")
    }

    /// A backend for the PATH fake with these settings, whose prompts these
    /// preset answers answer in turn.
    fn answered(&self, settings: Settings, answers: Vec<LifecycleAction>) -> NativeR {
        self.native_r(free_port())
            .with_settings(settings)
            .with_prompts(Prompts::new(answers))
    }

    /// Each `run <pid> <port> <app>` line of the fake's log, without the
    /// port.
    fn runs(&self) -> Vec<Run> {
        runs_in(&self.log())
    }

    /// Waits until the fake has started R's server code `n` times, and gives
    /// the last start.
    async fn run_number(&self, n: usize) -> Run {
        assert!(
            wait_until(|| self.runs().len() >= n, LIMIT).await,
            "the fake never started R {n} times: {:?}",
            self.log()
        );
        self.runs().swap_remove(n - 1)
    }
}

/// One start of R's server code, as the fake logged it.
#[derive(Debug)]
struct Run {
    pid: u32,
    app: String,
}

/// One installer run, as the fake read it from the code:
/// the package, the library (`None` for R's default) and the repositories
/// (`None` for `getOption("repos")`).
#[derive(Debug, Deserialize, PartialEq, Eq)]
struct Installed {
    package: String,
    lib: Option<String>,
    repos: Option<Vec<String>>,
}

/// Each installer run in a fake's log `lines`: its `installer <JSON>` lines.
fn installs_in(lines: &[String]) -> Vec<Installed> {
    installer_fields_in(lines)
        .into_iter()
        .map(|fields| serde_json::from_value(fields).expect("an installer line"))
        .collect()
}

/// The fields of each `installer <JSON>` line of a fake's log `lines`.
fn installer_fields_in(lines: &[String]) -> Vec<Value> {
    lines
        .iter()
        .filter_map(|line| line.strip_prefix("installer "))
        .map(|fields| serde_json::from_str(fields).expect("an installer line as JSON"))
        .collect()
}

/// Each `<name> <code>` line of a fake's log `lines`, in order, with the
/// library argument that run got: the `<name>-lib <lib>` line the fake
/// writes right after the code, or `None` when there was none.
fn with_library_in(lines: &[String], name: &str) -> Vec<(String, Option<String>)> {
    let (run, lib) = (format!("{name} "), format!("{name}-lib "));
    let mut found: Vec<(String, Option<String>)> = Vec::new();
    for line in lines {
        if let Some(code) = line.strip_prefix(&run) {
            found.push((code.to_owned(), None));
        } else if let Some(folder) = line.strip_prefix(&lib) {
            let last = found
                .last_mut()
                .unwrap_or_else(|| panic!("{line:?} before any {name} line: {lines:?}"));
            last.1 = Some(folder.to_owned());
        }
    }
    found
}

/// `folder` as the check and the probe get it: as given, never with `\`
/// made `/`.
fn as_given(folder: &Path) -> String {
    folder.to_string_lossy().into_owned()
}

/// Each `run <pid> <port> <app>` line of a fake's log `lines`, without the
/// port.
fn runs_in(lines: &[String]) -> Vec<Run> {
    lines
        .iter()
        .filter_map(|line| {
            let mut parts = line.strip_prefix("run ")?.splitn(3, ' ');
            let pid = parts.next()?.parse().ok()?;
            let _port = parts.next()?;
            Some(Run {
                pid,
                app: parts.next()?.to_owned(),
            })
        })
        .collect()
}

async fn start(r: &NativeR, log: &Arc<StatusLog>) -> Result<u16, StartError> {
    timeout(LIMIT, r.start(log.clone()))
        .await
        .expect("the start ends")
}

fn phases(statuses: &[Status]) -> Vec<&'static str> {
    statuses.iter().map(|s| s.phase.as_str()).collect()
}

fn starting_r() -> Status {
    Status::new(Phase::StartingServer, "Starting R Shiny server...")
}

fn is_starting_r(status: &Status) -> bool {
    *status == starting_r()
}

#[tokio::test]
async fn starts_and_reports_each_phase() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let preferred = free_port();
    let r = fx.native_r(preferred);
    let log = StatusLog::new();

    assert_eq!(start(&r, &log).await, Ok(preferred));
    let all = statuses(&log).await;
    assert_eq!(
        all[..3],
        [
            Status::new(Phase::FindingRuntime, "Looking for R..."),
            Status::new(
                Phase::RuntimeFound,
                format!("Found R: {}", fx.rscript.display())
            ),
            starting_r(),
        ],
        "{all:#?}"
    );
    let ready = Status::new(Phase::ServerReady, "R Shiny server ready");
    assert!(
        all.iter().skip(3).any(|s| *s == ready),
        "no server_ready after the first three: {all:#?}"
    );
    let loading = Status::new(Phase::StartingServer, "Loading package: shiny");
    assert!(
        wait_for_status(&log, Duration::from_secs(1), |s| *s == loading).await,
        "{:#?}",
        statuses(&log).await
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
    r.stop(&log).await;
}

#[tokio::test]
async fn passes_the_exact_launch_code() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let r = fx.native_r(free_port());
    let log = StatusLog::new();

    let port = start(&r, &log).await.expect("R starts");
    assert_eq!(
        launch_line(&fx.log()),
        Some(launch_code(&fx.app.to_string_lossy(), port, &[]))
    );
    r.stop(&log).await;
}

#[tokio::test]
async fn starts_an_app_whose_path_has_spaces_apostrophes_and_accents() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::with_app(
        &["Sales Dashboard.app", "Bob's Café", "app"],
        json!({"mode": "serve"}),
    );
    let r = fx.native_r(free_port());
    let log = StatusLog::new();

    assert!(start(&r, &log).await.is_ok(), "{:#?}", statuses(&log).await);
    let app = fx.app.to_string_lossy().into_owned();
    let expected = if cfg!(windows) {
        app.replace('\\', "/")
    } else {
        app
    };
    assert_eq!(fx.run_number(1).await.app, expected);
    r.stop(&log).await;
}

#[tokio::test]
async fn stops_when_r_is_too_old() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"version": "4.3.3", "mode": "serve"}));
    let r = fx.native_r(free_port());
    let log = StatusLog::new();

    assert_eq!(start(&r, &log).await, Err(StartError::Reported));
    assert_eq!(
        last_status(&log).await,
        Status::new(Phase::Error, too_old_message("4.3.3"))
            .with_detail(json!({"found": "4.3.3", "required": "4.4.0"}))
    );
    assert!(fx.runs().is_empty(), "R was started: {:?}", fx.log());
}

#[tokio::test]
async fn an_inconclusive_version_probe_continues() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"version_fails": true, "mode": "serve"}));
    let r = fx.native_r(free_port());
    let log = StatusLog::new();

    assert!(start(&r, &log).await.is_ok(), "{:#?}", statuses(&log).await);
    r.stop(&log).await;
}

#[tokio::test]
async fn a_hung_version_probe_continues() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"version_hangs": true, "mode": "serve"}));
    let r = fx
        .native_r(free_port())
        .with_command_limit(Duration::from_secs(1));
    let log = StatusLog::new();

    let started = timeout(Duration::from_secs(5), r.start(log.clone())).await;
    assert!(
        matches!(started, Ok(Ok(_))),
        "{started:?}: {:#?}",
        statuses(&log).await
    );
    r.stop(&log).await;
}

/// A stop cancels the start, so it ends the probe the start waits on
/// rather than waiting the shutdown timeout (10 s) for the start to settle.
#[tokio::test]
async fn a_stop_during_a_hung_version_probe_ends_it_at_once() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"version_hangs": true, "mode": "serve"}));
    let r = Arc::new(fx.native_r(free_port()));
    let log = StatusLog::new();
    let starting = tokio::spawn({
        let (r, log) = (r.clone(), log.clone());
        async move { r.start(log).await }
    });
    let probe_pid = || {
        fx.log()
            .iter()
            .find_map(|line| line.strip_prefix("version-probe ")?.parse::<u32>().ok())
    };
    assert!(
        wait_until(|| probe_pid().is_some(), LIMIT).await,
        "{:?}",
        fx.log()
    );
    let pid = probe_pid().expect("the probe's pid");

    let before = last_seq(&log).await;
    let began = Instant::now();
    timeout(LIMIT, r.stop(&log)).await.expect("the stop ends");
    let took = began.elapsed();
    let result = timeout(LIMIT, starting)
        .await
        .expect("the start ends")
        .expect("the start task");

    assert!(took < Duration::from_secs(5), "the stop took {took:?}");
    assert_eq!(result, Err(StartError::Superseded));
    assert_eq!(
        statuses_after(&log, before).await,
        [
            Status::new(Phase::StoppingServer, "Stopping R server..."),
            Status::bare(Phase::AppExit),
        ]
    );
    assert!(ends(pid).await, "the probe {pid} is still alive");
    assert!(fx.runs().is_empty(), "R was started: {:?}", fx.log());
}

/// A `dependencies.json` that lists shiny and bslib, from CRAN.
fn shiny_and_bslib() -> Value {
    json!({
        "schema_version": "2",
        "language": "r",
        "packages": ["shiny", "bslib"],
        "repos": {"CRAN": "https://cloud.r-project.org"}
    })
}

#[tokio::test]
async fn reports_a_port_conflict() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let held = TcpListener::bind("127.0.0.1:0").expect("a listener");
    let preferred = held.local_addr().expect("its address").port();
    let r = fx.native_r(preferred);
    let log = StatusLog::new();

    let port = start(&r, &log).await.expect("R starts");
    let conflicts: Vec<String> = statuses(&log)
        .await
        .into_iter()
        .filter(|s| s.phase == Phase::PortConflict)
        .map(|s| s.message.expect("a message"))
        .collect();
    assert_eq!(conflicts.len(), 2, "{conflicts:?}");
    assert_eq!(
        conflicts[0],
        format!(
            "Port {preferred} in use, trying {}...",
            u32::from(preferred) + 1
        )
    );
    let picked = conflicts[1]
        .strip_prefix(&format!("Port {preferred} in use, trying "))
        .and_then(|rest| rest.strip_suffix("..."))
        .and_then(|number| number.parse::<u16>().ok());
    assert_eq!(picked, Some(port), "{conflicts:?}");
    r.stop(&log).await;
    drop(held);
}

#[tokio::test]
async fn a_crash_before_ready_is_server_crashed() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "crash"}));
    let r = fx.native_r(free_port());
    let log = StatusLog::new();

    let started = timeout(Duration::from_secs(3), r.start(log.clone())).await;
    assert_eq!(started, Ok(Err(StartError::Reported)));
    let crashed = last_status(&log).await;
    assert_eq!(crashed.phase, Phase::ServerCrashed, "{crashed:?}");
    assert_eq!(
        crashed.message.as_deref(),
        Some("R process exited unexpectedly (code 1)")
    );
    let detail = detail(&crashed);
    let keys: Vec<&str> = detail.keys().map(String::as_str).collect();
    assert_eq!(keys, ["code", "signal", "stderr"]);
    assert_eq!(detail["code"], json!(1));
    assert_eq!(detail["signal"], Value::Null);
    let stderr = detail["stderr"].as_str().expect("stderr as text");
    assert!(stderr.contains("there is no package called"), "{stderr:?}");
}

/// The log file says why R ended, and not only that it did: what R printed
/// goes there before the status.
#[tokio::test]
async fn a_crash_before_ready_writes_what_r_printed_to_the_log() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "crash"}));
    let r = fx.native_r(free_port());
    let log = StatusLog::new();
    let watch = watch_log();

    assert_eq!(start(&r, &log).await, Err(StartError::Reported));
    let lines = watch.lines();
    let output = lines
        .iter()
        .position(|line| line.starts_with("ERROR R output:\n  "))
        .unwrap_or_else(|| panic!("no R output in {lines:#?}"));
    assert!(
        lines[output].contains("there is no package called"),
        "{}",
        lines[output]
    );
    let status = lines
        .iter()
        .position(|line| line.contains("server_crashed: R process exited unexpectedly"));
    assert!(status.is_some_and(|status| status > output), "{lines:#?}");
}

/// R writes more stderr than a pipe holds, so it ends only if every line is
/// read, and the report keeps them all.
#[tokio::test]
async fn a_crash_report_holds_all_of_a_long_stderr() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let lines: Vec<String> = (0..4000)
        .map(|n| format!("{n:04} {}", "x".repeat(60)))
        .collect();
    let fx = Fixture::new(json!({"mode": "crash", "stderr": lines}));
    let r = fx.native_r(free_port());
    let log = StatusLog::new();

    assert_eq!(start(&r, &log).await, Err(StartError::Reported));
    let crashed = last_status(&log).await;
    let stderr = detail(&crashed)["stderr"].as_str().expect("stderr as text");
    assert!(stderr.starts_with("0000 x"), "{:?}", &stderr[..40]);
    assert!(
        stderr.ends_with("there is no package called 'foo'\n"),
        "{:?}",
        &stderr[stderr.len() - 80..]
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_signal_before_ready_is_server_crashed() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "signal"}));
    let r = fx.native_r(free_port());
    let log = StatusLog::new();

    assert_eq!(start(&r, &log).await, Err(StartError::Reported));
    let crashed = last_status(&log).await;
    assert_eq!(crashed.phase, Phase::ServerCrashed, "{crashed:?}");
    let message = crashed.message.as_deref().expect("a message");
    assert!(message.ends_with("(signal SIGKILL)"), "{message:?}");
    assert_eq!(detail(&crashed)["signal"], json!("SIGKILL"));
    assert_eq!(detail(&crashed)["code"], Value::Null);
}

#[tokio::test]
async fn a_clean_exit_before_ready_is_an_error() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "exit0"}));
    let r = fx.native_r(free_port());
    let log = StatusLog::new();

    assert_eq!(start(&r, &log).await, Err(StartError::Reported));
    let error = last_status(&log).await;
    assert_eq!(error.phase, Phase::Error, "{error:?}");
    assert_eq!(
        error.message.as_deref(),
        Some("R exited before the Shiny server was ready.")
    );
    assert!(detail(&error).contains_key("stderr"), "{error:?}");
}

#[tokio::test]
async fn a_missing_rscript_is_reported() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let missing = fx.missing_rscript();
    let discovery = RDiscovery {
        command: missing.clone().into_os_string(),
        ..fx.discovery()
    };
    let r = fx.backend(free_port(), STARTUP, discovery);
    let log = StatusLog::new();

    assert_eq!(start(&r, &log).await, Err(StartError::Reported));
    let all = statuses(&log).await;
    assert_eq!(all.len(), 4, "{all:#?}");
    assert_eq!(
        all[..3],
        [
            Status::new(Phase::FindingRuntime, "Looking for R..."),
            Status::new(
                Phase::RuntimeFound,
                format!("Found R: {}", missing.display())
            ),
            starting_r(),
        ]
    );
    let error = &all[3];
    assert_eq!(error.phase, Phase::Error);
    let message = error.message.as_deref().expect("a message");
    assert!(
        message.starts_with("Failed to start Rscript: "),
        "{message:?}"
    );
    assert!(
        message.ends_with("\n\nIs R installed and Rscript on your PATH?"),
        "{message:?}"
    );
    assert_eq!(error.detail, Some(json!({"stderr": ""})));
}

/// The folder that holds `Rscript` for R `version` in the common install
/// locations of `os`, under `base`.
fn install_bin(base: &Path, os: Os, version: &str) -> PathBuf {
    match os {
        Os::Mac => base
            .join("Versions")
            .join(version)
            .join("Resources")
            .join("bin"),
        Os::Windows => base.join("R").join(format!("R-{version}")).join("bin"),
        Os::Linux => base.join("opt").join("R").join(version).join("bin"),
    }
}

#[tokio::test]
async fn scans_common_locations_when_path_fails() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let p45 = fx.common_install("4.5", json!({"mode": "serve"}));
    let p46 = fx.common_install("4.6", json!({"mode": "serve"}));
    let r = fx.backend(free_port(), STARTUP, fx.no_path_discovery());
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    assert_eq!(
        all[..3],
        [
            Status::new(Phase::FindingRuntime, "Looking for R..."),
            Status::new(Phase::RuntimeFound, "Found 2 R installations, using R 4.6").with_detail(
                json!({"versions": [
                    {"version": "4.6", "path": p46.to_string_lossy()},
                    {"version": "4.5", "path": p45.to_string_lossy()},
                ]})
            ),
            Status::new(Phase::RuntimeFound, format!("Found R: {}", p46.display())),
        ],
        "{all:#?}"
    );
    r.stop(&log).await;
}

#[tokio::test]
async fn a_startup_timeout_ends_on_error_and_stops_r() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "hang", "stderr": ["Warning: slow"]}));
    let r = fx.backend(free_port(), Duration::from_millis(1500), fx.discovery());
    let log = StatusLog::new();

    assert_eq!(start(&r, &log).await, Err(StartError::Reported));
    let error = last_status(&log).await;
    assert_eq!(error.phase, Phase::Error, "{error:?}");
    assert_eq!(
        error.message.as_deref(),
        Some("R Shiny server failed to start within 1.5 seconds.")
    );
    let stderr = detail(&error)["stderr"].as_str().expect("stderr as text");
    assert!(stderr.contains("Warning: slow"), "{stderr:?}");
    let pid = fx.run_number(1).await.pid;
    assert!(ends(pid).await, "{pid} is still alive");
}

#[tokio::test]
async fn quit_while_r_is_still_starting() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "hang"}));
    let r = Arc::new(fx.native_r(free_port()));
    let log = StatusLog::new();
    let starting = tokio::spawn({
        let (r, log) = (r.clone(), log.clone());
        async move { r.start(log).await }
    });

    assert!(wait_for_status(&log, LIMIT, is_starting_r).await);
    // R is running, not only about to start.
    let pid = fx.run_number(1).await.pid;
    let before = last_seq(&log).await;
    timeout(LIMIT, r.stop(&log)).await.expect("the stop ends");
    let result = timeout(LIMIT, starting)
        .await
        .expect("the start ends")
        .expect("the start task");
    assert_eq!(result, Err(StartError::Superseded));
    assert_eq!(
        statuses_after(&log, before).await,
        [
            Status::new(Phase::StoppingServer, "Stopping R server..."),
            Status::bare(Phase::AppExit),
        ]
    );
    assert!(ends(pid).await, "{pid} is still alive");
}

/// Tauri runs a start and a stop on different threads, so a quit can come
/// while the start is starting R. The stop must still find that R and return
/// only once it has ended: the app exits right after the stop, and an R
/// that leads its own process group would outlive it.
///
/// The hook holds the start just after R has started, until the stop returns
/// or `HOLD` has passed. A stop that cannot see that R returns at once, while
/// R runs. A single-thread runtime cannot show this: the start never yields
/// between starting R and making it the current R.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_while_r_is_being_started_waits_for_that_r() {
    let _serial = ONE_AT_A_TIME.lock().await;
    const HOLD: Duration = Duration::from_secs(1);
    let fx = Fixture::new(json!({"mode": "hang"}));
    let (started_tx, mut started_rx) = tokio::sync::mpsc::unbounded_channel();
    let (stopped_tx, stopped_rx) = std::sync::mpsc::channel::<()>();
    let stopped_rx = Mutex::new(stopped_rx);
    let r = fx.native_r(free_port()).with_r_started_hook(move |pid| {
        let _ = started_tx.send(pid);
        let stopped = stopped_rx.lock().expect("the stop's signal");
        let _ = stopped.recv_timeout(HOLD);
    });
    let r = Arc::new(r);
    let log = StatusLog::new();
    let starting = tokio::spawn({
        let (r, log) = (r.clone(), log.clone());
        async move { r.start(log).await }
    });

    let pid = timeout(LIMIT, started_rx.recv())
        .await
        .expect("R starts")
        .expect("the hook's pid");
    let before = last_seq(&log).await;
    timeout(LIMIT, r.stop(&log)).await.expect("the stop ends");
    let alive = pid_alive(pid);
    let _ = stopped_tx.send(());
    let result = timeout(LIMIT, starting)
        .await
        .expect("the start ends")
        .expect("the start task");

    assert!(!alive, "the stop returned while R ({pid}) ran");
    assert_eq!(result, Err(StartError::Superseded));
    assert_eq!(
        statuses_after(&log, before).await,
        [
            Status::new(Phase::StoppingServer, "Stopping R server..."),
            Status::bare(Phase::AppExit),
        ]
    );
}

#[tokio::test]
async fn stop_after_ready_ends_r() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let r = fx.native_r(free_port());
    let log = StatusLog::new();

    let port = start(&r, &log).await.expect("R starts");
    assert!(r.is_running());
    let pid = fx.run_number(1).await.pid;
    assert_eq!(r.current_pid(), Some(pid));
    timeout(LIMIT, r.stop(&log)).await.expect("the stop ends");

    let all = statuses(&log).await;
    assert_eq!(
        phases(&all[all.len() - 2..]),
        ["stopping_server", "app_exit"]
    );
    assert!(ends(pid).await, "{pid} is still alive");
    assert!(is_port_free(port));
    assert!(!r.is_running());
}

/// An R that ignores SIGTERM lives through the 500 ms grace period, so an
/// `app_exit` pushed before R ended would show while R still runs.
#[tokio::test]
async fn stop_pushes_app_exit_once_r_has_ended() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "ignore-term"}));
    let r = Arc::new(fx.native_r(free_port()));
    let log = StatusLog::new();

    start(&r, &log).await.expect("R starts");
    let pid = fx.run_number(1).await.pid;
    let stopping = tokio::spawn({
        let (r, log) = (r.clone(), log.clone());
        async move { r.stop(&log).await }
    });
    assert!(
        wait_for_status(&log, LIMIT, |s| s.phase == Phase::AppExit).await,
        "{:#?}",
        statuses(&log).await
    );
    assert!(!pid_alive(pid), "app_exit came while R ran");
    timeout(LIMIT, stopping)
        .await
        .expect("the stop ends")
        .expect("the stop task");
}

/// A quit whose stop outlasts its limit, here an R that ignores
/// SIGTERM, whose stop needs the 500 ms grace, exits by the deadline, and
/// R has ended.
#[tokio::test(flavor = "multi_thread")]
async fn a_quit_kills_an_r_that_ignores_the_stop() {
    let _serial = ONE_AT_A_TIME.lock().await;
    set_quiet_stderr(true);
    let fx = Fixture::new(json!({"mode": "ignore-term"}));
    let backend = Arc::new(Backend::NativeR(fx.native_r(free_port())));
    let log = StatusLog::new();
    let window = TestWindow::single(&log);
    let started = timeout(LIMIT, backend.start(Arc::clone(&log))).await;
    assert!(matches!(started, Ok(Ok(_))), "{started:?}");
    let pid = fx.run_number(1).await.pid;
    assert!(window.session.server_running());
    let shown = Arc::new(Notify::new());
    shown.notify_one();
    let parts = QuitParts {
        session: Arc::clone(&window.session),
        backend: Some(backend),
        suite: None,
        log,
        shutdown_timeout: Duration::from_millis(300),
        installing: false,
        rt: Handle::current(),
    };
    let exits = Exits::default();
    let began = Instant::now();

    let run = run_quit(parts, shown, exits.exit());

    assert!(run.is_some());
    let exited = exits.first(LIMIT).await.expect("the exit");
    assert!(exited - began < Duration::from_millis(1300));
    assert!(ends(pid).await, "{pid} is still alive");
}

#[tokio::test]
async fn a_newer_start_supersedes_the_old_one() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "hang"}));
    let r = Arc::new(fx.native_r(free_port()));
    let log = StatusLog::new();
    let first = tokio::spawn({
        let (r, log) = (r.clone(), log.clone());
        async move { r.start(log).await }
    });
    assert!(wait_for_status(&log, LIMIT, is_starting_r).await);
    // The first R has read its settings before they change.
    let old = fx.run_number(1).await.pid;
    fx.set(json!({"mode": "serve"}));

    let before = last_seq(&log).await;
    let second = start(&r, &log).await;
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
    assert!(pid_alive(new), "the second R is gone");
    assert_eq!(r.current_pid(), Some(new));
    r.stop(&log).await;
}

/// Resource Usage reads the R that became ready, and none before
/// that or from a stop, the next start or a crash on.
#[tokio::test]
async fn the_serving_pid_is_set_at_ready_and_cleared_by_stop() {
    const NONE: UsageTarget = UsageTarget::NotServing("R server");
    let _serial = ONE_AT_A_TIME.lock().await;
    set_quiet_stderr(true);
    let fx = Fixture::new(json!({"mode": "hang"}));
    let r = Arc::new(fx.native_r(free_port()));
    let log = StatusLog::new();
    let start_aside = || {
        let (r, log) = (Arc::clone(&r), Arc::clone(&log));
        tokio::spawn(async move { start(&r, &log).await })
    };
    let superseded = async |start: JoinHandle<Result<u16, StartError>>| {
        let result = start.await.expect("the start task");
        assert_eq!(result, Err(StartError::Superseded));
    };
    assert_eq!(r.usage_target(), NONE);

    let waiting = start_aside();
    let pid = fx.run_number(1).await.pid;
    assert!(wait_until(|| r.current_pid() == Some(pid), LIMIT).await);
    assert_eq!(r.usage_target(), NONE, "R is not ready yet");
    r.stop(&log).await;
    superseded(waiting).await;

    fx.set(json!({"mode": "serve"}));
    assert!(start(&r, &log).await.is_ok(), "{:#?}", statuses(&log).await);
    let pid = r.current_pid().expect("the current R");
    let serving = UsageTarget::Process {
        label: "R server",
        pid,
    };
    assert_eq!(r.usage_target(), serving);
    // The App window row leaves this R's tree out.
    assert!(started_pids().contains(&pid), "{:?}", started_pids());
    let reading = read_serving(|| r.usage_target()).await;
    assert!(
        matches!(&reading, ServerReading::Running { label: "R server", reading }
            if reading.memory_bytes > 0.0
                && reading.cpu_seconds.contains_key(&pid.to_string())),
        "{reading:?}"
    );
    timeout(LIMIT, r.stop(&log)).await.expect("the stop ends");
    assert_eq!(r.usage_target(), NONE);
    assert_eq!(
        read_server(serving).await,
        ServerReading::NotRunning("R server")
    );
    assert!(!started_pids().contains(&pid), "{:?}", started_pids());

    assert!(start(&r, &log).await.is_ok(), "{:#?}", statuses(&log).await);
    fx.set(json!({"mode": "hang"}));
    let waiting = start_aside();
    fx.run_number(4).await;
    assert_eq!(r.usage_target(), NONE, "the next R is not ready yet");
    r.stop(&log).await;
    superseded(waiting).await;

    fx.set(json!({"mode": "serve"}));
    assert!(start(&r, &log).await.is_ok(), "{:#?}", statuses(&log).await);
    kill(r.current_pid().expect("the current R"));
    assert!(
        wait_until(|| r.usage_target() == NONE, LIMIT).await,
        "{:?}",
        r.usage_target()
    );
    r.stop(&log).await;
}

#[tokio::test]
async fn a_start_while_r_serves_stops_the_old_r() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let r = fx.native_r(free_port());
    let log = StatusLog::new();

    assert!(start(&r, &log).await.is_ok(), "{:#?}", statuses(&log).await);
    let old = fx.run_number(1).await.pid;
    assert!(start(&r, &log).await.is_ok(), "{:#?}", statuses(&log).await);
    let new = fx.run_number(2).await.pid;
    assert!(ends(old).await, "{old} is still alive");
    assert!(pid_alive(new), "the second R is gone");
    assert_eq!(r.current_pid(), Some(new));
    r.stop(&log).await;
}

#[tokio::test]
async fn a_crash_after_ready_is_reported() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let r = fx.native_r(free_port());
    let log = StatusLog::new();

    start(&r, &log).await.expect("R starts");
    kill(fx.run_number(1).await.pid);
    assert!(
        wait_for_status(&log, Duration::from_secs(3), |s| s.phase
            == Phase::ServerCrashed)
        .await,
        "{:#?}",
        statuses(&log).await
    );
    assert!(!r.is_running());
}

/// The fake exits with code 0 once its lifetime has passed.
#[tokio::test]
async fn a_clean_exit_after_ready_is_reported_too() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve", "lifetime_ms": 6000}));
    let r = fx.native_r(free_port());
    let log = StatusLog::new();

    start(&r, &log).await.expect("R starts");
    let ended = |s: &Status| {
        s.phase == Phase::ServerCrashed
            && s.message.as_deref() == Some("R process exited unexpectedly (code 0)")
    };
    assert!(
        wait_for_status(&log, Duration::from_secs(15), ended).await,
        "{:#?}",
        statuses(&log).await
    );
    assert!(!r.is_running());
}

/// R that ends after the app page shows, here with code 0,
/// brings up the crash screen, which replays its `server_crashed`.
#[tokio::test]
async fn a_crash_after_ready_brings_up_the_crash_screen() {
    let _serial = ONE_AT_A_TIME.lock().await;
    set_quiet_stderr(true);
    let fx = Fixture::new(json!({"mode": "serve", "lifetime_ms": 6000}));
    let r = fx.native_r(free_port());
    let log = StatusLog::new();
    let window = TestWindow::single(&log);

    let port = start(&r, &log).await.expect("R starts");
    window.show_app(port);

    let shown = wait_for_shown(&window.shell, 1, Duration::from_secs(15)).await;
    let replay = log.next(None, LIMIT).await.items;
    assert_eq!(shown, [Shown::Page(LIFECYCLE_PAGE)]);
    assert_eq!(replay.len(), 1, "{replay:#?}");
    assert_eq!(replay[0].phase, Phase::ServerCrashed, "{replay:#?}");
}

#[tokio::test]
async fn retry_after_an_error_starts_cleanly() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"version": "4.3.3", "mode": "serve"}));
    let preferred = free_port();
    let backend = Backend::NativeR(fx.native_r(preferred));
    let log = StatusLog::new();

    let first = timeout(LIMIT, backend.start(log.clone())).await;
    assert_eq!(first, Ok(Err(StartError::Reported)));
    assert_eq!(last_status(&log).await.phase, Phase::Error);
    fx.set(json!({"version": "4.6.2", "mode": "serve"}));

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

#[tokio::test]
async fn retry_while_r_serves_stops_it_before_the_mark() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let backend = Backend::NativeR(fx.native_r(free_port()));
    let log = StatusLog::new();

    let first = timeout(LIMIT, backend.start(log.clone())).await;
    assert!(matches!(first, Ok(Ok(_))), "{first:?}");
    let old = fx.run_number(1).await.pid;
    // R's last line before the retry has been read.
    let listening = Status::new(Phase::StartingServer, "R server listening, loading app...");
    assert!(wait_for_status(&log, LIMIT, |s| *s == listening).await);
    let before = last_seq(&log).await;

    let result = timeout(LIMIT, backend::retry(&backend, log.clone(), || {}))
        .await
        .expect("the retry ends");
    assert!(result.is_ok(), "{result:?}");
    assert!(ends(old).await, "{old} is still alive");

    let replay = log.next(None, Duration::ZERO).await;
    // stopping_server and app_exit came before the mark, so the new page
    // never sees them.
    assert_eq!(replay.seq - replay.items.len() as u64, before + 2);
    assert_eq!(
        replay.items.first().map(|s| s.phase),
        Some(Phase::FindingRuntime)
    );
    assert!(
        replay
            .items
            .iter()
            .all(|s| s.phase != Phase::StoppingServer && s.phase != Phase::AppExit),
        "{:#?}",
        replay.items
    );
    backend.stop(&log).await;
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

/// Where `Rscript` sits in a downloaded R runtime on this system:
/// `portable-r-4.6.2/bin/<Rscript>`, or `bin/Rscript` on Linux, the only
/// form looked for there (runtimes:105-111).
fn downloaded_bin(install_path: &Path) -> PathBuf {
    if cfg!(target_os = "linux") {
        install_path.join("bin")
    } else {
        install_path.join("portable-r-4.6.2").join("bin")
    }
}

/// The `Rscript` a downloaded R runtime in `install_path` holds.
fn downloaded_rscript(install_path: &Path) -> PathBuf {
    downloaded_bin(install_path).join(format!("Rscript{}", std::env::consts::EXE_SUFFIX))
}

/// Puts a fake with these settings into `install_path` as a downloaded R
/// runtime holds it, and gives its path.
fn downloaded_r(install_path: &Path, cfg: Value) -> PathBuf {
    let bin = downloaded_bin(install_path);
    std::fs::create_dir_all(&bin).expect("the runtime's bin folder");
    fake_r(&bin, cfg)
}

/// A gzipped tarball of an R runtime holding a fake with these settings.
fn r_runtime_tarball(cfg: Value) -> Vec<u8> {
    let dir = TempDir::new().expect("a temporary folder");
    let root = dir.path().join("root");
    downloaded_r(&root, cfg);
    let out = dir.path().join("portable-r-4.6.2.tar.gz");
    tarball(&root, &out);
    std::fs::read(&out).expect("the tarball")
}

/// The R code of the fake's `shiny::runApp(` launch, if it ran one.
fn launch_line(lines: &[String]) -> Option<String> {
    lines
        .iter()
        .filter_map(|line| line.strip_prefix("code "))
        .find(|code| code.contains("shiny::runApp("))
        .map(str::to_owned)
}

/// Whether the fake whose log is `lines` started R's server code.
fn served(lines: &[String]) -> bool {
    lines.iter().any(|line| line.starts_with("run "))
}

/// `select_runtime` with this path.
fn select(path: &Path) -> LifecycleAction {
    LifecycleAction::SelectRuntime {
        runtime_path: Some(path.to_string_lossy().into_owned()),
    }
}

/// A backend that offers the picker, with these preset answers.
fn picker(fx: &Fixture, answers: Vec<LifecycleAction>) -> NativeR {
    fx.backend(free_port(), STARTUP, fx.no_path_discovery())
        .with_settings(Settings {
            prompt_runtime_version: true,
            ..Settings::default()
        })
        .with_prompts(Prompts::new(answers))
}

#[tokio::test]
async fn finds_a_bundled_r_whatever_the_strategy() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    fx.dependencies(shiny_and_bslib());
    // A package check would stop this start; a bundled R runs none.
    let bundled = fx.bundled_r(json!({"mode": "serve", "missing": ["bslib"]}));
    let discovery = RDiscovery {
        command: fx.missing_rscript().into_os_string(),
        ..fx.discovery()
    };
    let r = fx.backend(free_port(), STARTUP, discovery);
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    assert_eq!(
        all[..2],
        [
            Status::new(Phase::FindingRuntime, "Looking for R..."),
            Status::new(Phase::RuntimeFound, "Found bundled R"),
        ],
        "{all:#?}"
    );
    assert!(
        all.iter().all(|s| s.phase != Phase::CheckingPackages),
        "{all:#?}"
    );
    let lines = log_lines(bundled.parent().expect("the fake's folder"));
    let code = launch_line(&lines).expect("the launch code");
    let library = fx.bundled_library().to_string_lossy().replace('\\', "/");
    let prefix = format!(".libPaths(c(\"{library}\", .libPaths())); ");
    assert!(code.starts_with(&prefix), "{code}");
    let folders: Vec<&str> = lines
        .iter()
        .filter_map(|line| line.strip_prefix("cwd "))
        .collect();
    assert!(!folders.is_empty(), "{lines:?}");
    for folder in folders {
        assert!(same_folder(folder, &fx.app_folder()), "{folder}");
    }
    r.stop(&log).await;
}

/// A bundled R runs in the app's folder, so a home where that folder
/// cannot be made ends the start before R runs, naming the folder.
#[tokio::test]
async fn a_work_folder_that_cannot_be_made_fails_the_start() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let bundled = fx.bundled_r(json!({"mode": "serve"}));
    let home = fx.tmp.path().join("home-is-a-file");
    std::fs::write(&home, "").expect("a file where the home should be");
    let r = fx.native_r(free_port()).with_home(home.clone());
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    let folder = home.join(".shinytauri").join("apps").join("default");
    let prefix = format!("Could not create {}: ", folder.display());
    assert!(
        matches!(&started, Err(StartError::Failed(text)) if text.starts_with(&prefix)),
        "{started:?}"
    );
    let lines = log_lines(bundled.parent().expect("the fake's folder"));
    assert!(lines.is_empty(), "the bundled R ran: {lines:?}");
}

#[tokio::test]
async fn auto_download_uses_a_cached_runtime() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let server = serve(vec![status(200)]);
    let cached = downloaded_r(&fx.install_path(), json!({"mode": "serve"}));
    fx.runtime_manifest(manifest_json(
        "r",
        &server.url("/portable-r-4.6.2.tar.gz"),
        &tilde_runtime(R_RUNTIME),
        None,
    ));
    let r = fx
        .native_r(free_port())
        .with_settings(auto_download())
        .with_limits(local_limits());
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    assert_eq!(
        all[..2],
        [
            Status::new(Phase::FindingRuntime, "Looking for R..."),
            Status::new(
                Phase::RuntimeFound,
                format!("Found R: {}", cached.display())
            ),
        ],
        "{all:#?}"
    );
    assert!(
        all.iter().all(|s| s.phase != Phase::DownloadingRuntime),
        "{all:#?}"
    );
    assert_eq!(server.connections(), 0);
    let lines = log_lines(cached.parent().expect("the fake's folder"));
    assert!(served(&lines), "{lines:?}");
    for folder in lines.iter().filter_map(|line| line.strip_prefix("cwd ")) {
        assert!(same_folder(folder, &fx.app_folder()), "{folder}");
    }
    r.stop(&log).await;
}

#[tokio::test]
async fn auto_download_downloads_then_finds_r() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let archive = r_runtime_tarball(json!({"mode": "serve"}));
    let server = serve(vec![status(200), ok(&archive)]);
    fx.runtime_manifest(manifest_json(
        "r",
        &server.url("/portable-r-4.6.2.tar.gz"),
        &tilde_runtime(R_RUNTIME),
        Some(&sha256_hex(&archive)),
    ));
    let r = fx
        .native_r(free_port())
        .with_settings(auto_download())
        .with_limits(local_limits());
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    let found = all
        .iter()
        .position(|s| s.phase == Phase::RuntimeFound)
        .unwrap_or_else(|| panic!("no runtime_found: {all:#?}"));
    let sequence = &all[..=found];
    let downloading = |text: &str, percent: i64| {
        Status::new(Phase::DownloadingRuntime, text).with_percent(percent)
    };
    // The R sequence.
    assert_eq!(
        sequence[..3],
        [
            Status::new(Phase::FindingRuntime, "Looking for R..."),
            downloading("Downloading R runtime...", -1),
            downloading("[Runtime] Downloading R runtime...", -1),
        ],
        "{all:#?}"
    );
    let rscript = downloaded_rscript(&fx.install_path());
    let tail = sequence.len() - 4;
    assert_eq!(
        sequence[tail..],
        [
            downloading("[Runtime] Verifying download integrity...", -1),
            downloading("[Runtime] Extracting R runtime...", -1),
            downloading("[Runtime] R runtime ready", 100),
            Status::new(
                Phase::RuntimeFound,
                format!("Found R: {}", rscript.display())
            ),
        ],
        "{all:#?}"
    );
    // One status each time the whole percent changes, up to 100.
    let percents: Vec<i64> = sequence[3..tail]
        .iter()
        .map(|s| {
            let percent = s.percent.unwrap_or_else(|| panic!("no percent: {s:?}"));
            let text = format!("[Runtime] Downloading R runtime... {percent}%");
            assert_eq!(*s, downloading(&text, percent));
            percent
        })
        .collect();
    assert!(
        percents.windows(2).all(|pair| pair[0] < pair[1]),
        "{percents:?}"
    );
    assert_eq!(percents.last(), Some(&100), "{percents:?}");
    assert!(served(&log_lines(
        rscript.parent().expect("the fake's folder")
    )));
    r.stop(&log).await;
}

#[tokio::test]
async fn an_offline_first_launch_shows_one_error() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let url = format!("http://127.0.0.1:{}/portable-r-4.6.2.tar.gz", free_port());
    fx.runtime_manifest(manifest_json("r", &url, &tilde_runtime(R_RUNTIME), None));
    let r = fx
        .native_r(free_port())
        .with_settings(auto_download())
        .with_limits(local_limits());
    let log = StatusLog::new();

    assert_eq!(start(&r, &log).await, Err(StartError::Reported));
    assert_eq!(
        with_phase(&log, Phase::Error).await,
        [Status::new(
            Phase::Error,
            "This app needs to download R on first launch but no internet connection was \
             detected.\n\nPlease check your network connection and try again."
        )]
    );
    assert_eq!(
        last_status(&log).await.phase,
        Phase::Error,
        "{:#?}",
        statuses(&log).await
    );
    assert!(fx.log().is_empty(), "the PATH R ran: {:?}", fx.log());
}

#[tokio::test]
async fn an_http_manifest_is_refused_before_the_online_check() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let server = serve(vec![status(200)]);
    let url = server.url("/r.tar.gz");
    fx.runtime_manifest(manifest_json("r", &url, &tilde_runtime(R_RUNTIME), None));
    // Plain HTTP is not allowed.
    let r = fx.native_r(free_port()).with_settings(auto_download());
    let log = StatusLog::new();

    assert_eq!(start(&r, &log).await, Err(StartError::Reported));
    let reason = format!("Refusing to download over plain HTTP: {url}");
    assert_eq!(
        last_status(&log).await,
        Status::new(
            Phase::Error,
            format!("Failed to set up R runtime: {reason}")
        )
        .with_detail(json!({"stderr": reason}))
    );
    assert_eq!(server.connections(), 0);
}

#[tokio::test]
async fn a_failed_download_never_falls_back() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let server = serve(vec![status(200), status(404)]);
    fx.runtime_manifest(manifest_json(
        "r",
        &server.url("/portable-r-4.6.2.tar.gz"),
        &tilde_runtime(R_RUNTIME),
        None,
    ));
    let r = fx
        .native_r(free_port())
        .with_settings(auto_download())
        .with_limits(local_limits());
    let log = StatusLog::new();

    assert_eq!(start(&r, &log).await, Err(StartError::Reported));
    assert_eq!(
        last_status(&log).await,
        Status::new(
            Phase::Error,
            "Failed to set up R runtime: Download failed with status 404"
        )
        .with_detail(json!({"stderr": "Download failed with status 404"}))
    );
    assert!(
        !fx.bin.join("fake-r.log").exists(),
        "the PATH R ran: {:?}",
        fx.log()
    );
    assert!(part_siblings(&fx.install_path()).is_empty());
}

#[tokio::test]
async fn an_invalid_manifest_fails_the_start() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    fx.runtime_manifest(manifest_json(
        "python",
        "https://example.invalid/python.tar.gz",
        &tilde_runtime(R_RUNTIME),
        None,
    ));
    let r = fx.native_r(free_port()).with_settings(auto_download());
    let log = StatusLog::new();

    assert_eq!(start(&r, &log).await, Err(StartError::Reported));
    let reason = "runtime-manifest.json is for language \"python\", not \"r\"";
    assert_eq!(
        last_status(&log).await,
        Status::new(
            Phase::Error,
            format!("Failed to set up R runtime: {reason}")
        )
        .with_detail(json!({"stderr": reason}))
    );
    assert!(fx.log().is_empty(), "the PATH R ran: {:?}", fx.log());
}

#[tokio::test]
async fn without_a_manifest_auto_download_uses_the_system_r() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let r = fx.native_r(free_port()).with_settings(auto_download());
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    assert_eq!(
        all[..3],
        [
            Status::new(Phase::FindingRuntime, "Looking for R..."),
            Status::new(
                Phase::RuntimeFound,
                format!("Found R: {}", fx.rscript.display())
            ),
            starting_r(),
        ],
        "{all:#?}"
    );
    r.stop(&log).await;
}

/// The stop comes once the server has the file request, not at the first
/// `downloading_runtime`, which comes before it.
#[tokio::test]
async fn a_stop_during_the_download_cleans_up() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let server = serve(vec![status(200), Reply::Hold]);
    fx.runtime_manifest(manifest_json(
        "r",
        &server.url("/portable-r-4.6.2.tar.gz"),
        &tilde_runtime(R_RUNTIME),
        None,
    ));
    let settings = auto_download();
    let shutdown = settings.shutdown_timeout;
    let r = Arc::new(
        fx.native_r(free_port())
            .with_settings(settings)
            .with_limits(local_limits()),
    );
    let log = StatusLog::new();
    let starting = tokio::spawn({
        let (r, log) = (r.clone(), log.clone());
        async move { r.start(log).await }
    });
    assert!(
        wait_until(|| server.requests().len() >= 2, LIMIT).await,
        "{:#?}",
        statuses(&log).await
    );

    let before = last_seq(&log).await;
    let began = Instant::now();
    timeout(LIMIT, r.stop(&log)).await.expect("the stop ends");
    let took = began.elapsed();
    let result = timeout(LIMIT, starting)
        .await
        .expect("the start ends")
        .expect("the start task");

    assert_eq!(result, Err(StartError::Superseded));
    assert!(took < shutdown, "the stop took {took:?}");
    assert_eq!(
        statuses_after(&log, before).await,
        [
            Status::new(Phase::StoppingServer, "Stopping R server..."),
            Status::bare(Phase::AppExit),
        ]
    );
    assert!(with_phase(&log, Phase::Error).await.is_empty());
    assert_eq!(part_siblings(&fx.install_path()), Vec::<PathBuf>::new());
}

/// The second start comes once the server has the first start's file
/// request, so the replies go to the connections in this order.
#[tokio::test]
async fn a_newer_start_during_the_download_cleans_up() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let archive = r_runtime_tarball(json!({"mode": "serve"}));
    let server = serve(vec![status(200), Reply::Hold, status(200), ok(&archive)]);
    fx.runtime_manifest(manifest_json(
        "r",
        &server.url("/portable-r-4.6.2.tar.gz"),
        &tilde_runtime(R_RUNTIME),
        None,
    ));
    let r = Arc::new(
        fx.native_r(free_port())
            .with_settings(auto_download())
            .with_limits(local_limits()),
    );
    let log = StatusLog::new();
    let first = tokio::spawn({
        let (r, log) = (r.clone(), log.clone());
        async move { r.start(log).await }
    });
    assert!(
        wait_until(|| server.requests().len() >= 2, LIMIT).await,
        "{:#?}",
        statuses(&log).await
    );

    let before = last_seq(&log).await;
    let second = start(&r, &log).await;
    let after = statuses_after(&log, before).await;
    assert!(second.is_ok(), "{second:?}: {after:#?}");
    let result = timeout(LIMIT, first)
        .await
        .expect("the first start ends")
        .expect("the start task");

    assert_eq!(result, Err(StartError::Superseded));
    assert!(with_phase(&log, Phase::Error).await.is_empty());
    let rscript = downloaded_rscript(&fx.install_path());
    let found = Status::new(
        Phase::RuntimeFound,
        format!("Found R: {}", rscript.display()),
    );
    assert!(after.contains(&found), "{after:#?}");
    assert!(r.is_running());
    assert!(served(&log_lines(
        rscript.parent().expect("the fake's folder")
    )));
    assert_eq!(part_siblings(&fx.install_path()), Vec::<PathBuf>::new());
    r.stop(&log).await;
}

#[tokio::test]
async fn a_saved_runtime_path_is_used() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let saved_bin = fx.tmp.path().join("saved");
    std::fs::create_dir_all(&saved_bin).expect("the saved R's folder");
    let saved = fake_r(&saved_bin, json!({"mode": "serve"}));
    fx.save_prefs(json!({"runtime_path": saved.to_string_lossy()}));
    let r = fx.native_r(free_port());
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    assert_eq!(
        all[..3],
        [
            Status::new(Phase::FindingRuntime, "Looking for R..."),
            Status::new(
                Phase::RuntimeFound,
                format!("Found R: {}", fx.rscript.display())
            ),
            Status::new(
                Phase::RuntimeFound,
                format!("Using saved R: {}", saved.display())
            ),
        ],
        "{all:#?}"
    );
    assert!(served(&log_lines(&saved_bin)));
    assert!(fx.runs().is_empty(), "the PATH R served: {:?}", fx.log());
    r.stop(&log).await;
}

#[tokio::test]
async fn a_stale_saved_path_is_ignored() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let gone = fx.tmp.path().join("gone").join("Rscript");
    let prefs = json!({"runtime_path": gone.to_string_lossy()});
    fx.save_prefs(prefs.clone());
    let r = fx.native_r(free_port());
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    fx.run_number(1).await;
    let saved = |s: &Status| {
        s.message
            .as_deref()
            .is_some_and(|m| m.starts_with("Using saved R"))
    };
    assert!(!all.iter().any(saved), "{all:#?}");
    assert_eq!(fx.prefs(), prefs);
    r.stop(&log).await;
}

#[tokio::test]
async fn a_saved_path_never_replaces_a_bundled_runtime() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let bundled = fx.bundled_r(json!({"mode": "serve"}));
    fx.save_prefs(json!({"runtime_path": fx.rscript.to_string_lossy()}));
    let r = fx.native_r(free_port());
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    assert_eq!(
        all[1],
        Status::new(Phase::RuntimeFound, "Found bundled R"),
        "{all:#?}"
    );
    let saved = |s: &Status| {
        s.message
            .as_deref()
            .is_some_and(|m| m.starts_with("Using saved R"))
    };
    assert!(!all.iter().any(saved), "{all:#?}");
    assert!(served(&log_lines(
        bundled.parent().expect("the fake's folder")
    )));
    assert!(fx.log().is_empty(), "the saved R ran: {:?}", fx.log());
    r.stop(&log).await;
}

#[tokio::test]
async fn the_picker_offers_common_locations_newest_first() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let p45 = fx.common_install("4.5", json!({"mode": "serve"}));
    let p46 = fx.common_install("4.6", json!({"mode": "serve"}));
    let r = picker(&fx, vec![select(&p45)]);
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    let offered = all
        .iter()
        .position(|s| s.phase == Phase::RuntimeVersionsFound)
        .unwrap_or_else(|| panic!("no picker: {all:#?}"));
    assert_eq!(
        all[offered].message.as_deref(),
        Some("Found 2 R installations")
    );
    assert_eq!(
        detail(&all[offered])["versions"],
        json!([
            {"version": "4.6", "path": p46.to_string_lossy()},
            {"version": "4.5", "path": p45.to_string_lossy()},
        ])
    );
    assert_eq!(
        all[offered + 1],
        Status::new(
            Phase::RuntimeFound,
            format!("Selected R: {}", p45.display())
        ),
        "{all:#?}"
    );
    assert_eq!(fx.prefs(), json!({"runtime_path": p45.to_string_lossy()}));
    assert!(served(&log_lines(p45.parent().expect("4.5's folder"))));
    assert!(!served(&log_lines(p46.parent().expect("4.6's folder"))));
    r.stop(&log).await;
}

#[tokio::test]
async fn an_unoffered_path_is_ignored_and_the_picker_waits() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    fx.common_install("4.5", json!({"mode": "serve"}));
    let p46 = fx.common_install("4.6", json!({"mode": "serve"}));
    let r = Arc::new(picker(&fx, Vec::new()));
    let log = StatusLog::new();
    let starting = tokio::spawn({
        let (r, log) = (r.clone(), log.clone());
        async move { r.start(log).await }
    });
    let waiting = || {
        r.pending()
            .is_some_and(|(kind, _)| kind == PromptKind::Runtime)
    };
    assert!(
        wait_until(waiting, LIMIT).await,
        "{:#?}",
        statuses(&log).await
    );

    assert_eq!(
        r.answer(select(Path::new("/etc/x")), Source::Page),
        Delivery::Delivered
    );
    assert!(
        wait_until(waiting, LIMIT).await,
        "{:#?}",
        statuses(&log).await
    );
    assert_eq!(fx.prefs(), Value::Null);
    assert_eq!(r.answer(select(&p46), Source::Page), Delivery::Delivered);
    let result = timeout(LIMIT, starting)
        .await
        .expect("the start ends")
        .expect("the start task");

    let all = statuses(&log).await;
    assert!(result.is_ok(), "{result:?}: {all:#?}");
    let selected = Status::new(
        Phase::RuntimeFound,
        format!("Selected R: {}", p46.display()),
    );
    assert!(all.contains(&selected), "{all:#?}");
    assert_eq!(with_phase(&log, Phase::RuntimeVersionsFound).await.len(), 1);
    assert_eq!(fx.prefs(), json!({"runtime_path": p46.to_string_lossy()}));
    r.stop(&log).await;
}

#[tokio::test]
async fn a_refused_preset_answer_ends_the_start() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let p45 = fx.common_install("4.5", json!({"mode": "serve"}));
    let p46 = fx.common_install("4.6", json!({"mode": "serve"}));
    let r = picker(&fx, vec![LifecycleAction::SkipInstall]);
    let log = StatusLog::new();

    assert_eq!(start(&r, &log).await, Err(StartError::Reported));
    assert_eq!(
        last_status(&log).await,
        Status::new(
            Phase::Error,
            "SHINYTAURI_ANSWERS: the answer {\"type\":\"skip_install\"} does not fit \
             runtime_versions_found"
        )
    );
    assert_eq!(fx.prefs(), Value::Null);
    for rscript in [p45, p46] {
        let lines = log_lines(rscript.parent().expect("the fake's folder"));
        assert!(!served(&lines), "{lines:?}");
    }
}

/// "a path the picker did not offer" ends the start.
#[tokio::test]
async fn a_preset_path_that_was_not_offered_ends_the_start() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    fx.common_install("4.5", json!({"mode": "serve"}));
    fx.common_install("4.6", json!({"mode": "serve"}));
    let r = picker(&fx, vec![select(Path::new("/etc/x"))]);
    let log = StatusLog::new();

    assert_eq!(start(&r, &log).await, Err(StartError::Reported));
    assert_eq!(
        last_status(&log).await,
        Status::new(
            Phase::Error,
            "SHINYTAURI_ANSWERS: the answer {\"type\":\"select_runtime\",\"runtimePath\":\"/etc/x\"} \
             does not fit runtime_versions_found"
        )
    );
    assert_eq!(fx.prefs(), Value::Null);
}

#[tokio::test]
async fn one_candidate_shows_no_picker() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let p46 = fx.common_install("4.6", json!({"mode": "serve"}));
    let r = picker(&fx, Vec::new());
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    assert!(
        all.iter().all(|s| s.phase != Phase::RuntimeVersionsFound),
        "{all:#?}"
    );
    assert_eq!(r.pending(), None);
    assert!(served(&log_lines(p46.parent().expect("4.6's folder"))));
    r.stop(&log).await;
}

#[tokio::test]
async fn the_version_check_uses_the_selected_runtime() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let p45 = fx.common_install("4.5", json!({"version": "4.3.3", "mode": "serve"}));
    fx.common_install("4.6", json!({"mode": "serve"}));
    let r = picker(&fx, vec![select(&p45)]);
    let log = StatusLog::new();

    assert_eq!(start(&r, &log).await, Err(StartError::Reported));
    assert_eq!(
        last_status(&log).await,
        Status::new(Phase::Error, too_old_message("4.3.3"))
            .with_detail(json!({"found": "4.3.3", "required": "4.4.0"}))
    );
}

// The package step. It replaces the report of missing packages.

/// The one repository of these tests' dependency files.
const CRAN: &str = "https://cloud.r-project.org";

/// Bioconductor's `config.yaml` as saved for `tests/bioc.rs`: release 3.24
/// and out-of-date 3.23 for R 4.6, devel 3.25 for R 4.7.
const BIOC_CONFIG: &str = include_str!("fixtures/bioc-config.yaml");

/// A `dependencies.json` that lists `packages`, from CRAN.
fn needs(packages: &[&str]) -> Value {
    json!({
        "schema_version": "2",
        "language": "r",
        "packages": packages,
        "repos": [CRAN]
    })
}

/// shiny and rematch, from CRAN, with this `bioconductor` member.
fn with_bioconductor(bioconductor: Value) -> Value {
    let mut manifest = needs(&["shiny", "rematch"]);
    manifest["bioconductor"] = bioconductor;
    manifest
}

/// `bioconductor` per user, whose saved releases make 3.23 the release for
/// R 4.6, so a choice from them differs from one from `BIOC_CONFIG`.
fn per_user() -> Value {
    json!({
        "per_user": true,
        "releases": [{"release": "3.23", "r_version": "4.6", "status": "release"}]
    })
}

/// `bioconductor` per user, whose saved releases make 3.24 the release for
/// R 4.6, as `BIOC_CONFIG` does, so the prompt's pick and the install's
/// agree.
fn per_user_3_24() -> Value {
    json!({
        "per_user": true,
        "releases": [{"release": "3.24", "r_version": "4.6", "status": "release"}]
    })
}

/// `bioconductor` per user with this `release_at_build` and no releases.
fn built_with(release: &str) -> Value {
    json!({"per_user": true, "release_at_build": release, "releases": []})
}

/// The default limits, with Bioconductor's `config.yaml` fetched from
/// `server` over plain HTTP.
fn bioc_limits(server: &common::http::Server) -> Limits {
    Limits {
        bioc_url: server.url("/config.yaml"),
        ..local_limits()
    }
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

/// The install of `package` into `lib`, as given, from CRAN and the three
/// repositories of Bioconductor `release`.
fn from_bioc(package: &str, lib: Option<&Path>, release: &str) -> Installed {
    Installed {
        package: package.to_owned(),
        lib: lib.map(as_given),
        repos: Some(bioc_repos(release, &[CRAN.to_owned()])),
    }
}

/// The install of rematch into `lib`, from CRAN and the three repositories
/// of Bioconductor `release`.
fn rematch_from_bioc(lib: Option<&Path>, release: &str) -> Installed {
    from_bioc("rematch", lib, release)
}

/// The install of BiocVersion into `lib`, from CRAN and the three
/// repositories of Bioconductor `release`.
fn biocversion_from_bioc(lib: Option<&Path>, release: &str) -> Installed {
    from_bioc("BiocVersion", lib, release)
}

/// `Choosing the Bioconductor release for R 4.6...`
fn choosing_for_4_6() -> Status {
    Status::new(
        Phase::CheckingPackages,
        "Choosing the Bioconductor release for R 4.6...",
    )
}

/// Whether a status is the Bioconductor chooser's.
fn is_choosing(status: &Status) -> bool {
    status
        .message
        .as_deref()
        .is_some_and(|m| m.starts_with("Choosing the Bioconductor release"))
}

/// The code of `launch_line`, which must put `folder` in front of R's
/// libraries, as `r_path_literal` writes it.
fn assert_launches_with(lines: &[String], folder: &Path) {
    let code = launch_line(lines).expect("the launch code");
    let prefix = format!(
        ".libPaths(c({}, .libPaths())); ",
        r_path_literal(&folder.to_string_lossy())
    );
    assert!(code.starts_with(&prefix), "{code}");
}

#[tokio::test]
async fn missing_packages_install_without_a_prompt() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"]}));
    fx.dependencies(needs(&["shiny", "rematch"]));
    let r = fx.native_r(free_port());
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    assert_eq!(
        with_phase(&log, Phase::InstallingPackages).await,
        [
            Status::new(Phase::InstallingPackages, "Installing rematch...")
                .with_detail(json!({"index": 0, "total": 1}))
        ]
    );
    assert!(
        with_phase(&log, Phase::AwaitingInstallConfirmation)
            .await
            .is_empty()
    );
    assert_eq!(fx.logged("install "), ["rematch .libPaths()[1L]"]);
    assert!(served(&fx.log()), "{:?}", fx.log());
    r.stop(&log).await;
}

/// The choice is saved before the install starts: the first start's install
/// waits at the fake's gate while the preferences are read, then a stop ends
/// the start and leaves R installing. With the preferences gone, the second
/// start asks again; its install into the folder waits on the library's queue
/// until the first R has finished, which the test lets happen only once the
/// second start has asked; then it installs into the folder and launches with
/// it.
#[tokio::test]
async fn the_prompt_waits_and_install_uses_the_choice() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"], "install": "gate"}));
    fx.dependencies(needs(&["shiny", "rematch"]));
    let release = Release::new(&fx.bin, &["rematch"]);
    let app_local = install(Some("app-local"));
    let r = Arc::new(fx.answered(prompting(), vec![app_local.clone(), app_local]));
    let log = StatusLog::new();
    let first = tokio::spawn({
        let (r, log) = (r.clone(), log.clone());
        async move { r.start(log).await }
    });
    let folder = fx.app_local();
    let into_folder = format!("rematch {}", as_given(&folder));
    assert!(
        wait_until(|| fx.logged("install ").contains(&into_folder), LIMIT).await,
        "{:?}",
        fx.log()
    );

    let asked = Status::new(
        Phase::AwaitingInstallConfirmation,
        "1 package needs to be installed",
    )
    .with_detail(json!({
        "missing": ["rematch"],
        "maybe": [],
        "all": ["shiny", "rematch"],
        "system_deps": []
    }));
    assert_eq!(
        with_phase(&log, Phase::AwaitingInstallConfirmation).await,
        std::slice::from_ref(&asked)
    );
    assert_eq!(fx.prefs(), json!({"lib_path": "app-local"}));
    assert!(folder.is_dir());
    timeout(LIMIT, r.stop(&log)).await.expect("the stop ends");
    let result = timeout(LIMIT, first)
        .await
        .expect("the first start ends")
        .expect("the start task");
    assert_eq!(result, Err(StartError::Superseded));

    std::fs::remove_file(fx.prefs_path()).expect("remove preferences.json");
    fx.set(json!({"missing": ["rematch"]}));
    let releasing = tokio::spawn({
        let log = log.clone();
        async move {
            // Released earlier, the first R would install rematch before the
            // second check, which would then find nothing missing.
            let deadline = Instant::now() + LIMIT;
            while with_phase(&log, Phase::AwaitingInstallConfirmation)
                .await
                .len()
                < 2
                && Instant::now() < deadline
            {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            release.release("rematch");
        }
    });
    let started = start(&r, &log).await;
    timeout(LIMIT, releasing)
        .await
        .expect("the release ends")
        .expect("the release task");
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert_eq!(
        with_phase(&log, Phase::AwaitingInstallConfirmation).await,
        [asked.clone(), asked]
    );
    assert_eq!(fx.prefs(), json!({"lib_path": "app-local"}));
    assert_eq!(fx.logged("install "), [into_folder.clone(), into_folder]);
    assert_launches_with(&fx.log(), &folder);
    r.stop(&log).await;
}

#[tokio::test]
async fn a_saved_library_skips_the_prompt() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"]}));
    fx.dependencies(needs(&["shiny", "rematch"]));
    fx.save_prefs(json!({"lib_path": "app-local"}));
    // A prompt would take this Skip and install nothing.
    let r = fx.answered(prompting(), vec![LifecycleAction::SkipInstall]);
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    assert!(
        with_phase(&log, Phase::AwaitingInstallConfirmation)
            .await
            .is_empty()
    );
    let folder = fx.app_local();
    assert_eq!(
        fx.logged("install "),
        [format!("rematch {}", as_given(&folder))]
    );
    assert_launches_with(&fx.log(), &folder);
    r.stop(&log).await;
}

#[tokio::test]
async fn a_saved_library_folder_that_was_deleted_is_made_again() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"]}));
    fx.dependencies(needs(&["shiny", "rematch"]));
    fx.save_prefs(json!({"lib_path": "app-local"}));
    let folder = fx.app_local();
    assert!(!folder.exists());
    let r = fx.native_r(free_port());
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert!(folder.is_dir());
    assert_eq!(
        fx.logged("install "),
        [format!("rematch {}", as_given(&folder))]
    );
    r.stop(&log).await;
}

#[tokio::test]
async fn an_empty_lib_path_answer_saves_system() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"]}));
    fx.dependencies(needs(&["shiny", "rematch"]));
    let r = fx.answered(prompting(), vec![install(None)]);
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert_eq!(fx.prefs(), json!({"lib_path": "system"}));
    assert_eq!(fx.logged("install "), ["rematch .libPaths()[1L]"]);
    r.stop(&log).await;
}

#[tokio::test]
async fn the_check_sees_the_saved_library() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": []}));
    fx.dependencies(needs(&["shiny", "rematch"]));
    fx.save_prefs(json!({"lib_path": "app-local"}));
    let r = fx.native_r(free_port());
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    let checks = fx.checks();
    assert_eq!(checks.len(), 1, "{checks:?}");
    assert_eq!(checks[0].1, Some(as_given(&fx.app_local())), "{checks:?}");
    assert!(fx.logged("install ").is_empty());
    r.stop(&log).await;
}

/// An `app-local` app's package check, and its BiocVersion probe (its
/// `repos` hold a Bioconductor address, so the probe runs), get the
/// library as the argument after their code, the folder as given, with no
/// `\` made `/`, and neither code holds it.
#[tokio::test]
async fn the_check_and_the_probe_get_the_library_as_an_argument() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"]}));
    let mut manifest = needs(&["shiny", "rematch"]);
    manifest["repos"] = json!(cran_and_bioc_3_24());
    fx.dependencies(manifest);
    let server = serve(vec![status(404)]);
    let settings = Settings {
        lib_path: Some("app-local".to_owned()),
        ..Settings::default()
    };
    let r = fx
        .native_r(free_port())
        .with_settings(settings)
        .with_limits(bioc_limits(&server));
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    let folder = fx.app_local();
    assert_eq!(fx.logged("check-lib "), [as_given(&folder)]);
    assert_eq!(fx.logged("biocversion-lib "), [as_given(&folder)]);
    let codes = [fx.logged("check "), fx.logged("biocversion ")].concat();
    assert_eq!(codes.len(), 2, "{codes:?}");
    for text in [as_given(&folder), as_given(&folder).replace('\\', "/")] {
        assert!(codes.iter().all(|code| !code.contains(&text)), "{codes:?}");
    }
    assert_eq!(server.connections(), 0);
    r.stop(&log).await;
}

#[tokio::test]
async fn skip_goes_on_without_installing_or_saving() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"]}));
    fx.dependencies(needs(&["shiny", "rematch"]));
    let r = fx.answered(prompting(), vec![LifecycleAction::SkipInstall]);
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    assert_eq!(
        with_phase(&log, Phase::AwaitingInstallConfirmation)
            .await
            .len(),
        1
    );
    assert!(with_phase(&log, Phase::InstallingPackages).await.is_empty());
    assert!(fx.logged("install ").is_empty());
    assert_eq!(fx.prefs(), Value::Null);
    assert!(served(&fx.log()));
    r.stop(&log).await;
}

/// A check that fails counts every package, by its cleaned name.
#[tokio::test]
async fn a_failed_check_counts_every_package() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"check": "fail"}));
    fx.dependencies(needs(&["shiny", "bs;lib"]));
    let r = fx.native_r(free_port());
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert_eq!(
        fx.logged("install "),
        ["shiny .libPaths()[1L]", "bslib .libPaths()[1L]"]
    );
    r.stop(&log).await;
}

/// A line a profile prints is never taken for a package.
#[tokio::test]
async fn a_profile_line_on_stdout_is_not_a_package() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"check_preamble": ["Welcome to R!"], "missing": []}));
    fx.dependencies(needs(&["shiny", "rematch"]));
    let r = fx.native_r(free_port());
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert!(fx.logged("install ").is_empty(), "{:?}", fx.log());
    assert!(with_phase(&log, Phase::InstallingPackages).await.is_empty());
    r.stop(&log).await;
}

/// The `install_error` that ends a start whose one missing package, rematch,
/// fails to install as the fake's `cfg` says, under `limits`.
async fn failed_install(mut cfg: Value, limits: Limits) -> Status {
    cfg["missing"] = json!(["rematch"]);
    let fx = Fixture::new(cfg);
    fx.dependencies(needs(&["rematch"]));
    let r = fx.native_r(free_port()).with_limits(limits);
    let log = StatusLog::new();

    assert_eq!(start(&r, &log).await, Err(StartError::Reported));
    assert!(fx.runs().is_empty(), "R was started: {:?}", fx.log());
    let error = last_status(&log).await;
    assert_eq!(error.phase, Phase::InstallError, "{error:?}");
    error
}

/// R's last 15 lines that are not blank, in the message after its first
/// line, and nothing in the details box. The time limit is named as it was
/// in force.
#[tokio::test]
async fn install_failures_carry_rs_last_lines() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let lines: Vec<String> = (1..=20)
        .flat_map(|n| [format!("line {n:02}"), ["", "  "][n % 2].to_owned()])
        .collect();
    let error = failed_install(
        json!({"install": "fail", "install_lines": lines, "install_stream": "stderr"}),
        Limits::default(),
    )
    .await;
    let last: Vec<String> = (6..=20).map(|n| format!("line {n:02}")).collect();
    assert_eq!(
        error,
        Status::new(
            Phase::InstallError,
            format!("Failed to install rematch:\n{}", last.join("\n"))
        )
    );

    let error = failed_install(json!({"install": "absent"}), Limits::default()).await;
    assert_eq!(
        error,
        Status::new(
            Phase::InstallError,
            "Failed to install rematch:\nPackages that did not install: rematch"
        )
    );

    if cfg!(unix) {
        let error = failed_install(json!({"install": "signal"}), Limits::default()).await;
        assert_eq!(
            error,
            Status::new(
                Phase::InstallError,
                "Failed to install rematch:\nR was stopped by SIGKILL."
            )
        );
    }

    let short = Limits {
        r_install: Duration::from_secs(1),
        ..Limits::default()
    };
    let error = failed_install(json!({"install": "hang"}), short).await;
    assert_eq!(
        error,
        Status::new(
            Phase::InstallError,
            "The install of rematch did not finish within 1 second."
        )
    );
}

/// A download meter that redraws its line with `\r` comes
/// as one line per step, and R's own error lines still end the message,
/// which holds at most 15 lines after its first.
#[tokio::test]
async fn a_progress_meter_does_not_hide_the_error() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let meter = (0..100)
        .map(|n| format!("{n}%"))
        .collect::<Vec<_>>()
        .join("\r");
    let error_lines = [
        "Error: package 'rematch' is not available",
        "Packages that did not install: rematch",
    ];
    // One pipe, as R writes all three to stderr.
    let error = failed_install(
        json!({
            "install": "fail",
            "install_lines": [meter, error_lines[0], error_lines[1]],
            "install_stream": "stderr",
        }),
        Limits::default(),
    )
    .await;
    let message = error.message.as_deref().expect("a message");
    let lines: Vec<&str> = message.split('\n').collect();
    assert_eq!(lines.len(), 16, "{message:?}");
    assert_eq!(lines[0], "Failed to install rematch:");
    assert_eq!(lines[14..], error_lines, "{message:?}");
    assert_eq!(error.detail, None);
}

#[tokio::test]
async fn stops_at_the_first_failure() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["a", "b"], "install": "fail"}));
    fx.dependencies(needs(&["a", "b"]));
    let r = fx.native_r(free_port());
    let log = StatusLog::new();

    assert_eq!(start(&r, &log).await, Err(StartError::Reported));
    assert_eq!(fx.logged("install "), ["a .libPaths()[1L]"]);
    let message = last_status(&log).await.message.unwrap_or_default();
    assert!(message.starts_with("Failed to install a:\n"), "{message:?}");
}

#[tokio::test]
async fn a_refused_custom_path_saves_nothing() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"]}));
    fx.dependencies(needs(&["shiny", "rematch"]));
    let r = fx.answered(prompting(), vec![install(Some("relative/lib"))]);
    let log = StatusLog::new();

    assert_eq!(start(&r, &log).await, Err(StartError::Reported));
    assert_eq!(
        last_status(&log).await,
        Status::new(
            Phase::InstallError,
            "The custom library folder must be a full path: relative/lib"
        )
    );
    assert_eq!(fx.prefs(), Value::Null);
    assert!(fx.logged("install ").is_empty());
}

/// The answered folder reaches the installer and the launch
/// as it is.
async fn installs_into_a_custom_library(folder: &Path) {
    let fx = Fixture::new(json!({"missing": ["rematch"]}));
    fx.dependencies(needs(&["shiny", "rematch"]));
    let text = folder.to_string_lossy().into_owned();
    let r = fx.answered(prompting(), vec![install(Some(&text))]);
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert!(folder.is_dir());
    assert_eq!(fx.prefs(), json!({"lib_path": text}));
    assert_eq!(
        fx.logged("install "),
        [format!("rematch {}", as_given(folder))]
    );
    assert_launches_with(&fx.log(), folder);
    r.stop(&log).await;
}

#[cfg(unix)]
#[tokio::test]
async fn installs_into_a_custom_library_with_spaces_and_quotes() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let tmp = TempDir::new().expect("a temporary folder");
    let folder = tmp.path().join("Zoë O'Brien").join("R libs \"2026\"");
    installs_into_a_custom_library(&folder).await;
}

/// Windows file names cannot hold `"`; the unit test
/// `strings_keep_their_backslashes_and_quotes` keeps it covered.
#[cfg(windows)]
#[tokio::test]
async fn installs_into_a_custom_library_with_spaces_and_an_apostrophe() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let tmp = TempDir::new().expect("a temporary folder");
    let folder = tmp.path().join("Zoë O'Brien").join("R libs 2026");
    installs_into_a_custom_library(&folder).await;
}

#[tokio::test]
async fn the_choice_is_kept_when_the_install_fails() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"], "install": "fail"}));
    fx.dependencies(needs(&["shiny", "rematch"]));
    // A second prompt would take the Skip, and the second start would show it.
    let answers = vec![install(Some("app-local")), LifecycleAction::SkipInstall];
    let r = fx.answered(prompting(), answers);
    let log = StatusLog::new();

    assert_eq!(start(&r, &log).await, Err(StartError::Reported));
    assert_eq!(fx.prefs(), json!({"lib_path": "app-local"}));
    let before = last_seq(&log).await;
    assert_eq!(start(&r, &log).await, Err(StartError::Reported));
    let second = statuses_after(&log, before).await;
    assert!(
        second
            .iter()
            .all(|s| s.phase != Phase::AwaitingInstallConfirmation),
        "{second:#?}"
    );
    assert_eq!(fx.prefs(), json!({"lib_path": "app-local"}));
    let into_folder = format!("rematch {}", as_given(&fx.app_local()));
    assert_eq!(fx.logged("install "), [into_folder.clone(), into_folder]);
}

// Each package's code runs from a file in one private folder.

/// The 6 characters tempfile adds to `shinytauri-install-<this pid>-` in
/// the name of `folder`, which must have that prefix.
fn install_folder_suffix(folder: &Path) -> String {
    let name = folder.file_name().and_then(|name| name.to_str());
    let name = name.expect("the install folder's name in Unicode");
    let prefix = format!("shinytauri-install-{}-", std::process::id());
    name.strip_prefix(&prefix)
        .unwrap_or_else(|| panic!("{name} does not start {prefix}"))
        .to_owned()
}

/// R gets each package's code in a file of one private
/// folder in the start's temporary folder, which is also the index folder;
/// the first package is installed whatever is there, the next only if it
/// is still missing; the files and the folder are gone afterwards.
#[tokio::test]
async fn each_package_runs_from_a_code_file_that_is_removed() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["a", "b"]}));
    fx.dependencies(needs(&["a", "b"]));
    let r = fx.native_r(free_port());
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    let files: Vec<PathBuf> = fx
        .logged("code-file ")
        .into_iter()
        .map(PathBuf::from)
        .collect();
    assert_eq!(files.len(), 2, "{:?}", fx.log());
    let folder = files[0].parent().expect("the install folder").to_path_buf();
    assert_eq!(folder.parent(), Some(fx.tmp.path()));
    assert_eq!(
        files,
        [folder.join("install-0.R"), folder.join("install-1.R")]
    );
    let random = install_folder_suffix(&folder);
    assert_eq!(random.len(), 6, "{}", folder.display());
    assert!(
        random.chars().all(|c| c.is_ascii_alphanumeric()),
        "{random}"
    );
    let fields = installer_fields_in(&fx.log());
    let once: Vec<&Value> = fields.iter().map(|f| &f["once"]).collect();
    assert_eq!(once, [&json!(false), &json!(true)]);
    for (fields, file) in fields.iter().zip(&files) {
        assert_eq!(fields["index_dir"], json!(as_given(&folder)), "{fields}");
        assert_eq!(fields["file"], json!(as_given(file)), "{fields}");
    }
    assert!(files.iter().all(|file| !file.exists()), "{files:?}");
    assert!(!folder.exists(), "{}", folder.display());
    r.stop(&log).await;
}

/// A code file that cannot be removed, here because R left
/// its folder read-only, does not fail the install. Both removals are
/// logged at DEBUG.
#[cfg(unix)]
#[tokio::test]
async fn a_code_file_that_cannot_be_removed_does_not_fail_the_install() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: geteuid only reads this process's user id.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: root may delete inside a read-only folder");
        return;
    }
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"], "lock_code_folder": true}));
    fx.dependencies(needs(&["shiny", "rematch"]));
    let r = fx.native_r(free_port());
    let log = StatusLog::new();
    let watch = watch_log();

    let started = start(&r, &log).await;
    let files = fx.logged("code-file ");
    let folder = files
        .first()
        .and_then(|file| Path::new(file).parent())
        .map(Path::to_path_buf);
    // Writable and gone again before any assert, so none leaves it behind.
    if let Some(folder) = &folder {
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))
            .expect("make the install folder writable");
        std::fs::remove_dir_all(folder).expect("remove the install folder");
    }
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    let folder = folder.unwrap_or_else(|| panic!("no code file: {:?}", fx.log()));
    let lines = watch.lines();
    for said in [
        format!("DEBUG Could not remove the install code {}: ", files[0]),
        format!(
            "DEBUG Could not remove the install folder {}: ",
            folder.display()
        ),
    ] {
        assert!(
            lines.iter().any(|line| line.starts_with(&said)),
            "no {said:?} in {lines:#?}"
        );
    }
    r.stop(&log).await;
}

/// A temporary folder where no install folder can be made
/// ends the install before R runs, naming what tempfile was asked for and
/// tempfile's error, which names the path it tried.
#[tokio::test]
async fn an_install_folder_that_cannot_be_made_ends_the_install() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"]}));
    fx.dependencies(needs(&["shiny", "rematch"]));
    let file = fx.tmp.path().join("not-a-folder");
    std::fs::write(&file, "").expect("write a file");
    let r = fx.native_r(free_port()).with_temp_dir(file.clone());
    let log = StatusLog::new();

    assert_eq!(start(&r, &log).await, Err(StartError::Reported));
    let error = last_status(&log).await;
    assert_eq!(error.phase, Phase::InstallError, "{error:?}");
    assert_eq!(error.detail, None);
    let asked = file.join(format!("shinytauri-install-{}-", std::process::id()));
    let begins = format!(
        "Could not install rematch: Could not create {}: ",
        asked.display()
    );
    let message = error.message.as_deref().unwrap_or_default();
    assert!(message.starts_with(&begins), "{message:?}");
    assert!(message.contains(" at path "), "{message:?}");
    assert!(fx.logged("installer ").is_empty(), "{:?}", fx.log());
    assert!(fx.runs().is_empty(), "{:?}", fx.log());
}

/// A package that an earlier one of the same install brought in is
/// announced in its turn, then not installed again.
#[tokio::test]
async fn a_package_an_earlier_one_brought_in_is_skipped() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["a", "b"], "brings": {"a": ["b"]}}));
    fx.dependencies(needs(&["a", "b"]));
    let r = fx.native_r(free_port());
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    let installing = |package: &str, index: usize| {
        Status::new(
            Phase::InstallingPackages,
            format!("Installing {package}..."),
        )
        .with_detail(json!({"index": index, "total": 2}))
    };
    assert_eq!(
        with_phase(&log, Phase::InstallingPackages).await,
        [installing("a", 0), installing("b", 1)]
    );
    assert_eq!(
        fx.logged("install "),
        ["a .libPaths()[1L]", "b .libPaths()[1L]"]
    );
    assert_eq!(fx.logged("install-skip "), ["b"]);
    r.stop(&log).await;
}

/// A home whose path holds spaces, an apostrophe, a double
/// quote (not on Windows, whose names cannot hold one) and a letter
/// outside ASCII. With `app-local`, the installer gets the folder in its
/// code, the check as an argument and the launch through
/// `r_path_literal`, which writes `/` for `\`; all three name the same
/// folder, and a second start installs nothing.
#[tokio::test]
async fn a_home_with_spaces_quotes_and_accents_installs_and_checks() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let mut fx = Fixture::new(json!({"missing": ["rematch"]}));
    let home = if cfg!(windows) {
        "Zoë O'Brien R home"
    } else {
        "Zoë O'Brien \"R\" home"
    };
    fx.home = fx.tmp.path().join(home);
    fx.dependencies(needs(&["shiny", "rematch"]));
    fx.save_prefs(json!({"lib_path": "app-local"}));
    let r = fx.native_r(free_port());
    let log = StatusLog::new();
    let slashed = |text: &str| text.replace('\\', "/");
    let folder = slashed(&as_given(&fx.app_local()));

    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    let installs = fx.installs();
    assert_eq!(installs.len(), 1, "{:?}", fx.log());
    let lib = installs[0].lib.clone().expect("the installer's library");
    assert_eq!(slashed(&lib), folder);
    let launch = launch_line(&fx.log()).expect("the launch code");
    let prefix = format!(".libPaths(c({}, .libPaths())); ", r_path_literal(&lib));
    assert!(launch.starts_with(&prefix), "{launch}");
    r.stop(&log).await;

    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert_eq!(fx.installs().len(), 1, "{:?}", fx.log());
    let checks: Vec<String> = fx
        .logged("check-lib ")
        .iter()
        .map(|lib| slashed(lib))
        .collect();
    assert_eq!(checks, [folder.clone(), folder]);
    r.stop(&log).await;
}

// Before its check, a start waits for an install into the
// check's library: one another start of this app process runs (the queue)
// or one another app process runs (the lock file).

/// `checking_packages` `Checking R packages...`.
fn checking_r_packages() -> Status {
    Status::new(Phase::CheckingPackages, "Checking R packages...")
}

/// `checking_packages` `Waiting for another install into this library to
/// finish...`.
fn waiting_for_install() -> Status {
    Status::new(
        Phase::CheckingPackages,
        "Waiting for another install into this library to finish...",
    )
}

/// The default limits, but a wait for another install looks at the
/// library's lock every 20 ms.
fn quick_lock() -> Limits {
    Limits {
        install_lock: LockLimits {
            poll: Duration::from_millis(20),
            ..LockLimits::default()
        },
        ..Limits::default()
    }
}

/// The default settings with `backend_config.lib_path` naming `folder`.
fn configured(folder: &Path) -> Settings {
    Settings {
        lib_path: Some(as_given(folder)),
        ..Settings::default()
    }
}

/// Starts `r` in a task of its own.
fn spawn_start(r: &Arc<NativeR>, log: &Arc<StatusLog>) -> JoinHandle<Result<u16, StartError>> {
    tokio::spawn({
        let (r, log) = (r.clone(), log.clone());
        async move { r.start(log).await }
    })
}

/// The result of a start that runs in a task of its own.
async fn settled(start: JoinHandle<Result<u16, StartError>>) -> Result<u16, StartError> {
    timeout(LIMIT, start)
        .await
        .expect("the start ends")
        .expect("the start task")
}

/// How many times the start whose log is `log` said it waits for another
/// install.
async fn times_waited(log: &StatusLog) -> usize {
    let all = statuses(log).await;
    all.iter().filter(|s| **s == waiting_for_install()).count()
}

/// Waits until the start whose log is `log` says it waits for another
/// install, then watches it wait for [`WATCH`].
async fn waits_for_another_install(log: &StatusLog) {
    let waits = wait_for_status(log, LIMIT, |s| *s == waiting_for_install()).await;
    assert!(waits, "{:#?}", statuses(log).await);
    tokio::time::sleep(WATCH).await;
}

/// Another app process's install into `lib`, or for `None` into R's default
/// library of the fixture's fake: the lock as that process writes it, naming a
/// stand-in that runs. Gives the stand-in, the lock's path and its text.
fn another_app_installs(fx: &Fixture, lib: Option<&Path>) -> (StandIn, PathBuf, String) {
    let place = lock_place(&fx.home, lib, fx.rscript.as_os_str());
    std::fs::create_dir_all(&place.folder).expect("the lock's folder");
    let other = StandIn::start();
    let text = lock_text(other.pid(), None);
    std::fs::write(&place.lock, &text).expect("write the lock");
    (other, place.lock, text)
}

/// A start waits for the install another
/// start of this app process runs into its library, says so once, and
/// checks the library again only once that install has ended, so it
/// installs nothing.
#[tokio::test]
async fn a_start_waits_for_the_install_another_start_runs_into_its_library() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["a"], "install": "gate"}));
    fx.dependencies(needs(&["a"]));
    fx.save_prefs(json!({"lib_path": "app-local"}));
    let release = Release::new(&fx.bin, &["a"]);
    let (first_log, second_log) = (StatusLog::new(), StatusLog::new());
    let first = Arc::new(fx.native_r(free_port()));
    let first_start = spawn_start(&first, &first_log);
    fx.gated("a").await;

    let second = Arc::new(fx.native_r(free_port()));
    let second_start = spawn_start(&second, &second_log);
    waits_for_another_install(&second_log).await;
    assert_eq!(
        with_phase(&second_log, Phase::CheckingPackages).await,
        [checking_r_packages(), waiting_for_install()]
    );
    assert_eq!(fx.checks().len(), 1, "{:?}", fx.log());

    release.release("a");
    let started = settled(first_start).await;
    assert!(
        started.is_ok(),
        "{started:?}: {:#?}",
        statuses(&first_log).await
    );
    let started = settled(second_start).await;
    assert!(
        started.is_ok(),
        "{started:?}: {:#?}",
        statuses(&second_log).await
    );
    assert_eq!(
        with_phase(&second_log, Phase::CheckingPackages).await,
        [
            checking_r_packages(),
            waiting_for_install(),
            checking_r_packages()
        ]
    );
    let checks = fx.positions("check ");
    let installed = fx.positions("installer ");
    assert_eq!((checks.len(), installed.len()), (2, 1), "{:?}", fx.log());
    assert!(checks[1] > installed[0], "{:?}", fx.log());
    first.stop(&first_log).await;
    second.stop(&second_log).await;
}

/// Each library has its own queue, so installs into two
/// libraries run at once.
#[tokio::test]
async fn installs_into_two_libraries_run_at_once() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["a"], "install": "gate"}));
    fx.dependencies(needs(&["a"]));
    let release = Release::new(&fx.bin, &["a"]);
    let folders = [fx.tmp.path().join("one"), fx.tmp.path().join("two")];
    let backends = folders
        .iter()
        .map(|folder| Arc::new(fx.native_r(free_port()).with_settings(configured(folder))));
    let starts: Vec<_> = backends
        .map(|r| {
            let log = StatusLog::new();
            let start = spawn_start(&r, &log);
            (r, log, start)
        })
        .collect();

    let both = wait_until(|| fx.logged("gate ").len() == 2, LIMIT).await;
    assert!(both, "{:?}", fx.log());
    let mut libraries = fx.logged("install ");
    libraries.sort();
    let expected: Vec<String> = folders
        .iter()
        .map(|folder| format!("a {}", as_given(folder)))
        .collect();
    assert_eq!(libraries, expected);

    release.release("a");
    for (r, log, start) in starts {
        let started = settled(start).await;
        assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
        assert_eq!(times_waited(&log).await, 0, "{:#?}", statuses(&log).await);
        r.stop(&log).await;
    }
}

/// A lock in the app's library that another app process holds
/// makes the start wait before its check, and say so once; once that
/// process has ended, the start checks, then installs.
#[tokio::test]
async fn a_start_waits_for_another_app_process_and_says_so() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["a"]}));
    fx.dependencies(needs(&["a"]));
    let lib = fx.tmp.path().join("custom");
    let (other, _, _) = another_app_installs(&fx, Some(&lib));
    let r = fx
        .native_r(free_port())
        .with_settings(configured(&lib))
        .with_limits(quick_lock());
    let r = Arc::new(r);
    let log = StatusLog::new();
    let starting = spawn_start(&r, &log);
    waits_for_another_install(&log).await;
    assert!(fx.checks().is_empty(), "{:?}", fx.log());

    other.end();
    let started = settled(starting).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    let checks = fx.positions("check ");
    let installed = fx.positions("installer ");
    assert_eq!((checks.len(), installed.len()), (1, 1), "{:?}", fx.log());
    assert!(checks[0] < installed[0], "{:?}", fx.log());
    assert_eq!(fx.logged("install "), [format!("a {}", as_given(&lib))]);
    assert_eq!(times_waited(&log).await, 1, "{:#?}", statuses(&log).await);
    r.stop(&log).await;
}

/// A stop while the start waits for another app process ends
/// the wait at once: no check, no install, and that process's lock is left
/// as it was.
#[tokio::test]
async fn a_start_stopped_while_it_waits_stops_waiting() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["a"]}));
    fx.dependencies(needs(&["a"]));
    let lib = fx.tmp.path().join("custom");
    let (_other, lock, text) = another_app_installs(&fx, Some(&lib));
    let r = fx
        .native_r(free_port())
        .with_settings(configured(&lib))
        .with_limits(quick_lock());
    let r = Arc::new(r);
    let log = StatusLog::new();
    let starting = spawn_start(&r, &log);
    waits_for_another_install(&log).await;

    let stopping = tokio::spawn({
        let (r, log) = (r.clone(), log.clone());
        async move { r.stop(&log).await }
    });
    let result = timeout(Duration::from_secs(1), starting)
        .await
        .expect("the start ends within 1 s")
        .expect("the start task");
    timeout(LIMIT, stopping)
        .await
        .expect("the stop ends")
        .expect("the stop task");

    assert_eq!(result, Err(StartError::Superseded));
    assert!(fx.checks().is_empty(), "{:?}", fx.log());
    assert!(fx.positions("installer ").is_empty(), "{:?}", fx.log());
    assert_eq!(std::fs::read(&lock).expect("the lock"), text.as_bytes());
}

/// The lock of R's default library is under the home, keyed by the
/// Rscript; a start waits for another app process that holds it, then
/// checks and installs.
#[tokio::test]
async fn a_start_waits_for_another_app_process_in_rs_default_library() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["a"]}));
    fx.dependencies(needs(&["a"]));
    let (other, _, _) = another_app_installs(&fx, None);
    let r = Arc::new(fx.native_r(free_port()).with_limits(quick_lock()));
    let log = StatusLog::new();
    let starting = spawn_start(&r, &log);
    waits_for_another_install(&log).await;
    assert!(fx.checks().is_empty(), "{:?}", fx.log());

    other.end();
    let started = settled(starting).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert_eq!(fx.checks().len(), 1, "{:?}", fx.log());
    assert_eq!(fx.logged("install "), ["a .libPaths()[1L]"]);
    assert_eq!(times_waited(&log).await, 1, "{:#?}", statuses(&log).await);
    r.stop(&log).await;
}

/// A library named through a link shares the
/// queue of the folder it reaches. The second start counts no lock file as
/// held (`max_age` 0), so only that queue can make it wait.
#[cfg(unix)]
#[tokio::test]
async fn a_library_reached_through_a_link_shares_the_queue() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["a"], "install": "gate"}));
    fx.dependencies(needs(&["a"]));
    let real = fx.tmp.path().join("real");
    std::fs::create_dir(&real).expect("the library");
    let link = fx.tmp.path().join("link");
    std::os::unix::fs::symlink(&real, &link).expect("a link to the library");
    let release = Release::new(&fx.bin, &["a"]);
    let (first_log, second_log) = (StatusLog::new(), StatusLog::new());
    let first = Arc::new(fx.native_r(free_port()).with_settings(configured(&real)));
    let first_start = spawn_start(&first, &first_log);
    fx.gated("a").await;

    let no_lock_counts = Limits {
        install_lock: LockLimits {
            max_age: Duration::ZERO,
            ..LockLimits::default()
        },
        ..Limits::default()
    };
    let second = fx
        .native_r(free_port())
        .with_settings(configured(&link))
        .with_limits(no_lock_counts);
    let second = Arc::new(second);
    let second_start = spawn_start(&second, &second_log);
    waits_for_another_install(&second_log).await;
    assert_eq!(fx.checks().len(), 1, "{:?}", fx.log());

    release.release("a");
    let started = settled(first_start).await;
    assert!(
        started.is_ok(),
        "{started:?}: {:#?}",
        statuses(&first_log).await
    );
    let started = settled(second_start).await;
    assert!(
        started.is_ok(),
        "{started:?}: {:#?}",
        statuses(&second_log).await
    );
    assert_eq!(
        with_phase(&second_log, Phase::CheckingPackages).await,
        [
            checking_r_packages(),
            waiting_for_install(),
            checking_r_packages()
        ]
    );
    assert_eq!(fx.logged("install "), [format!("a {}", as_given(&real))]);
    first.stop(&first_log).await;
    second.stop(&second_log).await;
}

// A stop during an R install ends the start at once and lets R finish
// the package it is installing; the install then installs no more packages
// and keeps the library's queue and lock until R ends. A quit still ends R.

/// `installing_packages` `Installing <package>...`, number `index` of
/// `total`.
fn installing(package: &str, index: usize, total: usize) -> Status {
    Status::new(
        Phase::InstallingPackages,
        format!("Installing {package}..."),
    )
    .with_detail(json!({"index": index, "total": total}))
}

/// Stops `r` while the fake holds the install of `a` that `r`'s start
/// `starting` runs at its gate, and asserts that the stop ends the start
/// within 1 s and leaves R running. Gives R's pid.
async fn stop_while_r_installs_a(
    fx: &Fixture,
    r: &NativeR,
    log: &Arc<StatusLog>,
    starting: JoinHandle<Result<u16, StartError>>,
) -> u32 {
    fx.gated("a").await;
    let installer = fx.last_pid();
    timeout(Duration::from_secs(1), r.stop(log))
        .await
        .expect("the stop ends within 1 s");
    let result = timeout(Duration::from_secs(1), starting)
        .await
        .expect("the start ends within 1 s")
        .expect("the start task");
    assert_eq!(result, Err(StartError::Superseded));
    assert!(pid_alive(installer), "the stop ended R {installer}");
    installer
}

/// Lets R `installer` finish its install of `a` and waits for the install
/// to end, which it has once its lock `lock` is gone; asserts that R
/// installed `a` and that the install went on to no other package.
async fn the_install_ends_after_a(fx: &Fixture, release: &Release, installer: u32, lock: &Path) {
    release.release("a");
    assert!(ends(installer).await, "R {installer} still runs");
    let ended = wait_until(|| !lock.exists() || fx.logged("gate ").len() > 1, LIMIT).await;
    assert!(ended, "the install still runs: {:?}", fx.log());
    assert_eq!(fx.installed(), ["a"]);
    let packages: Vec<String> = fx.installs().into_iter().map(|i| i.package).collect();
    assert_eq!(packages, ["a"], "{:?}", fx.log());
}

/// A stop while R installs the first of two packages
/// ends the start at once; R finishes that package, the install installs
/// no more, and the start reports nothing after the stop's own statuses.
#[tokio::test]
async fn a_stopped_start_installs_no_more_packages_and_reports_nothing_more() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["a", "b"], "install": "gate"}));
    fx.dependencies(needs(&["a", "b"]));
    let release = Release::new(&fx.bin, &["a", "b"]);
    let r = Arc::new(fx.native_r(free_port()));
    let log = StatusLog::new();
    let starting = spawn_start(&r, &log);
    let installer = stop_while_r_installs_a(&fx, &r, &log, starting).await;
    assert_eq!(
        with_phase(&log, Phase::InstallingPackages).await,
        [installing("a", 0, 2)]
    );
    let stopped = last_seq(&log).await;

    let lock = lock_place(&fx.home, None, fx.rscript.as_os_str()).lock;
    the_install_ends_after_a(&fx, &release, installer, &lock).await;
    assert_eq!(statuses_after(&log, stopped).await, []);
}

/// The same for an install the user confirmed at the prompt,
/// into the library the answer chose.
#[tokio::test]
async fn a_start_stopped_during_a_confirmed_install_installs_no_more() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["a", "b"], "install": "gate"}));
    fx.dependencies(needs(&["a", "b"]));
    let release = Release::new(&fx.bin, &["a", "b"]);
    let r = Arc::new(fx.answered(prompting(), vec![install(Some("app-local"))]));
    let log = StatusLog::new();
    let starting = spawn_start(&r, &log);
    let installer = stop_while_r_installs_a(&fx, &r, &log, starting).await;
    assert_eq!(
        with_phase(&log, Phase::AwaitingInstallConfirmation)
            .await
            .len(),
        1
    );
    assert_eq!(fx.prefs(), json!({"lib_path": "app-local"}));
    assert_eq!(
        fx.logged("install "),
        [format!("a {}", as_given(&fx.app_local()))]
    );
    let stopped = last_seq(&log).await;

    let lock = lock_place(&fx.home, Some(&fx.app_local()), fx.rscript.as_os_str()).lock;
    the_install_ends_after_a(&fx, &release, installer, &lock).await;
    assert_eq!(statuses_after(&log, stopped).await, []);
}

/// A start after the stop waits for the install the stop left
/// running into its library and says so; once R has finished its package,
/// the start checks again and installs only what is still missing.
#[tokio::test]
async fn the_next_start_waits_for_the_install_a_stop_left() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["a", "b"], "install": "gate"}));
    fx.dependencies(needs(&["a", "b"]));
    let release = Release::new(&fx.bin, &["a", "b"]);
    let r = Arc::new(fx.native_r(free_port()));
    let log = StatusLog::new();
    let first = spawn_start(&r, &log);
    stop_while_r_installs_a(&fx, &r, &log, first).await;

    let stopped = last_seq(&log).await;
    let second = spawn_start(&r, &log);
    waits_for_another_install(&log).await;
    assert_eq!(fx.checks().len(), 1, "{:?}", fx.log());

    // The gated R keeps its settings; the next installer is not gated.
    fx.set(json!({"missing": ["a", "b"]}));
    release.release("a");
    let started = settled(second).await;
    let after = statuses_after(&log, stopped).await;
    assert!(started.is_ok(), "{started:?}: {after:#?}");
    let checking: Vec<&Status> = after
        .iter()
        .filter(|s| s.phase == Phase::CheckingPackages)
        .collect();
    assert_eq!(
        checking,
        [
            &checking_r_packages(),
            &waiting_for_install(),
            &checking_r_packages()
        ]
    );
    let installing_after: Vec<&Status> = after
        .iter()
        .filter(|s| s.phase == Phase::InstallingPackages)
        .collect();
    assert_eq!(installing_after, [&installing("b", 0, 1)]);
    let packages: Vec<String> = fx.installs().into_iter().map(|i| i.package).collect();
    assert_eq!(packages, ["a", "b"], "{:?}", fx.log());
    let checks = fx.positions("check ");
    let installed = fx.positions("installer ");
    assert_eq!(checks.len(), 2, "{:?}", fx.log());
    assert!(checks[1] < installed[1], "{:?}", fx.log());
    r.stop(&log).await;
}

/// A quit still ends the installer R the stop left running, through
/// `kill_registered_groups()`, which every quit path runs after its stops
/// (`wrapper/src/app.rs`). On Windows that call does nothing, since each
/// Job Object closes with the app process, which a test inside this
/// process cannot show.
#[cfg(unix)]
#[tokio::test]
async fn quit_still_ends_the_installer() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["a"], "install": "gate"}));
    fx.dependencies(needs(&["a"]));
    let _release = Release::new(&fx.bin, &["a"]);
    let r = Arc::new(fx.native_r(free_port()));
    let log = StatusLog::new();
    let starting = spawn_start(&r, &log);
    let installer = stop_while_r_installs_a(&fx, &r, &log, starting).await;

    shinytauri_wrapper::process::kill_registered_groups();
    assert!(ends(installer).await, "R {installer} still runs");
}

/// The install a stop left running is still awaited, and
/// its later failure is a WARN line with the failure's first line only: the
/// lines after it are R's own, which stay out of the file.
#[tokio::test]
async fn an_install_a_stop_interrupted_logs_its_failure() {
    let _serial = ONE_AT_A_TIME.lock().await;
    set_quiet_stderr(true);
    // Never released, the gated R exits 1 after 2 s.
    let package = "interruptedpkg";
    let fx = Fixture::new(json!({
        "missing": [package],
        "install": "gate",
        "gate_limit_ms": 2000
    }));
    fx.dependencies(needs(&[package]));
    let watch = watch_log();
    let r = Arc::new(fx.native_r(free_port()));
    let log = StatusLog::new();
    let starting = spawn_start(&r, &log);
    fx.gated(package).await;
    let installer = fx.last_pid();
    timeout(Duration::from_secs(1), r.stop(&log))
        .await
        .expect("the stop ends within 1 s");
    assert_eq!(settled(starting).await, Err(StartError::Superseded));
    assert!(pid_alive(installer), "the stop ended R {installer}");

    let warning = format!(
        "WARN An R package install that a stop interrupted failed: Failed to install {package}:"
    );
    let logged = wait_until(|| watch.lines().contains(&warning), LIMIT).await;
    assert!(logged, "{:#?}", watch.lines());
    assert!(ends(installer).await, "R {installer} still runs");
    let r_said = format!("{package} was not released");
    assert!(
        !watch
            .lines()
            .iter()
            .any(|line| !line.starts_with("DEBUG ") && line.contains(&r_said)),
        "{:#?}",
        watch.lines()
    );
}

// Once an install holds a library under `<home>/.shinytauri/libraries/`,
// it removes the `00LOCK-*` folders an earlier install left there, as a quit
// during an install does; in any other library it leaves them to R.

/// Starts the fixture's app, which needs `a`, with its `app-local` library
/// holding a leftover `00LOCK-a` folder with a file and, on Unix, a link
/// `00LOCK-l` to the folder `outside`: R finds neither, `outside` and its
/// file stay, and a DEBUG line names the folder that went.
async fn starts_without_the_lock_folders(fx: &Fixture, outside: &Path) {
    fx.dependencies(needs(&["a"]));
    fx.save_prefs(json!({"lib_path": "app-local"}));
    let lib = fx.app_local();
    let left = lib.join("00LOCK-a");
    std::fs::create_dir_all(&left).expect("a leftover lock folder");
    std::fs::write(left.join("DESCRIPTION"), "Package: a\n").expect("a file in it");
    std::fs::create_dir_all(outside).expect("a folder outside the library");
    std::fs::write(outside.join("kept"), "").expect("a file outside the library");
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside, lib.join("00LOCK-l")).expect("a link outside");
    let watch = watch_log();
    let r = fx.native_r(free_port());
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert_eq!(fx.logged("lock-dirs "), [""], "{:?}", fx.log());
    assert!(!left.exists());
    assert!(std::fs::symlink_metadata(lib.join("00LOCK-l")).is_err());
    assert!(outside.join("kept").is_file());
    let removed = format!(
        "DEBUG Removed the lock folder {} that an earlier install left",
        left.display()
    );
    assert!(watch.lines().contains(&removed), "{:?}", watch.lines());
    r.stop(&log).await;
}

/// An `app-local` library's leftover lock folders go before R runs,
/// and a link among them goes as a link; so they do when the home is given
/// through a link (Unix).
#[tokio::test]
async fn a_lock_folder_left_in_the_apps_library_is_removed() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["a"]}));
    starts_without_the_lock_folders(&fx, &fx.tmp.path().join("outside")).await;

    #[cfg(unix)]
    {
        let mut fx = Fixture::new(json!({"missing": ["a"]}));
        std::fs::create_dir(&fx.home).expect("the home");
        let linked = fx.tmp.path().join("linked home");
        std::os::unix::fs::symlink(&fx.home, &linked).expect("a link to the home");
        fx.home = linked;
        starts_without_the_lock_folders(&fx, &fx.tmp.path().join("outside")).await;
    }
}

/// A custom library's leftover lock folder is left: R finds it.
#[tokio::test]
async fn a_lock_folder_in_a_custom_library_is_left() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["a"]}));
    fx.dependencies(needs(&["a"]));
    let lib = fx.tmp.path().join("custom");
    let left = lib.join("00LOCK-a");
    std::fs::create_dir_all(&left).expect("a leftover lock folder");
    let r = fx.native_r(free_port()).with_settings(configured(&lib));
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert_eq!(fx.logged("lock-dirs "), ["00LOCK-a"], "{:?}", fx.log());
    assert!(left.is_dir());
    r.stop(&log).await;
}

/// On Linux only: the family comes from the os-release file, and a name that
/// neither `dpkg -s` nor `rpm -q` finds is missing.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn system_libraries_on_linux() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"]}));
    let mut manifest = needs(&["shiny", "rematch"]);
    manifest["system_deps"] = json!({"debian": ["libshinytauri-none-dev"]});
    fx.dependencies(manifest);
    let os_release = fx.tmp.path().join("os-release");
    std::fs::write(&os_release, "ID=ubuntu\n").expect("write the os-release file");

    let r = fx
        .answered(prompting(), vec![LifecycleAction::SkipInstall])
        .with_os_release(os_release.clone());
    let log = StatusLog::new();
    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    let asked = with_phase(&log, Phase::AwaitingInstallConfirmation).await;
    assert_eq!(asked.len(), 1, "{asked:#?}");
    let asked = detail(&asked[0]);
    assert_eq!(asked["system_deps"], json!(["libshinytauri-none-dev"]));
    assert_eq!(
        asked["system_deps_command"],
        json!("sudo apt install libshinytauri-none-dev")
    );
    r.stop(&log).await;

    let r = fx.native_r(free_port()).with_os_release(os_release);
    let log = StatusLog::new();
    let started = start(&r, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    let hint = Status::new(
        Phase::CheckingPackages,
        "System libraries may be needed: libshinytauri-none-dev",
    );
    assert!(all.contains(&hint), "{all:#?}");
    r.stop(&log).await;
}

#[tokio::test]
async fn bioconductor_release_is_chosen_for_the_r_default_library() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"], "version": "4.6.2"}));
    fx.dependencies(with_bioconductor(per_user()));
    let server = serve(vec![ok(BIOC_CONFIG.as_bytes())]);
    let r = fx.native_r(free_port()).with_limits(bioc_limits(&server));
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    assert!(all.contains(&choosing_for_4_6()), "{all:#?}");
    assert_eq!(fx.probes(), [(biocversion_code(), None)]);
    // No BiocVersion in R's libraries, so it installs first.
    assert_eq!(
        fx.installs(),
        [
            biocversion_from_bioc(None, "3.24"),
            rematch_from_bioc(None, "3.24")
        ]
    );
    assert_eq!(
        with_phase(&log, Phase::InstallingPackages).await,
        [
            Status::new(Phase::InstallingPackages, "Installing BiocVersion...")
                .with_detail(json!({"index": 0, "total": 2})),
            Status::new(Phase::InstallingPackages, "Installing rematch...")
                .with_detail(json!({"index": 1, "total": 2})),
        ]
    );
    r.stop(&log).await;
}

#[tokio::test]
async fn a_failed_fetch_uses_the_saved_releases() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"], "version": "4.6.2"}));
    fx.dependencies(with_bioconductor(per_user()));
    let server = serve(vec![status(404)]);
    let r = fx.native_r(free_port()).with_limits(bioc_limits(&server));
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    assert!(all.contains(&choosing_for_4_6()), "{all:#?}");
    assert_eq!(server.connections(), 1);
    assert_eq!(
        fx.installs(),
        [
            biocversion_from_bioc(None, "3.23"),
            rematch_from_bioc(None, "3.23")
        ]
    );
    r.stop(&log).await;
}

/// The dependency file R writes for shiny and Biostrings, built with
/// Bioconductor 3.24 per user: with `config.yaml` unread, its
/// saved releases choose 3.24 for R 4.6.
#[tokio::test]
async fn the_r_written_dependency_file_installs_biocversion_then_biostrings() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["Biostrings"]}));
    let written = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("dependencies-bioc-per-user.json");
    std::fs::copy(&written, fx.app.join("dependencies.json")).expect("copy the fixture");
    let server = serve(vec![status(404)]);
    let r = fx.native_r(free_port()).with_limits(bioc_limits(&server));
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    assert_eq!(server.connections(), 1);
    assert_eq!(
        fx.installs(),
        [
            biocversion_from_bioc(None, "3.24"),
            from_bioc("Biostrings", None, "3.24")
        ]
    );
    r.stop(&log).await;
}

#[tokio::test]
async fn biocversion_keeps_its_release() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"], "biocversion": "3.23.1"}));
    fx.dependencies(with_bioconductor(per_user()));
    let server = serve(vec![ok(BIOC_CONFIG.as_bytes())]);
    let r = fx.native_r(free_port()).with_limits(bioc_limits(&server));
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert_eq!(fx.installs(), [rematch_from_bioc(None, "3.23")]);
    r.stop(&log).await;
}

/// A line a profile prints before the probe's output does not hide
/// the installed BiocVersion, so its release is kept.
#[tokio::test]
async fn a_profile_line_does_not_hide_biocversion() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({
        "missing": ["rematch"],
        "biocversion": "3.23.1",
        "biocversion_preamble": ["Welcome to R!"]
    }));
    fx.dependencies(with_bioconductor(per_user()));
    let server = serve(vec![ok(BIOC_CONFIG.as_bytes())]);
    let r = fx.native_r(free_port()).with_limits(bioc_limits(&server));
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert_eq!(fx.installs(), [rematch_from_bioc(None, "3.23")]);
    r.stop(&log).await;
}

#[tokio::test]
async fn no_release_for_r_is_an_install_error() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"], "version": "4.8.0"}));
    fx.dependencies(with_bioconductor(per_user()));
    let server = serve(vec![ok(BIOC_CONFIG.as_bytes())]);
    let r = fx.native_r(free_port()).with_limits(bioc_limits(&server));
    let log = StatusLog::new();

    assert_eq!(start(&r, &log).await, Err(StartError::Reported));
    assert_eq!(
        last_status(&log).await,
        Status::new(
            Phase::InstallError,
            "This app needs Bioconductor packages, but Bioconductor has no release for R \
             4.8.0. Install an R version that Bioconductor supports, or ask the developer."
        )
    );
    assert!(fx.logged("install ").is_empty());
}

/// BiocVersion is read in the library the answer chose, after
/// the prompt read it in the check's library, R's default ones.
#[tokio::test]
async fn the_chooser_reads_biocversion_in_the_chosen_library() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({
        "missing": ["rematch"],
        "version": "4.6.2",
        "biocversion": "3.23.1"
    }));
    fx.dependencies(with_bioconductor(per_user()));
    let server = serve(vec![ok(BIOC_CONFIG.as_bytes())]);
    let r = fx
        .answered(prompting(), vec![install(Some("app-local"))])
        .with_limits(bioc_limits(&server));
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    assert!(all.contains(&choosing_for_4_6()), "{all:#?}");
    let folder = fx.app_local();
    assert_eq!(
        fx.probes(),
        [
            (biocversion_code(), None),
            (biocversion_code(), Some(as_given(&folder)))
        ]
    );
    let installs = fx.installs();
    assert_eq!(installs, [rematch_from_bioc(Some(&folder), "3.23")]);
    let repos = installs[0].repos.as_deref().unwrap_or_default();
    assert!(
        repos.contains(&"https://bioconductor.org/packages/3.23/bioc".to_owned()),
        "{installs:?}"
    );
    r.stop(&log).await;
}

/// The prompt reads BiocVersion once, in the check's library, and lists it; after Skip there is no chooser, fetch or other probe.
#[tokio::test]
async fn no_chooser_after_skip() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"]}));
    fx.dependencies(with_bioconductor(per_user()));
    let server = serve(vec![ok(BIOC_CONFIG.as_bytes())]);
    let r = fx
        .answered(prompting(), vec![LifecycleAction::SkipInstall])
        .with_limits(bioc_limits(&server));
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    assert!(!all.iter().any(is_choosing), "{all:#?}");
    assert_eq!(server.connections(), 0);
    assert_eq!(fx.probes(), [(biocversion_code(), None)]);
    assert_eq!(
        with_phase(&log, Phase::AwaitingInstallConfirmation).await,
        [Status::new(
            Phase::AwaitingInstallConfirmation,
            "2 packages need to be installed"
        )
        .with_detail(json!({
            "missing": ["BiocVersion", "rematch"],
            "maybe": [],
            "all": ["shiny", "rematch"],
            "system_deps": []
        }))]
    );
    r.stop(&log).await;
}

/// An `auto-download` app with no runtime manifest uses the system's R,
/// and gets no chooser.
#[tokio::test]
async fn no_chooser_unless_the_strategy_is_system() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"], "version": "4.6.2"}));
    fx.dependencies(with_bioconductor(per_user()));
    let server = serve(vec![ok(BIOC_CONFIG.as_bytes())]);
    let r = fx
        .native_r(free_port())
        .with_settings(auto_download())
        .with_limits(bioc_limits(&server));
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    assert!(!all.iter().any(is_choosing), "{all:#?}");
    assert_eq!(server.connections(), 0);
    let installs = fx.installs();
    assert_eq!(installs.len(), 1, "{:?}", fx.log());
    let repos = installs[0].repos.as_deref().unwrap_or_default();
    assert!(
        repos.iter().all(|repo| !repo.contains("bioconductor.org")),
        "{installs:?}"
    );
    assert_eq!(fx.logged("install "), ["rematch .libPaths()[1L]"]);
    r.stop(&log).await;
}

/// `backend_config.lib_path` gives the check its library, and the
/// prompt still shows.
#[tokio::test]
async fn a_configured_lib_path_does_not_silence_the_prompt() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"]}));
    fx.dependencies(needs(&["shiny", "rematch"]));
    let settings = Settings {
        lib_path: Some("app-local".to_owned()),
        ..prompting()
    };
    let r = fx.answered(settings, vec![LifecycleAction::SkipInstall]);
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert_eq!(
        with_phase(&log, Phase::AwaitingInstallConfirmation)
            .await
            .len(),
        1
    );
    let checks = fx.checks();
    assert_eq!(checks.len(), 1, "{checks:?}");
    assert_eq!(checks[0].1, Some(as_given(&fx.app_local())), "{checks:?}");
    assert_eq!(fx.prefs(), Value::Null);
    r.stop(&log).await;
}

/// A BiocVersion probe that runs past its limit counts as none.
#[tokio::test]
async fn a_hung_biocversion_probe_means_none() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({
        "missing": ["rematch"],
        "version": "4.6.2",
        "biocversion_hangs": true
    }));
    fx.dependencies(with_bioconductor(per_user()));
    let server = serve(vec![ok(BIOC_CONFIG.as_bytes())]);
    let limits = Limits {
        command: Duration::from_secs(1),
        ..bioc_limits(&server)
    };
    let r = fx.native_r(free_port()).with_limits(limits);
    let log = StatusLog::new();

    let started = timeout(Duration::from_secs(5), r.start(log.clone())).await;
    let all = statuses(&log).await;
    assert!(matches!(started, Ok(Ok(_))), "{started:?}: {all:#?}");
    assert!(all.contains(&choosing_for_4_6()), "{all:#?}");
    assert_eq!(
        fx.installs(),
        [
            biocversion_from_bioc(None, "3.24"),
            rematch_from_bioc(None, "3.24")
        ]
    );
    r.stop(&log).await;
}

/// A `system` app with a Bioconductor package and the custom
/// library `<tmp>/R lib` gives the BiocVersion probe that folder as its
/// last argument, as given, and no other argument holds it.
#[tokio::test]
async fn the_probe_gets_its_library_as_the_last_argument() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"], "version": "4.6.2"}));
    fx.dependencies(with_bioconductor(per_user()));
    let server = serve(vec![ok(BIOC_CONFIG.as_bytes())]);
    let folder = fx.tmp.path().join("R lib");
    let typed = folder.to_str().expect("the folder as UTF-8").to_owned();
    let settings = Settings {
        lib_path: Some(typed.clone()),
        ..Settings::default()
    };
    let r = fx
        .native_r(free_port())
        .with_settings(settings)
        .with_limits(bioc_limits(&server));
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert_eq!(fx.logged("biocversion-lib "), [typed.as_str()]);
    let codes = fx.logged("biocversion ");
    assert_eq!(codes, [biocversion_code()]);
    for text in [typed.replace('\\', "/"), typed] {
        assert!(codes.iter().all(|code| !code.contains(&text)), "{codes:?}");
    }
    r.stop(&log).await;
}

/// A BiocVersion probe that reaches its limit logs
/// shinyelectron's WARN line, and the start goes on.
#[tokio::test]
async fn a_biocversion_probe_that_times_out_warns() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({
        "missing": ["rematch"],
        "version": "4.6.2",
        "biocversion_hangs": true
    }));
    fx.dependencies(with_bioconductor(per_user()));
    let server = serve(vec![ok(BIOC_CONFIG.as_bytes())]);
    let r = fx
        .native_r(free_port())
        .with_limits(bioc_limits(&server))
        .with_command_limit(Duration::from_millis(200));
    // The 200 ms limit covers every short R command, including the
    // `--version` discovery, the version probe and the package check. A
    // version probe that times out leaves R's version unknown, and this
    // per-user Bioconductor start then ends with `install_error`
    // before the BiocVersion probe runs. A fake's first run is much slower
    // than later runs (on Windows each fixture gets a fresh copy), so the
    // fake runs once here, outside the limit.
    let first = std::process::Command::new(&fx.rscript)
        .arg("--version")
        .output()
        .expect("run the fake once");
    assert!(first.status.success(), "{first:?}");
    let watch = watch_log();
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    let warning = "WARN R did not report the installed BiocVersion within 0.2 seconds; \
                   going on as if it is not installed";
    let lines = watch.lines();
    assert!(lines.iter().any(|line| line == warning), "{lines:?}");
    r.stop(&log).await;
}

/// With R's version unknown, a per-user Bioconductor install ends
/// with `install_error`, before the chooser's status, the fetch, the
/// BiocVersion probe or an install. The release at build is not used.
#[tokio::test]
async fn an_unknown_r_version_is_an_install_error() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"], "version_fails": true}));
    fx.dependencies(with_bioconductor(built_with("3.24")));
    let server = serve(vec![ok(BIOC_CONFIG.as_bytes())]);
    let r = fx.native_r(free_port()).with_limits(bioc_limits(&server));
    let log = StatusLog::new();

    assert_eq!(start(&r, &log).await, Err(StartError::Reported));
    let all = statuses(&log).await;
    assert_eq!(
        last_status(&log).await,
        Status::new(
            Phase::InstallError,
            "This app needs Bioconductor packages, but it could not read the version of R, so \
             it cannot tell which Bioconductor release to install from. Check that R starts on \
             this computer, or ask the developer."
        )
    );
    assert!(!all.iter().any(is_choosing), "{all:#?}");
    assert_eq!(server.connections(), 0);
    assert!(fx.logged("biocversion ").is_empty());
    assert!(fx.logged("install ").is_empty());
}

/// Never after Skip, which installs nothing, so the app starts.
#[tokio::test]
async fn an_unknown_r_version_after_skip_starts_the_app() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"], "version_fails": true}));
    fx.dependencies(with_bioconductor(built_with("3.24")));
    let server = serve(vec![ok(BIOC_CONFIG.as_bytes())]);
    let r = fx
        .answered(prompting(), vec![LifecycleAction::SkipInstall])
        .with_limits(bioc_limits(&server));
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    assert!(
        with_phase(&log, Phase::InstallError).await.is_empty(),
        "{all:#?}"
    );
    r.stop(&log).await;
}

/// After an answer: the prompt reads BiocVersion and lists it, then the answer
/// settles the library and the install ends with `install_error`, with no
/// chooser, fetch, second probe or install.
#[tokio::test]
async fn an_unknown_r_version_after_an_answer_is_an_install_error() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"], "version_fails": true}));
    fx.dependencies(with_bioconductor(built_with("3.24")));
    let server = serve(vec![ok(BIOC_CONFIG.as_bytes())]);
    let r = fx
        .answered(prompting(), vec![install(None)])
        .with_limits(bioc_limits(&server));
    let log = StatusLog::new();

    assert_eq!(start(&r, &log).await, Err(StartError::Reported));
    let all = statuses(&log).await;
    assert_eq!(
        last_status(&log).await,
        Status::new(Phase::InstallError, no_release_message(None))
    );
    assert_eq!(
        with_phase(&log, Phase::AwaitingInstallConfirmation)
            .await
            .len(),
        1,
        "{all:#?}"
    );
    assert!(!all.iter().any(is_choosing), "{all:#?}");
    assert_eq!(server.connections(), 0);
    assert_eq!(fx.probes(), [(biocversion_code(), None)]);
    assert!(fx.logged("install ").is_empty());
}

// Installs put BiocVersion first.

/// CRAN, then the three repositories of Bioconductor 3.24, as the R side
/// writes `repos` for an app whose strategy is not `system`.
fn cran_and_bioc_3_24() -> Vec<String> {
    bioc_repos("3.24", &[CRAN.to_owned()])
}

/// An `auto-download` app whose dependency file lists shiny and rematch
/// from [`cran_and_bioc_3_24`], run by a cached downloaded fake R with these
/// settings. `server` is the runtime manifest's address and Bioconductor's,
/// so a fetch of either shows as a connection. Gives the backend and the
/// fake's folder.
fn address_app(fx: &Fixture, server: &common::http::Server, cfg: Value) -> (NativeR, PathBuf) {
    let cached = downloaded_r(&fx.install_path(), cfg);
    fx.runtime_manifest(manifest_json(
        "r",
        &server.url("/portable-r-4.6.2.tar.gz"),
        &tilde_runtime(R_RUNTIME),
        None,
    ));
    let mut manifest = needs(&["shiny", "rematch"]);
    manifest["repos"] = json!(cran_and_bioc_3_24());
    fx.dependencies(manifest);
    let r = fx
        .native_r(free_port())
        .with_settings(auto_download())
        .with_limits(bioc_limits(server));
    let bin = cached.parent().expect("the fake's folder").to_path_buf();
    (r, bin)
}

/// The install of `package` into R's default library, from
/// [`cran_and_bioc_3_24`].
fn from_addresses(package: &str) -> Installed {
    Installed {
        package: package.to_owned(),
        lib: None,
        repos: Some(cran_and_bioc_3_24()),
    }
}

/// An app whose `repos` hold a Bioconductor address installs BiocVersion
/// from that release first, whatever its strategy: the library is probed,
/// the repositories stay as they are, and nothing is fetched or chosen.
#[tokio::test]
async fn an_address_app_gets_biocversion_first() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let server = serve(vec![status(200)]);
    let (r, bin) = address_app(&fx, &server, json!({"missing": ["rematch"]}));
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    let lines = log_lines(&bin);
    assert_eq!(
        with_library_in(&lines, "biocversion"),
        [(biocversion_code(), None)]
    );
    assert_eq!(
        installs_in(&lines),
        [from_addresses("BiocVersion"), from_addresses("rematch")]
    );
    // The probe runs before the installs.
    let first = |prefix: &str| lines.iter().position(|line| line.starts_with(prefix));
    let (probe, installer) = (first("biocversion "), first("installer "));
    assert!(probe.is_some() && probe < installer, "{lines:?}");
    assert_eq!(server.connections(), 0);
    assert!(!all.iter().any(is_choosing), "{all:#?}");
    r.stop(&log).await;
}

#[tokio::test]
async fn an_address_app_with_its_biocversion_installs_only_the_package() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"mode": "serve"}));
    let server = serve(vec![status(200)]);
    let cfg = json!({"missing": ["rematch"], "biocversion": "3.24.0"});
    let (r, bin) = address_app(&fx, &server, cfg);
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert_eq!(installs_in(&log_lines(&bin)), [from_addresses("rematch")]);
    assert_eq!(server.connections(), 0);
    r.stop(&log).await;
}

/// The library's BiocVersion is from a release no row for R 4.6 has, so the
/// chooser takes the release row, and BiocVersion from it installs first.
#[tokio::test]
async fn a_library_with_another_release_gets_biocversion_first() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"], "biocversion": "3.20.1"}));
    fx.dependencies(with_bioconductor(per_user()));
    let server = serve(vec![ok(BIOC_CONFIG.as_bytes())]);
    let r = fx.native_r(free_port()).with_limits(bioc_limits(&server));
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert_eq!(
        fx.installs(),
        [
            biocversion_from_bioc(None, "3.24"),
            rematch_from_bioc(None, "3.24")
        ]
    );
    r.stop(&log).await;
}

/// An app that lists BiocVersion itself installs it once, in its place.
#[tokio::test]
async fn biocversion_missing_is_not_added_twice() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["BiocVersion", "rematch"]}));
    let mut manifest = needs(&["shiny", "BiocVersion", "rematch"]);
    manifest["bioconductor"] = per_user();
    fx.dependencies(manifest);
    let server = serve(vec![ok(BIOC_CONFIG.as_bytes())]);
    let r = fx.native_r(free_port()).with_limits(bioc_limits(&server));
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert_eq!(
        fx.installs(),
        [
            biocversion_from_bioc(None, "3.24"),
            rematch_from_bioc(None, "3.24")
        ]
    );
    r.stop(&log).await;
}

/// Neither a per-user field nor a Bioconductor address: no probe.
#[tokio::test]
async fn a_cran_only_app_reads_no_biocversion() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"]}));
    fx.dependencies(needs(&["shiny", "rematch"]));
    let r = fx.native_r(free_port());
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert!(fx.logged("biocversion ").is_empty(), "{:?}", fx.log());
    assert_eq!(fx.logged("install "), ["rematch .libPaths()[1L]"]);
    r.stop(&log).await;
}

// The install prompt lists BiocVersion, or names it as maybe.

/// The one `awaiting_install_confirmation` status of a start.
async fn the_prompt(log: &StatusLog) -> Status {
    let asked = with_phase(log, Phase::AwaitingInstallConfirmation).await;
    assert_eq!(asked.len(), 1, "{asked:#?}");
    asked.into_iter().next().expect("one prompt")
}

/// A per-user app that saved no releases: the prompt cannot tell whether
/// the library's BiocVersion is kept, so it names BiocVersion without
/// counting it. The prompt reads only the saved releases, and after Skip
/// nothing is fetched.
#[tokio::test]
async fn the_prompt_names_biocversion_as_maybe() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"], "biocversion": "3.23.1"}));
    fx.dependencies(with_bioconductor(json!({"per_user": true, "releases": []})));
    let server = serve(vec![ok(BIOC_CONFIG.as_bytes())]);
    let r = fx
        .answered(prompting(), vec![LifecycleAction::SkipInstall])
        .with_limits(bioc_limits(&server));
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    let asked = the_prompt(&log).await;
    assert_eq!(
        asked.message.as_deref(),
        Some("1 package needs to be installed, plus BiocVersion if the library does not have it")
    );
    assert_eq!(detail(&asked)["missing"], json!(["rematch"]));
    assert_eq!(detail(&asked)["maybe"], json!(["BiocVersion"]));
    assert_eq!(server.connections(), 0);
    r.stop(&log).await;
}

/// a947dca:tests/js/native-r.test.js:544-565: a stop while the prompt's
/// BiocVersion probe runs ends it, and the start settles as superseded
/// with no prompt and no fetch.
#[tokio::test]
async fn a_stop_during_the_prompts_probe_shows_no_prompt() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"], "biocversion_hangs": true}));
    fx.dependencies(with_bioconductor(per_user()));
    let server = serve(vec![ok(BIOC_CONFIG.as_bytes())]);
    let r = Arc::new(
        fx.answered(prompting(), Vec::new())
            .with_limits(bioc_limits(&server)),
    );
    let log = StatusLog::new();
    let starting = tokio::spawn({
        let (r, log) = (r.clone(), log.clone());
        async move { r.start(log).await }
    });
    assert!(
        wait_until(|| !fx.logged("biocversion ").is_empty(), LIMIT).await,
        "{:?}",
        fx.log()
    );

    timeout(LIMIT, r.stop(&log)).await.expect("the stop ends");
    let result = timeout(LIMIT, starting)
        .await
        .expect("the start ends")
        .expect("the start task");
    assert_eq!(result, Err(StartError::Superseded));
    assert!(
        with_phase(&log, Phase::AwaitingInstallConfirmation)
            .await
            .is_empty(),
        "{:#?}",
        statuses(&log).await
    );
    assert_eq!(server.connections(), 0);
}

/// First case: the prompt reads BiocVersion in the check's library, R's
/// default ones, which have 3.24, so it counts rematch alone; the install
/// reads the answered library, which lacks it, so BiocVersion installs first.
#[tokio::test]
async fn the_prompt_reads_the_checks_library() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({
        "missing": ["rematch"],
        "biocversion": "3.24.0",
        "biocversion_default_only": true
    }));
    fx.dependencies(with_bioconductor(per_user_3_24()));
    let server = serve(vec![ok(BIOC_CONFIG.as_bytes())]);
    let r = fx
        .answered(prompting(), vec![install(Some("app-local"))])
        .with_limits(bioc_limits(&server));
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    let asked = the_prompt(&log).await;
    assert_eq!(detail(&asked)["missing"], json!(["rematch"]));
    assert_eq!(detail(&asked)["maybe"], json!([]));
    let app_local = fx.app_local();
    assert_eq!(
        fx.installs(),
        [
            biocversion_from_bioc(Some(&app_local), "3.24"),
            rematch_from_bioc(Some(&app_local), "3.24")
        ]
    );
    r.stop(&log).await;
}

/// Second case: a configured `lib_path` gives the check, and so the prompt, a
/// library without BiocVersion, so the prompt counts it; the answer `system`
/// gives the install R's default libraries, which have it, so rematch alone
/// installs.
#[tokio::test]
async fn a_configured_library_decides_the_prompt_and_the_answer_the_install() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({
        "missing": ["rematch"],
        "biocversion": "3.24.0",
        "biocversion_default_only": true
    }));
    fx.dependencies(with_bioconductor(per_user_3_24()));
    let server = serve(vec![ok(BIOC_CONFIG.as_bytes())]);
    let settings = Settings {
        prompt_before_install: true,
        lib_path: Some("app-local".into()),
        ..Settings::default()
    };
    let r = fx
        .answered(settings, vec![install(Some("system"))])
        .with_limits(bioc_limits(&server));
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert_eq!(
        fx.probes(),
        [
            (biocversion_code(), Some(as_given(&fx.app_local()))),
            (biocversion_code(), None)
        ]
    );
    let asked = the_prompt(&log).await;
    assert_eq!(
        asked.message.as_deref(),
        Some("2 packages need to be installed")
    );
    assert_eq!(detail(&asked)["missing"], json!(["BiocVersion", "rematch"]));
    assert_eq!(detail(&asked)["maybe"], json!([]));
    assert_eq!(fx.installs(), [rematch_from_bioc(None, "3.24")]);
    r.stop(&log).await;
}

/// a947dca:tests/js/native-r.test.js:474-490 and :516-525: an app whose
/// `repos` hold a Bioconductor address counts BiocVersion at the prompt when
/// the library lacks it, and not when it has that release; nothing is
/// fetched.
#[tokio::test]
async fn an_address_apps_prompt_counts_biocversion() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let repos = cran_and_bioc_3_24();
    let cases = [
        (
            json!({"missing": ["rematch"]}),
            "2 packages need to be installed",
            vec!["BiocVersion", "rematch"],
        ),
        (
            json!({"missing": ["rematch"], "biocversion": "3.24.0"}),
            "1 package needs to be installed",
            vec!["rematch"],
        ),
    ];
    for (cfg, message, packages) in cases {
        let fx = Fixture::new(cfg);
        let mut manifest = needs(&["shiny", "rematch"]);
        manifest["repos"] = json!(repos);
        fx.dependencies(manifest);
        let server = serve(vec![status(404)]);
        let r = fx
            .answered(prompting(), vec![install(Some("app-local"))])
            .with_limits(bioc_limits(&server));
        let log = StatusLog::new();

        let started = start(&r, &log).await;
        assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
        assert_eq!(
            the_prompt(&log).await,
            Status::new(Phase::AwaitingInstallConfirmation, message).with_detail(json!({
                "missing": packages,
                "maybe": [],
                "all": ["shiny", "rematch"],
                "system_deps": []
            })),
            "{message}"
        );
        let lib = as_given(&fx.app_local());
        let installs: Vec<Installed> = packages
            .iter()
            .map(|package| Installed {
                package: (*package).to_owned(),
                lib: Some(lib.clone()),
                repos: Some(repos.clone()),
            })
            .collect();
        assert_eq!(fx.installs(), installs, "{message}");
        assert_eq!(server.connections(), 0, "{message}");
        r.stop(&log).await;
    }
}

/// A folder typed at the prompt whose path holds spaces, an
/// apostrophe and a letter outside ASCII. The chooser reads BiocVersion
/// there, BiocVersion and rematch install into it from one release, and
/// the app launches with it.
#[tokio::test]
async fn a_typed_folder_with_spaces_and_accents_gets_biocversion_first() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"missing": ["rematch"]}));
    let folder = fx.tmp.path().join("Zoë O'Brien libs");
    fx.dependencies(with_bioconductor(per_user()));
    let server = serve(vec![ok(BIOC_CONFIG.as_bytes())]);
    let typed = folder.to_str().expect("the folder as UTF-8");
    let r = fx
        .answered(prompting(), vec![install(Some(typed))])
        .with_limits(bioc_limits(&server));
    let log = StatusLog::new();

    let started = start(&r, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert_eq!(
        fx.probes(),
        [
            (biocversion_code(), None),
            (biocversion_code(), Some(typed.to_owned()))
        ]
    );
    let asked = the_prompt(&log).await;
    assert_eq!(
        asked.message.as_deref(),
        Some("2 packages need to be installed")
    );
    assert_eq!(detail(&asked)["missing"], json!(["BiocVersion", "rematch"]));
    assert_eq!(
        fx.installs(),
        [
            biocversion_from_bioc(Some(&folder), "3.24"),
            rematch_from_bioc(Some(&folder), "3.24")
        ]
    );
    assert_launches_with(&fx.log(), &folder);
    r.stop(&log).await;
}

// The three prompt rows of afb9f1e:tests/testthat/js/backend-lifecycle.js, ported for R.

/// A fake whose check finds rematch missing, an app that needs it, and a
/// backend that asks before installing, with no preset answer.
fn waits_to_install() -> (Fixture, Arc<NativeR>) {
    let fx = Fixture::new(json!({"missing": ["rematch"]}));
    fx.dependencies(needs(&["shiny", "rematch"]));
    let r = Arc::new(fx.answered(prompting(), Vec::new()));
    (fx, r)
}

/// Starts `r` in its own task and waits until the start waits at the
/// install prompt, as `promptStart` does
/// (afb9f1e:tests/testthat/js/backend-lifecycle.js:374-386).
async fn start_at_the_install_prompt(
    r: &Arc<NativeR>,
    log: &Arc<StatusLog>,
) -> tokio::task::JoinHandle<Result<u16, StartError>> {
    let starting = tokio::spawn({
        let (r, log) = (r.clone(), log.clone());
        async move { r.start(log).await }
    });
    let waiting = || {
        r.pending()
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
/// status of its own. Formerly
/// `a_stop_while_the_prompt_waits_settles_quietly`.
#[tokio::test]
async fn stop_settles_a_start_waiting_at_the_install_prompt() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let (fx, r) = waits_to_install();
    let log = StatusLog::new();
    let starting = start_at_the_install_prompt(&r, &log).await;

    let before = last_seq(&log).await;
    let stopping = tokio::spawn({
        let (r, log) = (r.clone(), log.clone());
        async move { r.stop(&log).await }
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
        [
            Status::new(Phase::StoppingServer, "Stopping R server..."),
            Status::bare(Phase::AppExit),
        ]
    );
    assert!(with_phase(&log, Phase::Error).await.is_empty());
    assert_eq!(r.pending(), None);
    assert!(fx.logged("install ").is_empty());
    assert!(!served(&fx.log()), "{:?}", fx.log());
}

/// afb9f1e:tests/testthat/js/backend-lifecycle.js:400-409: a newer start
/// settles the start waiting at the prompt as superseded within 2 s, starts
/// no R for it, and serves. The newer start finds nothing missing, so it
/// asks nothing.
#[tokio::test]
async fn a_newer_start_settles_a_start_waiting_at_the_install_prompt() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let (fx, r) = waits_to_install();
    let log = StatusLog::new();
    let first = start_at_the_install_prompt(&r, &log).await;
    fx.set(json!({"missing": []}));

    let second = start(&r, &log).await;
    assert!(second.is_ok(), "{second:?}: {:#?}", statuses(&log).await);
    let result = timeout(Duration::from_secs(2), first)
        .await
        .expect("the first start settles within 2 s")
        .expect("the start task");

    assert_eq!(result, Err(StartError::Superseded));
    let runs = fx.runs();
    assert_eq!(runs.len(), 1, "R started for the first start: {runs:?}");
    assert!(pid_alive(runs[0].pid), "the newer R is gone");
    assert_eq!(r.current_pid(), Some(runs[0].pid));
    assert_eq!(r.pending(), None);
    assert!(fx.logged("install ").is_empty());
    r.stop(&log).await;
}

/// afb9f1e:tests/testthat/js/backend-lifecycle.js:411-419: Skip from the
/// page, while the start waits, lets it go on and serve.
#[tokio::test]
async fn skipping_the_install_prompt_lets_the_start_go_on() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let (fx, r) = waits_to_install();
    let log = StatusLog::new();
    let starting = start_at_the_install_prompt(&r, &log).await;

    assert_eq!(
        r.answer(LifecycleAction::SkipInstall, Source::Page),
        Delivery::Delivered
    );
    let result = timeout(LIMIT, starting)
        .await
        .expect("the start ends")
        .expect("the start task");

    assert!(result.is_ok(), "{result:?}: {:#?}", statuses(&log).await);
    assert_eq!(r.pending(), None);
    assert!(fx.logged("install ").is_empty());
    assert!(served(&fx.log()), "{:?}", fx.log());
    r.stop(&log).await;
}

// `Backend::for_app` builds a suite's native app from its own folder
// under `<resources>/apps`, with the resources folder and the discoveries
// it is given.

/// A `shinytauri.json` for an R app with this `runtime_strategy`.
fn r_config(strategy: &str) -> ShellConfig {
    serde_json::from_value(json!({
        "app_name": "Suite",
        "app_slug": "suite",
        "backend": "native-r",
        "backend_config": {"runtime_strategy": strategy, "app_type": "r-shiny"},
        "server_port": free_port()
    }))
    .expect("a settings file")
}

/// `Backend::for_app` for the suite app in `<tmp>/apps/dash`, with `<tmp>`
/// as the resources folder and `r` as the R discovery.
fn dash(fx: &Fixture, cfg: &ShellConfig, r: RDiscovery) -> Backend {
    let discoveries = Discoveries {
        r,
        ..Discoveries::system()
    };
    Backend::for_app(cfg, &fx.app, fx.tmp.path(), &fx.home, &discoveries, true)
}

async fn start_backend(backend: &Backend, log: &Arc<StatusLog>) -> Result<u16, StartError> {
    timeout(LIMIT, backend.start(log.clone()))
        .await
        .expect("the start ends")
}

/// The `run` line, not the `cwd` one: a system R keeps the inherited
/// working folder.
#[tokio::test]
async fn for_app_runs_the_app_in_its_own_folder() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::with_app(&["apps", "dash"], json!({"mode": "serve"}));
    let backend = dash(&fx, &r_config("system"), fx.discovery());
    let log = StatusLog::new();

    let started = start_backend(&backend, &log).await;
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    let run = fx.run_number(1).await;
    let folder = fx.tmp.path().join("apps").join("dash");
    assert!(same_folder(&run.app, &folder), "{run:?}");
    backend.stop(&log).await;
}

/// The resources folder is the one given, never the app folder's parent
/// (`<tmp>/apps`), which holds no runtime.
#[tokio::test]
async fn for_app_finds_the_bundled_runtime_under_resources() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::with_app(&["apps", "dash"], json!({"mode": "serve"}));
    let bundled = fx.bundled_r(json!({"mode": "serve"}));
    let no_path_r = RDiscovery {
        command: fx.missing_rscript().into_os_string(),
        ..fx.discovery()
    };
    let backend = dash(&fx, &r_config("bundled"), no_path_r);
    let log = StatusLog::new();

    let started = start_backend(&backend, &log).await;
    let all = statuses(&log).await;
    assert!(started.is_ok(), "{started:?}: {all:#?}");
    assert!(
        all.iter().any(|s| s.phase == Phase::ServerReady),
        "{all:#?}"
    );
    let lines = log_lines(bundled.parent().expect("the fake's folder"));
    let runs = runs_in(&lines);
    let folder = fx.tmp.path().join("apps").join("dash");
    assert!(
        runs.len() == 1 && same_folder(&runs[0].app, &folder),
        "{runs:?}"
    );
    let code = launch_line(&lines).expect("the launch code");
    let library = fx.bundled_library().to_string_lossy().replace('\\', "/");
    let prefix = format!(".libPaths(c(\"{library}\", .libPaths())); ");
    assert!(code.starts_with(&prefix), "{code}");
    backend.stop(&log).await;
}

/// An app's runtime manifest is read from its own folder.
#[tokio::test]
async fn for_app_reads_the_runtime_manifest_from_the_app_folder() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::with_app(&["apps", "dash"], json!({"mode": "serve"}));
    std::fs::write(fx.app.join("runtime-manifest.json"), "not json")
        .expect("write runtime-manifest.json");
    let backend = dash(&fx, &r_config("auto-download"), fx.discovery());
    let log = StatusLog::new();

    assert_eq!(
        start_backend(&backend, &log).await,
        Err(StartError::Reported)
    );
    let manifest = fx
        .tmp
        .path()
        .join("apps")
        .join("dash")
        .join("runtime-manifest.json");
    let expected = format!("Could not parse {}", manifest.display());
    let last = last_status(&log).await;
    assert!(
        last.phase == Phase::Error
            && last
                .message
                .as_deref()
                .is_some_and(|message| message.contains(&expected)),
        "{last:?}"
    );
    assert!(fx.log().is_empty(), "the PATH R ran: {:?}", fx.log());
}
