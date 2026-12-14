//! The native R backend: an R installed on the user's computer runs the app
//! on the language-free core in `native`.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tokio::task::JoinHandle;

use super::generation::Attempt;
use super::native::{
    Core, Found, Libraries, Limits, R_TEXTS, Settings, SystemLibraries, folder, succeeded,
    unless_cancelled,
};
use super::{StartError, UsageTarget};
use crate::bioc::{
    BiocChoice, PromptList, bioc_repos, biocversion_timeout_line, choose_bioc_release,
    chosen_release_line, fetch_config, no_release_message, prompt_list, prompt_reads_biocversion,
    r_minor, repos_bioc_release, rows_from_config, saved_rows, with_biocversion,
};
use crate::debug::{self, Level};
use crate::download::client;
use crate::logfile::escape_controls;
use crate::manifest::{Bioconductor, DependencyManifest, SystemDeps, read_dependency_manifest};
use crate::preferences::LibTarget;
use crate::process::{ChildSpec, Supervised, ToolEnd};
use crate::prompt::{Delivery, LifecycleAction, PromptKind, Prompts, Source};
use crate::r_install::{
    InstallError, InstallEvent, InstallRequest, install_packages, lock_place, wait_for_library,
};
use crate::r_launch::{
    LinuxFamily, Os, R_MIN_VERSION, SearchRoots, VERSION_PROBE, biocversion_code,
    biocversion_release, clean_package_name, launch_code, linux_family, missing_packages_code,
    parse_missing_names, r_candidates, rscript_command, too_old_message,
};
use crate::runtimes::{Candidate, Lang, RuntimeSource, bundled_r, child_env};
use crate::status::{Phase, Status, StatusLog};

/// Where Linux names its distribution.
const OS_RELEASE: &str = "/etc/os-release";

/// The `checking_packages` message before the package check, and again
/// after a wait for another install.
const CHECKING_PACKAGES: &str = "Checking R packages...";

/// The `checking_packages` message while another install into the library
/// runs.
const WAITING_FOR_INSTALL: &str = "Waiting for another install into this library to finish...";

/// Where to find R.
#[derive(Clone, Debug)]
pub struct RDiscovery {
    /// Tried first, as `<command> --version`.
    pub command: OsString,
    /// Searched when the command fails.
    pub roots: SearchRoots,
    /// The system whose install layout to search `roots` for.
    pub os: Os,
}

impl RDiscovery {
    /// `Rscript` (`Rscript.exe` on Windows) on the PATH, then the common
    /// install locations of this system.
    pub fn system() -> RDiscovery {
        let os = Os::current();
        RDiscovery {
            command: OsString::from(rscript_command(os)),
            roots: SearchRoots::system(),
            os,
        }
    }
}

/// An R process of the start: `rscript` with no arguments yet. A bundled
/// or downloaded R runs without `R_ENVIRON` and `R_PROFILE`, so its own
/// `Rprofile.site` runs, and in `work_dir`, the app's own folder; a system R
/// keeps the inherited environment and folder. None runs with
/// `--vanilla`. A bundled R lives inside the app, in its AppImage on Linux,
/// and keeps the environment the image's `AppRun` set; a downloaded or
/// system R gets the user's own back ([`ChildSpec::env_on`]).
pub fn r_child(rscript: &OsStr, source: RuntimeSource, work_dir: &Path) -> ChildSpec {
    let spec = ChildSpec::new(rscript).envs(child_env(Lang::R, source));
    match source {
        RuntimeSource::System => spec,
        RuntimeSource::Downloaded => spec.cwd(work_dir),
        RuntimeSource::Bundled => spec.cwd(work_dir).keep_image_env(),
    }
}

/// The library folders the launch puts in front of R's own, in this order:
/// the bundled library, then the user library, each when there is one
/// (runtimes:117). The paths are never canonicalized, so no `\\?\` reaches
/// R on Windows.
fn launch_lib_paths(bundled: Option<&Path>, user: Option<&Path>) -> Vec<String> {
    [bundled, user]
        .into_iter()
        .flatten()
        .map(|path| path.to_string_lossy().into_owned())
        .collect()
}

/// Runs the app with R.
pub struct NativeR {
    app_dir: PathBuf,
    discovery: RDiscovery,
    /// The file that names the Linux distribution.
    os_release: PathBuf,
    core: Core,
}

impl NativeR {
    /// A backend for the app in `app_dir`, with the version probe and package
    /// check limited to [`R_COMMAND_LIMIT`](crate::r_launch::R_COMMAND_LIMIT).
    /// Its resources folder and home are `app_dir`'s parent until
    /// `with_resources` and `with_home` say otherwise.
    pub fn new(
        app_dir: PathBuf,
        preferred_port: u16,
        startup_timeout: Duration,
        discovery: RDiscovery,
    ) -> NativeR {
        NativeR {
            core: Core::new(&R_TEXTS, &app_dir, preferred_port, startup_timeout),
            app_dir,
            discovery,
            os_release: PathBuf::from(OS_RELEASE),
        }
    }

