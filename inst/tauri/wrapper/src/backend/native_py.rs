//! The native Python backend: a Python bundled with the app, downloaded for
//! it or installed on the user's computer runs the app with py-shiny, on the language-free core in `native`.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tempfile::TempDir;
use tokio::sync::Mutex;
use tokio::task::JoinSet;

use super::generation::Attempt;
use super::native::{
    Core, Found, Limits, PY_TEXTS, Settings, SystemLibraries, folder, succeeded, unless_canceled,
};
use super::{StartError, UsageTarget};
use crate::debug::{self, Level};
use crate::manifest::{DependencyManifest, read_dependency_manifest};
use crate::preferences::venv_dir;
use crate::process::{ChildSpec, ExitInfo, Supervised, ToolEnd, run_short, run_tool};
use crate::prompt::{Delivery, LifecycleAction, PromptKind, Prompts, Source};
use crate::py_launch::{
    PY_MIN_VERSION, check_script, parse_missing, pip_install_args, python_path, requirements_for,
    shiny_run_args, too_old_message, venv_args, venv_python, version_probe_args,
};
use crate::r_launch::Os;
use crate::readiness::format_seconds;
use crate::runtimes::{
    Candidate, Lang, PythonRoots, RuntimeSource, bundled_python, child_env, python_exe,
    python_locations, python_path_commands,
};
use crate::status::{Phase, Status, StatusLog};
use crate::versions::{compare_versions, first_version};

/// The start of the name of the package check's private folder.
const CHECK_PREFIX: &str = "shinytauri-check-";

/// The package check's file in that folder.
const CHECK_FILE: &str = "check.py";

/// Where to find Python.
#[derive(Clone, Debug)]
pub struct PyDiscovery {
    /// Tried first, in order, each as `<command> --version`.
    pub commands: Vec<OsString>,
    /// Searched when no command answers.
    pub roots: PythonRoots,
    /// What the start runs when neither finds a Python, as the R backend runs
    /// its command; it then fails to start with a clear error.
    pub fallback: OsString,
    /// The system whose locations and names to use.
    pub os: Os,
}

impl PyDiscovery {
    /// The PATH commands of this system, then its common locations, then
    /// `python3` (`python.exe` on Windows) (runtimes:57-58).
    pub fn system() -> PyDiscovery {
        let os = Os::current();
        PyDiscovery {
            commands: python_path_commands(os)
                .iter()
                .map(OsString::from)
                .collect(),
            roots: PythonRoots::system(),
            fallback: OsString::from(python_exe(os)),
            os,
        }
    }
}

/// A Python process of the start: `python` with no arguments yet, in
/// `work_dir`, since with `-m` and `-c` Python imports first from its
/// working folder. A bundled or downloaded Python, or a venv made over
/// one, runs without `PYTHONHOME`, so it loads its own standard library; a
/// system Python keeps the inherited environment. A bundled Python writes
/// no bytecode into its read-only bundle, in the version probe too: from
/// 3.13 Python imports `linecache` for `-c`. It lives inside the app, in
/// its AppImage on Linux, and keeps the environment the image's `AppRun`
/// set; a downloaded or system Python, and a venv over one, gets the
/// user's own back, without the `PYTHONHOME` `AppRun` sets
/// ([`ChildSpec::env_on`]).
pub fn py_child(python: &OsStr, source: RuntimeSource, work_dir: &Path) -> ChildSpec {
    let spec = ChildSpec::new(python)
        .envs(child_env(Lang::Python, source))
        .cwd(work_dir);
    match source {
        RuntimeSource::Bundled => spec.env("PYTHONDONTWRITEBYTECODE", "1").keep_image_env(),
        RuntimeSource::Downloaded | RuntimeSource::System => spec,
    }
}

