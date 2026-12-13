//! The R package install: one private folder per install, and
//! each package's code in a file of its own there, which `Rscript` runs.
//! Statuses are the caller's: it learns what happens through
//! [`InstallEvent`]s. Also the library lock: its places and rules, its take, touch and release, the running-process
//! check and the sweep of install folders that earlier runs left; the queue of this app process's installs into each library, with
//! the wait for a library before a package check; the wait for R's
//! process group after the time limit; and the removal of the lock
//! folders R left in the app's own libraries.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::task::AbortHandle;

use crate::debug::{self, Level};
use crate::download::hex;
use crate::process::{Cancel, ChildSpec, ToolEnd, lock, run_tool_started, wait_for_group_end};
use crate::r_launch::{
    InstallerOptions, R_INSTALL_LIMIT, could_not_install, install_failed_message,
    install_folder_error, installer_code, taken_over_message,
};

/// The name an install folder starts with, before the app's process id and
/// tempfile's 6 random characters.
const FOLDER_PREFIX: &str = "shinytauri-install-";

/// The variable with which R runs `R CMD INSTALL` outside R's process
/// group, where neither the time limit nor a quit reaches it.
const ELAPSED_TIMEOUT: &str = "_R_INSTALL_PACKAGES_ELAPSED_TIMEOUT_";

/// The WARN of an install whose R left a process running past the time
/// limit and the group wait.
pub const GROUP_WAIT_WARNING: &str = "A process R started was still running 5 seconds after the install time limit, so the install ended without waiting for it.";

/// The start of the name of the folder R keeps in a library while it
/// installs a package, `00LOCK-<pkg>`.
const R_LOCK_PREFIX: &str = "00LOCK-";

/// `shinytauri-install-<app pid>-`, what tempfile is asked for.
fn folder_prefix() -> String {
    format!("{FOLDER_PREFIX}{}-", std::process::id())
}

/// One install's private folder: made with mode 0700 on Unix, it
/// holds the code file of each package and serves as the folder through
/// which R shares the repository indexes it reads. Dropping it removes it.
#[derive(Debug)]
pub struct InstallFolder {
    dir: tempfile::TempDir,
    /// The number of the next code file.
    next: usize,
}

impl InstallFolder {
    /// A new folder `<temp>/shinytauri-install-<app pid>-XXXXXX`, made in one
    /// step with mode 0700 on Unix, so no other user can write to it at any
    /// moment.
    pub fn new(temp: &Path) -> io::Result<InstallFolder> {
        let prefix = folder_prefix();
        let mut builder = tempfile::Builder::new();
        builder.prefix(&prefix);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let dir = builder.tempdir_in(temp)?;
        Ok(InstallFolder { dir, next: 0 })
    }

    /// The folder.
    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    /// Writes `<code>\n` to a new file `install-<n>.R` in the folder, `n`
    /// counting from 0, with mode 0600 on Unix, and gives its path. A file
    /// already there is an error, never overwritten.
    pub fn write_code(&mut self, code: &str) -> io::Result<PathBuf> {
        let file = self.path().join(format!("install-{}.R", self.next));
        self.next += 1;
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options
            .open(&file)?
            .write_all(format!("{code}\n").as_bytes())?;
        Ok(file)
    }

    /// Removes the folder and everything in it. A folder that cannot be
    /// removed is logged at DEBUG and left.
    pub fn close(self) {
        let dir = self.dir.keep();
        if let Err(err) = fs::remove_dir_all(&dir) {
            debug::log(
                Level::Debug,
                &format!(
                    "Could not remove the install folder {}: {err}",
                    dir.display()
                ),
            );
        }
    }
}

/// An install of R packages.
#[derive(Clone, Debug)]
pub struct InstallRequest {
    /// The R that installs: `Rscript`, with no arguments yet.
    pub r: ChildSpec,
    /// The packages to install, in this order.
    pub packages: Vec<String>,
    /// The library to install into, as given, or `None` for R's default
    /// library.
    pub lib: Option<PathBuf>,
    /// The repositories; with none, R's own.
    pub repos: Vec<String>,
    /// The wrapper home.
    pub home: PathBuf,
    /// The folder the install folder is made in.
    pub temp: PathBuf,
    /// How long each package's R may run.
    pub limit: Duration,
    /// The lock's intervals and the sweep's age.
    pub lock: LockLimits,
}

/// What an install tells its caller as it goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallEvent {
    /// It waits for another install into the same library to end.
    Waiting,
    /// It is about to install `package`, number `index` (from 0) of
    /// `total`.
    Installing {
        package: String,
        index: usize,
        total: usize,
    },
}

/// Why an install did not finish.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallError {
    /// The caller stopped wanting it, or it was cancelled.
    Stopped,
    /// It failed, with this `install_error` message.
    Failed(String),
}

/// Installs `request.packages` one by one, each by its own `Rscript
/// <file>` run for at most `request.limit`, without
/// `_R_INSTALL_PACKAGES_ELAPSED_TIMEOUT_`, from a code file in one
/// private folder that is removed when the install ends, while it
/// holds the library's queue and lock. Before each package, the
/// install ends there with `Stopped` once `cancel` has come; else `events`
/// gets `Installing`, and when it says `false`, the install ends there
/// with `Stopped` too. R itself runs under no cancel, so a cancel that
/// comes while R installs lets R finish that package, and the install
/// keeps the queue and the lock until R has ended. The first package
/// is always installed, every later one only when it is still missing or
/// too old (upstream's `ifStillMissing: i > 0`). The first failure ends
/// the install with its message; a folder that cannot be made, or a code
/// file that cannot be written, with `Could not install <a, b>: <error>`.
///
/// In upstream's order (`installR` and `installLocked`,
/// `a947dca:inst/electron/backends/dependency-checker.js:630-730`): it
/// waits for the library's queue ([`queue_entry`]), raced against
/// `cancel`, and sends nothing while it does; sweeps
/// `request.temp` of the folders earlier installs left
/// ([`sweep_install_folders`]); takes the lock with [`take_lock`], which
/// sends one `Waiting` while another install holds it, ends with `Stopped`
/// once `cancel` comes, and whose folder errors end the install with
/// [`install_folder_error`]'s text; removes the lock folders an earlier
/// install left in the library ([`remove_leftover_r_locks`]); makes its
/// folder; then installs. R records its pid in the lock's `.r-pid` file,
/// and the lock names it too ([`InstallLock::set_r_pid`]). Before each
/// package, after the cancel, it checks that the lock is still this
/// process's; once another install has taken it, the install ends with
/// [`taken_over_message`]'s text. After a run that its time limit stopped,
/// the install waits up to `request.lock.group_wait` for the processes R
/// started to end ([`wait_for_group_end`]), with [`GROUP_WAIT_WARNING`]
/// when they have not. The folder, then the lock, then the queue are
/// let go when it ends.
pub async fn install_packages(
    request: InstallRequest,
    cancel: Cancel,
    mut events: impl FnMut(InstallEvent) -> bool + Send,
) -> Result<(), InstallError> {
    let place = lock_place(&request.home, request.lib.as_deref(), &request.r.program);
    let queued = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(InstallError::Stopped),
        queued = queue_entry(&place.key).lock_owned() => queued,
    };
    sweep_install_folders(&request.temp, &request.lock);
    let mut waiting = || {
        events(InstallEvent::Waiting);
    };
    let held = match take_lock(&place, &request.lock, &cancel, &mut waiting).await {
        Ok(held) => held,
        Err(TakeError::Stopped) => return Err(InstallError::Stopped),
        Err(TakeError::Folder(err)) => {
            let message = install_folder_error(&request.packages, &place.folder, &err);
            return Err(InstallError::Failed(message));
        }
    };
    if let Some(lib) = &request.lib {
        remove_leftover_r_locks(lib, &request.home);
    }
    let mut folder = match InstallFolder::new(&request.temp) {
        Ok(folder) => folder,
        Err(err) => {
            let asked = request.temp.join(folder_prefix());
            let error = format!("Could not create {}: {err}", asked.display());
            return Err(InstallError::Failed(could_not_install(
                &request.packages,
                &error,
            )));
        }
    };
    let result = install_each(&request, &place, &held, &mut folder, &cancel, &mut events).await;
    folder.close();
    drop(held);
    drop(queued);
    result
}

