//! The language-free core of the native backends, on the start
//! generation in [`super::generation`]: the runtime a runtime manifest names, the saved runtime and the picker, the port, the
//! launch with its readiness wait and its crash and exit reports, the stop,
//! and the backend's prompt. Each language gives its texts as a
//! [`Texts`].

use std::ffi::{OsStr, OsString};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::task::JoinHandle;
use tokio::time::timeout;

use super::generation::{Attempt, Current, Shared};
use super::{StartError, UsageTarget};
use crate::bioc::{BIOC_CONFIG_URL, BIOC_FETCH_LIMIT};
use crate::config::ShellConfig;
use crate::debug::{self, Level};
use crate::download::{
    DownloadLimits, Failure, Online, check_online, client, install_runtime, redirect_check,
};
use crate::logfile;
use crate::ports::{PortConflict, choose_port};
use crate::preferences::{
    DEFAULT_SLUG, LibContext, LibTarget, PrefKeys, Preferences, app_dir, create_library, pref_keys,
    preferences_path, read_preferences, resolve_lib_choice, save_preference, saved_lib_choice,
    slug_or_default,
};
use crate::process::{
    Cancel, ChildSpec, ExitInfo, OUTPUT_WAIT, Pipes, STDERR_TAIL_BYTES, STOP_GRACE, StderrTail,
    Supervised, ToolEnd, ToolRun, run_short, run_tool, spawn_reader, start_group,
};
use crate::prompt::{
    Answered, LifecycleAction, PromptKind, Prompts, Source, refused_answer_message,
};
use crate::py_launch::{self, PIP_LIMIT, PY_CHECK_LIMIT, VENV_LIMIT};
use crate::r_install::LockLimits;
use crate::r_launch::{
    self, LinuxFamily, Os, R_COMMAND_LIMIT, R_INSTALL_LIMIT, SYSDEP_CHECK_LIMIT,
    system_deps_command,
};
use crate::readiness::{POLL_INTERVAL, Readiness, format_seconds, wait_for_server};
use crate::runtime_manifest::{
    ManifestRead, RuntimeManifest, offline_message, read_runtime_manifest, setup_failed,
};
use crate::runtimes::{Candidate, Lang, RuntimeSource, bundled_debug_line, cached_executable};
use crate::status::{Phase, Status, StatusLog};
use crate::versions::{first_version, meets_minimum};

/// A language's texts and status rules for the launch and the stop.
pub struct Texts {
    /// The language, which names the process in log lines.
    pub lang: Lang,
    /// `starting_server`, sent before the process starts.
    pub starting: &'static str,
    /// `server_ready`.
    pub ready: &'static str,
    /// `stopping_server`.
    pub stopping: &'static str,
    /// `error` for a process that ended with code 0 before its server
    /// answered.
    pub exited_early: &'static str,
    /// `server_crashed`, before ` (signal <S>)` or ` (code <C>)`.
    pub crash_prefix: &'static str,
    /// `error` for a process that could not be started, from the OS's error.
    pub start_failed: fn(&str) -> String,
    /// `error` for a server that did not answer in time, from the time
    /// waited, such as `1.5 seconds`.
    pub timeout: fn(&str) -> String,
    /// The `starting_server` message for a line of stderr, if any.
    pub stderr_rule: fn(&str) -> Option<String>,
    /// Whether the first `starting_server` and `server_ready` carry `port`,
    /// and `port_conflict` carries `attempted` and `next`.
    pub ports_in_status: bool,
    /// Whether `stopping_server` is sent only when a process exists.
    pub stopping_needs_process: bool,
    /// What goes before each report of the runtime download on
    /// `downloading_runtime`.
    pub download_prefix: &'static str,
    /// The install prompt's message, from the number of packages it lists
    /// and the names it adds without counting.
    pub prompt_message: fn(usize, &[String]) -> String,
    /// Whether the install prompt's detail carries `maybe`.
    pub sends_maybe: bool,
    /// The server's row in Resource Usage.
    pub usage_label: &'static str,
}

/// The texts for R.
pub const R_TEXTS: Texts = Texts {
    lang: Lang::R,
    starting: "Starting R Shiny server...",
    ready: "R Shiny server ready",
    stopping: "Stopping R server...",
    exited_early: "R exited before the Shiny server was ready.",
    crash_prefix: "R process exited unexpectedly",
    start_failed: r_start_failed,
    timeout: r_timeout,
    stderr_rule: r_launch::starting_message,
    ports_in_status: false,
    stopping_needs_process: false,
    download_prefix: "[Runtime] ",
    prompt_message: r_prompt_message,
    sends_maybe: true,
    usage_label: "R server",
};

/// The texts of the Python launch.
pub const PY_TEXTS: Texts = Texts {
    lang: Lang::Python,
    starting: "Starting Python Shiny server...",
    ready: "Python Shiny server ready",
    stopping: "Stopping Python Shiny server...",
    exited_early: "Python exited before the Shiny server was ready.",
    crash_prefix: "Python process exited unexpectedly",
    start_failed: py_start_failed,
    timeout: py_timeout,
    stderr_rule: py_launch::starting_message,
    ports_in_status: true,
    stopping_needs_process: true,
    download_prefix: "",
    prompt_message: py_prompt_message,
    sends_maybe: false,
    usage_label: "Python server",
};

fn r_start_failed(err: &str) -> String {
    format!("Failed to start Rscript: {err}\n\nIs R installed and Rscript on your PATH?")
}

fn r_timeout(waited: &str) -> String {
    format!("R Shiny server failed to start within {waited}.")
}

fn py_start_failed(err: &str) -> String {
    format!("Failed to start Python: {err}\n\nIs Python installed and on your PATH?")
}

fn py_timeout(waited: &str) -> String {
    format!("Python Shiny server failed to start within {waited}.")
}

/// R's install prompt message (a947dca:inst/electron/backends/native-r.js:576-586): `1 package needs`
/// or `<n> packages need`, `to be installed`, then the `maybe` names, which
/// the install adds only if the library lacks them.
fn r_prompt_message(listed: usize, maybe: &[String]) -> String {
    let count = if listed == 1 {
        "1 package needs".to_owned()
    } else {
        format!("{listed} packages need")
    };
    let also = if maybe.is_empty() {
        String::new()
    } else {
        format!(
            ", plus {} if the library does not have it",
            maybe.join(", ")
        )
    };
    format!("{count} to be installed{also}")
}

/// Python's install prompt message
/// (a947dca:inst/electron/backends/native-py.js:416-419).
fn py_prompt_message(listed: usize, _maybe: &[String]) -> String {
    format!("{listed} packages need to be installed")
}

impl Texts {
    /// `status`, with `port` for a language that sends it.
    fn with_port(&self, status: Status, port: u16) -> Status {
        if self.ports_in_status {
            status.with_port(port)
        } else {
            status
        }
    }

    /// The `port_conflict` for `conflict`. R sends only the message;
    /// `attempted` and `next` are Python's.
    fn conflict_status(&self, conflict: PortConflict) -> Status {
        let PortConflict {
            attempted,
            next,
            message,
        } = conflict;
        let status = Status::new(Phase::PortConflict, message);
        if self.ports_in_status {
            status.with_conflict(attempted, next)
        } else {
            status
        }
    }
}

/// What a native backend reads from `shinytauri.json` beyond the port and
/// the start-up limit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// `runtime_strategy` is `auto-download`: a runtime manifest may name a
    /// runtime to download.
    pub auto_download: bool,
    /// `runtime_strategy` is `system`: the gate of the Bioconductor chooser.
    pub system_strategy: bool,
    /// The app's folder name under `.shinytauri`.
    pub slug: String,
    /// Ask before installing missing packages.
    pub prompt_before_install: bool,
    /// Offer the runtime picker when the system has several runtimes.
    pub prompt_runtime_version: bool,
    /// `backend_config.lib_path`.
    pub lib_path: Option<String>,
    /// How long a stop waits for a canceled start to settle.
    pub shutdown_timeout: Duration,
    /// The app is one of a suite's: a Python app then keeps its own saved
    /// runtime, library choice and `app-local` library.
    pub suite: bool,
}