/// What the launch of the app needs.
#[derive(Clone, Copy, Debug)]
pub struct PyLaunch<'a> {
    pub python: &'a OsStr,
    pub source: RuntimeSource,
    pub port: u16,
    /// The app's folder, which `--app-dir` names and the launch runs in.
    pub app_dir: &'a Path,
    /// `<resources>/runtime/Python`, whose site-packages go on `PYTHONPATH`.
    pub runtime_dir: &'a Path,
    /// The user library, which goes on `PYTHONPATH` after them.
    pub user_lib: Option<&'a Path>,
    /// The wrapper's own `PYTHONPATH`, which goes last.
    pub existing_pythonpath: Option<&'a OsStr>,
    pub os: Os,
}

/// The launch of the app: `<python> -m shiny run ...` in the app's
/// folder, with `PYTHONPATH` built as shinyelectron builds it when there is
/// anything to put on it, and otherwise left as inherited.
pub fn launch_spec(l: &PyLaunch<'_>) -> ChildSpec {
    let mut spec = py_child(l.python, l.source, l.app_dir).args(shiny_run_args(l.port, l.app_dir));
    if let Some(value) = python_path(l.runtime_dir, l.user_lib, l.existing_pythonpath, l.os) {
        spec = spec.env("PYTHONPATH", value);
    }
    spec
}

/// Runs the app with Python.
pub struct NativePy {
    app_dir: PathBuf,
    discovery: PyDiscovery,
    core: Core,
    /// Held by a start through its venv step, so a newer start looks at the
    /// venv only once a superseded one has stopped making it and has
    /// removed what it left.
    venv_step: Mutex<()>,
}

impl NativePy {
    /// A backend for the app in `app_dir`, with the Python probes limited to
    /// [`R_COMMAND_LIMIT`](crate::r_launch::R_COMMAND_LIMIT). Its
    /// resources folder and home are `app_dir`'s parent until
    /// `with_resources` and `with_home` say otherwise.
    pub fn new(
        app_dir: PathBuf,
        preferred_port: u16,
        startup_timeout: Duration,
        discovery: PyDiscovery,
    ) -> NativePy {
        NativePy {
            core: Core::new(&PY_TEXTS, &app_dir, preferred_port, startup_timeout),
            app_dir,
            discovery,
            venv_step: Mutex::new(()),
        }
    }

    /// The same backend with another limit on the Python probes.
    pub fn with_command_limit(mut self, limit: Duration) -> NativePy {
        self.core.limits.command = limit;
        self
    }

    /// For tests only: the same backend, running `hook` with Python's process
    /// id as soon as the app's Python has started, before the start makes it
    /// the current Python and while it holds the lock that a stop waits on.
    /// A test can hold a start there to see what a stop does meanwhile.
    #[doc(hidden)]
    pub fn with_py_started_hook(mut self, hook: impl Fn(u32) + Send + Sync + 'static) -> NativePy {
        self.core.started_hook = Some(Arc::new(hook));
        self
    }

    /// The same backend with `home` as the wrapper home, which holds the
    /// app's preferences, venv and downloaded runtimes.
    pub fn with_home(mut self, home: PathBuf) -> NativePy {
        self.core.home = home;
        self
    }

    /// The same backend with `dir` as the resources folder, which holds
    /// `runtime/` and `app/`.
    pub fn with_resources(mut self, dir: PathBuf) -> NativePy {
        self.core.resources = dir;
        self
    }

    /// The same backend with the app's settings.
    pub fn with_settings(mut self, s: Settings) -> NativePy {
        self.core.settings = s;
        self
    }

    /// The same backend with other limits, the Python probes' included.
    pub fn with_limits(mut self, l: Limits) -> NativePy {
        self.core.limits = l;
        self
    }

    /// The same backend with `p` as its prompt.
    pub fn with_prompts(mut self, p: Prompts) -> NativePy {
        self.core.prompts = p;
        self
    }

    /// Whether the current Python runs.
    pub fn is_running(&self) -> bool {
        self.core.is_running()
    }

    /// The current Python's process id.
    pub fn current_pid(&self) -> Option<u32> {
        self.core.current_pid()
    }

    /// What Resource Usage reads: the Python whose server is ready.
    pub fn usage_target(&self) -> UsageTarget {
        self.core.usage_target()
    }