/// [`install_packages`]' loop over the packages, with the lock of `place`
/// held and the folder made. `cancel` is read only between packages: R
/// runs under [`Cancel::never`], since R stopped mid-package leaves a
/// `00LOCK-<pkg>` folder in the library. A run its time limit stopped
/// returns only once R's process group has ended or the group wait has
/// passed, so the lock is never let go while a process R started
/// still writes the library.
async fn install_each(
    request: &InstallRequest,
    place: &LockPlace,
    held: &InstallLock,
    folder: &mut InstallFolder,
    cancel: &Cancel,
    events: &mut (impl FnMut(InstallEvent) -> bool + Send),
) -> Result<(), InstallError> {
    let lib = request.lib.as_ref().map(|lib| lib.to_string_lossy());
    let index_dir = folder.path().to_string_lossy().into_owned();
    let pid_file = place.r_pid.to_string_lossy();
    let total = request.packages.len();
    let never = Cancel::never();
    for (index, package) in request.packages.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(InstallError::Stopped);
        }
        if !held.still_ours() {
            let rest = &request.packages[index..];
            let library = place.library.as_deref();
            return Err(InstallError::Failed(taken_over_message(library, rest)));
        }
        let installing = InstallEvent::Installing {
            package: package.clone(),
            index,
            total,
        };
        if !events(installing) {
            return Err(InstallError::Stopped);
        }
        let options = InstallerOptions {
            lib: lib.as_deref(),
            repos: &request.repos,
            pid_file: Some(&pid_file),
            index_dir: Some(&index_dir),
            if_still_missing: index > 0,
        };
        let file = folder
            .write_code(&installer_code(package, &options))
            .map_err(|err| {
                InstallError::Failed(could_not_install(&request.packages, &err.to_string()))
            })?;
        let installer = request.r.clone().env_remove(ELAPSED_TIMEOUT).arg(&file);
        let mut r_pid = None;
        let named = |pid| {
            r_pid = Some(pid);
            held.set_r_pid(pid);
        };
        let run = run_tool_started(&installer, Some(request.limit), &never, named).await;
        remove_code(&file);
        if run.end == ToolEnd::TimedOut
            && let Some(pid) = r_pid
            && !wait_for_group_end(pid, request.lock.group_wait).await
        {
            debug::log(Level::Warn, GROUP_WAIT_WARNING);
        }
        if let Some(message) = install_failed_message(package, &run.end, &run.ring, request.limit) {
            return Err(InstallError::Failed(message));
        }
    }
    Ok(())
}

/// Removes a package's code file once R has ended. One that cannot be
/// removed is logged at DEBUG and goes with the folder.
fn remove_code(file: &Path) {
    if let Err(err) = fs::remove_file(file) {
        debug::log(
            Level::Debug,
            &format!(
                "Could not remove the install code {}: {err}",
                file.display()
            ),
        );
    }
}

/// The lock file in a chosen library.
const LIBRARY_LOCK: &str = ".shinytauri-install.lock";

/// The file beside it in which R records its pid.
const LIBRARY_R_PID: &str = ".shinytauri-install.r-pid";

/// The intervals of the install lock and of the sweep of left-over
/// install folders, reached as `Limits.install_lock`. Tests shorten
/// them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockLimits {
    /// A lock modified less than this long ago counts its app's pid, and
    /// one that cannot be read counts as held (upstream's `LOCK_FRESH_MS`).
    pub fresh: Duration,
    /// A lock older than this is left over whatever pids it names: one
    /// package's time limit and a minute (`LOCK_LEFT_OVER_MS`).
    pub max_age: Duration,
    /// How long a lock that does not parse counts as being written
    /// (`LOCK_WRITE_MS`).
    pub unparsed: Duration,
    /// How often a wait looks at the lock (`LOCK_POLL_MS`).
    pub poll: Duration,
    /// How often an install touches its lock (`LOCK_TOUCH_MS`).
    pub touch: Duration,
    /// How long, after a time limit, an install waits for the processes R
    /// started.
    pub group_wait: Duration,
    /// How old a left-over install folder must be before the sweep removes
    /// it (upstream's `CODE_LEFT_OVER_MS`).
    pub sweep_age: Duration,
}

impl Default for LockLimits {
    /// 60 s, 31 minutes, 10 s, 1 s, 15 s, 5 s and 1 hour.
    fn default() -> LockLimits {
        LockLimits {
            fresh: Duration::from_secs(60),
            max_age: R_INSTALL_LIMIT + Duration::from_secs(60),
            unparsed: Duration::from_secs(10),
            poll: Duration::from_secs(1),
            touch: Duration::from_secs(15),
            group_wait: Duration::from_secs(5),
            sweep_age: Duration::from_secs(60 * 60),
        }
    }
}

/// Whether the process `pid` is running: `kill(pid, 0)` succeeding,
/// or refused with `EPERM` (the process is another user's). A pid of 0 or
/// below, or one that does not fit `pid_t`, is not running, and no call is
/// made for it: `kill(0, 0)` would address this process's own group.
#[cfg(unix)]
pub fn process_running(pid: i64) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    if pid <= 0 {
        return false;
    }
    // SAFETY: signal 0 sends nothing; it only checks that the process exists.
    if unsafe { libc::kill(pid, 0) } == 0 {
        return true;
    }
    io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// Whether the process `pid` is running: it can be opened and waiting