    /// The same backend reading the Linux distribution from `path` in place
    /// of `/etc/os-release`. A test hook.
    pub fn with_os_release(mut self, path: PathBuf) -> NativeR {
        self.os_release = path;
        self
    }

    /// The same backend with another limit on the short R commands.
    pub fn with_command_limit(mut self, limit: Duration) -> NativeR {
        self.core.limits.command = limit;
        self
    }

    /// For tests only: the same backend, running `hook` with R's process id
    /// as soon as R has started, before the start makes it the current R and
    /// while it holds the lock that a stop waits on. A test can hold a start
    /// there to see what a stop does meanwhile.
    #[doc(hidden)]
    pub fn with_r_started_hook(mut self, hook: impl Fn(u32) + Send + Sync + 'static) -> NativeR {
        self.core.started_hook = Some(Arc::new(hook));
        self
    }

    /// The same backend with `home` as the wrapper home, which holds the
    /// app's preferences, libraries and downloaded runtimes.
    pub fn with_home(mut self, home: PathBuf) -> NativeR {
        self.core.home = home;
        self
    }

    /// The same backend making each R install's private folder in `dir`
    /// rather than the system's temporary folder.
    pub fn with_temp_dir(mut self, dir: PathBuf) -> NativeR {
        self.core.temp = dir;
        self
    }

    /// The same backend with `dir` as the resources folder, which holds
    /// `runtime/` and `app/`.
    pub fn with_resources(mut self, dir: PathBuf) -> NativeR {
        self.core.resources = dir;
        self
    }

    /// The same backend with the app's settings.
    pub fn with_settings(mut self, s: Settings) -> NativeR {
        self.core.settings = s;
        self
    }

    /// The same backend with other limits, the short R commands' included.
    pub fn with_limits(mut self, l: Limits) -> NativeR {
        self.core.limits = l;
        self
    }

    /// The same backend with `p` as its prompt.
    pub fn with_prompts(mut self, p: Prompts) -> NativeR {
        self.core.prompts = p;
        self
    }

    /// Whether the current R runs.
    pub fn is_running(&self) -> bool {
        self.core.is_running()
    }

    /// The current R's process id.
    pub fn current_pid(&self) -> Option<u32> {
        self.core.current_pid()
    }

    /// What Resource Usage reads: the R whose server is ready.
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

    /// Finds R, checks its version and, unless it is bundled, the app's
    /// packages, installing those missing, starts the app on a free port and
    /// gives the port once the server answers. Every start or stop that
    /// comes later supersedes this one.
    pub async fn start(&self, log: Arc<StatusLog>) -> Result<u16, StartError> {
        let attempt = self.core.begin();
        let found = self.find_r(&attempt, &log).await?;
        let work_dir = match found.source {
            RuntimeSource::System => self.core.work_dir(),
            RuntimeSource::Bundled | RuntimeSource::Downloaded => {
                self.core.make_work_dir(attempt.generation)?
            }
        };
        let r = r_child(&found.path, found.source, &work_dir);
        let probe = r.clone().args(["-e", VERSION_PROBE]);
        let version = self
            .core
            .check_version(&attempt, &log, &probe, R_MIN_VERSION, too_old_message)
            .await?;
        // A bundled app skips the package step.
        let user_library = if found.source == RuntimeSource::Bundled {
            None
        } else {
            let version = version.as_deref();
            self.check_packages(&attempt, &log, &r, version).await?
        };
        let port = self.core.pick_port(attempt.generation, &log)?;
        let bundled_library = self.bundled_library(found.source);
        let lib_paths = launch_lib_paths(bundled_library.as_deref(), user_library.as_deref());
        // Never canonicalized: Windows would add `\\?\`, which R cannot read.
        let code = launch_code(&self.app_dir.to_string_lossy(), port, &lib_paths);
        debug::debug(&format!(
            "Starting R on port {port}: {} -e {code}",
            Path::new(&found.path).display()
        ));
        let spec = r.arg("-e").arg(code);
        self.core.launch(&attempt, log, &spec, port).await
    }

    /// Supersedes and cancels every start, waits for it to settle,
    /// then stops the current R, if any, and waits for it to end.
    pub async fn stop(&self, log: &Arc<StatusLog>) {
        self.core.stop(log).await;
    }

    /// `<resources>/runtime/R`, which holds a bundled R.
    fn runtime_dir(&self) -> PathBuf {
        self.core.resources.join("runtime").join(Lang::R.folder())
    }

    /// `<resources>/runtime/R/library` for a bundled R, when the folder
    /// exists (runtimes:117).
    fn bundled_library(&self, source: RuntimeSource) -> Option<PathBuf> {
        let library = self.runtime_dir().join("library");
        (source == RuntimeSource::Bundled && library.is_dir()).then_some(library)
    }