impl Settings {
    /// The settings in `cfg`, for an app that is not in a suite.
    pub fn from_config(cfg: &ShellConfig) -> Settings {
        let backend = &cfg.backend_config;
        Settings {
            auto_download: backend.runtime_strategy == "auto-download",
            system_strategy: backend.runtime_strategy == "system",
            slug: slug_or_default(backend.app_slug.as_deref()),
            prompt_before_install: backend.prompt_before_install,
            prompt_runtime_version: backend.prompt_runtime_version,
            lib_path: backend.lib_path.clone(),
            shutdown_timeout: Duration::from_millis(cfg.shutdown_timeout),
            suite: false,
        }
    }
}

impl Default for Settings {
    /// A `system` app with no slug, no prompts and `shinytauri.json`'s
    /// default shutdown timeout of 10 s, not in a suite.
    fn default() -> Settings {
        Settings {
            auto_download: false,
            system_strategy: true,
            slug: DEFAULT_SLUG.to_string(),
            prompt_before_install: false,
            prompt_runtime_version: false,
            lib_path: None,
            shutdown_timeout: Duration::from_secs(10),
            suite: false,
        }
    }
}

/// Every limit a native start runs under. Tests shorten them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The R version probe, R package check, BiocVersion probe and Python
    /// version probes.
    pub command: Duration,
    /// Each Linux system library check.
    pub sysdep_check: Duration,
    /// Making the Python venv.
    pub venv: Duration,
    /// The Python package check.
    pub py_check: Duration,
    /// The pip install.
    pub pip: Duration,
    /// Each R package install.
    pub r_install: Duration,
    /// Fetching Bioconductor's `config.yaml`.
    pub bioc_fetch: Duration,
    /// Where Bioconductor's `config.yaml` is fetched from.
    pub bioc_url: String,
    /// The runtime download.
    pub download: DownloadLimits,
    /// The install lock's intervals and the install folder sweep's age.
    pub install_lock: LockLimits,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            command: R_COMMAND_LIMIT,
            sysdep_check: SYSDEP_CHECK_LIMIT,
            venv: VENV_LIMIT,
            py_check: PY_CHECK_LIMIT,
            pip: PIP_LIMIT,
            r_install: R_INSTALL_LIMIT,
            bioc_fetch: BIOC_FETCH_LIMIT,
            bioc_url: BIOC_CONFIG_URL.to_string(),
            download: DownloadLimits::default(),
            install_lock: LockLimits::default(),
        }
    }
}

/// The runtime a start uses, and where it came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub path: OsString,
    pub source: RuntimeSource,
}

/// A test's hook on the moment a backend's process has started.
pub(crate) type StartedHook = Arc<dyn Fn(u32) + Send + Sync>;

/// What a native backend holds whatever its language, and the steps of a
/// start that do not depend on it.
pub(crate) struct Core {
    texts: &'static Texts,
    preferred_port: u16,
    startup_timeout: Duration,
    /// The folder that holds `runtime/` and `app/`.
    pub(crate) resources: PathBuf,
    /// The wrapper home, whose `.shinytauri` holds the app's own files.
    pub(crate) home: PathBuf,
    /// The folder an R install makes its private folder in.
    pub(crate) temp: PathBuf,
    pub(crate) settings: Settings,
    pub(crate) limits: Limits,
    /// The backend's one prompt.
    pub(crate) prompts: Prompts,
    /// For tests: runs with the process id as soon as the process has
    /// started, before the start makes it the current process and while it
    /// holds the lock that a stop waits on.
    pub(crate) started_hook: Option<StartedHook>,
    pub(crate) shared: Arc<Shared<Supervised>>,
}

impl Core {
    /// A core with `texts` for the app in `app_dir`. Until they are set, the
    /// resources folder and the home are `app_dir`'s parent, so a backend
    /// made without a home never writes into the user's, and the temporary
    /// folder is the system's.
    pub(crate) fn new(
        texts: &'static Texts,
        app_dir: &Path,
        preferred_port: u16,
        startup_timeout: Duration,
    ) -> Core {
        let parent = app_dir.parent().unwrap_or(app_dir).to_path_buf();
        Core {
            texts,
            preferred_port,
            startup_timeout,
            resources: parent.clone(),
            home: parent,
            temp: std::env::temp_dir(),
            settings: Settings::default(),
            limits: Limits::default(),
            prompts: Prompts::new(Vec::new()),
            started_hook: None,
            shared: Arc::new(Shared::new()),
        }
    }

    /// Whether the current process runs.
    pub(crate) fn is_running(&self) -> bool {
        self.shared
            .lock()
            .as_ref()
            .is_some_and(|current| current.held.has_exited().is_none())
    }

    /// The current process's id.
    pub(crate) fn current_pid(&self) -> Option<u32> {
        self.shared
            .lock()
            .as_ref()
            .map(|current| current.held.pid())
    }

    /// What Resource Usage reads: the process whose server is
    /// ready, while it runs.
    pub(crate) fn usage_target(&self) -> UsageTarget {
        let label = self.texts.usage_label;
        match self.shared.serving() {
            Some(child) if child.has_exited().is_none() => UsageTarget::Process {
                label,
                pid: child.pid(),
            },
            _ => UsageTarget::NotServing(label),
        }
    }

    /// Supersedes and cancels every earlier start and drops its prompt, and gives the new start.
    pub(crate) fn begin(&self) -> Attempt<Supervised> {
        let attempt = self.shared.attempt();
        self.prompts.drop_pending();
        attempt
    }

    /// The preferred port, or one the OS picks with two `port_conflict`
    /// statuses.
    pub(crate) fn pick_port(&self, generation: u64, log: &StatusLog) -> Result<u16, StartError> {
        let choice = choose_port(self.preferred_port);
        self.shared.check(generation)?;
        let choice = choice
            .map_err(|err| StartError::Failed(format!("Could not find a free port: {err}")))?;
        for conflict in choice.conflicts {
            self.shared
                .push(generation, log, self.texts.conflict_status(conflict))?;
        }
        Ok(choice.port)
    }

    /// The app's own folder, `<home>/.shinytauri/apps/<slug>`: its
    /// preferences, and the working folder of a bundled or downloaded
    /// runtime's processes.
    pub(crate) fn work_dir(&self) -> PathBuf {
        app_dir(&self.home, &self.settings.slug)
    }

    /// Makes [`Core::work_dir`] and gives it, for the first process that
    /// runs in it. A folder that cannot be made fails the start with
    /// `Could not create <dir>: <error>`.
    pub(crate) fn make_work_dir(&self, generation: u64) -> Result<PathBuf, StartError> {
        let dir = self.work_dir();
        let made = std::fs::create_dir_all(&dir);
        self.shared.check(generation)?;
        made.map_err(|err| {
            StartError::Failed(format!("Could not create {}: {err}", dir.display()))
        })?;
        Ok(dir)
    }

    /// The first two steps of finding the runtime. The bundled runtime,
    /// whatever the strategy, when `bundled` names one (its executable and its
    /// `runtime_found` message); else, under `auto-download` with a runtime
    /// manifest, the cached or downloaded runtime. `None` sends the start on
    /// to the system's runtime.
    pub(crate) async fn bundled_or_downloaded(
        &self,
        attempt: &Attempt<Supervised>,
        log: &StatusLog,
        bundled: Option<(PathBuf, String)>,
        app_dir: &Path,
        os: Os,
    ) -> Result<Option<Found>, StartError> {
        if let Some((exe, message)) = bundled {
            let status = Status::new(Phase::RuntimeFound, message);
            self.shared.push(attempt.generation, log, status)?;
            debug::debug(&bundled_debug_line(self.texts.lang, &exe));
            return Ok(Some(Found {
                path: exe.into_os_string(),
                source: RuntimeSource::Bundled,
            }));
        }
        let downloaded = self.manifest_runtime(attempt, log, app_dir, os).await?;
        Ok(downloaded.map(|path| Found {
            path,
            source: RuntimeSource::Downloaded,
        }))
    }