/// on it times out at once, or opening it is refused with
/// `ERROR_ACCESS_DENIED`. Not `GetExitCodeProcess` against `STILL_ACTIVE`,
/// since a process can end with code 259. A pid of 0 or below, or one that
/// does not fit a `DWORD`, is not running.
#[cfg(windows)]
pub fn process_running(pid: i64) -> bool {
    use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, WAIT_TIMEOUT};
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };

    let Ok(pid) = u32::try_from(pid) else {
        return false;
    };
    if pid == 0 {
        return false;
    }
    let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
    // SAFETY: OpenProcess only opens a handle, which is closed below.
    match unsafe { OpenProcess(access, false, pid) } {
        Ok(handle) => {
            // SAFETY: the handle is open and was opened with SYNCHRONIZE;
            // a wait of 0 ms only reads whether the process has ended.
            let running = unsafe { WaitForSingleObject(handle, 0) } == WAIT_TIMEOUT;
            // SAFETY: the handle is open and is not used again.
            let _ = unsafe { CloseHandle(handle) };
            running
        }
        Err(err) => err.code() == ERROR_ACCESS_DENIED.to_hresult(),
    }
}

/// What a read of a lock file found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LockRead {
    /// There is no lock.
    Missing,
    /// There is a lock that could not be read, modified `age` ago, or with
    /// `None` when its modified time cannot be read either.
    Unreadable { age: Option<Duration> },
    /// The lock's text, modified `age` ago.
    Text { age: Duration, text: String },
}

/// Whether the install that wrote a lock still runs (upstream's `readLock`, `a947dca:inst/electron/backends/dependency-checker.js:445-471`).
/// A missing lock is not held. One that cannot be read is held while younger
/// than `limits.fresh`, and not when its age is unknown. A lock older than
/// `limits.max_age` is not held whatever it names, and one that does not
/// parse is held while younger than `limits.unparsed`. Otherwise it is held
/// while it is younger than `limits.fresh` and its `pid` is a running
/// process other than `own_pid`, or while its `rPid` or `r_pid_file` (the
/// `.r-pid` file's pid, from [`read_r_pid`]) is a running process: a lock
/// naming this process counts only through R's pids. A pid of 0 or below
/// is not running, and `running` is not asked about it.
pub fn lock_is_held(
    read: &LockRead,
    r_pid_file: Option<i64>,
    own_pid: u32,
    running: &dyn Fn(i64) -> bool,
    limits: &LockLimits,
) -> bool {
    let (age, text) = match read {
        LockRead::Missing => return false,
        LockRead::Unreadable { age } => return age.is_some_and(|age| age < limits.fresh),
        LockRead::Text { age, text } => (*age, text),
    };
    if age > limits.max_age {
        return false;
    }
    let Ok(lock) = serde_json::from_str::<Value>(text) else {
        return age < limits.unparsed;
    };
    let runs = |pid: Option<i64>| pid.is_some_and(|pid| pid > 0 && running(pid));
    let pid = lock.get("pid").and_then(Value::as_i64);
    let r_pid = lock.get("rPid").and_then(Value::as_i64);
    let app = age < limits.fresh && pid != Some(i64::from(own_pid)) && runs(pid);
    app || runs(r_pid) || runs(r_pid_file)
}

/// The lock's text, `JSON.stringify`'s form with no spaces:
/// `{"pid":<pid>,"rPid":<R's pid or null>}`.
pub fn lock_text(pid: u32, r_pid: Option<u32>) -> String {
    let r_pid = r_pid.map_or_else(|| "null".to_string(), |r_pid| r_pid.to_string());
    format!(r#"{{"pid":{pid},"rPid":{r_pid}}}"#)
}

/// The `pid` a lock's text names, or `None` when it does not parse or
/// names none.
pub fn lock_pid(text: &str) -> Option<i64> {
    serde_json::from_str::<Value>(text)
        .ok()?
        .get("pid")?
        .as_i64()
}

/// The pid in a `.r-pid` file's text: the text trimmed, then parsed, as
/// upstream's `readPid` (`a947dca:inst/electron/backends/dependency-checker.js:407-410`);
/// R's `writeLines()` ends it with a line end.
pub fn read_r_pid(text: &str) -> Option<i64> {
    text.trim().parse().ok()
}

/// Where the lock of the installs into one library lives, and the names it
/// goes by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockPlace {
    /// The lock file.
    pub lock: PathBuf,
    /// The file beside it in which R records its pid.
    pub r_pid: PathBuf,
    /// The folder that holds both, which folder errors name.
    pub folder: PathBuf,
    /// The in-process key: `library <canonical library>` or
    /// `default library of <canonical Rscript>`.
    pub key: String,
    /// The library as given, or `None` for R's default library.
    pub library: Option<PathBuf>,
}

/// Where the lock of the installs into the library `lib`, as given, lives,
/// or with `None`, that of the installs into R's default library of
/// `rscript`. A library holds its own lock, keyed by its canonical
/// folder, or by the folder as given when that does not resolve. R's
/// default library's lock is `<home>/.shinytauri/install-locks/<id>.lock`,
/// `<id>` being [`default_library_id`] of `rscript` with this process's
/// `PATH`, keyed by the Rscript that resolves to.
pub fn lock_place(home: &Path, lib: Option<&Path>, rscript: &OsStr) -> LockPlace {
    if let Some(lib) = lib {
        let canonical = fs::canonicalize(lib).unwrap_or_else(|_| lib.to_path_buf());
        return LockPlace {
            lock: lib.join(LIBRARY_LOCK),
            r_pid: lib.join(LIBRARY_R_PID),
            folder: lib.to_path_buf(),
            key: format!("library {}", canonical.display()),
            library: Some(lib.to_path_buf()),
        };
    }
    let path_var = std::env::var_os("PATH");
    let resolved = resolve_rscript(rscript, path_var.as_deref());
    let id = library_id(&resolved);
    let folder = home.join(".shinytauri").join("install-locks");
    LockPlace {
        lock: folder.join(format!("{id}.lock")),
        r_pid: folder.join(format!("{id}.r-pid")),
        folder,
        key: format!("default library of {}", resolved.display()),
        library: None,
    }
}

/// The name of the lock of R's default library of `rscript`: the first 16 hex characters of the SHA-256 of the Rscript's
/// canonical path. A bare command is first looked for in the folders of
/// `path_var`; one that is not found, or a path that does not resolve, is
/// hashed as given.
pub fn default_library_id(rscript: &OsStr, path_var: Option<&OsStr>) -> String {
    library_id(&resolve_rscript(rscript, path_var))
}

/// The first 16 hex characters of the SHA-256 of `rscript`'s path.
fn library_id(rscript: &Path) -> String {
    let digest = Sha256::digest(rscript.as_os_str().as_encoded_bytes());
    let mut id = hex(&digest);
    id.truncate(16);
    id
}

/// The Rscript `rscript` names, canonicalized. A bare command is first
/// looked for in `path_var`'s folders, as the first file of that name, and
/// on Windows also of that name with `.exe`. As given when
/// it does not resolve.
fn resolve_rscript(rscript: &OsStr, path_var: Option<&OsStr>) -> PathBuf {
    let given = Path::new(rscript);
    let mut parts = given.components();
    let bare = matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(_)), None)
    );
    let found = if bare {
        path_var.and_then(|path_var| find_on_path(rscript, path_var))
    } else {
        Some(given.to_path_buf())
    };
    found
        .and_then(|path| fs::canonicalize(path).ok())
        .unwrap_or_else(|| given.to_path_buf())
}