    /// The R the start uses, in order after `finding_runtime`: the bundled R,
    /// whatever the strategy; else, under `auto-download` with a runtime
    /// manifest, the cached or downloaded R; else the system's R, which a
    /// saved `runtime_path` or the picker may replace.
    async fn find_r(
        &self,
        attempt: &Attempt<Supervised>,
        log: &StatusLog,
    ) -> Result<Found, StartError> {
        let core = &self.core;
        let os = self.discovery.os;
        core.shared.push(
            attempt.generation,
            log,
            Status::new(Phase::FindingRuntime, "Looking for R..."),
        )?;
        let bundled = bundled_r(&self.runtime_dir(), os);
        let found = core.bundled_or_downloaded(attempt, log, bundled, &self.app_dir, os);
        if let Some(found) = found.await? {
            return Ok(found);
        }
        let system = self.system_r(attempt, log).await?;
        let scan = async { Ok::<_, StartError>(r_candidates(os, &self.discovery.roots)) };
        core.saved_or_picked(attempt, log, system, scan).await
    }

    /// The command when `<command> --version` works; else the newest R in the
    /// common install locations; else the command, which then fails to start
    /// with a clear error. Also gives the common-location candidates when it
    /// scanned them.
    async fn system_r(
        &self,
        attempt: &Attempt<Supervised>,
        log: &StatusLog,
    ) -> Result<(OsString, Option<Vec<Candidate>>), StartError> {
        let RDiscovery { command, roots, os } = &self.discovery;
        let work_dir = self.core.work_dir();
        let child = |command: &OsStr| r_child(command, RuntimeSource::System, &work_dir);
        let commands = std::slice::from_ref(command);
        if let Some(rscript) = self
            .core
            .path_command(attempt, log, commands, child)
            .await?
        {
            return Ok((rscript, None));
        }
        let candidates = r_candidates(*os, roots);
        let rscript = self
            .core
            .use_newest(attempt.generation, log, &candidates, command)?;
        Ok((rscript, Some(candidates)))
    }

    /// The package step: checks the packages that
    /// `dependencies.json` lists against the library the launch will use, once no other install runs into it, and installs
    /// the missing ones, BiocVersion first when the install plan adds it, into the library saved or configured, or answered at the
    /// prompt, which shows with `prompt_before_install` while the
    /// preferences hold no usable library and lists BiocVersion,
    /// or names it as maybe. The install plan starts again from
    /// the check's missing packages, so an answer that names another
    /// library decides BiocVersion afresh. Gives the library the launch
    /// puts in front of R's own. `version` is the R version the probe read,
    /// if any.
    async fn check_packages(
        &self,
        attempt: &Attempt<Supervised>,
        log: &Arc<StatusLog>,
        r: &ChildSpec,
        version: Option<&str>,
    ) -> Result<Option<PathBuf>, StartError> {
        let (shared, generation) = (&self.core.shared, attempt.generation);
        let (manifest, warnings) =
            read_dependency_manifest(&self.app_dir.join("dependencies.json"));
        for warning in &warnings {
            debug::log(Level::Warn, warning);
        }
        let Some(manifest) = manifest.filter(|m| !m.packages.is_empty()) else {
            return Ok(None);
        };
        shared.push(
            generation,
            log,
            Status::new(Phase::CheckingPackages, CHECKING_PACKAGES),
        )?;
        let libraries = self.core.libraries(self.discovery.os);
        self.wait_for_installs(attempt, log, r, &libraries).await?;
        let missing = self
            .missing_packages(attempt, r, &manifest.packages, libraries.lib.as_ref())
            .await?;
        if missing.is_empty() {
            return Ok(libraries.lib.and_then(folder));
        }
        let system = self
            .missing_system_libraries(attempt, &manifest.system_deps)
            .await?;
        let all = &manifest.packages;
        let PromptList { listed, maybe } = self
            .prompt_packages(attempt, r, &manifest, &libraries, &missing, version)
            .await?;
        let chosen = self
            .core
            .install_target(attempt, log, &libraries, &listed, &maybe, all, &system);
        let Some(target) = chosen.await? else {
            return Ok(libraries.lib.and_then(folder));
        };
        let lib = lib_text(&target);
        let (repos, packages) = self
            .install_plan(
                attempt,
                log,
                r,
                &manifest,
                lib.as_deref(),
                &missing,
                version,
            )
            .await?;
        let request = InstallRequest {
            r: r.clone(),
            packages,
            lib: folder(target.clone()),
            repos,
            home: self.core.home.clone(),
            temp: self.core.temp.clone(),
            limit: self.core.limits.r_install,
            lock: self.core.limits.install_lock.clone(),
        };
        self.install(attempt, log, request).await?;
        Ok(folder(target))
    }