    /// The first of `commands` whose `<command> --version`, run as `child`
    /// builds it for at most `limits.command`, ends with status 0, with
    /// `runtime_found` `Found <Lang>: <command>`. `None` when none answers.
    pub(crate) async fn path_command(
        &self,
        attempt: &Attempt<Supervised>,
        log: &StatusLog,
        commands: &[OsString],
        child: impl Fn(&OsStr) -> ChildSpec,
    ) -> Result<Option<OsString>, StartError> {
        for command in commands {
            let probe = child(command.as_os_str()).arg("--version");
            let answer =
                unless_canceled(&attempt.cancel, run_short(&probe, self.limits.command)).await?;
            self.shared.check(attempt.generation)?;
            match answer {
                Ok(_) => {
                    let status = found_status(self.texts.lang, command);
                    self.shared.push(attempt.generation, log, status)?;
                    return Ok(Some(command.clone()));
                }
                Err(why) => debug::debug(&format!(
                    "{} --version failed ({why})",
                    Path::new(command).display()
                )),
            }
        }
        Ok(None)
    }

    /// The newest of the common-location `candidates`, given newest first,
    /// else `fallback`, which then fails to start with a clear error. With two
    /// or more, `runtime_found`
    /// `Found <n> <Lang> installations, using <Lang> <v>` with
    /// `detail.versions` comes first
    /// (afb9f1e:inst/electron/backends/utils.js:322-336); then
    /// `Found <Lang>: <path>` for the one used.
    pub(crate) fn use_newest(
        &self,
        generation: u64,
        log: &StatusLog,
        candidates: &[Candidate],
        fallback: &OsStr,
    ) -> Result<OsString, StartError> {
        let name = self.texts.lang.name();
        if let [newest, _, ..] = candidates {
            let message = format!(
                "Found {} {name} installations, using {name} {}",
                candidates.len(),
                newest.version
            );
            let status = Status::new(Phase::RuntimeFound, message)
                .with_detail(json!({"versions": versions_detail(candidates)}));
            self.shared.push(generation, log, status)?;
        }
        let exe = candidates.first().map_or_else(
            || fallback.to_os_string(),
            |newest| newest.path.clone().into_os_string(),
        );
        self.shared
            .push(generation, log, found_status(self.texts.lang, &exe))?;
        Ok(exe)
    }

    /// The last steps of finding the runtime: the system runtime `found`, with
    /// the common-location candidates when finding it scanned them, unless a
    /// saved `runtime_path` or the picker replaces it. The picker offers
    /// `scanned`, or what `scan` gives when finding it scanned nothing, so the
    /// common locations are scanned once per start.
    pub(crate) async fn saved_or_picked(
        &self,
        attempt: &Attempt<Supervised>,
        log: &StatusLog,
        (found, scanned): (OsString, Option<Vec<Candidate>>),
        scan: impl Future<Output = Result<Vec<Candidate>, StartError>>,
    ) -> Result<Found, StartError> {
        let path = match self.saved_runtime(attempt.generation, log)? {
            Some(saved) => saved,
            None if self.settings.prompt_runtime_version => {
                let candidates = match scanned {
                    Some(candidates) => candidates,
                    None => scan.await?,
                };
                let picked = self.pick_runtime(attempt, log, &candidates).await?;
                picked.unwrap_or(found)
            }
            None => found,
        };
        Ok(Found {
            path,
            source: RuntimeSource::System,
        })
    }

    /// Stops the start when the runtime that `probe` asks for its version
    /// is older than `minimum`, with the `error` `too_old(<version>)` and
    /// `detail {found, required}`; otherwise gives the version it printed.
    /// A probe that fails, times out or prints no version gives none and
    /// lets the start go on.
    pub(crate) async fn check_version(
        &self,
        attempt: &Attempt<Supervised>,
        log: &StatusLog,
        probe: &ChildSpec,
        minimum: &str,
        too_old: fn(&str) -> String,
    ) -> Result<Option<String>, StartError> {
        let answer =
            unless_canceled(&attempt.cancel, run_short(probe, self.limits.command)).await?;
        self.shared.check(attempt.generation)?;
        let what = format!("the {} version", self.texts.lang.name());
        let version = match answer.map(|stdout| first_version(&stdout)) {
            Ok(Some(version)) => version,
            Ok(None) => {
                inconclusive(&what, "it printed no version");
                return Ok(None);
            }
            Err(why) => {
                inconclusive(&what, &why);
                return Ok(None);
            }
        };
        if meets_minimum(&version, minimum) {
            return Ok(Some(version));
        }
        let status = Status::new(Phase::Error, too_old(&version))
            .with_detail(json!({"found": version, "required": minimum}));
        self.shared.push(attempt.generation, log, status)?;
        Err(StartError::Reported)
    }

    /// Under `auto-download`, the runtime the app's runtime manifest names: the one already in its `install_path`, else one downloaded
    /// there now, with `runtime_found` `Found <Lang>: <path>`
    /// for either. `None` when the app is not `auto-download`
    /// or has no manifest. A manifest the start cannot use, or a download
    /// that fails, ends the start with `error`: it never falls back to a
    /// system runtime.
    pub(crate) async fn manifest_runtime(
        &self,
        attempt: &Attempt<Supervised>,
        log: &StatusLog,
        app_dir: &Path,
        os: Os,
    ) -> Result<Option<OsString>, StartError> {
        if !self.settings.auto_download {
            return Ok(None);
        }
        let lang = self.texts.lang;
        let manifest = match read_runtime_manifest(app_dir, lang, &self.home) {
            ManifestRead::Absent => return Ok(None),
            ManifestRead::Invalid(reason) => {
                return self.setup_error(attempt.generation, log, &reason, &reason);
            }
            ManifestRead::Ready { manifest, warnings } => {
                for warning in &warnings {
                    debug::log(Level::Warn, warning);
                }
                manifest
            }
        };
        let exe = match cached_executable(lang, &manifest.install_path, os) {
            Some(exe) => exe,
            None => self.download(attempt, log, &manifest, os).await?,
        };
        let exe = exe.into_os_string();
        self.shared
            .push(attempt.generation, log, found_status(lang, &exe))?;
        Ok(Some(exe))
    }

    /// Downloads `manifest`'s runtime and gives its executable. A URL that is
    /// refused, or one that cannot be read, fails before any connection. The
    /// online check, the transfer and the extraction end when the start is
    /// canceled.
    async fn download(
        &self,
        attempt: &Attempt<Supervised>,
        log: &StatusLog,
        manifest: &RuntimeManifest,
        os: Os,
    ) -> Result<PathBuf, StartError> {
        let (shared, generation, lang) = (&self.shared, attempt.generation, self.texts.lang);
        let (url, limits) = (&manifest.download_url, &self.limits.download);
        if let Err(reason) = redirect_check(url, 0, limits.allow_http) {
            return self.setup_error(generation, log, &reason, &reason);
        }
        match unless_canceled(&attempt.cancel, check_online(url, limits)).await? {
            Online::Yes => {}
            Online::No => {
                // The friendly text alone, with no second error.
                shared.push(
                    generation,
                    log,
                    Status::new(Phase::Error, offline_message(lang)),
                )?;
                return Err(StartError::Reported);
            }
            Online::Failed(reason) => return self.setup_error(generation, log, &reason, &reason),
        }
        let opening = format!("Downloading {} runtime...", lang.name());
        shared.push(
            generation,
            log,
            Status::new(Phase::DownloadingRuntime, opening).with_percent(-1),
        )?;
        let client = match client(limits) {
            Ok(client) => client,
            Err(reason) => return self.setup_error(generation, log, &reason, &reason),
        };
        let prefix = self.texts.download_prefix;
        let mut report = |text: String, percent: i64| {
            let status = Status::new(Phase::DownloadingRuntime, format!("{prefix}{text}"))
                .with_percent(percent);
            // A superseded start shows nothing.
            let _ = shared.push(generation, log, status);
        };
        let installed =
            install_runtime(manifest, os, &client, limits, &mut report, &attempt.cancel).await;
        match installed {
            Ok(exe) => Ok(exe),
            Err(Failure::Canceled) => Err(StartError::Superseded),
            Err(Failure::Failed { reason, stderr }) => {
                self.setup_error(generation, log, &reason, &stderr)
            }
        }
    }