/// The first file named `name` in the folders of `path_var`; on Windows a
/// folder's `<name>.exe` comes after its `<name>`.
fn find_on_path(name: &OsStr, path_var: &OsStr) -> Option<PathBuf> {
    let mut names = vec![name.to_os_string()];
    if cfg!(windows) {
        let mut exe = name.to_os_string();
        exe.push(".exe");
        names.push(exe);
    }
    std::env::split_paths(path_var)
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|candidate| candidate.is_file())
}

/// Why [`take_lock`] did not take the lock, or [`wait_for_library`] did not
/// see the library free.
#[derive(Debug)]
pub enum TakeError {
    /// The cancel came while another install held the lock, or, for
    /// [`wait_for_library`], before the library was free.
    Stopped,
    /// The lock's folder could not be made, the lock could not be made
    /// there, or a lock that is not held could not be removed; the install
    /// ends with [`install_folder_error`]'s text.
    Folder(io::Error),
}

/// Takes the lock of `place` for this process (upstream's `takeInstallLock`, `a947dca:inst/electron/backends/dependency-checker.js:483-520`): makes
/// the lock's folder, then makes the lock, `{"pid":<this process>,"rPid":null}`,
/// only where there is none, and removes the `.r-pid` file an earlier
/// install's R left. A lock there that is not held ([`lock_is_held`]) is
/// removed, when it could not be read or still holds the text read, and the
/// take tries again at once. While one is held, `waiting` is called once,
/// and the lock is read again every `limits.poll` until `cancel` comes,
/// which ends the take with `Stopped`. The lock it gives is touched every
/// `limits.touch`.
pub async fn take_lock(
    place: &LockPlace,
    limits: &LockLimits,
    cancel: &Cancel,
    waiting: &mut (dyn FnMut() + Send),
) -> Result<InstallLock, TakeError> {
    fs::create_dir_all(&place.folder).map_err(TakeError::Folder)?;
    let own = std::process::id();
    let mut told = false;
    loop {
        match create_lock(&place.lock, own) {
            Ok(()) => {
                remove_quietly(&place.r_pid);
                return Ok(InstallLock::hold(place, own, limits.touch));
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(TakeError::Folder(err)),
        }
        let (read, held) = read_held(place, limits);
        if !held {
            remove_left_over_lock(&place.lock, &read).map_err(TakeError::Folder)?;
            continue;
        }
        if cancel.is_cancelled() {
            return Err(TakeError::Stopped);
        }
        if !told {
            told = true;
            waiting();
        }
        tokio::select! {
            () = tokio::time::sleep(limits.poll) => {}
            () = cancel.cancelled() => return Err(TakeError::Stopped),
        }
    }
}

/// Makes the lock at `path`, naming `own` and no R, only where there is
/// none. A lock that is made but cannot be written goes again.
fn create_lock(path: &Path, own: u32) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    let written = file.write_all(lock_text(own, None).as_bytes());
    if written.is_err() {
        drop(file);
        let _ = fs::remove_file(path);
    }
    written
}

/// Reads the lock of `place`, and the pid in the `.r-pid` file beside it,
/// and says whether the lock is held. A lock that cannot be read costs
/// a DEBUG line that says how it counts.
fn read_held(place: &LockPlace, limits: &LockLimits) -> (LockRead, bool) {
    let (read, unreadable) = read_lock(&place.lock);
    let r_pid_file = fs::read_to_string(&place.r_pid)
        .ok()
        .and_then(|text| read_r_pid(&text));
    let own = std::process::id();
    let held = lock_is_held(&read, r_pid_file, own, &process_running, limits);
    if let Some(err) = unreadable {
        let counts = if held {
            "it is fresh, so it counts as held"
        } else {
            "counting it as no lock"
        };
        debug::log(
            Level::Debug,
            &format!(
                "Could not read the install lock {} ({:?}); {counts}",
                place.lock.display(),
                err.kind()
            ),
        );
    }
    (read, held)
}

/// Reads the lock at `path` as upstream's `readLock` does
/// (`a947dca:inst/electron/backends/dependency-checker.js:445-458`): its
/// modified time, then its text, decoded lossily; with the error that made
/// it unreadable, if one did.
fn read_lock(path: &Path) -> (LockRead, Option<io::Error>) {
    let modified = match fs::metadata(path).and_then(|meta| meta.modified()) {
        Ok(modified) => modified,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return (LockRead::Missing, None),
        Err(err) => return (LockRead::Unreadable { age: None }, Some(err)),
    };
    let age = modified.elapsed().unwrap_or(Duration::ZERO);
    match fs::read(path) {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            (LockRead::Text { age, text }, None)
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => (LockRead::Missing, None),
        Err(err) => (LockRead::Unreadable { age: Some(age) }, Some(err)),
    }
}

/// Removes the lock at `path` that `read` found not held, when it could not
/// be read or still holds the text read, so never a new lock another
/// process has just taken. A lock already gone counts as removed.
fn remove_left_over_lock(path: &Path, read: &LockRead) -> io::Result<()> {
    let still_there = match read {
        LockRead::Missing => false,
        LockRead::Unreadable { .. } => true,
        LockRead::Text { text, .. } => read_text(path).as_ref() == Some(text),
    };
    if !still_there {
        return Ok(());
    }
    debug::log(
        Level::Debug,
        &format!("Removing a left-over install lock: {}", path.display()),
    );
    match fs::remove_file(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        removed => removed,
    }
}