    /// Waits, before the check, until no install runs into the check's
    /// library, `libraries.lib`, or R's default library of `r` for none:
    /// one another start of this app process runs, as a suite's earlier
    /// pick, or one another app process runs. The first time it
    /// waits, `checking_packages` says so, unless the start is superseded;
    /// after a wait, `Checking R packages...` again, as upstream's start
    /// (`a947dca:inst/electron/backends/native-r.js:480-495`). A stop ends
    /// the wait at once.
    async fn wait_for_installs(
        &self,
        attempt: &Attempt<Supervised>,
        log: &StatusLog,
        r: &ChildSpec,
        libraries: &Libraries,
    ) -> Result<(), StartError> {
        let (shared, generation) = (&self.core.shared, attempt.generation);
        let lib = libraries.lib.clone().and_then(folder);
        let place = lock_place(&self.core.home, lib.as_deref(), &r.program);
        let mut waiting = || {
            let status = Status::new(Phase::CheckingPackages, WAITING_FOR_INSTALL);
            // A superseded start shows nothing.
            let _ = shared.push(generation, log, status);
        };
        let limits = &self.core.limits.install_lock;
        let waited = wait_for_library(&place, limits, &attempt.cancel, &mut waiting).await;
        // The wait takes nothing, so only a stop ends it early.
        let waited = waited.map_err(|_| StartError::Superseded)?;
        shared.check(generation)?;
        if waited {
            let status = Status::new(Phase::CheckingPackages, CHECKING_PACKAGES);
            shared.push(generation, log, status)?;
        }
        Ok(())
    }

    /// The cleaned names of `packages` that the R `r` runs finds neither in
    /// `lib` nor in its own libraries. The library's folder, as given,
    /// is the argument after the code. Only lines that name a package
    /// asked for count, so a line a profile prints is never one. A check that fails, runs past its limit or cannot start counts
    /// every package as missing.
    async fn missing_packages(
        &self,
        attempt: &Attempt<Supervised>,
        r: &ChildSpec,
        packages: &[String],
        lib: Option<&LibTarget>,
    ) -> Result<Vec<String>, StartError> {
        let check = r
            .clone()
            .arg("-e")
            .arg(missing_packages_code(packages))
            .args(lib.and_then(lib_text));
        let run = self
            .core
            .run(attempt, &check, self.core.limits.command)
            .await?;
        if succeeded(&run.end) {
            return Ok(parse_missing_names(&run.stdout, packages));
        }
        debug::debug(&format!(
            "The R package check failed ({:?}); counting every package as missing",
            run.end
        ));
        Ok(every_package(packages))
    }

    /// On Linux, the names `deps` gives for this distribution's family that
    /// neither `dpkg -s` nor `rpm -q` finds, each run for at most
    /// `limits.sysdep_check`. Elsewhere, or for a family it cannot
    /// tell, none. It never stops the start.
    async fn missing_system_libraries(
        &self,
        attempt: &Attempt<Supervised>,
        deps: &SystemDeps,
    ) -> Result<SystemLibraries, StartError> {
        if self.discovery.os != Os::Linux {
            return Ok(SystemLibraries::default());
        }
        let os_release = std::fs::read_to_string(&self.os_release).unwrap_or_default();
        let Some(family) = linux_family(&os_release) else {
            return Ok(SystemLibraries::default());
        };
        let names = match family {
            LinuxFamily::Debian => &deps.debian,
            LinuxFamily::Fedora => &deps.fedora,
        };
        let mut missing = Vec::new();
        for name in names {
            if !self.system_has(attempt, "dpkg", "-s", name).await?
                && !self.system_has(attempt, "rpm", "-q", name).await?
            {
                missing.push(name.clone());
            }
        }
        Ok(SystemLibraries {
            family: Some(family),
            missing,
        })
    }

    /// Whether `<tool> <flag> <name>` ends with status 0, which says the
    /// system package `name` is installed.
    async fn system_has(
        &self,
        attempt: &Attempt<Supervised>,
        tool: &str,
        flag: &str,
        name: &str,
    ) -> Result<bool, StartError> {
        let spec = ChildSpec::new(tool).args([flag, name]);
        let run = self
            .core
            .run(attempt, &spec, self.core.limits.sysdep_check)
            .await?;
        Ok(succeeded(&run.end))
    }

    /// What the install prompt lists for the `missing` packages. When the
    /// prompt will ask and its list depends on BiocVersion
    /// ([`prompt_reads_biocversion`]), BiocVersion is read in the check's
    /// library, `libraries.lib`, or in every library R searches for none,
    /// under the start's cancel, so a stop during the read shows no prompt;
    /// then [`prompt_list`], with the per-user field only under the gate and
    /// the release of a Bioconductor address in the repositories. Otherwise
    /// `missing`, as no prompt reads it.
    async fn prompt_packages(
        &self,
        attempt: &Attempt<Supervised>,
        r: &ChildSpec,
        manifest: &DependencyManifest,
        libraries: &Libraries,
        missing: &[String],
        version: Option<&str>,
    ) -> Result<PromptList, StartError> {
        let per_user = self.per_user_bioc(manifest);
        let address = repos_bioc_release(&manifest.repos.0);
        let address = address.as_deref();
        if !self.core.will_ask(libraries) || !prompt_reads_biocversion(missing, per_user, address) {
            return Ok(PromptList {
                listed: missing.to_vec(),
                maybe: Vec::new(),
            });
        }
        let lib = libraries.lib.as_ref().and_then(lib_text);
        let installed = self.probe_biocversion(attempt, r, lib.as_deref()).await?;
        Ok(prompt_list(
            missing,
            per_user,
            address,
            installed.as_deref(),
            version,
        ))
    }