    /// Ends the start with `error` `Failed to set up <Lang> runtime:
    /// <reason>`, with `stderr` in the details box.
    fn setup_error<T>(
        &self,
        generation: u64,
        log: &StatusLog,
        reason: &str,
        stderr: &str,
    ) -> Result<T, StartError> {
        let status = Status::new(Phase::Error, setup_failed(self.texts.lang, reason))
            .with_detail(json!({"stderr": stderr}));
        self.shared.push(generation, log, status)?;
        Err(StartError::Reported)
    }

    /// The app's `preferences.json`.
    pub(crate) fn prefs_path(&self) -> PathBuf {
        preferences_path(&self.home, &self.settings.slug)
    }

    /// The keys this app reads and saves in its `preferences.json`.
    pub(crate) fn pref_keys(&self) -> PrefKeys {
        pref_keys(self.texts.lang, self.settings.suite)
    }

    /// The saved runtime path, when the file it names exists, with
    /// `runtime_found` `Using saved <Lang>: <path>`. A saved path that does
    /// not exist is ignored with a WARN line, and the key stays. An empty
    /// one is none, as shinyelectron's `if (prefs.runtime_path)`.
    pub(crate) fn saved_runtime(
        &self,
        generation: u64,
        log: &StatusLog,
    ) -> Result<Option<OsString>, StartError> {
        let prefs = read_preferences(&self.prefs_path(), self.pref_keys());
        let Some(saved) = prefs.runtime_path.filter(|path| !path.is_empty()) else {
            return Ok(None);
        };
        if !Path::new(&saved).exists() {
            debug::log(
                Level::Warn,
                &format!("Saved runtime {saved} does not exist; ignoring it"),
            );
            return Ok(None);
        }
        let message = format!("Using saved {}: {saved}", self.texts.lang.name());
        self.shared
            .push(generation, log, Status::new(Phase::RuntimeFound, message))?;
        Ok(Some(saved.into()))
    }

    /// With `prompt_runtime_version` and more than one common-location
    /// `candidate`, the runtime picker: `runtime_versions_found`
    /// `Found <n> <Lang> installations` with `detail.versions` in the order
    /// given, newest first, then the answer.
    ///
    /// A `select_runtime` whose path is one offered (the same text) is saved
    /// under the runtime key of [`Core::pref_keys`] and gives
    /// `runtime_found` `Selected <Lang>: <path>`. A page answer that offers
    /// another path is logged at WARN and the picker waits again. A preset
    /// answer that does not fit, of another type or with a path not
    /// offered, ends the start.
    pub(crate) async fn pick_runtime(
        &self,
        attempt: &Attempt<Supervised>,
        log: &StatusLog,
        candidates: &[Candidate],
    ) -> Result<Option<OsString>, StartError> {
        if !self.settings.prompt_runtime_version || candidates.len() < 2 {
            return Ok(None);
        }
        let (shared, generation, lang) = (&self.shared, attempt.generation, self.texts.lang);
        let message = format!("Found {} {} installations", candidates.len(), lang.name());
        let status = Status::new(Phase::RuntimeVersionsFound, message)
            .with_detail(json!({"versions": versions_detail(candidates)}));
        shared.push(generation, log, status)?;
        loop {
            let answer = self
                .wait_for_answer(attempt, PromptKind::Runtime, Phase::RuntimeVersionsFound)
                .await?;
            let path = match &answer.action {
                LifecycleAction::SelectRuntime { runtime_path } => runtime_path.as_deref(),
                _ => None,
            };
            // The text compared is the one `detail.versions` offered.
            let offered = path.and_then(|path| {
                candidates
                    .iter()
                    .find(|c| c.path.to_string_lossy() == path)
                    .map(|c| (path, &c.path))
            });
            if let Some((text, path)) = offered {
                self.save_pref(self.pref_keys().runtime_path, text);
                let message = format!("Selected {}: {text}", lang.name());
                shared.push(generation, log, Status::new(Phase::RuntimeFound, message))?;
                return Ok(Some(path.clone().into_os_string()));
            }
            if answer.source == Source::Preset {
                let message = refused_answer_message(&answer.action, Phase::RuntimeVersionsFound);
                shared.push(generation, log, Status::new(Phase::Error, message))?;
                return Err(StartError::Reported);
            }
            debug::log(
                Level::Warn,
                &format!(
                    "select_runtime: {} was not offered; ignored",
                    path.unwrap_or_default()
                ),
            );
        }
    }

    /// Merges `key` into the app's preferences: the runtime key of
    /// [`Core::pref_keys`] for the runtime picked, its library key for the
    /// library answered. A file that held no JSON object is replaced with a
    /// WARN line; a save that fails is logged at WARN, and the start goes on
    /// with the choice.
    pub(crate) fn save_pref(&self, key: &str, value: &str) {
        let file = self.prefs_path();
        match save_preference(&file, key, value) {
            Ok(false) => {}
            Ok(true) => debug::log(
                Level::Warn,
                &format!("Replacing unreadable preferences {}", file.display()),
            ),
            Err(err) => debug::log(
                Level::Warn,
                &format!("Could not write {}: {err}", file.display()),
            ),
        }
    }

    /// Registers the start's prompt of `kind`, shown with `phase`, and waits
    /// for its answer or the start's cancel. The check and the
    /// registration hold the lock that starts and stops bump the generation
    /// under, so a superseded start never replaces a newer start's prompt.
    /// A prompt dropped while the start is still current is asked again.
    pub(crate) async fn wait_for_answer(
        &self,
        attempt: &Attempt<Supervised>,
        kind: PromptKind,
        phase: Phase,
    ) -> Result<Answered, StartError> {
        let generation = attempt.generation;
        loop {
            let receiver = {
                let _current = self.shared.lock();
                self.shared.check(generation)?;
                self.prompts.ask(kind, generation, phase)
            };
            let answer = unless_canceled(&attempt.cancel, receiver).await?;
            self.shared.check(generation)?;
            if let Ok(answer) = answer {
                return Ok(answer);
            }
        }
    }

    /// What a library choice resolves against on `os`.
    pub(crate) fn lib_context(&self, os: Os) -> LibContext {
        LibContext {
            home: self.home.clone(),
            slug: self.settings.slug.clone(),
            lang: self.texts.lang,
            os,
            suite: self.settings.suite,
        }
    }

    /// The library choices of this start on `os`, each value
    /// resolved once, so a refused one logs its WARN line once.
    pub(crate) fn libraries(&self, os: Os) -> Libraries {
        let ctx = self.lib_context(os);
        let prefs = read_preferences(&self.prefs_path(), self.pref_keys());
        let saved = saved_lib_choice(&prefs, None, &ctx).map(|(_, target)| target);
        let lib = saved.clone().or_else(|| {
            let configured = self.settings.lib_path.as_deref();
            saved_lib_choice(&Preferences::default(), configured, &ctx).map(|(_, target)| target)
        });
        Libraries { ctx, saved, lib }
    }

    /// Whether the install prompt asks where missing packages go: with
    /// `prompt_before_install` and no usable library in the preferences
    /// (a configured `lib_path` never silences it).
    pub(crate) fn will_ask(&self, libraries: &Libraries) -> bool {
        self.settings.prompt_before_install && libraries.saved.is_none()
    }