    /// Hands an answer to the prompt waiting, if any.
    pub fn answer(&self, action: LifecycleAction, source: Source) -> Delivery {
        self.core.prompts.deliver(action, source)
    }

    /// The kind and start generation of the prompt waiting, if any.
    pub fn pending(&self) -> Option<(PromptKind, u64)> {
        self.core.prompts.pending()
    }

    /// Finds Python, checks its version and, unless it is bundled, makes or
    /// reuses the app's venv and checks the app's packages, installing those
    /// missing, starts the app on a free port and gives the port once the
    /// server answers. Every start or stop that comes later supersedes this
    /// one.
    pub async fn start(&self, log: Arc<StatusLog>) -> Result<u16, StartError> {
        let attempt = self.core.begin();
        let generation = attempt.generation;
        self.core.shared.push(
            generation,
            &log,
            Status::new(Phase::FindingRuntime, "Looking for Python..."),
        )?;
        // Every Python process but the launch runs here, the probes too.
        let work_dir = self.core.make_work_dir(generation)?;
        let found = self.find_python(&attempt, &log, &work_dir).await?;
        let probe = py_child(&found.path, found.source, &work_dir).args(version_probe_args());
        // Nothing later needs the version.
        self.core
            .check_version(&attempt, &log, &probe, PY_MIN_VERSION, too_old_message)
            .await?;
        // A bundled Python runs as it is, with the packages bundled with it:
        // no venv and no package step, as shinyelectron
        // tells it by the folder (afb9f1e:inst/electron/backends/native-py.js:371).
        let (python, user_library) = if self.runtime_dir().exists() {
            (found, None)
        } else {
            let (python, venv_failure) = self.venv(&attempt, &log, found, &work_dir).await?;
            let packages = self.check_packages(&attempt, &log, &python, &venv_failure, &work_dir);
            let library = packages.await?;
            (python, library)
        };
        let port = self.core.pick_port(generation, &log)?;
        let runtime_dir = self.runtime_dir();
        let existing = std::env::var_os("PYTHONPATH");
        let spec = launch_spec(&PyLaunch {
            python: &python.path,
            source: python.source,
            port,
            app_dir: &self.app_dir,
            runtime_dir: &runtime_dir,
            user_lib: user_library.as_deref(),
            existing_pythonpath: existing.as_deref(),
            os: self.discovery.os,
        });
        debug::debug(&format!(
            "Starting Python on port {port}: {} {}",
            Path::new(&python.path).display(),
            spec.args
                .iter()
                .map(|arg| arg.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" ")
        ));
        self.core.launch(&attempt, log, &spec, port).await
    }

    /// Supersedes and cancels every start, waits for it to settle,
    /// then stops the current Python, if any, and waits for it to end.
    pub async fn stop(&self, log: &Arc<StatusLog>) {
        self.core.stop(log).await;
    }

    /// `<resources>/runtime/Python`, which holds a bundled Python.
    fn runtime_dir(&self) -> PathBuf {
        self.core
            .resources
            .join("runtime")
            .join(Lang::Python.folder())
    }

    /// The Python the start uses, in order: the bundled Python, whatever
    /// the strategy; else, under `auto-download` with a runtime manifest, the
    /// cached or downloaded Python; else the system's Python, which a saved
    /// `runtime_path` or the picker may replace.
    async fn find_python(
        &self,
        attempt: &Attempt<Supervised>,
        log: &StatusLog,
        work_dir: &Path,
    ) -> Result<Found, StartError> {
        let core = &self.core;
        let os = self.discovery.os;
        let bundled = bundled_python(&self.runtime_dir(), os)
            .map(|python| (python, "Found bundled Python".to_owned()));
        let found = core.bundled_or_downloaded(attempt, log, bundled, &self.app_dir, os);
        if let Some(found) = found.await? {
            return Ok(found);
        }
        let system = self.system_python(attempt, log, work_dir).await?;
        let scan = self.common_locations(attempt, work_dir);
        core.saved_or_picked(attempt, log, system, scan).await
    }