    /// `manifest`'s `bioconductor` field when it is per user and the app's
    /// strategy is `system`, the gate of the release chooser.
    fn per_user_bioc<'a>(&self, manifest: &'a DependencyManifest) -> Option<&'a Bioconductor> {
        let system = self.core.settings.system_strategy;
        manifest
            .bioconductor
            .as_ref()
            .filter(|bioc| bioc.per_user && system)
    }

    /// The repositories to install from, then the packages to install. For a `system` app whose `bioconductor` is per
    /// user, the repositories are `dependencies.json`'s, then those of
    /// the Bioconductor release chosen for this R; an R version
    /// that is not known ends the start with `install_error` before the
    /// chooser runs. Else, for any strategy, when
    /// `dependencies.json`'s repositories hold a Bioconductor address, they
    /// stay as they are and give the release. In both cases the packages are
    /// `missing` with BiocVersion first, unless the library's BiocVersion is
    /// from that release. Otherwise the repositories and `missing` as they
    /// are. `lib` is the settled library, `None` for R's default, whose
    /// BiocVersion is read in every library R searches; `version`
    /// is R's, if known.
    #[allow(clippy::too_many_arguments)]
    async fn install_plan(
        &self,
        attempt: &Attempt<Supervised>,
        log: &StatusLog,
        r: &ChildSpec,
        manifest: &DependencyManifest,
        lib: Option<&str>,
        missing: &[String],
        version: Option<&str>,
    ) -> Result<(Vec<String>, Vec<String>), StartError> {
        let repos = &manifest.repos.0;
        if let Some(bioc) = self.per_user_bioc(manifest) {
            let known = version.and_then(|version| r_minor(version).map(|minor| (version, minor)));
            let Some((version, minor)) = known else {
                let message = no_release_message(None);
                return self.core.install_error(attempt.generation, log, message);
            };
            let (release, installed) = self
                .bioc_release(attempt, log, bioc, r, lib, version, &minor)
                .await?;
            let packages = with_biocversion(missing, Some(&release), installed.as_deref());
            return Ok((bioc_repos(&release, repos), packages));
        }
        if let Some(release) = repos_bioc_release(repos) {
            let installed = self.probe_biocversion(attempt, r, lib).await?;
            let packages = with_biocversion(missing, Some(&release), installed.as_deref());
            return Ok((repos.clone(), packages));
        }
        Ok((repos.clone(), missing.to_vec()))
    }

    /// The Bioconductor release for R `version`, whose minor version is
    /// `minor`, chosen among the releases Bioconductor publishes, else those
    /// `bioc` saved, keeping the release of the BiocVersion that R `r` finds
    /// in `lib`, or in any of its libraries for `None`. Gives the release and
    /// that BiocVersion's release, if any. No release for this R ends the
    /// start with `install_error`.
    #[allow(clippy::too_many_arguments)]
    async fn bioc_release(
        &self,
        attempt: &Attempt<Supervised>,
        log: &StatusLog,
        bioc: &Bioconductor,
        r: &ChildSpec,
        lib: Option<&str>,
        version: &str,
        minor: &str,
    ) -> Result<(String, Option<String>), StartError> {
        let (shared, generation) = (&self.core.shared, attempt.generation);
        let limits = &self.core.limits;
        let message = format!("Choosing the Bioconductor release for R {minor}...");
        shared.push(
            generation,
            log,
            Status::new(Phase::CheckingPackages, message),
        )?;
        let fetched = match client(&limits.download) {
            Ok(client) => {
                let fetch = fetch_config(&client, &limits.bioc_url, limits.bioc_fetch);
                unless_cancelled(&attempt.cancel, fetch).await?
            }
            Err(reason) => Err(reason),
        };
        shared.check(generation)?;
        let (rows, source) = match fetched {
            Ok(config) => (rows_from_config(&config), limits.bioc_url.as_str()),
            Err(reason) => {
                debug::log(
                    Level::Warn,
                    &format!(
                        "Could not fetch the Bioconductor releases: {reason}; using the releases in dependencies.json"
                    ),
                );
                (saved_rows(bioc), "dependencies.json")
            }
        };
        let installed = self.probe_biocversion(attempt, r, lib).await?;
        let choice = choose_bioc_release(minor, &rows, installed.as_deref());
        let release = match &choice {
            BiocChoice::Keep(release)
            | BiocChoice::Release(release)
            | BiocChoice::OutOfDate(release) => release.clone(),
            BiocChoice::Devel(release) => {
                debug::log(
                    Level::Warn,
                    &format!(
                        "Bioconductor has no release for R {minor} yet; using its development branch {release}"
                    ),
                );
                release.clone()
            }
            BiocChoice::NoRelease => {
                return self
                    .core
                    .install_error(generation, log, no_release_message(Some(version)));
            }
        };
        if let Some(line) = chosen_release_line(&choice, minor, source) {
            debug::log(Level::Info, &line);
        }
        Ok((release, installed))
    }

    /// The release of the BiocVersion that R `r` finds in `lib`, given as the
    /// argument after the code, or in any of its libraries for `None`, such as `3.23`, run under `limits.command` and the start's
    /// cancel. A run that fails, prints no version or reaches
    /// the limit gives `None`: the limit logs shinyelectron's WARN
    /// line, any other failure a debug line.
    async fn probe_biocversion(
        &self,
        attempt: &Attempt<Supervised>,
        r: &ChildSpec,
        lib: Option<&str>,
    ) -> Result<Option<String>, StartError> {
        let limit = self.core.limits.command;
        let probe = r.clone().arg("-e").arg(biocversion_code()).args(lib);
        let run = self.core.run(attempt, &probe, limit).await?;
        if succeeded(&run.end) {
            return Ok(biocversion_release(&run.stdout));
        }
        if run.end == ToolEnd::TimedOut {
            debug::log(Level::Warn, &biocversion_timeout_line(limit));
        } else {
            debug::debug(&format!(
                "Could not read the installed BiocVersion ({:?})",
                run.end
            ));
        }
        Ok(None)
    }

    /// Installs `request`'s packages with [`install_packages`],
    /// with `installing_packages` before each, which counts BiocVersion when
    /// the install plan added it, and `checking_packages` while it
    /// waits for another install into the library. The install runs in a
    /// task of its own, which the start waits for raced against
    /// its cancel: a stop or a newer start ends the start at once with
    /// `Superseded`, while the task pushes nothing more, lets R finish the
    /// package it is installing, installs no more, and holds the library's
    /// queue and lock until R ends, and a task of its own waits for its
    /// result, to log a failure. The first failure ends the start
    /// with `install_error`, R's last lines in its message and nothing in
    /// the details box.
    async fn install(
        &self,
        attempt: &Attempt<Supervised>,
        log: &Arc<StatusLog>,
        request: InstallRequest,
    ) -> Result<(), StartError> {
        let (shared, generation) = (&self.core.shared, attempt.generation);
        let events = {
            let (shared, log) = (Arc::clone(shared), Arc::clone(log));
            // A superseded start shows nothing and installs no more.
            move |event| shared.push(generation, &log, install_status(event)).is_ok()
        };
        let mut task = tokio::spawn(install_packages(request, attempt.cancel.clone(), events));
        let joined = tokio::select! {
            biased;
            () = attempt.cancel.cancelled() => {
                tokio::spawn(log_interrupted_install(task));
                return Err(StartError::Superseded);
            }
            joined = &mut task => joined,
        };
        let installed = match joined {
            Ok(installed) => installed,
            // Nothing aborts the task, so it is cancelled only as the
            // runtime shuts down; a panic in it is the start's own.
            Err(err) => match err.try_into_panic() {
                Ok(panic) => std::panic::resume_unwind(panic),
                Err(_) => return Err(StartError::Superseded),
            },
        };
        match installed {
            Ok(()) => shared.check(generation),
            Err(InstallError::Stopped) => Err(StartError::Superseded),
            Err(InstallError::Failed(message)) => self.core.install_error(generation, log, message),
        }
    }
}