/// The text of the file `path`, decoded lossily, or `None` when it cannot
/// be read.
fn read_text(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Removes the file `path`. One that is not there counts as removed; any
/// other error costs a DEBUG line.
fn remove_quietly(path: &Path) {
    if let Err(err) = fs::remove_file(path)
        && err.kind() != io::ErrorKind::NotFound
    {
        debug::log(
            Level::Debug,
            &format!("Could not remove {}: {err}", path.display()),
        );
    }
}

/// The queue of this app process's installs into each library, by the
/// in-process key ([`LockPlace::key`]). An entry only the map holds has no
/// install in it or waiting for it, so [`queue_entry`] lets it go.
static QUEUES: Mutex<BTreeMap<String, Arc<tokio::sync::Mutex<()>>>> = Mutex::new(BTreeMap::new());

/// The queue of the installs into the library whose in-process key is `key`
/// ([`LockPlace::key`]): this app process's installs into one library
/// hold it one after the other, in the order they asked, as upstream's
/// `libraryInstalls` chains them
/// (`a947dca:inst/electron/backends/dependency-checker.js:339-341`,
/// `:630-644`). It is the same for every backend of the process, so a
/// suite's picks share it.
pub fn queue_entry(key: &str) -> Arc<tokio::sync::Mutex<()>> {
    let mut queues = lock(&QUEUES);
    queues.retain(|_, entry| Arc::strong_count(entry) > 1);
    Arc::clone(queues.entry(key.to_owned()).or_default())
}

/// Waits until no install runs into the library of `place` (upstream's `waitForInstall`, `a947dca:inst/electron/backends/dependency-checker.js:579-593`): none of
/// this app process, by the library's queue ([`queue_entry`]), which it
/// waits on raced against `cancel`, and none of another, by the lock file
/// ([`lock_is_held`]), which it reads again every `limits.poll` while it is
/// held. `waiting` is called once, whichever it waits on.
/// Gives whether it waited, or `Stopped` once `cancel` comes; it takes
/// nothing, so it never gives `Folder`.
pub async fn wait_for_library(
    place: &LockPlace,
    limits: &LockLimits,
    cancel: &Cancel,
    waiting: &mut (dyn FnMut() + Send),
) -> Result<bool, TakeError> {
    let queue = queue_entry(&place.key);
    let mut waited = false;
    loop {
        if cancel.is_cancelled() {
            return Err(TakeError::Stopped);
        }
        let queued = queue.try_lock().is_err();
        if !queued && !read_held(place, limits).1 {
            return Ok(waited);
        }
        if !waited {
            waited = true;
            waiting();
        }
        let turn = async {
            if queued {
                drop(queue.lock().await);
            } else {
                tokio::time::sleep(limits.poll).await;
            }
        };
        tokio::select! {
            () = turn => {}
            () = cancel.cancelled() => return Err(TakeError::Stopped),
        }
    }
}

/// How many [`InstallLock`]s this process holds now.
static LOCKS_HELD: AtomicUsize = AtomicUsize::new(0);

/// Whether an R package install runs in this process: it holds at least
/// one library's [`InstallLock`]. A quit stops such an
/// install, so the quit question names it.
pub fn installs_running() -> bool {
    LOCKS_HELD.load(Ordering::SeqCst) > 0
}

/// The lock of a library, held by this process while an install runs into it.
/// A task touches it every `LockLimits.touch` while it is still this
/// process's, and ends with it. Dropping it releases it: the `.r-pid` file and
/// the lock go while the lock still names this process, but stay while the R
/// last given to [`InstallLock::set_r_pid`] still runs, so a lock dropped with
/// R still installing, as when the install's future is dropped, never frees
/// the library early; the rule for a running `rPid` then holds the library
/// until that R ends.
#[derive(Debug)]
pub struct InstallLock {
    file: Arc<LockFile>,
    touch: AbortHandle,
}

/// The lock file an [`InstallLock`] holds, which its touch task shares.
#[derive(Debug)]
struct LockFile {
    lock: PathBuf,
    r_pid: PathBuf,
    /// This process's pid.
    own: u32,
    /// Taken for every read or change of the lock, so a touch never comes
    /// between the release's read and its removal.
    state: Mutex<LockState>,
}

/// What has become of a held lock.
#[derive(Debug, Default)]
struct LockState {
    /// Another install has taken it: it is never touched, rewritten or
    /// removed again.
    lost: bool,
    /// The [`InstallLock`] has been dropped.
    released: bool,
    /// The R pid last given to [`InstallLock::set_r_pid`].
    r_pid: Option<u32>,
}

impl InstallLock {
    /// The lock this process, `own`, has just made at `place`, touched
    /// every `touch` from now on.
    fn hold(place: &LockPlace, own: u32, touch: Duration) -> InstallLock {
        let file = Arc::new(LockFile {
            lock: place.lock.clone(),
            r_pid: place.r_pid.clone(),
            own,
            state: Mutex::default(),
        });
        let touch = tokio::spawn(keep_touching(Arc::clone(&file), touch)).abort_handle();
        LOCKS_HELD.fetch_add(1, Ordering::SeqCst);
        InstallLock { file, touch }
    }

    /// Names R's `pid` in the lock, `{"pid":<this process>,"rPid":<pid>}`,
    /// while the lock is still this process's; a lock another install
    /// has taken is left as it is. A write that fails costs a WARN. The
    /// release counts `pid` either way.
    pub fn set_r_pid(&self, pid: u32) {
        let file = &self.file;
        let mut state = lock(&file.state);
        state.r_pid = Some(pid);
        if !file.still_ours(&mut state) {
            return;
        }
        if let Err(err) = fs::write(&file.lock, lock_text(file.own, Some(pid))) {
            debug::log(
                Level::Warn,
                &format!(
                    "Could not update the install lock {}: {err}",
                    file.lock.display()
                ),
            );
        }
    }

    /// Whether the lock is still this process's (upstream's `ownsLock`, `a947dca:inst/electron/backends/dependency-checker.js:535-551`). A
    /// lock that is gone, that does not parse, or that names another process
    /// has been taken by another install: the first time, a WARN says so,
    /// and from then on it is never this process's again. A read that fails
    /// any other way, as while another program has the file open on
    /// Windows, says nothing either way, so the lock still counts.
    pub fn still_ours(&self) -> bool {
        let mut state = lock(&self.file.state);
        self.file.still_ours(&mut state)
    }
}

impl Drop for InstallLock {
    fn drop(&mut self) {
        LOCKS_HELD.fetch_sub(1, Ordering::SeqCst);
        self.touch.abort();
        let file = &self.file;
        let mut state = lock(&file.state);
        state.released = true;
        let r_runs = state
            .r_pid
            .is_some_and(|pid| process_running(i64::from(pid)));
        if state.lost || r_runs || !file.names_this_process() {
            return;
        }
        remove_quietly(&file.r_pid);
        remove_quietly(&file.lock);
    }
}

impl LockFile {
    /// [`InstallLock::still_ours`], with the state taken.
    fn still_ours(&self, state: &mut LockState) -> bool {
        if state.lost {
            return false;
        }
        if self.owned() {
            return true;
        }
        state.lost = true;
        debug::log(
            Level::Warn,
            &format!(
                "Lost the install lock {} to another install; leaving it alone",
                self.lock.display()
            ),
        );
        false
    }

    /// Whether a read of the lock leaves it this process's: it names this
    /// process, or the read failed other than with `NotFound` or
    /// `NotADirectory`, which costs a DEBUG line.
    fn owned(&self) -> bool {
        match fs::read(&self.lock) {
            Ok(bytes) => self.names(&bytes),
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                false
            }
            Err(err) => {
                debug::log(
                    Level::Debug,
                    &format!(
                        "Could not read the install lock {}: {err}",
                        self.lock.display()
                    ),
                );
                true
            }
        }
    }

    /// Whether the lock can be read and names this process.
    fn names_this_process(&self) -> bool {
        fs::read(&self.lock).is_ok_and(|bytes| self.names(&bytes))
    }

    /// Whether the lock's text `bytes` names this process.
    fn names(&self, bytes: &[u8]) -> bool {
        lock_pid(&String::from_utf8_lossy(bytes)) == Some(i64::from(self.own))
    }

    /// Touches the lock, through a handle opened for writing, while it is
    /// still this process's and not released; says whether to touch it
    /// again. A touch that fails costs a DEBUG line.
    fn touch(&self) -> bool {
        let mut state = lock(&self.state);
        if state.released || !self.still_ours(&mut state) {
            return false;
        }
        let touched = OpenOptions::new()
            .write(true)
            .open(&self.lock)
            .and_then(|file| file.set_modified(SystemTime::now()));
        if let Err(err) = touched {
            debug::log(
                Level::Debug,
                &format!(
                    "Could not touch the install lock {}: {err}",
                    self.lock.display()
                ),
            );
        }
        true
    }
}