    /// The first PATH command whose `--version` works; else the newest
    /// Python in the common locations; else the fallback, which then fails
    /// to start with a clear error. Also gives the common-location
    /// candidates when it scanned them.
    async fn system_python(
        &self,
        attempt: &Attempt<Supervised>,
        log: &StatusLog,
        work_dir: &Path,
    ) -> Result<(OsString, Option<Vec<Candidate>>), StartError> {
        let PyDiscovery {
            commands, fallback, ..
        } = &self.discovery;
        let child = |command: &OsStr| py_child(command, RuntimeSource::System, work_dir);
        if let Some(python) = self
            .core
            .path_command(attempt, log, commands, child)
            .await?
        {
            return Ok((python, None));
        }
        let candidates = self.common_locations(attempt, work_dir).await?;
        let python = self
            .core
            .use_newest(attempt.generation, log, &candidates, fallback)?;
        Ok((python, Some(candidates)))
    }

    /// The Pythons in the common locations whose version probe prints a
    /// version, newest first, each with the version it printed. The
    /// probes run at once, each for at most `limits.command`; one that fails,
    /// times out or prints no version leaves its Python out. A cancel ends
    /// them all.
    async fn common_locations(
        &self,
        attempt: &Attempt<Supervised>,
        work_dir: &Path,
    ) -> Result<Vec<Candidate>, StartError> {
        let limit = self.core.limits.command;
        let mut probes = JoinSet::new();
        for (index, path) in python_locations(self.discovery.os, &self.discovery.roots)
            .into_iter()
            .enumerate()
        {
            let probe = py_child(path.as_os_str(), RuntimeSource::System, work_dir)
                .args(version_probe_args());
            probes.spawn(async move { (index, path, run_short(&probe, limit).await) });
        }
        // On a cancel the set is dropped, which aborts each probe, and each
        // probe's child is killed as its `run_short` is dropped.
        let mut probed = unless_canceled(&attempt.cancel, async {
            let mut probed = Vec::new();
            while let Some(done) = probes.join_next().await {
                probed.extend(done.ok());
            }
            probed
        })
        .await?;
        self.core.shared.check(attempt.generation)?;
        // Location order, so equal versions keep shinyelectron's order.
        probed.sort_by_key(|(index, ..)| *index);
        let mut candidates: Vec<Candidate> = probed
            .into_iter()
            .filter_map(|(_, path, answer)| {
                let why = match answer.map(|stdout| first_version(&stdout)) {
                    Ok(Some(version)) => return Some(Candidate { version, path }),
                    Ok(None) => "it printed no version".to_owned(),
                    Err(why) => why,
                };
                debug::debug(&format!(
                    "Leaving out {}: its version probe failed ({why})",
                    path.display()
                ));
                None
            })
            .collect();
        // A stable sort, newest first.
        candidates.sort_by(|a, b| compare_versions(&b.version, &a.version));
        Ok(candidates)
    }

    /// The app's venv, which a bundled Python never gets: made over
    /// `base` when its interpreter does not exist, then used, with `Using
    /// Python venv: <dir>`, whenever it does. The venv's interpreter keeps
    /// `base`'s source, so a venv over a downloaded Python runs without
    /// `PYTHONHOME`. A venv that cannot be made is logged at WARN and deleted, and
    /// the start goes on with `base`. Gives the interpreter to run, and the
    /// lines that say why the venv failed, if it did.
    async fn venv(
        &self,
        attempt: &Attempt<Supervised>,
        log: &StatusLog,
        base: Found,
        work_dir: &Path,
    ) -> Result<(Found, Vec<String>), StartError> {
        // A start this one superseded may still be stopping its `-m venv`
        // and removing what that left; until then, its half-made venv would
        // look made.
        let _step = unless_canceled(&attempt.cancel, self.venv_step.lock()).await?;
        let (shared, generation) = (&self.core.shared, attempt.generation);
        let dir = venv_dir(&self.core.home, &self.core.settings.slug);
        let python = venv_python(&dir, self.discovery.os);
        if !exists(&python) {
            shared.push(
                generation,
                log,
                Status::new(
                    Phase::CheckingPackages,
                    "Creating Python virtual environment...",
                ),
            )?;
            if let Err(lines) = self.make_venv(attempt, &base, &dir, work_dir).await? {
                // The venv tool's lines stay out of the file.
                debug::log(Level::Warn, "Failed to create venv");
                debug::log(
                    Level::Debug,
                    &format!("Failed to create venv: {}", lines.join("\n")),
                );
                // This start made or cleared it. Whether or not it could be
                // deleted, the start goes on with `base`.
                remove_venv(&dir);
                return Ok((base, lines));
            }
            shared.push(
                generation,
                log,
                Status::new(Phase::CheckingPackages, "Python environment ready"),
            )?;
            if !exists(&python) {
                return Ok((base, Vec::new()));
            }
        }
        let message = format!("Using Python venv: {}", dir.display());
        shared.push(generation, log, Status::new(Phase::RuntimeFound, message))?;
        let venv = Found {
            path: python.into_os_string(),
            source: base.source,
        };
        Ok((venv, Vec::new()))
    }