    /// Where the missing packages go, or `None` after `skip_install`,
    /// which saves nothing and installs nothing.
    ///
    /// When [`Core::will_ask`], the install prompt asks, listing `listed`
    /// and naming `maybe`, which nothing else here reads.
    /// Otherwise, after naming any `system` libraries that are missing, the
    /// saved or configured library, else the runtime's default one; its
    /// folder is made first, since it may have been deleted since it was
    /// saved, as shinyelectron makes it before every install
    /// (afb9f1e:inst/electron/backends/dependency-checker.js:167-169,
    /// :268). A folder that cannot be made ends the start with
    /// `install_error`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn install_target(
        &self,
        attempt: &Attempt<Supervised>,
        log: &StatusLog,
        libraries: &Libraries,
        listed: &[String],
        maybe: &[String],
        all: &[String],
        system: &SystemLibraries,
    ) -> Result<Option<LibTarget>, StartError> {
        if self.will_ask(libraries) {
            let ctx = &libraries.ctx;
            let asked = self.ask_to_install(attempt, log, listed, maybe, all, system, ctx);
            return asked.await;
        }
        let generation = attempt.generation;
        if !system.missing.is_empty() {
            let names = system.missing.join(", ");
            let message = format!("System libraries may be needed: {names}");
            let status = Status::new(Phase::CheckingPackages, message);
            self.shared.push(generation, log, status)?;
        }
        let target = libraries.lib.clone().unwrap_or(LibTarget::System);
        if let Err(reason) = make_library(&target) {
            return self.install_error(generation, log, reason);
        }
        Ok(Some(target))
    }

    /// The install prompt: `awaiting_install_confirmation` with the
    /// language's message, the `listed` names as `missing`, the
    /// `maybe` names when the language sends them, `all` the app's packages
    /// and the system libraries, then the answer. Gives the library an
    /// `install` answer chose, or `None` after `skip_install`. A preset
    /// answer of another kind ends the start.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn ask_to_install(
        &self,
        attempt: &Attempt<Supervised>,
        log: &StatusLog,
        listed: &[String],
        maybe: &[String],
        all: &[String],
        system: &SystemLibraries,
        ctx: &LibContext,
    ) -> Result<Option<LibTarget>, StartError> {
        let (shared, generation) = (&self.shared, attempt.generation);
        let phase = Phase::AwaitingInstallConfirmation;
        let mut detail = json!({
            "missing": listed,
            "all": all,
            "system_deps": system.missing,
        });
        if self.texts.sends_maybe {
            detail["maybe"] = json!(maybe);
        }
        if let (Some(family), false) = (system.family, system.missing.is_empty()) {
            detail["system_deps_command"] = json!(system_deps_command(family, &system.missing));
        }
        let message = (self.texts.prompt_message)(listed.len(), maybe);
        shared.push(
            generation,
            log,
            Status::new(phase, message).with_detail(detail),
        )?;
        loop {
            let answer = self
                .wait_for_answer(attempt, PromptKind::Install, phase)
                .await?;
            match answer.action {
                LifecycleAction::SkipInstall => return Ok(None),
                LifecycleAction::Install { lib_path } => {
                    return self
                        .chosen_library(generation, log, lib_path, ctx)
                        .map(Some);
                }
                // A page answer of another kind never arrives: the prompt
                // keeps waiting for it.
                other if answer.source == Source::Preset => {
                    let message = refused_answer_message(&other, phase);
                    shared.push(generation, log, Status::new(Phase::Error, message))?;
                    return Err(StartError::Reported);
                }
                _ => {}
            }
        }
    }

    /// The library an `install` answer chose: `libPath`, or `system` when it
    /// is missing or empty. A choice that is refused, or a folder that
    /// cannot be made, ends the start with `install_error` and saves
    /// nothing; otherwise the choice is saved as sent, before any install.
    pub(crate) fn chosen_library(
        &self,
        generation: u64,
        log: &StatusLog,
        lib_path: Option<String>,
        ctx: &LibContext,
    ) -> Result<LibTarget, StartError> {
        let choice = lib_path
            .filter(|path| !path.is_empty())
            .unwrap_or_else(|| "system".to_owned());
        let target = match resolve_lib_choice(&choice, ctx) {
            Ok(target) => target,
            Err(reason) => return self.install_error(generation, log, reason),
        };
        if let Err(reason) = make_library(&target) {
            return self.install_error(generation, log, reason);
        }
        self.save_pref(self.pref_keys().lib_path, &choice);
        Ok(target)
    }

    /// Ends the start with `install_error` `message`, which fills no details
    /// box.
    pub(crate) fn install_error<T>(
        &self,
        generation: u64,
        log: &StatusLog,
        message: String,
    ) -> Result<T, StartError> {
        let status = Status::new(Phase::InstallError, message);
        self.shared.push(generation, log, status)?;
        Err(StartError::Reported)
    }

    /// Runs `spec` in its own process group for at most `limit`.
    /// The start's cancel stops it, and the start is then superseded;
    /// dropping the run instead would leave the process running.
    pub(crate) async fn run(
        &self,
        attempt: &Attempt<Supervised>,
        spec: &ChildSpec,
        limit: Duration,
    ) -> Result<ToolRun, StartError> {
        let run = run_tool(spec, Some(limit), &attempt.cancel).await;
        if run.end == ToolEnd::Canceled {
            return Err(StartError::Superseded);
        }
        self.shared.check(attempt.generation)?;
        Ok(run)
    }

    /// Starts `spec`, which serves the app on `port`, and waits for its
    /// server. A superseded start stops its own process and reports nothing.
    pub(crate) async fn launch(
        &self,
        attempt: &Attempt<Supervised>,
        log: Arc<StatusLog>,
        spec: &ChildSpec,
        port: u16,
    ) -> Result<u16, StartError> {
        let (shared, texts, generation) = (&self.shared, self.texts, attempt.generation);
        let starting = Status::new(Phase::StartingServer, texts.starting);
        shared.push(generation, &log, texts.with_port(starting, port))?;
        let tail = Arc::new(Mutex::new(StderrTail::new(STDERR_TAIL_BYTES)));
        let (child, pipes) = self.start_child(generation, &log, spec, &tail)?;

        let stderr = spawn_reader(pipes.stderr, {
            let (shared, log, tail) = (Arc::clone(shared), Arc::clone(&log), Arc::clone(&tail));
            move |line: &str, ended: bool| {
                // The tail joins the pieces of a long line.
                lock(&tail).push_piece(line, ended);
                debug::debug(&format!("[{} stderr] {line}", texts.lang.name()));
                if let Some(message) = (texts.stderr_rule)(line) {
                    // A superseded start shows nothing.
                    let _ = shared.push(
                        generation,
                        &log,
                        Status::new(Phase::StartingServer, message),
                    );
                }
            }
        });
        spawn_reader(pipes.stdout, move |line: &str, _ended: bool| {
            debug::debug(&format!("[{} stdout] {line}", texts.lang.name()));
        });

        let started = Started {
            generation,
            log,
            child: child.clone(),
            tail,
            stderr,
        };
        let result = self.wait_until_ready(started, &attempt.cancel, port).await;
        if result == Err(StartError::Superseded) {
            // A stop may have ended it already; then this returns at once.
            child.stop(STOP_GRACE).await;
            shared.release(generation);
        }
        result
    }

    /// Starts the process and makes it the current process in one step,
    /// under the lock that a stop takes the current process under, unless
    /// the start is superseded.
    ///
    /// Tauri runs starts and stops on different threads, and the app exits
    /// right after a stop. So a stop must either supersede the start
    /// before the process starts, and then none starts, or find this process
    /// and wait for it to end. With a gap between the two, a stop would find
    /// no process and return while it runs. The only lock `start_group`
    /// takes is its group registry (on Unix), and nothing that holds the
    /// registry waits for this one.
    ///
    /// A process that this one replaces belongs to a superseded start or to
    /// one that has ended, so it is stopped.
    fn start_child(
        &self,
        generation: u64,
        log: &StatusLog,
        spec: &ChildSpec,
        tail: &Mutex<StderrTail>,
    ) -> Result<(Supervised, Pipes), StartError> {
        let mut current = self.shared.lock();
        self.shared.check(generation)?;
        let (child, pipes) = match start_group(spec) {
            Ok(started) => started,
            Err(err) => {
                let message = (self.texts.start_failed)(&err.to_string());
                // Under the lock and after the check, as `Shared::push` does.
                log.push(
                    Status::new(Phase::Error, message)
                        .with_detail(json!({"stderr": tail_text(tail)})),
                );
                return Err(StartError::Reported);
            }
        };
        if let Some(hook) = &self.started_hook {
            hook(child.pid());
        }
        let replaced = current.replace(Current::new(generation, child.clone()));
        if let Some(old) = replaced {
            tokio::spawn(async move {
                old.held.stop(STOP_GRACE).await;
            });
        }
        Ok((child, pipes))
    }

    /// Races the readiness probe against the process's end and the start's
    /// cancel.
    async fn wait_until_ready(
        &self,
        mut started: Started,
        cancel: &Cancel,
        port: u16,
    ) -> Result<u16, StartError> {
        let (shared, texts) = (&self.shared, self.texts);
        let generation = started.generation;
        let superseded = || !shared.is_current(generation);
        let outcome = tokio::select! {
            readiness = wait_for_server(port, self.startup_timeout, POLL_INTERVAL, superseded) => {
                Outcome::Answered(readiness)
            }
            exit = started.child.exited() => Outcome::Ended(exit),
            () = cancel.canceled() => Outcome::Answered(Readiness::Canceled),
        };
        shared.check(generation)?;

        let status = match outcome {
            Outcome::Answered(Readiness::Ready) => {
                let ready = Status::new(Phase::ServerReady, texts.ready);
                shared.push_ready(generation, &started.log, texts.with_port(ready, port))?;
                tokio::spawn(watch_after_ready(Arc::clone(shared), texts, started));
                return Ok(port);
            }
            // Only a superseded start is canceled.
            Outcome::Answered(Readiness::Canceled) => return Err(StartError::Superseded),
            Outcome::Answered(Readiness::TimedOut) => {
                started.child.stop(STOP_GRACE).await;
                let waited = u64::try_from(self.startup_timeout.as_millis()).unwrap_or(u64::MAX);
                let message = (texts.timeout)(&format_seconds(waited));
                let stderr = rest_of_stderr(&mut started.stderr, &started.tail).await;
                log_output(texts, &stderr);
                Status::new(Phase::Error, message).with_detail(json!({"stderr": stderr}))
            }
            Outcome::Ended(exit) => {
                let stderr = rest_of_stderr(&mut started.stderr, &started.tail).await;
                log_output(texts, &stderr);
                if crashed(&exit) {
                    crash_status(texts, &exit, stderr)
                } else {
                    Status::new(Phase::Error, texts.exited_early)
                        .with_detail(json!({"stderr": stderr}))
                }
            }
        };
        shared.finish(generation, &started.log, status)?;
        Err(StartError::Reported)
    }

    /// Supersedes and cancels every start and drops its prompt,
    /// waits up to the shutdown timeout for the newest start to settle, then
    /// stops the current process, if any, and waits for it to end.
    pub(crate) async fn stop(&self, log: &Arc<StatusLog>) {
        let (current, newest) = self.shared.end();
        self.prompts.drop_pending();
        if current.is_some() || !self.texts.stopping_needs_process {
            log.push(Status::new(Phase::StoppingServer, self.texts.stopping));
        }
        let limit = self.settings.shutdown_timeout;
        if !self.shared.wait_settled(newest, limit).await {
            debug::debug(&format!(
                "The start did not settle within {} ms; stopping anyway",
                limit.as_millis()
            ));
        }
        if let Some(current) = current {
            current.held.stop(STOP_GRACE).await;
        }
        log.push(Status::bare(Phase::AppExit));
    }
}