/// Touches `file`'s lock every `every` until it is released or lost, to
/// show other app processes that this one still runs.
async fn keep_touching(file: Arc<LockFile>, every: Duration) {
    loop {
        tokio::time::sleep(every).await;
        if !file.touch() {
            return;
        }
    }
}

/// The app pid in an install folder's name, when the whole name is
/// `shinytauri-install-<digits>-<6 ASCII letters or digits>`
/// (`^shinytauri-install-(\d+)-[A-Za-z0-9]{6}$`, matched by hand). A pid too
/// large for a `u64` gives `None`.
pub fn install_folder_pid(name: &str) -> Option<u64> {
    let (digits, random) = name.strip_prefix(FOLDER_PREFIX)?.split_once('-')?;
    let pid = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
    let random = random.len() == 6 && random.bytes().all(|b| b.is_ascii_alphanumeric());
    if pid && random {
        digits.parse().ok()
    } else {
        None
    }
}

/// Removes the install folders that earlier runs left in `temp`, as when
/// the app quit during an install (upstream's `removeLeftOverCode`, `a947dca:inst/electron/backends/dependency-checker.js:749-781`): each
/// entry whose name [`install_folder_pid`] matches, whose pid is not a
/// running process, and that is a real folder, on Unix this user's, last
/// modified at least `limits.sweep_age` ago. A link or a file is left
/// alone, since another user can put one in a shared `temp`. Any error
/// only costs a DEBUG line.
pub fn sweep_install_folders(temp: &Path, limits: &LockLimits) {
    let not_listed = |err: io::Error| {
        debug::log(
            Level::Debug,
            &format!("Could not look for left-over install code: {err}"),
        );
    };
    let entries = match fs::read_dir(temp) {
        Ok(entries) => entries,
        Err(err) => return not_listed(err),
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(err) => return not_listed(err),
        };
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(install_folder_pid) else {
            continue;
        };
        if i64::try_from(pid).is_ok_and(process_running) {
            continue;
        }
        let path = entry.path();
        if let Err(err) = remove_left_over(&path, limits) {
            debug::log(
                Level::Debug,
                &format!(
                    "Could not remove left-over install code {}: {err}",
                    path.display()
                ),
            );
        }
    }
}

/// Removes the `00LOCK-*` entries an earlier install left in `library`, as a quit while R installed does: while one is there, R refuses
/// to install its package. Only in a library strictly below
/// `<home>/.shinytauri/libraries`, the `app-local` and suite libraries,
/// which only shinytauri installs into; the two are compared canonical,
/// and when either does not resolve, nothing is removed. The caller holds
/// the library's queue entry and lock. A folder goes with all it
/// holds, and a link as a link, never followed. Each removal, and each
/// failure, costs a DEBUG line.
pub fn remove_leftover_r_locks(library: &Path, home: &Path) {
    let libraries = home.join(".shinytauri").join("libraries");
    let below = match (fs::canonicalize(library), fs::canonicalize(libraries)) {
        (Ok(library), Ok(libraries)) => library != libraries && library.starts_with(&libraries),
        _ => false,
    };
    if !below {
        return;
    }
    let not_listed = |err: io::Error| {
        debug::log(
            Level::Debug,
            &format!(
                "Could not look for lock folders in {}: {err}",
                library.display()
            ),
        );
    };
    let entries = match fs::read_dir(library) {
        Ok(entries) => entries,
        Err(err) => return not_listed(err),
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(err) => return not_listed(err),
        };
        let name = entry.file_name();
        let r_lock = name
            .as_encoded_bytes()
            .starts_with(R_LOCK_PREFIX.as_bytes());
        if !r_lock {
            continue;
        }
        let path = entry.path();
        let message = match remove_entry(&path) {
            Ok(()) => format!(
                "Removed the lock folder {} that an earlier install left",
                path.display()
            ),
            Err(err) => format!(
                "Could not remove the lock folder {} that an earlier install left: {err}",
                path.display()
            ),
        };
        debug::log(Level::Debug, &message);
    }
}

/// Removes `path`: a folder with all it holds, or a file or a link, which
/// is never followed (as `download.rs`'s `remove_once`).
fn remove_entry(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path)?.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

/// Removes `path` when it is a real folder, on Unix this user's, last
/// modified at least `limits.sweep_age` ago; leaves anything else.
fn remove_left_over(path: &Path, limits: &LockLimits) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() || !owned_by_this_user(&meta) {
        return Ok(());
    }
    let age = meta.modified()?.elapsed().unwrap_or(Duration::ZERO);
    if age < limits.sweep_age {
        return Ok(());
    }
    fs::remove_dir_all(path)
}

/// Whether this process's effective user owns the entry `meta` describes.
#[cfg(unix)]
fn owned_by_this_user(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: geteuid only reads this process's user id.
    meta.uid() == unsafe { libc::geteuid() }
}