    /// Makes the venv in `dir` with `base`, in its own process group for at
    /// most `limits.venv`, and gives, when that fails, the lines that
    /// say why. The start's cancel stops it, and the start is then
    /// superseded.
    ///
    /// A superseded start deletes `dir` unless the run made the venv. A run
    /// cut short leaves a venv that looks made: CPython's
    /// `EnvBuilder.create` places the interpreter before ensurepip, and
    /// writes `include-system-site-packages = false` until pip is in. Every
    /// later start would then use it without pip or the system's packages,
    /// since a venv whose interpreter exists is never made again.
    async fn make_venv(
        &self,
        attempt: &Attempt<Supervised>,
        base: &Found,
        dir: &Path,
        work_dir: &Path,
    ) -> Result<Result<(), Vec<String>>, StartError> {
        // Read before anything is made, so a new venv never gets `--clear`;
        // a folder already there may hold a half-made venv or a link its
        // removed base Python left dangling.
        let clear = dir.exists();
        if let Err(err) = std::fs::create_dir_all(dir) {
            return Ok(Err(vec![format!(
                "Could not create {}: {err}",
                dir.display()
            )]));
        }
        let limit = self.core.limits.venv;
        let spec = py_child(&base.path, base.source, work_dir).args(venv_args(dir, clear));
        let run = run_tool(&spec, Some(limit), &attempt.cancel).await;
        let superseded =
            run.end == ToolEnd::Canceled || !self.core.shared.is_current(attempt.generation);
        let failure = failure_lines(&run.end, run.ring, limit);
        if superseded {
            if failure.is_some() {
                remove_venv(dir);
            }
            return Err(StartError::Superseded);
        }
        Ok(failure.map_or(Ok(()), Err))
    }

    /// The package step, in the R step's order without its system libraries,
    /// which a Python app never names. It runs only when `dependencies.json`
    /// lists packages (afb9f1e:inst/electron/backends/native-py.js:402).
    ///
    /// `python`, the venv's interpreter or else the base one, checks the
    /// packages against the library the launch will use, and installs the
    /// missing ones with one pip run: into its own site-packages for
    /// `system`, else into the folder saved, configured or answered at the
    /// prompt. `venv_failure` holds the lines of a venv that failed in
    /// this start, which a failed install shows first. Gives the
    /// library the launch puts on `PYTHONPATH`.
    async fn check_packages(
        &self,
        attempt: &Attempt<Supervised>,
        log: &StatusLog,
        python: &Found,
        venv_failure: &[String],
        work_dir: &Path,
    ) -> Result<Option<PathBuf>, StartError> {
        let (manifest, warnings) =
            read_dependency_manifest(&self.app_dir.join("dependencies.json"));
        for warning in &warnings {
            debug::log(Level::Warn, warning);
        }
        let Some(manifest) = manifest.filter(|m| !m.packages.is_empty()) else {
            return Ok(None);
        };
        let status = Status::new(Phase::CheckingPackages, "Checking Python packages...");
        self.core.shared.push(attempt.generation, log, status)?;
        let libraries = self.core.libraries(self.discovery.os);
        let lib = libraries.lib.clone().and_then(folder);
        let missing = self
            .missing_packages(attempt, python, &manifest, lib.as_deref())
            .await?;
        if missing.is_empty() {
            return Ok(lib);
        }
        let (all, none) = (&manifest.packages, SystemLibraries::default());
        // Python names no package as maybe.
        let chosen = self
            .core
            .install_target(attempt, log, &libraries, &missing, &[], all, &none);
        let Some(target) = chosen.await? else {
            return Ok(lib);
        };
        let target = folder(target);
        let specs = requirements_for(&missing, &manifest.requirements);
        let args = pip_install_args(&specs, &manifest.index_urls, target.as_deref());
        let pip = py_child(&python.path, python.source, work_dir).args(args);
        self.pip_install(attempt, log, &pip, &specs, venv_failure)
            .await?;
        Ok(target)
    }