/// `work`'s result, or `Superseded` once `cancel` comes first. The
/// work is dropped then, which ends a probe that
/// [`run_short`](crate::process::run_short) runs.
pub(crate) async fn unless_canceled<T>(
    cancel: &Cancel,
    work: impl Future<Output = T>,
) -> Result<T, StartError> {
    tokio::select! {
        biased;
        () = cancel.canceled() => Err(StartError::Superseded),
        done = work => Ok(done),
    }
}

/// `runtime_found` `Found <Lang>: <path>` for the runtime a start uses.
pub(crate) fn found_status(lang: Lang, path: &OsStr) -> Status {
    Status::new(
        Phase::RuntimeFound,
        format!("Found {}: {}", lang.name(), Path::new(path).display()),
    )
}

/// The Linux system libraries an app names that are not installed, and the
/// family whose package manager installs them. Python's are always none.
#[derive(Debug, Default)]
pub(crate) struct SystemLibraries {
    pub(crate) family: Option<LinuxFamily>,
    pub(crate) missing: Vec<String>,
}

/// A start's library choices.
#[derive(Debug)]
pub(crate) struct Libraries {
    /// What a choice resolves against.
    pub(crate) ctx: LibContext,
    /// The usable `lib_path` the preferences hold, the only choice that
    /// silences the install prompt.
    pub(crate) saved: Option<LibTarget>,
    /// The saved choice, else `backend_config.lib_path`: the library
    /// the package check sees and an install uses when no prompt
    /// asks.
    pub(crate) lib: Option<LibTarget>,
}

/// Whether a tool ended by itself with status 0.
pub(crate) fn succeeded(end: &ToolEnd) -> bool {
    matches!(
        end,
        ToolEnd::Exited(ExitInfo {
            code: Some(0),
            signal: None
        })
    )
}

/// The folder of a library choice; the runtime's default library has none.
pub(crate) fn folder(target: LibTarget) -> Option<PathBuf> {
    match target {
        LibTarget::Folder(dir) => Some(dir),
        LibTarget::System => None,
    }
}

/// Makes the folder of a library choice, with its parents.
pub(crate) fn make_library(target: &LibTarget) -> Result<(), String> {
    match target {
        LibTarget::Folder(dir) => create_library(dir),
        LibTarget::System => Ok(()),
    }
}

/// `detail.versions` of a status that lists runtimes: each one's version
/// and path, in the order given.
pub(crate) fn versions_detail(candidates: &[Candidate]) -> Value {
    candidates
        .iter()
        .map(|c| json!({"version": c.version, "path": c.path.to_string_lossy()}))
        .collect()
}

/// A started process and what reads its output.
struct Started {
    generation: u64,
    log: Arc<StatusLog>,
    child: Supervised,
    tail: Arc<Mutex<StderrTail>>,
    /// The task reading stderr into `tail`.
    stderr: JoinHandle<()>,
}

/// How the wait for the server ended.
enum Outcome {
    Answered(Readiness),
    Ended(ExitInfo),
}

/// Reports the process's end after `server_ready`, while it is still the
/// current process. The app's page shows by then, so the status waits for
/// the crash screen. Any end counts, a clean one too, since the app's
/// server is gone either way; shinyelectron reports only a signal or a code
/// other than 0.
async fn watch_after_ready(
    shared: Arc<Shared<Supervised>>,
    texts: &'static Texts,
    started: Started,
) {
    let Started {
        generation,
        log,
        child,
        tail,
        mut stderr,
    } = started;
    let exit = child.exited().await;
    if !shared.is_current(generation) {
        return;
    }
    let stderr = rest_of_stderr(&mut stderr, &tail).await;
    log_output(texts, &stderr);
    let _ = shared.finish(generation, &log, crash_status(texts, &exit, stderr));
}

/// The log entry for what a server printed before it failed: `<R|Python>
/// output:` and then `stderr` without the blank space at its ends, laid out
/// by [`logfile::escape_block`], as the container backend writes a
/// container's logs. Output that is only blank space gives none.
fn output_dump(texts: &Texts, stderr: &str) -> Option<String> {
    let output = stderr.trim();
    (!output.is_empty()).then(|| {
        format!(
            "{} output:\n{}",
            texts.lang.name(),
            logfile::escape_block(output)
        )
    })
}

/// Writes [`output_dump`] at ERROR, before the failure's status, so the log
/// file says why the server ended and not only that it did.
fn log_output(texts: &Texts, stderr: &str) {
    if let Some(dump) = output_dump(texts, stderr) {
        debug::log(Level::Error, &dump);
    }
}