/// Waits for the install task a stop left running and logs WARN
/// [`interrupted_install_line`] when it fails. An install
/// that ends, or that the cancel stopped, logs nothing; a panic in it is
/// written by the panic hook.
async fn log_interrupted_install(task: JoinHandle<Result<(), InstallError>>) {
    if let Ok(Err(InstallError::Failed(message))) = task.await {
        debug::log(Level::Warn, &interrupted_install_line(&message));
    }
}

/// `An R package install that a stop interrupted failed: <error>`, with only the first line of the install's `install_error` message,
/// its control characters escaped: the lines after it are R's output,
/// which stays out of the log file.
fn interrupted_install_line(message: &str) -> String {
    let first = message.lines().next().unwrap_or_default();
    format!(
        "An R package install that a stop interrupted failed: {}",
        escape_controls(first)
    )
}

/// The status an install's event shows.
fn install_status(event: InstallEvent) -> Status {
    match event {
        InstallEvent::Waiting => Status::new(Phase::CheckingPackages, WAITING_FOR_INSTALL),
        InstallEvent::Installing {
            package,
            index,
            total,
        } => Status::new(
            Phase::InstallingPackages,
            format!("Installing {package}..."),
        )
        .with_detail(json!({"index": index, "total": total})),
    }
}

/// What a failed check counts as missing: the cleaned name of each
/// package, once each, leaving out a name that cleaning empties.
fn every_package(packages: &[String]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for name in packages.iter().map(|package| clean_package_name(package)) {
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// The folder of a library choice as R is given it, never canonicalized;
/// R's default library has none.
fn lib_text(target: &LibTarget) -> Option<String> {
    match target {
        LibTarget::Folder(dir) => Some(dir.to_string_lossy().into_owned()),
        LibTarget::System => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::backend::Backend;
    use crate::config::ShellConfig;
    use crate::r_launch::R_COMMAND_LIMIT;

    /// An interrupted install's WARN keeps the first line of
    /// its message, escaped, and none of R's lines after it.
    #[test]
    fn an_interrupted_install_line_keeps_r_out() {
        assert_eq!(
            interrupted_install_line("Failed to install a:\ntrying URL 'https://u:t@repo/a'"),
            "An R package install that a stop interrupted failed: Failed to install a:"
        );
        assert_eq!(
            interrupted_install_line("Could not install a: \u{1b}[31mno"),
            "An R package install that a stop interrupted failed: Could not install a: \\u{1b}[31mno"
        );
    }

    /// A bundled or downloaded R runs without `R_ENVIRON` and
    /// `R_PROFILE`, in the app's folder; a system R keeps the inherited
    /// environment and folder; none runs with `--vanilla`.
    #[test]
    fn r_child_by_source() {
        let (rscript, work) = (OsStr::new("/r/Rscript"), Path::new("/w"));
        for source in [RuntimeSource::Bundled, RuntimeSource::Downloaded] {
            let spec = r_child(rscript, source, work);
            assert_eq!(spec.program, rscript, "{source:?}");
            assert_eq!(spec.env_value("R_ENVIRON"), Some(None), "{source:?}");
            assert_eq!(spec.env_value("R_PROFILE"), Some(None), "{source:?}");
            assert_eq!(spec.env.len(), 2, "{source:?}");
            assert_eq!(spec.cwd.as_deref(), Some(work), "{source:?}");
            assert!(spec.args.is_empty(), "{source:?}");
        }
        // No changes at all: the inherited environment and folder.
        assert_eq!(
            r_child(rscript, RuntimeSource::System, work),
            ChildSpec::new(rscript)
        );
    }

    /// A bundled R lives inside the app's AppImage and keeps the environment
    /// its `AppRun` set; a downloaded or system R gets the user's own search
    /// paths back.
    #[test]
    fn a_bundled_runtime_keeps_the_image_environment() {
        let (rscript, work) = (OsStr::new("/r/Rscript"), Path::new("/w"));
        let image = |name: &str| match name {
            "APPDIR" => Some(OsString::from("/tmp/.mount_abc")),
            "LD_LIBRARY_PATH" => Some(OsString::from("/tmp/.mount_abc/usr/lib/:/opt/mine:")),
            _ => None,
        };
        let bundled = r_child(rscript, RuntimeSource::Bundled, work);
        assert!(bundled.keep_image_env);
        let probe = bundled.arg("-e").arg(VERSION_PROBE);
        assert_eq!(probe.env_on(Os::Linux, image), probe.env);
        let scrubbed = (
            OsString::from("LD_LIBRARY_PATH"),
            Some(OsString::from("/opt/mine")),
        );
        for source in [RuntimeSource::Downloaded, RuntimeSource::System] {
            let spec = r_child(rscript, source, work);
            assert!(!spec.keep_image_env, "{source:?}");
            let env = spec.env_on(Os::Linux, image);
            assert_eq!(env.last(), Some(&scrubbed), "{source:?}");
        }
    }

    #[test]
    fn launch_libraries_put_the_bundled_one_first() {
        let (bundled, user) = (Path::new("/res/runtime/R/library"), Path::new("/u/lib"));
        assert!(launch_lib_paths(None, None).is_empty());
        assert_eq!(
            launch_lib_paths(Some(bundled), None),
            ["/res/runtime/R/library"]
        );
        assert_eq!(launch_lib_paths(None, Some(user)), ["/u/lib"]);
        assert_eq!(
            launch_lib_paths(Some(bundled), Some(user)),
            ["/res/runtime/R/library", "/u/lib"]
        );
    }

    #[test]
    fn the_system_discovery_uses_the_plain_command() {
        let discovery = RDiscovery::system();
        assert_eq!(discovery.os, Os::current());
        assert_eq!(discovery.command, rscript_command(Os::current()));
        assert_eq!(discovery.roots, SearchRoots::system());
    }

    fn backend(app_dir: &str) -> NativeR {
        NativeR::new(
            PathBuf::from(app_dir),
            3838,
            Duration::from_secs(180),
            RDiscovery::system(),
        )
    }

    #[test]
    fn a_new_backend_uses_the_r_command_limit() {
        let r = backend("app");
        assert_eq!(r.core.limits.command, R_COMMAND_LIMIT);
        let r = r.with_command_limit(Duration::from_secs(1));
        assert_eq!(r.core.limits.command, Duration::from_secs(1));
        assert!(!r.is_running());
        assert_eq!(r.current_pid(), None);
    }

    /// A backend made without `with_home` keeps its files beside the app,
    /// never under the user's home.
    #[test]
    fn the_folders_default_to_the_app_folders_parent() {
        let r = backend("/res/app");
        assert_eq!(r.core.resources, Path::new("/res"));
        assert_eq!(r.core.home, Path::new("/res"));
        assert_eq!(r.core.temp, std::env::temp_dir());
        assert_eq!(r.core.settings, Settings::default());
        assert_eq!(r.core.limits, Limits::default());
        assert_eq!(r.os_release, Path::new("/etc/os-release"));
    }

    #[test]
    fn the_builders_replace_each_part() {
        let settings = Settings {
            auto_download: true,
            ..Settings::default()
        };
        let limits = Limits {
            pip: Duration::from_secs(1),
            ..Limits::default()
        };
        let r = backend("/res/app")
            .with_resources(PathBuf::from("/other"))
            .with_home(PathBuf::from("/home/u"))
            .with_settings(settings.clone())
            .with_limits(limits.clone())
            .with_os_release(PathBuf::from("/tmp/os-release"))
            .with_temp_dir(PathBuf::from("/t"));
        assert_eq!(r.app_dir, Path::new("/res/app"));
        assert_eq!(r.core.resources, Path::new("/other"));
        assert_eq!(r.core.home, Path::new("/home/u"));
        assert_eq!(r.core.temp, Path::new("/t"));
        assert_eq!(r.core.settings, settings);
        assert_eq!(r.core.limits, limits);
        assert_eq!(r.os_release, Path::new("/tmp/os-release"));
    }

    /// A failed check counts each cleaned name once.
    #[test]
    fn every_package_is_cleaned_once() {
        let packages = ["shiny", "bs;lib", "shiny", ";;", "data.table"].map(String::from);
        assert_eq!(every_package(&packages), ["shiny", "bslib", "data.table"]);
        assert!(every_package(&[]).is_empty());
    }

    /// An install's events as the start shows them.
    #[test]
    fn install_events_become_statuses() {
        assert_eq!(
            install_status(InstallEvent::Waiting),
            Status::new(
                Phase::CheckingPackages,
                "Waiting for another install into this library to finish..."
            )
        );
        let installing = InstallEvent::Installing {
            package: "rematch".to_owned(),
            index: 1,
            total: 2,
        };
        assert_eq!(
            install_status(installing),
            Status::new(Phase::InstallingPackages, "Installing rematch...")
                .with_detail(json!({"index": 1, "total": 2}))
        );
    }

    #[test]
    fn library_choices_as_r_text() {
        let folder_choice = LibTarget::Folder(PathBuf::from("/h/R libs"));
        assert_eq!(lib_text(&folder_choice).as_deref(), Some("/h/R libs"));
        assert_eq!(lib_text(&LibTarget::System), None);
    }

    #[test]
    fn answers_reach_the_prompt() {
        let prompts = Prompts::new(Vec::new());
        let r = backend("app").with_prompts(prompts.clone());
        assert_eq!(r.pending(), None);
        let _answer = prompts.ask(PromptKind::Install, 1, Phase::AwaitingInstallConfirmation);
        assert_eq!(r.pending(), Some((PromptKind::Install, 1)));
        assert_eq!(
            r.answer(LifecycleAction::SkipInstall, Source::Page),
            Delivery::Delivered
        );
        assert_eq!(r.pending(), None);
        assert_eq!(
            r.answer(LifecycleAction::SkipInstall, Source::Page),
            Delivery::NoPrompt
        );
    }

    #[test]
    fn backend_new_passes_the_folders_settings_and_answers() {
        let cfg: ShellConfig = serde_json::from_value(json!({
            "app_name": "My App",
            "app_slug": "my-app",
            "backend": "native-r",
            "backend_config": {"runtime_strategy": "auto-download", "app_slug": "my-app"},
            "shutdown_timeout": 4000
        }))
        .expect("a settings file");
        let backend = Backend::new(&cfg, Path::new("/res"), Path::new("/home/u"))
            .with_answers(vec![LifecycleAction::SkipInstall]);
        let Backend::NativeR(r) = backend else {
            panic!("not the native R backend");
        };
        assert_eq!(r.app_dir, Path::new("/res/app"));
        assert_eq!(r.core.resources, Path::new("/res"));
        assert_eq!(r.core.home, Path::new("/home/u"));
        assert_eq!(r.core.settings, Settings::from_config(&cfg));
        let mut answer =
            r.core
                .prompts
                .ask(PromptKind::Install, 1, Phase::AwaitingInstallConfirmation);
        assert_eq!(
            answer.try_recv().map(|a| a.action),
            Ok(LifecycleAction::SkipInstall)
        );
    }
}