    /// The app's packages that `python` finds missing: shinyelectron's
    /// check script, written as `check.py` into a new private folder, run
    /// from that folder for at most `limits.py_check` with the `PYTHONPATH`
    /// the launch gets with the user library `lib`, then deleted. A script
    /// that cannot be written, a run that fails, runs past its limit or
    /// cannot start, or output with no list of names counts every package
    /// as missing.
    async fn missing_packages(
        &self,
        attempt: &Attempt<Supervised>,
        python: &Found,
        manifest: &DependencyManifest,
        lib: Option<&Path>,
    ) -> Result<Vec<String>, StartError> {
        let packages = &manifest.packages;
        let every_package = |why: String| {
            debug::debug(&format!(
                "The Python package check failed ({why}); counting every package as missing"
            ));
            packages.clone()
        };
        let dir = match write_check(&check_script(packages, &manifest.requirements)) {
            Ok(dir) => dir,
            Err(err) => return Ok(every_package(format!("its script was not written: {err}"))),
        };
        let script = dir.path().join(CHECK_FILE);
        let mut check = py_child(&python.path, python.source, dir.path()).arg(script);
        if let Some(value) = self.launch_pythonpath(lib) {
            check = check.env("PYTHONPATH", value);
        }
        // A canceled run drops `dir`, which deletes it.
        let run = self
            .core
            .run(attempt, &check, self.core.limits.py_check)
            .await?;
        remove_check_folder(dir);
        if !succeeded(&run.end) {
            return Ok(every_package(format!("{:?}", run.end)));
        }
        Ok(parse_missing(&run.stdout)
            .unwrap_or_else(|| every_package("it printed no list of names".to_owned())))
    }

    /// The `PYTHONPATH` the launch gets with the user library `lib`,
    /// which the package check gets too; `None` leaves the inherited
    /// one.
    fn launch_pythonpath(&self, lib: Option<&Path>) -> Option<OsString> {
        let existing = std::env::var_os("PYTHONPATH");
        let os = self.discovery.os;
        python_path(&self.runtime_dir(), lib, existing.as_deref(), os)
    }

    /// Runs `pip`, one `-m pip install` of `specs`, for at most
    /// `limits.pip`, after `installing_packages` `Installing <first
    /// spec>...` `{index: 0, total: <n>}`. A failure ends the start with
    /// `install_error` `Failed to install packages:` and, on the lines after
    /// it, the last lines of pip's output, or how pip ended when it printed
    /// none (`failure_lines`); the details box holds only the
    /// `venv_failure` lines, when the venv failed.
    async fn pip_install(
        &self,
        attempt: &Attempt<Supervised>,
        log: &StatusLog,
        pip: &ChildSpec,
        specs: &[String],
        venv_failure: &[String],
    ) -> Result<(), StartError> {
        let (shared, generation) = (&self.core.shared, attempt.generation);
        let first = specs.first().map_or("", String::as_str);
        let status = Status::new(Phase::InstallingPackages, format!("Installing {first}..."))
            .with_detail(json!({"index": 0, "total": specs.len()}));
        shared.push(generation, log, status)?;
        let limit = self.core.limits.pip;
        let run = self.core.run(attempt, pip, limit).await?;
        let Some(lines) = failure_lines(&run.end, run.ring, limit) else {
            return Ok(());
        };
        let message = format!("Failed to install packages:\n{}", lines.join("\n"));
        let mut status = Status::new(Phase::InstallError, message);
        if let Some(tail) = install_tail(venv_failure) {
            status = status.with_detail(json!({"stderr": tail}));
        }
        shared.push(generation, log, status)?;
        Err(StartError::Reported)
    }
}