/// Whether the process ended by a signal or with a code other than 0.
fn crashed(exit: &ExitInfo) -> bool {
    exit.signal.is_some() || exit.code.is_some_and(|code| code != 0)
}

/// `server_crashed` for a process that ended, saying how. Each `detail` key
/// is always there, `null` when unset.
fn crash_status(texts: &Texts, exit: &ExitInfo, stderr: String) -> Status {
    let how = match (&exit.signal, exit.code) {
        (Some(signal), _) => format!("signal {signal}"),
        (None, Some(code)) => format!("code {code}"),
        // shinyelectron's text for a code of `null`.
        (None, None) => "code null".to_owned(),
    };
    Status::new(
        Phase::ServerCrashed,
        format!("{} ({how})", texts.crash_prefix),
    )
    .with_detail(json!({"stderr": stderr, "code": exit.code, "signal": exit.signal}))
}

/// Logs a check that could not tell, which lets the start go on. It is a
/// debug line, as shinyelectron logs the version probe's failure.
pub(crate) fn inconclusive(what: &str, why: &str) {
    debug::debug(&format!("Could not check {what} ({why}); starting anyway"));
}

/// The stderr tail of a process that has ended, once `reader` has read to
/// the end of the pipe or [`OUTPUT_WAIT`] has passed. The last lines, often
/// the error itself, can still be in the pipe when the end is seen.
async fn rest_of_stderr(reader: &mut JoinHandle<()>, tail: &Mutex<StderrTail>) -> String {
    let _ = timeout(OUTPUT_WAIT, reader).await;
    tail_text(tail)
}