/// Every entry counts as this user's outside Unix: on Windows a user's
/// temporary folder is by default in their own profile
/// (`%LOCALAPPDATA%\Temp`).
#[cfg(not(unix))]
fn owned_by_this_user(_meta: &fs::Metadata) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `shinytauri-install-<app pid>-` and tempfile's 6 random
    /// characters, private, with numbered private code files, and gone once
    /// closed.
    #[test]
    fn an_install_folder_is_private_and_numbered() {
        let temp = tempfile::tempdir().expect("a temporary folder");
        let mut folder = InstallFolder::new(temp.path()).expect("an install folder");
        let dir = folder.path().to_path_buf();
        assert_eq!(dir.parent(), Some(temp.path()));
        let name = dir.file_name().and_then(|name| name.to_str());
        let name = name.expect("a name in Unicode");
        let prefix = format!("shinytauri-install-{}-", std::process::id());
        let random = name.strip_prefix(&prefix);
        let random = random.unwrap_or_else(|| panic!("{name} does not start {prefix}"));
        assert_eq!(random.len(), 6, "{name}");
        assert!(random.chars().all(|c| c.is_ascii_alphanumeric()), "{name}");

        let first = folder.write_code("a <- 1").expect("the first code file");
        let second = folder.write_code("b <- 2").expect("the second code file");
        assert_eq!(first, dir.join("install-0.R"));
        assert_eq!(second, dir.join("install-1.R"));
        assert_eq!(fs::read_to_string(&first).ok().as_deref(), Some("a <- 1\n"));
        assert_eq!(
            fs::read_to_string(&second).ok().as_deref(),
            Some("b <- 2\n")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &Path| fs::metadata(path).expect("its mode").permissions().mode();
            assert_eq!(mode(&dir) & 0o777, 0o700);
            for file in [&first, &second] {
                assert_eq!(mode(file) & 0o777, 0o600, "{}", file.display());
            }
        }

        folder.close();
        assert!(!dir.exists());
    }

    /// The WARN, pinned by value.
    #[test]
    fn the_group_wait_warning() {
        assert_eq!(
            GROUP_WAIT_WARNING,
            "A process R started was still running 5 seconds after the install time limit, so the install ended without waiting for it."
        );
    }

    /// Lock folders go only in a library strictly below
    /// `<home>/.shinytauri/libraries`: not in that folder itself, not in one
    /// whose name only begins the same, and not while that folder does not
    /// exist.
    #[test]
    fn lock_folders_go_only_below_the_wrappers_libraries() {
        let tmp = tempfile::tempdir().expect("a temporary folder");
        let home = tmp.path().join("home");
        let wrapper = home.join(".shinytauri");
        let with_lock_folder = |lib: &Path| {
            let folder = lib.join("00LOCK-x");
            fs::create_dir_all(&folder).expect("a lock folder");
            folder
        };

        let custom = with_lock_folder(&tmp.path().join("custom"));
        remove_leftover_r_locks(&tmp.path().join("custom"), &home);
        assert!(custom.is_dir(), "no libraries folder");

        let libraries = wrapper.join("libraries");
        let itself = with_lock_folder(&libraries);
        let beside = with_lock_folder(&wrapper.join("libraries-old").join("app"));
        let below = with_lock_folder(&libraries.join("app"));
        remove_leftover_r_locks(&libraries, &home);
        remove_leftover_r_locks(&wrapper.join("libraries-old").join("app"), &home);
        assert!(itself.is_dir() && beside.is_dir());
        assert!(below.is_dir());
        remove_leftover_r_locks(&libraries.join("app"), &home);
        assert!(!below.exists());
        assert!(itself.is_dir() && beside.is_dir());
    }

    /// The pid of a child this test started and waited for, so of a process
    /// that has ended. The child is the test binary itself, asked
    /// to list no tests, which runs on every system.
    fn ended_pid() -> u32 {
        let exe = std::env::current_exe().expect("the test binary");
        let mut child = std::process::Command::new(exe)
            .args(["--list", "--exact", "no-such-test"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("a child");
        let pid = child.id();
        child.wait().expect("the child's end");
        pid
    }

    /// A stand-in for [`process_running`].
    type Running = Box<dyn Fn(i64) -> bool>;

    /// A `running` that says yes only to `pids`.
    fn only(pids: &'static [i64]) -> Running {
        Box::new(move |pid| pids.contains(&pid))
    }

    /// A `running` that says yes to every pid.
    fn all() -> Running {
        Box::new(|_| true)
    }

    /// The rules table, with this process's pid 7 and the default limits.
    #[test]
    fn lock_rules() {
        let limits = LockLimits::default();
        let secs = Duration::from_secs;
        let mins = |n: u64| secs(n * 60);
        let text = |age: Duration, text: &str| LockRead::Text {
            age,
            text: text.to_string(),
        };
        let unreadable = |age: Option<Duration>| LockRead::Unreadable { age };
        let none = || only(&[]);
        let p8 = r#"{"pid":8,"rPid":null}"#;
        let p8_r9 = r#"{"pid":8,"rPid":9}"#;
        let p7 = r#"{"pid":7,"rPid":null}"#;
        let p7_r9 = r#"{"pid":7,"rPid":9}"#;
        let p0 = r#"{"pid":0,"rPid":-1}"#;
        let rows: Vec<(LockRead, Option<i64>, Running, bool)> = vec![
            (LockRead::Missing, None, all(), false),
            (unreadable(Some(secs(59))), None, none(), true),
            (unreadable(Some(secs(61))), None, none(), false),
            (unreadable(None), None, all(), false),
            (text(secs(59), p8), None, only(&[8]), true),
            (text(secs(61), p8), None, only(&[8]), false),
            (text(mins(31) + secs(1), p8_r9), None, only(&[8, 9]), false),
            (text(secs(9), "nonsense"), None, all(), true),
            (text(secs(11), "nonsense"), None, all(), false),
            (text(secs(5), p7), None, only(&[7]), false),
            (text(mins(30), p7_r9), None, only(&[9]), true),
            (text(mins(20), p8), Some(9), only(&[9]), true),
            (text(secs(5), p0), Some(0), all(), false),
            (text(secs(5), p8_r9), None, none(), false),
        ];
        for (read, r_pid_file, running, held) in rows {
            assert_eq!(
                lock_is_held(&read, r_pid_file, 7, &*running, &limits),
                held,
                "{read:?} with .r-pid {r_pid_file:?}"
            );
        }
    }

    /// `JSON.stringify`'s form, and its `pid` read back.
    #[test]
    fn lock_texts() {
        assert_eq!(lock_text(7, None), r#"{"pid":7,"rPid":null}"#);
        assert_eq!(lock_text(7, Some(9)), r#"{"pid":7,"rPid":9}"#);
        assert_eq!(lock_pid(&lock_text(7, Some(9))), Some(7));
        assert_eq!(lock_pid(r#"{"rPid":9}"#), None);
        assert_eq!(lock_pid("garbage"), None);
    }

    /// The default intervals.
    #[test]
    fn lock_limits_default() {
        let limits = LockLimits::default();
        assert_eq!(limits.fresh, Duration::from_secs(60));
        assert_eq!(limits.max_age, Duration::from_secs(31 * 60));
        assert_eq!(limits.max_age, R_INSTALL_LIMIT + Duration::from_secs(60));
        assert_eq!(limits.unparsed, Duration::from_secs(10));
        assert_eq!(limits.poll, Duration::from_secs(1));
        assert_eq!(limits.touch, Duration::from_secs(15));
        assert_eq!(limits.group_wait, Duration::from_secs(5));
        assert_eq!(limits.sweep_age, Duration::from_secs(60 * 60));
    }

    /// The `.r-pid` file as R's `writeLines()` writes it, trimmed as
    /// upstream's `readPid`.
    #[test]
    fn r_pid_texts() {
        assert_eq!(read_r_pid("4242\n"), Some(4242));
        assert_eq!(read_r_pid(" 4242 \r\n"), Some(4242));
        assert_eq!(read_r_pid(""), None);
        assert_eq!(read_r_pid("abc"), None);
    }

    /// The real check.
    #[test]
    fn process_running_rows() {
        assert!(process_running(i64::from(std::process::id())));
        for pid in [0, -1, i64::from(u32::MAX)] {
            assert!(!process_running(pid), "{pid}");
        }
        let ended = ended_pid();
        assert!(!process_running(i64::from(ended)), "{ended}");
    }

    /// In a chosen library, beside it; for R's default library, under
    /// the home, named after the resolved Rscript.
    #[test]
    fn lock_places() {
        let rscript = OsStr::new("Rscript");
        let given = Path::new("/l");
        let place = lock_place(Path::new("/h"), Some(given), rscript);
        assert_eq!(
            place,
            LockPlace {
                lock: given.join(".shinytauri-install.lock"),
                r_pid: given.join(".shinytauri-install.r-pid"),
                folder: given.to_path_buf(),
                key: format!("library {}", given.display()),
                library: Some(given.to_path_buf()),
            }
        );

        let temp = tempfile::tempdir().expect("a temporary folder");
        let lib = temp.path().join("lib");
        fs::create_dir(&lib).expect("a library");
        let canonical = fs::canonicalize(&lib).expect("the library's real path");
        let place = lock_place(Path::new("/h"), Some(&lib), rscript);
        assert_eq!(place.lock, lib.join(".shinytauri-install.lock"));
        assert_eq!(place.folder, lib);
        assert_eq!(place.key, format!("library {}", canonical.display()));
        assert_eq!(place.library, Some(lib.clone()));

        let file = temp.path().join("Rscript");
        fs::write(&file, "").expect("an Rscript");
        let home = temp.path().join("home");
        let id = default_library_id(file.as_os_str(), None);
        let locks = home.join(".shinytauri").join("install-locks");
        let canonical = fs::canonicalize(&file).expect("the Rscript's real path");
        assert_eq!(
            lock_place(&home, None, file.as_os_str()),
            LockPlace {
                lock: locks.join(format!("{id}.lock")),
                r_pid: locks.join(format!("{id}.r-pid")),
                folder: locks,
                key: format!("default library of {}", canonical.display()),
                library: None,
            }
        );
    }

    /// The first 16 hex characters of the SHA-256 of the
    /// resolved Rscript's path.
    #[test]
    fn default_library_ids() {
        use sha2::{Digest, Sha256};

        let temp = tempfile::tempdir().expect("a temporary folder");
        let name = if cfg!(windows) {
            "Rscript.exe"
        } else {
            "Rscript"
        };
        let empty = temp.path().join("empty");
        let a = temp.path().join("a");
        let b = temp.path().join("b");
        for dir in [&empty, &a, &b] {
            fs::create_dir(dir).expect("a folder");
        }
        for dir in [&a, &b] {
            fs::write(dir.join(name), "").expect("an Rscript");
        }

        let id_a = default_library_id(a.join(name).as_os_str(), None);
        assert_eq!(id_a.len(), 16, "{id_a}");
        assert!(
            id_a.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')),
            "{id_a}"
        );
        let canonical = fs::canonicalize(a.join(name)).expect("the real path");
        let digest = Sha256::digest(canonical.as_os_str().as_encoded_bytes());
        assert_eq!(id_a, crate::download::hex(&digest)[..16]);
        assert_ne!(id_a, default_library_id(b.join(name).as_os_str(), None));

        let path_var = std::env::join_paths([&empty, &a, &b]).expect("a PATH");
        let bare = OsStr::new("Rscript");
        assert_eq!(default_library_id(bare, Some(&path_var)), id_a);

        // `printf Rscript | shasum -a 256`
        let own = "f6743b54c63a778c";
        let nowhere = std::env::join_paths([&empty]).expect("a PATH");
        assert_eq!(default_library_id(bare, Some(&nowhere)), own);
        assert_eq!(default_library_id(bare, None), own);
    }

    /// The match, `^shinytauri-install-(\d+)-[A-Za-z0-9]{6}$`, by hand.
    #[test]
    fn install_folder_names() {
        assert_eq!(install_folder_pid("shinytauri-install-12-abcDE9"), Some(12));
        for name in [
            "shinytauri-install-12-abc",
            "shinytauri-install-x-abcdef",
            "shinytauri-install-12-abcdef.bak",
            "shinytauri-install--abcdef",
        ] {
            assert_eq!(install_folder_pid(name), None, "{name}");
        }
    }

    /// Only an old folder of an ended process goes; a file or a link with a
    /// matching name stays, and so does what the link points to.
    #[test]
    fn the_sweep_removes_old_folders_of_ended_processes() {
        let temp = tempfile::tempdir().expect("a temporary folder");
        let ended = ended_pid();
        let own = std::process::id();
        let gone = temp
            .path()
            .join(format!("shinytauri-install-{ended}-aaaaaa"));
        let mine = temp.path().join(format!("shinytauri-install-{own}-bbbbbb"));
        let others = [
            "shinytauri-install-12-abc",
            "shinytauri-install-x-abcdef",
            "shinytauri-install-12-abcdef.bak",
        ]
        .map(|name| temp.path().join(name));
        for dir in [&gone, &mine].into_iter().chain(&others) {
            fs::create_dir(dir).expect("a folder");
            fs::write(dir.join("install-0.R"), "x").expect("a code file");
        }
        let file = temp
            .path()
            .join(format!("shinytauri-install-{ended}-dddddd"));
        fs::write(&file, "x").expect("a file");
        let outside = tempfile::tempdir().expect("an outside folder");
        let kept = outside.path().join("kept.txt");
        fs::write(&kept, "x").expect("a file outside");
        #[cfg(unix)]
        let link = {
            let link = temp
                .path()
                .join(format!("shinytauri-install-{ended}-cccccc"));
            std::os::unix::fs::symlink(outside.path(), &link).expect("a link");
            link
        };

        let hour = LockLimits::default();
        sweep_install_folders(temp.path(), &hour);
        for path in [&gone, &mine, &file].into_iter().chain(&others) {
            assert!(path.exists(), "{}", path.display());
        }

        let now = LockLimits {
            sweep_age: Duration::ZERO,
            ..LockLimits::default()
        };
        sweep_install_folders(temp.path(), &now);
        assert!(!gone.exists(), "{}", gone.display());
        for path in [&mine, &file].into_iter().chain(&others) {
            assert!(path.exists(), "{}", path.display());
        }
        #[cfg(unix)]
        {
            let link_meta = fs::symlink_metadata(&link).expect("the link");
            assert!(link_meta.file_type().is_symlink());
        }
        assert!(outside.path().is_dir());
        assert!(kept.is_file());
    }

    /// An install sweeps its temporary folder, here with `sweep_age` 0
    /// and an R that cannot start.
    #[tokio::test]
    async fn an_install_sweeps_its_temporary_folder() {
        let temp = tempfile::tempdir().expect("a temporary folder");
        let left = temp
            .path()
            .join(format!("shinytauri-install-{}-aaaaaa", ended_pid()));
        fs::create_dir(&left).expect("a left-over folder");
        let request = InstallRequest {
            r: ChildSpec::new(temp.path().join("no-such-Rscript")),
            packages: vec!["a".to_string()],
            lib: None,
            repos: Vec::new(),
            home: temp.path().join("home"),
            temp: temp.path().to_path_buf(),
            limit: Duration::from_secs(5),
            lock: LockLimits {
                sweep_age: Duration::ZERO,
                ..LockLimits::default()
            },
        };
        let installed = install_packages(request, Cancel::never(), |_| true).await;
        assert!(
            matches!(installed, Err(InstallError::Failed(_))),
            "{installed:?}"
        );
        assert!(!left.exists(), "{}", left.display());
    }
}