/// A new private folder holding the package check `script` as `check.py`: `shinytauri-check-<random>` in the system's temporary folder,
/// open to its owner alone on Unix. Python puts the script's folder first on
/// `sys.path`, and the script's `-m pip show` runs put their working folder
/// first, so in a shared folder another user could plant a module.
fn write_check(script: &str) -> io::Result<TempDir> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(CHECK_PREFIX);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let dir = builder.tempdir()?;
    std::fs::write(dir.path().join(CHECK_FILE), script)?;
    Ok(dir)
}

/// Deletes the package check's folder. One that cannot be deleted, such as
/// one holding a file that Windows still keeps open just after a stopped
/// run, is logged at WARN and left.
fn remove_check_folder(dir: TempDir) {
    let path = dir.path().to_owned();
    if let Err(err) = dir.close() {
        debug::log(
            Level::Warn,
            &format!("Could not delete {}: {err}", path.display()),
        );
    }
}

/// `detail.stderr` of a failed pip run: the venv's lines after `Creating
/// the virtual environment failed:` when the venv failed in the same start,
/// else `None`; pip's own lines are in the message.
fn install_tail(venv_failure: &[String]) -> Option<String> {
    if venv_failure.is_empty() {
        return None;
    }
    let heading = "Creating the virtual environment failed:";
    Some(format!("{heading}\n{}", venv_failure.join("\n")))
}

/// Deletes the venv folder `dir`, which this start made or cleared. A
/// folder that cannot be deleted, such as one holding a file that Windows
/// still keeps open just after a stopped run, is logged at WARN and left.
fn remove_venv(dir: &Path) {
    match std::fs::remove_dir_all(dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => debug::log(
            Level::Warn,
            &format!("Could not delete {}: {err}", dir.display()),
        ),
    }
}

/// Whether `path` exists, following links.
fn exists(path: &Path) -> bool {
    matches!(path.try_exists(), Ok(true))
}

/// The lines that say why a venv or pip run that ended this way failed, or
/// `None` when it ended by itself with status 0: the last lines of its
/// output, else how it ended, as shinyelectron falls back to the error's
/// message (afb9f1e:inst/electron/backends/dependency-checker.js:279).
/// `limit` is the limit it ran under. A canceled run supersedes its start,
/// so its lines are never shown; for a venv they mark it as not made.
fn failure_lines(end: &ToolEnd, ring: Vec<String>, limit: Duration) -> Option<Vec<String>> {
    let how = match end {
        ToolEnd::Exited(ExitInfo {
            code: Some(0),
            signal: None,
        }) => return None,
        ToolEnd::Exited(ExitInfo {
            signal: Some(signal),
            ..
        }) => format!("Python was stopped by {signal}"),
        ToolEnd::Exited(ExitInfo {
            code: Some(code), ..
        }) => format!("Python exited with status {code}"),
        ToolEnd::Exited(ExitInfo {
            code: None,
            signal: None,
        }) => "Python exited with status null".to_owned(),
        ToolEnd::TimedOut => {
            let ms = u64::try_from(limit.as_millis()).unwrap_or(u64::MAX);
            format!("Python did not finish within {}", format_seconds(ms))
        }
        ToolEnd::Canceled => "Python was stopped".to_owned(),
        ToolEnd::NotStarted(err) => format!("Python could not be started: {err}"),
    };
    Some(if ring.is_empty() { vec![how] } else { ring })
}

#[cfg(test)]
#[path = "../unit_tests/backend/native_py.rs"]
mod tests;