fn tail_text(tail: &Mutex<StderrTail>) -> String {
    lock(tail).text()
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exit(code: Option<i64>, signal: Option<&str>) -> ExitInfo {
        ExitInfo {
            code,
            signal: signal.map(str::to_owned),
        }
    }

    #[test]
    fn r_texts_are_unchanged() {
        let texts = &R_TEXTS;
        assert_eq!(texts.lang, Lang::R);
        assert_eq!(texts.starting, "Starting R Shiny server...");
        assert_eq!(texts.ready, "R Shiny server ready");
        assert_eq!(texts.stopping, "Stopping R server...");
        assert_eq!(
            texts.exited_early,
            "R exited before the Shiny server was ready."
        );
        assert_eq!(texts.crash_prefix, "R process exited unexpectedly");
        assert_eq!(
            (texts.start_failed)("No such file or directory (os error 2)"),
            "Failed to start Rscript: No such file or directory (os error 2)\n\nIs R installed and Rscript on your PATH?"
        );
        assert_eq!(
            (texts.timeout)("1.5 seconds"),
            "R Shiny server failed to start within 1.5 seconds."
        );
        assert_eq!(
            (texts.stderr_rule)("Listening on http://127.0.0.1:3838"),
            Some("R server listening, loading app...".to_owned())
        );
        assert_eq!((texts.stderr_rule)("INFO: Uvicorn running on x"), None);
        assert!(!texts.ports_in_status);
        assert!(!texts.stopping_needs_process);
        assert_eq!(texts.download_prefix, "[Runtime] ");
        assert_eq!(
            (texts.prompt_message)(1, &[]),
            "1 package needs to be installed"
        );
        assert!(texts.sends_maybe);
        assert_eq!(texts.usage_label, "R server");
    }

    #[test]
    fn py_texts() {
        let texts = &PY_TEXTS;
        assert_eq!(texts.lang, Lang::Python);
        assert_eq!(texts.starting, "Starting Python Shiny server...");
        assert_eq!(texts.ready, "Python Shiny server ready");
        assert_eq!(texts.stopping, "Stopping Python Shiny server...");
        assert_eq!(
            texts.exited_early,
            "Python exited before the Shiny server was ready."
        );
        assert_eq!(texts.crash_prefix, "Python process exited unexpectedly");
        assert_eq!(
            (texts.start_failed)("No such file or directory (os error 2)"),
            "Failed to start Python: No such file or directory (os error 2)\n\nIs Python installed and on your PATH?"
        );
        assert_eq!(
            (texts.timeout)("2 seconds"),
            "Python Shiny server failed to start within 2 seconds."
        );
        assert_eq!(
            (texts.stderr_rule)("INFO:     Uvicorn running on http://127.0.0.1:8000"),
            Some("Python server listening, loading app...".to_owned())
        );
        assert_eq!(
            (texts.stderr_rule)("Listening on http://127.0.0.1:3838"),
            None
        );
        assert!(texts.ports_in_status);
        assert!(texts.stopping_needs_process);
        assert_eq!(texts.download_prefix, "");
        assert_eq!(
            (texts.prompt_message)(1, &[]),
            "1 packages need to be installed"
        );
        assert!(!texts.sends_maybe);
        assert_eq!(texts.usage_label, "Python server");
        assert_eq!(
            crash_status(texts, &exit(None, Some("SIGTERM")), String::new()).message,
            Some("Python process exited unexpectedly (signal SIGTERM)".to_owned())
        );
        assert_eq!(
            crash_status(texts, &exit(Some(1), None), String::new()).message,
            Some("Python process exited unexpectedly (code 1)".to_owned())
        );
    }

    #[test]
    fn only_python_statuses_carry_ports() {
        let conflict = PortConflict {
            attempted: 3838,
            next: 3839,
            message: "Port 3838 in use, trying 3839...".to_owned(),
        };
        let plain = Status::new(Phase::PortConflict, "Port 3838 in use, trying 3839...");
        assert_eq!(R_TEXTS.conflict_status(conflict.clone()), plain);
        assert_eq!(
            PY_TEXTS.conflict_status(conflict),
            plain.with_conflict(3838, 3839)
        );
        let ready = |texts: &Texts| Status::new(Phase::ServerReady, texts.ready);
        assert_eq!(R_TEXTS.with_port(ready(&R_TEXTS), 4000), ready(&R_TEXTS));
        assert_eq!(
            PY_TEXTS.with_port(ready(&PY_TEXTS), 4000),
            ready(&PY_TEXTS).with_port(4000)
        );
    }

    /// R counts one package in the singular and names a `maybe`
    /// package without counting it; Python keeps its text.
    #[test]
    fn prompt_messages() {
        assert_eq!(r_prompt_message(1, &[]), "1 package needs to be installed");
        assert_eq!(r_prompt_message(2, &[]), "2 packages need to be installed");
        assert_eq!(
            r_prompt_message(1, &["BiocVersion".into()]),
            "1 package needs to be installed, plus BiocVersion if the library does not have it"
        );
        assert_eq!(py_prompt_message(1, &[]), "1 packages need to be installed");
    }

    fn config(strategy: &str) -> ShellConfig {
        serde_json::from_value(json!({
            "app_name": "My App",
            "app_slug": "my-app",
            "backend": "native-r",
            "backend_config": {
                "runtime_strategy": strategy,
                "app_slug": "my/app",
                "lib_path": "app-local",
                "prompt_before_install": true,
                "prompt_runtime_version": true
            },
            "shutdown_timeout": 4000
        }))
        .expect("a settings file")
    }

    #[test]
    fn settings_from_config() {
        assert_eq!(
            Settings::from_config(&config("auto-download")),
            Settings {
                auto_download: true,
                system_strategy: false,
                slug: "default".to_owned(),
                prompt_before_install: true,
                prompt_runtime_version: true,
                lib_path: Some("app-local".to_owned()),
                shutdown_timeout: Duration::from_secs(4),
                suite: false,
            }
        );
        let system = Settings::from_config(&config("system"));
        assert!(system.system_strategy && !system.auto_download);
        let bundled = Settings::from_config(&config("bundled"));
        assert!(!bundled.system_strategy && !bundled.auto_download);
    }

    #[test]
    fn default_settings_are_a_system_app() {
        assert_eq!(
            Settings::default(),
            Settings {
                auto_download: false,
                system_strategy: true,
                slug: "default".to_owned(),
                prompt_before_install: false,
                prompt_runtime_version: false,
                lib_path: None,
                shutdown_timeout: Duration::from_secs(10),
                suite: false,
            }
        );
    }

    #[test]
    fn limits_default() {
        let limits = Limits::default();
        assert_eq!(limits.command, Duration::from_secs(30));
        assert_eq!(limits.command, R_COMMAND_LIMIT);
        assert_eq!(limits.sysdep_check, Duration::from_secs(30));
        assert_eq!(limits.sysdep_check, SYSDEP_CHECK_LIMIT);
        assert_eq!(limits.venv, Duration::from_secs(60));
        assert_eq!(limits.venv, VENV_LIMIT);
        assert_eq!(limits.py_check, Duration::from_secs(60));
        assert_eq!(limits.py_check, PY_CHECK_LIMIT);
        assert_eq!(limits.pip, Duration::from_secs(600));
        assert_eq!(limits.pip, PIP_LIMIT);
        assert_eq!(limits.r_install, Duration::from_secs(1800));
        assert_eq!(limits.r_install, R_INSTALL_LIMIT);
        assert_eq!(limits.bioc_fetch, Duration::from_secs(10));
        assert_eq!(limits.bioc_fetch, BIOC_FETCH_LIMIT);
        assert_eq!(limits.bioc_url, BIOC_CONFIG_URL);
        assert_eq!(limits.download, DownloadLimits::default());
        assert_eq!(limits.install_lock, LockLimits::default());
    }

    #[tokio::test]
    async fn stopping_server_needs_a_process_only_for_python() {
        for (texts, expected) in [
            (&R_TEXTS, vec![Phase::StoppingServer, Phase::AppExit]),
            (&PY_TEXTS, vec![Phase::AppExit]),
        ] {
            let core = Core::new(texts, Path::new("/res/app"), 3838, Duration::from_secs(1));
            let log = StatusLog::new();
            core.stop(&log).await;
            let batch = log.next(Some(0), Duration::ZERO).await;
            let phases: Vec<Phase> = batch.items.iter().map(|s| s.phase).collect();
            assert_eq!(phases, expected, "{}", texts.lang.name());
        }
    }

    /// A tail of 100 bytes, and a reader that adds `late` after `delay`, or
    /// never ends when there is none.
    fn late_reader(delay: Option<Duration>) -> (Arc<Mutex<StderrTail>>, JoinHandle<()>) {
        let tail = Arc::new(Mutex::new(StderrTail::new(100)));
        lock(&tail).push_line("early");
        let reader = tokio::spawn({
            let tail = Arc::clone(&tail);
            async move {
                let Some(delay) = delay else {
                    return std::future::pending().await;
                };
                tokio::time::sleep(delay).await;
                lock(&tail).push_line("late");
            }
        });
        (tail, reader)
    }

    #[tokio::test(start_paused = true)]
    async fn the_report_waits_for_the_rest_of_stderr() {
        let (tail, mut reader) = late_reader(Some(Duration::from_millis(300)));
        let began = tokio::time::Instant::now();
        assert_eq!(rest_of_stderr(&mut reader, &tail).await, "early\nlate\n");
        assert_eq!(began.elapsed(), Duration::from_millis(300));
    }

    #[tokio::test(start_paused = true)]
    async fn the_report_waits_for_stderr_one_second_at_most() {
        let (tail, mut reader) = late_reader(None);
        let began = tokio::time::Instant::now();
        assert_eq!(rest_of_stderr(&mut reader, &tail).await, "early\n");
        assert_eq!(began.elapsed(), OUTPUT_WAIT);
    }

    #[test]
    fn crash_messages_name_the_signal_or_the_code() {
        let message = |exit: &ExitInfo| crash_status(&R_TEXTS, exit, String::new()).message;
        assert_eq!(
            message(&exit(None, Some("SIGSEGV"))).as_deref(),
            Some("R process exited unexpectedly (signal SIGSEGV)")
        );
        assert_eq!(
            message(&exit(Some(3221225477), None)).as_deref(),
            Some("R process exited unexpectedly (code 3221225477)")
        );
        assert_eq!(
            message(&exit(None, None)).as_deref(),
            Some("R process exited unexpectedly (code null)")
        );
        assert_eq!(
            crash_status(&R_TEXTS, &exit(Some(2), None), "oops".into()).detail,
            Some(json!({"stderr": "oops", "code": 2, "signal": null}))
        );
    }

    #[test]
    fn a_failed_server_s_output_is_one_block() {
        assert_eq!(
            output_dump(&R_TEXTS, "\nError in loadNamespace(x) : there is no package called 'shiny'\nExecution halted\n\n")
                .as_deref(),
            Some("R output:\n  Error in loadNamespace(x) : there is no package called 'shiny'\n  Execution halted")
        );
        assert_eq!(
            output_dump(&PY_TEXTS, "Traceback\n").as_deref(),
            Some("Python output:\n  Traceback")
        );
        assert_eq!(output_dump(&R_TEXTS, " \n\t\n"), None);
    }

    #[test]
    fn only_status_0_succeeds() {
        let exited = |code, signal: Option<&str>| ToolEnd::Exited(exit(code, signal));
        assert!(succeeded(&exited(Some(0), None)));
        assert!(!succeeded(&exited(Some(1), None)));
        assert!(!succeeded(&exited(None, Some("SIGKILL"))));
        assert!(!succeeded(&exited(None, None)));
        assert!(!succeeded(&ToolEnd::TimedOut));
        assert!(!succeeded(&ToolEnd::Canceled));
        assert!(!succeeded(&ToolEnd::NotStarted("gone".to_owned())));
    }

    #[test]
    fn library_choices_as_folders() {
        let dir = PathBuf::from("/h/R libs");
        assert_eq!(folder(LibTarget::Folder(dir.clone())), Some(dir));
        assert_eq!(folder(LibTarget::System), None);
        assert_eq!(make_library(&LibTarget::System), Ok(()));
    }

    #[test]
    fn the_library_context_is_the_cores() {
        let mut core = Core::new(&PY_TEXTS, Path::new("/res/app"), 3838, Duration::ZERO);
        core.home = PathBuf::from("/home/u");
        core.settings.slug = "my-app".to_owned();
        core.settings.suite = true;
        assert_eq!(
            core.lib_context(Os::Linux),
            LibContext {
                home: PathBuf::from("/home/u"),
                slug: "my-app".to_owned(),
                lang: Lang::Python,
                os: Os::Linux,
                suite: true,
            }
        );
    }

    /// The saved choice wins and alone counts as saved; the
    /// configured one fills in, and a refused saved one reads as none.
    #[test]
    fn libraries_read_the_preferences_then_the_config() {
        let tmp = tempfile::tempdir().expect("a temporary folder");
        let mut core = Core::new(&PY_TEXTS, Path::new("/res/app"), 3838, Duration::ZERO);
        core.home = tmp.path().to_owned();
        let app_local = tmp
            .path()
            .join(".shinytauri")
            .join("libraries")
            .join("default");
        let custom = LibTarget::Folder(PathBuf::from("/opt/py libs"));
        let read = |core: &Core| {
            let libraries = core.libraries(Os::Mac);
            assert_eq!(libraries.ctx, core.lib_context(Os::Mac));
            (libraries.saved, libraries.lib)
        };
        assert_eq!(read(&core), (None, None));

        core.settings.lib_path = Some("app-local".to_owned());
        let configured = Some(LibTarget::Folder(app_local.clone()));
        assert_eq!(read(&core), (None, configured.clone()));

        core.save_pref("lib_path", "/opt/py libs");
        assert_eq!(read(&core), (Some(custom.clone()), Some(custom)));

        // A `:` would split `PYTHONPATH`, so the saved choice is refused.
        core.save_pref("lib_path", "/a:b");
        assert_eq!(read(&core), (None, configured));
    }

    #[test]
    fn only_a_signal_or_a_code_other_than_0_is_a_crash() {
        assert!(crashed(&exit(Some(1), None)));
        assert!(crashed(&exit(None, Some("SIGKILL"))));
        assert!(!crashed(&exit(Some(0), None)));
        assert!(!crashed(&exit(None, None)));
    }
}
