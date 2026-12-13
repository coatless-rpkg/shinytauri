//! The install lock of a library, and what the installer's time limit and
//! environment leave, run against the fake `Rscript` through
//! [`install_packages`], as upstream's lock tests call `installR()`
//! (`a947dca:tests/js/dependency-checker.test.js:1119-1669`). A running pid
//! comes from a stand-in the test starts, an ended one from a child it started
//! and waited for.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde_json::{Value, json};
use shinytauri_wrapper::debug::watch_log;
use shinytauri_wrapper::process::{
    Cancel, CancelHandle, ChildSpec, ToolEnd, cancel_pair, run_tool,
};
use shinytauri_wrapper::r_install::{
    InstallError, InstallEvent, InstallRequest, LockLimits, LockPlace, install_packages,
    installs_running, lock_place, lock_text, queue_entry, take_lock,
};
use shinytauri_wrapper::r_launch::missing_packages_code;
use tempfile::TempDir;
use tokio::task::JoinHandle;
use tokio::time::timeout;

use common::backend::{ONE_AT_A_TIME, ends};
use common::{Release, StandIn, ended_pid, fake_r, log_lines, wait_until};

/// How long a test waits for an install, a gate or a file.
const LIMIT: Duration = Duration::from_secs(30);

/// How long each package's R may run.
const INSTALL_LIMIT: Duration = Duration::from_secs(60);

/// How long a test watches an install wait before it ends the wait.
const WATCH: Duration = Duration::from_millis(300);

/// The variable with which R runs `R CMD INSTALL` outside R's process group.
const ELAPSED_TIMEOUT: &str = "_R_INSTALL_PACKAGES_ELAPSED_TIMEOUT_";

/// A test's temporary folder, which is also the install's temporary folder:
/// the fake `Rscript` in `bin/` with its settings and log, a library `lib/`
/// and the wrapper home `home/`.
struct Fixture {
    tmp: TempDir,
    bin: PathBuf,
    rscript: PathBuf,
    lib: PathBuf,
    home: PathBuf,
}

impl Fixture {
    /// A fake with these settings and an empty library.
    fn new(settings: Value) -> Fixture {
        let tmp = tempfile::tempdir().expect("a temporary folder");
        let bin = tmp.path().join("bin");
        fs::create_dir(&bin).expect("the fake's folder");
        let rscript = fake_r(&bin, settings);
        let lib = tmp.path().join("lib");
        fs::create_dir(&lib).expect("a library");
        let home = tmp.path().join("home");
        Fixture {
            tmp,
            bin,
            rscript,
            lib,
            home,
        }
    }

    /// An install of `packages` into `lib`, or R's default library, with
    /// these lock limits.
    fn request(&self, packages: &[&str], lib: Option<&Path>, lock: LockLimits) -> InstallRequest {
        InstallRequest {
            r: ChildSpec::new(&self.rscript),
            packages: packages.iter().map(|name| (*name).to_owned()).collect(),
            lib: lib.map(Path::to_path_buf),
            repos: Vec::new(),
            home: self.home.clone(),
            temp: self.tmp.path().to_path_buf(),
            limit: INSTALL_LIMIT,
            lock,
        }
    }

    /// An install of `packages` into the library.
    fn lib_request(&self, packages: &[&str], lock: LockLimits) -> InstallRequest {
        self.request(packages, Some(&self.lib), lock)
    }

    /// Where the lock of the installs into `lib`, or R's default library,
    /// lives.
    fn place(&self, lib: Option<&Path>) -> LockPlace {
        lock_place(&self.home, lib, self.rscript.as_os_str())
    }

    /// Where the library's lock lives.
    fn lib_place(&self) -> LockPlace {
        self.place(Some(&self.lib))
    }

    /// A guard that releases the fake's gates on `packages`.
    fn release(&self, packages: &[&str]) -> Release {
        Release::new(&self.bin, packages)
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

    /// The fields of each `installer` line the fake logged.
    fn installer_fields(&self) -> Vec<Value> {
        self.log()
            .iter()
            .filter_map(|line| line.strip_prefix("installer "))
            .map(|fields| serde_json::from_str(fields).expect("the installer line as JSON"))
            .collect()
    }

    /// The package of each `installer` line.
    fn installers(&self) -> Vec<String> {
        self.installer_fields()
            .iter()
            .map(|fields| fields["package"].as_str().expect("a package").to_owned())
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
}

/// The default lock limits, but looking at a held lock every 20 ms.
fn quick() -> LockLimits {
    LockLimits {
        poll: Duration::from_millis(20),
        ..LockLimits::default()
    }
}

/// [`quick`], touching the lock every 100 ms.
fn touching() -> LockLimits {
    LockLimits {
        touch: Duration::from_millis(100),
        ..quick()
    }
}

fn own() -> u32 {
    std::process::id()
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()))
}

/// Writes a lock as another app process writes it, and gives its text.
fn write_lock(path: &Path, pid: u32, r_pid: Option<u32>) -> String {
    let text = lock_text(pid, r_pid);
    fs::write(path, &text).expect("write the lock");
    text
}

fn installing(package: &str, index: usize, total: usize) -> InstallEvent {
    InstallEvent::Installing {
        package: package.to_owned(),
        index,
        total,
    }
}

/// The WARN of a lost lock.
fn lost_warning(place: &LockPlace) -> String {
    format!(
        "WARN Lost the install lock {} to another install; leaving it alone",
        place.lock.display()
    )
}

/// An install running in a task of its own, its events recorded.
struct Running {
    task: JoinHandle<Result<(), InstallError>>,
    events: Arc<Mutex<Vec<InstallEvent>>>,
    cancel: CancelHandle,
}

impl Running {
    fn start(request: InstallRequest) -> Running {
        let (cancel, stop) = cancel_pair();
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&events);
        let task = tokio::spawn(install_packages(request, stop, move |event| {
            seen.lock().expect("the events").push(event);
            true
        }));
        Running {
            task,
            events,
            cancel,
        }
    }

    fn waits(&self) -> usize {
        let events = self.events.lock().expect("the events");
        events
            .iter()
            .filter(|event| **event == InstallEvent::Waiting)
            .count()
    }

    /// Waits until the install has said it waits.
    async fn waited(&self) {
        let waited = wait_until(|| self.waits() > 0, LIMIT).await;
        assert!(waited, "no Waiting event");
    }

    /// Asserts that the install still waits after [`WATCH`] and has run no
    /// installer.
    async fn still_waits(&self, fx: &Fixture) {
        tokio::time::sleep(WATCH).await;
        assert!(!self.task.is_finished(), "the install did not wait");
        assert_eq!(fx.installers(), Vec::<String>::new());
        assert_eq!(self.waits(), 1);
    }

    /// The install's result and its events.
    async fn result(self) -> (Result<(), InstallError>, Vec<InstallEvent>) {
        let Running { task, events, .. } = self;
        let ended = timeout(LIMIT, task)
            .await
            .expect("the install ends in time");
        let result = ended.expect("the install task");
        let events = events.lock().expect("the events").clone();
        (result, events)
    }
}

/// Installs `request` to its end.
async fn install(request: InstallRequest) -> (Result<(), InstallError>, Vec<InstallEvent>) {
    Running::start(request).result().await
}

/// Whether this process runs as root, which file modes do not refuse
/// (upstream's `canChmod`).
#[cfg(unix)]
fn is_root() -> bool {
    // SAFETY: geteuid only reads this process's user id.
    unsafe { libc::geteuid() == 0 }
}

/// Sets a file's mode, and sets it back when dropped.
#[cfg(unix)]
struct Mode {
    path: PathBuf,
    back: u32,
}

#[cfg(unix)]
impl Mode {
    fn set(path: &Path, mode: u32, back: u32) -> Mode {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("set the mode");
        Mode {
            path: path.to_path_buf(),
            back,
        }
    }
}

#[cfg(unix)]
impl Drop for Mode {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(self.back));
    }
}

/// While R installs, the lock names this process and R; it goes
/// when the install ends, whether it succeeded or failed.
#[tokio::test]
async fn the_lock_names_r_while_it_installs_and_goes_after() {
    let _one = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"install": "gate"}));
    let release = fx.release(&["a"]);
    let place = fx.lib_place();
    assert_eq!(place.lock, fx.lib.join(".shinytauri-install.lock"));

    let running = Running::start(fx.lib_request(&["a"], quick()));
    fx.gated("a").await;
    assert_eq!(read(&place.lock), lock_text(own(), Some(fx.last_pid())));
    release.release("a");
    let (result, _) = running.result().await;
    assert_eq!(result, Ok(()));
    for file in [&place.lock, &place.r_pid] {
        assert!(!file.exists(), "{}", file.display());
    }

    fs::write(
        fx.bin.join("fake-r.json"),
        json!({"install": "fail"}).to_string(),
    )
    .expect("write fake-r.json");
    let (result, _) = install(fx.lib_request(&["b"], quick())).await;
    assert!(matches!(result, Err(InstallError::Failed(_))), "{result:?}");
    for file in [&place.lock, &place.r_pid] {
        assert!(!file.exists(), "{}", file.display());
    }
}

/// The lock of R's default library is in the wrapper home,
/// named after the Rscript.
#[tokio::test]
async fn rs_default_library_lock_is_under_the_home() {
    let _one = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"install": "gate"}));
    let release = fx.release(&["a"]);
    let place = fx.place(None);
    let locks = fx.home.join(".shinytauri").join("install-locks");

    let running = Running::start(fx.request(&["a"], None, quick()));
    fx.gated("a").await;
    assert_eq!(place.lock.parent(), Some(locks.as_path()));
    let name = place.lock.file_name().and_then(|name| name.to_str());
    let id = name.and_then(|name| name.strip_suffix(".lock"));
    let id = id.unwrap_or_else(|| panic!("{}", place.lock.display()));
    assert_eq!(id.len(), 16, "{id}");
    assert!(
        id.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')),
        "{id}"
    );
    let mut names: Vec<String> = fs::read_dir(&locks)
        .expect("the locks' folder")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    assert_eq!(names, [format!("{id}.lock"), format!("{id}.r-pid")]);
    assert_eq!(read(&place.lock), lock_text(own(), Some(fx.last_pid())));
    assert!(!fx.lib.join(".shinytauri-install.lock").exists());

    release.release("a");
    let (result, _) = running.result().await;
    assert_eq!(result, Ok(()));
    assert!(!place.lock.exists(), "{}", place.lock.display());
}

/// An install waits while another app process holds the lock,
/// says so once, and installs once that lock is gone.
#[tokio::test]
async fn an_install_waits_for_another_app_process_and_says_so_once() {
    let _one = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({}));
    let other = StandIn::start();
    let place = fx.lib_place();
    write_lock(&place.lock, other.pid(), None);

    let running = Running::start(fx.lib_request(&["a"], quick()));
    running.waited().await;
    running.still_waits(&fx).await;
    fs::remove_file(&place.lock).expect("remove the other lock");
    let (result, events) = running.result().await;
    assert_eq!(result, Ok(()));
    assert_eq!(events, [InstallEvent::Waiting, installing("a", 0, 1)]);
    assert_eq!(fx.installers(), ["a"]);
}

/// An install waits while the R that an app process which has
/// ended left behind still runs.
#[tokio::test]
async fn an_install_waits_for_an_r_left_behind() {
    let _one = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({}));
    let r = StandIn::start();
    let place = fx.lib_place();
    write_lock(&place.lock, ended_pid(), Some(r.pid()));

    let running = Running::start(fx.lib_request(&["a"], quick()));
    running.waited().await;
    running.still_waits(&fx).await;
    r.end();
    let (result, events) = running.result().await;
    assert_eq!(result, Ok(()));
    assert_eq!(events, [InstallEvent::Waiting, installing("a", 0, 1)]);
    assert_eq!(fx.installers(), ["a"]);
    assert!(!place.lock.exists());
}

/// A lock whose processes have ended, one naming this process
/// and an R that has ended, and one older than `max_age` whatever it names,
/// are removed, and the install goes on without waiting.
#[tokio::test]
async fn a_lock_whose_processes_ended_is_removed() {
    let _one = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({}));
    let place = fx.lib_place();
    let other = StandIn::start();
    let old = LockLimits {
        max_age: Duration::ZERO,
        ..quick()
    };
    let rows = [
        ("a", lock_text(ended_pid(), Some(ended_pid())), quick()),
        ("b", lock_text(own(), Some(ended_pid())), quick()),
        ("c", lock_text(other.pid(), Some(other.pid())), old),
    ];
    for (package, text, limits) in rows {
        fs::write(&place.lock, &text).expect("write the lock");
        // So the lock's age is above 0.
        tokio::time::sleep(Duration::from_millis(20)).await;
        let (result, events) = install(fx.lib_request(&[package], limits)).await;
        assert_eq!(result, Ok(()), "{text}");
        assert_eq!(events, [installing(package, 0, 1)], "{text}");
        assert!(!place.lock.exists(), "{text}");
    }
    assert_eq!(fx.installers(), ["a", "b", "c"]);
}

/// A cancel ends the wait at once and leaves the other lock.
#[tokio::test]
async fn a_wait_stops_when_cancelled() {
    let _one = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({}));
    let other = StandIn::start();
    let place = fx.lib_place();
    let text = write_lock(&place.lock, other.pid(), None);

    let running = Running::start(fx.lib_request(&["a"], quick()));
    running.waited().await;
    running.cancel.cancel();
    let cancelled = Instant::now();
    let (result, events) = running.result().await;
    assert_eq!(result, Err(InstallError::Stopped));
    assert!(cancelled.elapsed() < Duration::from_secs(1));
    assert_eq!(events, [InstallEvent::Waiting]);
    assert_eq!(read(&place.lock), text);
    assert_eq!(fx.installers(), Vec::<String>::new());
}

/// A `.r-pid` file an earlier install's R left goes when the lock
/// is taken; R writes its own where the installer says, and it goes when
/// the install ends.
#[tokio::test]
async fn the_r_pid_file_goes_at_take_and_at_release() {
    let _one = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"install": "gate"}));
    let release = fx.release(&["a"]);
    let place = fx.lib_place();
    assert_eq!(place.r_pid, fx.lib.join(".shinytauri-install.r-pid"));

    fs::write(&place.r_pid, format!("{}\n", ended_pid())).expect("write a .r-pid file");
    let taken = take_lock(&place, &quick(), &Cancel::never(), &mut || {}).await;
    let taken = taken.expect("the lock");
    assert!(!place.r_pid.exists());
    drop(taken);
    assert!(!place.lock.exists());

    fs::write(&place.r_pid, format!("{}\n", ended_pid())).expect("write a .r-pid file");
    let running = Running::start(fx.lib_request(&["a"], quick()));
    fx.gated("a").await;
    assert_eq!(read(&place.r_pid), format!("{}\n", fx.last_pid()));
    let fields = fx.installer_fields();
    assert_eq!(fields[0]["pid_file"], json!(place.r_pid.to_string_lossy()));
    release.release("a");
    let (result, _) = running.result().await;
    assert_eq!(result, Ok(()));
    for file in [&place.lock, &place.r_pid] {
        assert!(!file.exists(), "{}", file.display());
    }
}

/// An install waits while the `.r-pid` file names a running R,
/// written as R's `writeLines()` writes it, after both pids in the lock
/// have ended.
#[tokio::test]
async fn an_install_waits_while_the_r_pid_file_names_a_running_r() {
    let _one = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({}));
    let r = StandIn::start();
    let place = fx.lib_place();
    write_lock(&place.lock, ended_pid(), Some(ended_pid()));
    fs::write(&place.r_pid, format!("{}\n", r.pid())).expect("write the .r-pid file");

    let running = Running::start(fx.lib_request(&["a"], quick()));
    running.waited().await;
    running.still_waits(&fx).await;
    r.end();
    let (result, events) = running.result().await;
    assert_eq!(result, Ok(()));
    assert_eq!(events, [InstallEvent::Waiting, installing("a", 0, 1)]);
    assert!(!place.lock.exists());
}

/// A lock not touched for `fresh` no longer counts its app
/// process, and still counts its R.
#[tokio::test]
async fn an_untouched_lock_counts_only_its_r() {
    let _one = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({}));
    let other = StandIn::start();
    let place = fx.lib_place();
    let untouched = LockLimits {
        fresh: Duration::ZERO,
        ..quick()
    };

    write_lock(&place.lock, other.pid(), None);
    let (result, events) = install(fx.lib_request(&["a"], untouched.clone())).await;
    assert_eq!(result, Ok(()));
    assert_eq!(events, [installing("a", 0, 1)]);

    let text = write_lock(&place.lock, ended_pid(), Some(other.pid()));
    let running = Running::start(fx.lib_request(&["b"], untouched));
    running.waited().await;
    tokio::time::sleep(WATCH).await;
    assert!(!running.task.is_finished(), "the install did not wait");
    assert_eq!(fx.installers(), ["a"]);
    running.cancel.cancel();
    let (result, _) = running.result().await;
    assert_eq!(result, Err(InstallError::Stopped));
    assert_eq!(read(&place.lock), text);
}

/// The lock is touched while R installs, and is gone once the
/// install ends.
#[tokio::test]
async fn the_lock_is_touched_while_installing() {
    let _one = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"install": "gate"}));
    let release = fx.release(&["a"]);
    let place = fx.lib_place();

    let running = Running::start(fx.lib_request(&["a"], touching()));
    fx.gated("a").await;
    let modified = || {
        fs::metadata(&place.lock)
            .and_then(|meta| meta.modified())
            .expect("the lock's modified time")
    };
    let first = modified();
    let touched = wait_until(|| modified() > first, Duration::from_secs(5)).await;
    assert!(touched, "the lock was not touched");
    release.release("a");
    let (result, _) = running.result().await;
    assert_eq!(result, Ok(()));
    assert!(!place.lock.exists());
}

/// A library this app cannot write to names the packages and the
/// folder, and no R runs.
#[cfg(unix)]
#[tokio::test]
async fn a_library_it_cannot_write_names_the_packages_and_folder() {
    if is_root() {
        return;
    }
    let _one = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({}));
    let _mode = Mode::set(&fx.lib, 0o555, 0o755);

    let (result, events) = install(fx.lib_request(&["a", "b"], quick())).await;
    let message = format!(
        "Could not install a, b: this app cannot write to the folder {}.",
        fx.lib.display()
    );
    assert_eq!(result, Err(InstallError::Failed(message)));
    assert_eq!(events, Vec::<InstallEvent>::new());
    assert_eq!(fx.installers(), Vec::<String>::new());
}

/// A lock that cannot be read counts as held while it is fresh,
/// and as no lock after that, which the install removes.
#[cfg(unix)]
#[tokio::test]
async fn an_unreadable_lock_is_held_while_fresh() {
    if is_root() {
        return;
    }
    let _one = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({}));
    let place = fx.lib_place();
    write_lock(&place.lock, ended_pid(), None);
    let _mode = Mode::set(&place.lock, 0o000, 0o644);
    let watch = watch_log();
    let lock = place.lock.display();

    let running = Running::start(fx.lib_request(&["a"], quick()));
    running.waited().await;
    running.still_waits(&fx).await;
    running.cancel.cancel();
    let (result, _) = running.result().await;
    assert_eq!(result, Err(InstallError::Stopped));
    assert!(place.lock.exists());
    let held = format!(
        "DEBUG Could not read the install lock {lock} (PermissionDenied); it is fresh, so it counts as held"
    );
    assert!(watch.lines().contains(&held), "{:?}", watch.lines());

    let untouched = LockLimits {
        fresh: Duration::ZERO,
        ..quick()
    };
    let (result, events) = install(fx.lib_request(&["a"], untouched)).await;
    assert_eq!(result, Ok(()));
    assert_eq!(events, [installing("a", 0, 1)]);
    assert!(!place.lock.exists());
    for line in [
        format!(
            "DEBUG Could not read the install lock {lock} (PermissionDenied); counting it as no lock"
        ),
        format!("DEBUG Removing a left-over install lock: {lock}"),
    ] {
        assert!(watch.lines().contains(&line), "no {line:?}");
    }
}

/// A lock another install took mid-install is never touched
/// again, the install stops before its next package and leaves that lock,
/// and the loss is said once.
#[tokio::test]
async fn a_lock_taken_over_mid_install_stops_before_the_next_package() {
    let _one = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"install": "gate"}));
    let release = fx.release(&["a", "b"]);
    let place = fx.lib_place();
    let watch = watch_log();

    let running = Running::start(fx.lib_request(&["a", "b"], touching()));
    fx.gated("a").await;
    // The computer slept past the time limit: another process removed the
    // lock as left over and took it.
    let other = StandIn::start();
    let text = write_lock(&place.lock, other.pid(), None);
    let then = SystemTime::now() - Duration::from_secs(5 * 60);
    fs::File::options()
        .write(true)
        .open(&place.lock)
        .and_then(|file| file.set_modified(then))
        .expect("set the lock's time back");
    tokio::time::sleep(Duration::from_millis(500)).await;
    let modified = fs::metadata(&place.lock).and_then(|meta| meta.modified());
    let age = modified.expect("the lock's modified time").elapsed();
    let age = age.expect("a time in the past");
    assert!(age > Duration::from_secs(60), "the lost lock was touched");

    release.release("a");
    let (result, events) = running.result().await;
    let message = format!(
        "Another install took over the library {}, so this one stopped before installing b.",
        fx.lib.display()
    );
    assert_eq!(result, Err(InstallError::Failed(message)));
    assert_eq!(events, [installing("a", 0, 2)]);
    assert_eq!(fx.installers(), ["a"]);
    assert_eq!(read(&place.lock), text);
    let warn = lost_warning(&place);
    let lines = watch.lines();
    assert_eq!(
        lines.iter().filter(|line| **line == warn).count(),
        1,
        "{lines:?}"
    );
}

/// `set_r_pid` does not name R in a lock another install took.
#[tokio::test]
async fn set_r_pid_leaves_a_lost_lock_alone() {
    let _one = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({}));
    let place = fx.lib_place();
    let lock = take_lock(&place, &quick(), &Cancel::never(), &mut || {}).await;
    let lock = lock.expect("the lock");
    assert_eq!(read(&place.lock), lock_text(own(), None));

    let other = StandIn::start();
    let text = write_lock(&place.lock, other.pid(), None);
    lock.set_r_pid(4242);
    assert_eq!(fs::read(&place.lock).expect("the lock"), text.as_bytes());
    assert!(!lock.still_ours());
    drop(lock);
    assert_eq!(read(&place.lock), text);
}

/// The quit question names an install while this process
/// holds an install lock, and not once the lock goes.
#[tokio::test]
async fn installs_run_while_a_lock_is_held() {
    let _one = ONE_AT_A_TIME.lock().await;
    // A lock an earlier test's install task held goes with that test's
    // runtime, which can end after the test has let the others run.
    let none = wait_until(|| !installs_running(), LIMIT).await;
    assert!(none, "an earlier test's install lock is still held");
    let fx = Fixture::new(json!({}));
    let lock = take_lock(&fx.lib_place(), &quick(), &Cancel::never(), &mut || {}).await;
    let lock = lock.expect("the lock");
    assert!(installs_running());
    drop(lock);
    assert!(!installs_running());
}

/// A lock that cannot be read for a moment stays this process's:
/// the next package installs, its R is named in the lock, and no loss is
/// said.
#[cfg(unix)]
#[tokio::test]
async fn a_lock_that_cannot_be_read_for_a_moment_stays_ours() {
    if is_root() {
        return;
    }
    let _one = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"install": "gate"}));
    let release = fx.release(&["a", "b"]);
    let place = fx.lib_place();
    let watch = watch_log();

    let running = Running::start(fx.lib_request(&["a", "b"], touching()));
    fx.gated("a").await;
    {
        let _mode = Mode::set(&place.lock, 0o000, 0o644);
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    release.release("a");
    fx.gated("b").await;
    assert_eq!(read(&place.lock), lock_text(own(), Some(fx.last_pid())));
    release.release("b");
    let (result, _) = running.result().await;
    assert_eq!(result, Ok(()));
    assert!(!place.lock.exists());

    let lines = watch.lines();
    let unread = format!(
        "DEBUG Could not read the install lock {}: ",
        place.lock.display()
    );
    assert!(
        lines.iter().any(|line| line.starts_with(&unread)),
        "{lines:?}"
    );
    assert!(!lines.contains(&lost_warning(&place)), "{lines:?}");
}

/// A lock that is gone, or no longer parses, is lost: the install stops before
/// its next package and leaves the lock as it found it, in a library and in
/// R's default library.
#[tokio::test]
async fn a_lock_gone_or_unparseable_is_lost() {
    let _one = ONE_AT_A_TIME.lock().await;
    for in_library in [true, false] {
        let fx = Fixture::new(json!({"install": "gate"}));
        let release = fx.release(&["a", "b"]);
        let lib = in_library.then_some(fx.lib.as_path());
        let place = fx.place(lib);
        let watch = watch_log();

        let running = Running::start(fx.request(&["a", "b"], lib, touching()));
        fx.gated("a").await;
        if in_library {
            fs::remove_file(&place.lock).expect("remove the lock");
        } else {
            fs::write(&place.lock, "garbage").expect("write the lock");
        }
        let warn = lost_warning(&place);
        let warned = wait_until(|| watch.lines().contains(&warn), LIMIT).await;
        assert!(warned, "{:?}", watch.lines());
        release.release("a");
        let (result, _) = running.result().await;
        let library = if in_library {
            format!("the library {}", fx.lib.display())
        } else {
            "R's default library".to_owned()
        };
        let message = format!(
            "Another install took over {library}, so this one stopped before installing b."
        );
        assert_eq!(result, Err(InstallError::Failed(message)));
        assert_eq!(fx.installers(), ["a"]);
        if in_library {
            assert!(!place.lock.exists());
        } else {
            assert_eq!(read(&place.lock), "garbage");
        }
        let lines = watch.lines();
        assert_eq!(
            lines.iter().filter(|line| **line == warn).count(),
            1,
            "{lines:?}"
        );
    }
}

/// A folder at the lock's path reads as a lock that is not held,
/// which no file removal deletes: the take ends at once with a folder text
/// naming the library, and leaves the folder.
#[tokio::test]
async fn a_folder_at_the_lock_path_ends_the_take() {
    let _one = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({}));
    let place = fx.lib_place();
    fs::create_dir(&place.lock).expect("a folder at the lock's path");
    let untouched = LockLimits {
        fresh: Duration::ZERO,
        ..quick()
    };

    let started = Instant::now();
    let (result, events) = install(fx.lib_request(&["a"], untouched)).await;
    assert!(started.elapsed() < Duration::from_secs(2));
    let Err(InstallError::Failed(message)) = result else {
        panic!("{result:?}");
    };
    let lib = fx.lib.display();
    let cannot_write = format!("Could not install a: this app cannot write to the folder {lib}.");
    let other = format!("Could not install a into the folder {lib}: ");
    assert!(
        message == cannot_write || message.starts_with(&other),
        "{message}"
    );
    assert!(place.lock.is_dir());
    assert_eq!(events, Vec::<InstallEvent>::new());
    assert_eq!(fx.installers(), Vec::<String>::new());
}

/// A start that stops wanting the install between packages
/// ends it there and frees the library at once.
#[tokio::test]
async fn a_superseded_start_frees_the_library() {
    let _one = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({}));
    let place = fx.lib_place();
    let wanted = |event: InstallEvent| !matches!(event, InstallEvent::Installing { package, .. } if package == "b");
    let install_ab = install_packages(
        fx.lib_request(&["a", "b"], quick()),
        Cancel::never(),
        wanted,
    );
    let result = timeout(LIMIT, install_ab).await;
    assert_eq!(
        result.expect("the install ends in time"),
        Err(InstallError::Stopped)
    );
    assert_eq!(fx.installers(), ["a"]);
    for file in [&place.lock, &place.r_pid] {
        assert!(!file.exists(), "{}", file.display());
    }

    let (result, events) = install(fx.lib_request(&["b"], quick())).await;
    assert_eq!(result, Ok(()));
    assert_eq!(events, [installing("b", 0, 1)]);
}

/// An install whose future is dropped while its R runs leaves the lock
/// naming that R, which holds the library until R ends.
#[tokio::test]
async fn a_dropped_install_keeps_the_lock_while_r_runs() {
    let _one = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({"install": "gate"}));
    let release = fx.release(&["a"]);
    let place = fx.lib_place();

    let mut install_a = Box::pin(install_packages(
        fx.lib_request(&["a"], quick()),
        Cancel::never(),
        |_| true,
    ));
    let gate = "gate a".to_owned();
    let ended = tokio::select! {
        result = &mut install_a => Some(result),
        _ = wait_until(|| fx.log().contains(&gate), LIMIT) => None,
    };
    assert_eq!(ended, None, "the install ended before its gate");
    fx.gated("a").await;
    let r_pid = fx.last_pid();
    drop(install_a);
    assert_eq!(read(&place.lock), lock_text(own(), Some(r_pid)));
    assert_eq!(read(&place.r_pid), format!("{r_pid}\n"));

    release.release("a");
    assert!(ends(r_pid).await, "the fake did not end");
    let mut waits = 0;
    let mut waiting = || waits += 1;
    let taken = timeout(
        LIMIT,
        take_lock(&place, &quick(), &Cancel::never(), &mut waiting),
    )
    .await;
    let taken = taken.expect("the take ends in time").expect("the lock");
    assert_eq!(waits, 0);
    assert_eq!(read(&place.lock), lock_text(own(), None));
    drop(taken);
    assert!(!place.lock.exists());
}

/// An install behind another install of this app
/// process into its library waits on the library's queue, before the lock
/// file, and says nothing; it runs once the queue is free.
#[tokio::test]
async fn an_install_behind_the_queue_says_nothing() {
    let _one = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({}));
    let place = fx.lib_place();
    let entry = queue_entry(&place.key);
    let queued = entry.lock().await;

    let running = Running::start(fx.lib_request(&["a"], quick()));
    tokio::time::sleep(WATCH).await;
    assert!(!running.task.is_finished(), "the install did not wait");
    assert_eq!(running.waits(), 0);
    assert_eq!(fx.installers(), Vec::<String>::new());
    assert!(!place.lock.exists(), "the lock was taken while queued");
    drop(queued);
    let (result, events) = running.result().await;
    assert_eq!(result, Ok(()));
    assert_eq!(events, [installing("a", 0, 1)]);
    assert_eq!(fx.installers(), ["a"]);
}

/// R's last lines reach the install error.
#[tokio::test]
async fn an_install_error_carries_rs_last_lines() {
    let _one = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({
        "install": "fail",
        "install_lines": ["ERROR: dependency not available"],
    }));
    let (result, _) = install(fx.request(&["DESeq2"], None, quick())).await;
    let Err(InstallError::Failed(message)) = result else {
        panic!("{result:?}");
    };
    assert!(
        message.starts_with("Failed to install DESeq2:\n"),
        "{message}"
    );
    assert!(
        message
            .lines()
            .any(|line| line == "ERROR: dependency not available"),
        "{message}"
    );
}

/// At the time limit the install stops R's
/// whole process group, a process R started that ignores SIGTERM included,
/// and frees the library only once that group has ended. The error holds
/// R's lines after its sentence.
#[cfg(unix)]
#[tokio::test]
async fn the_time_limit_frees_the_library_once_rs_children_end() {
    use common::pid_alive;
    use shinytauri_wrapper::r_install::GROUP_WAIT_WARNING;

    let _one = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({
        "install": "child-ignores-term",
        "install_lines": ["building a"],
    }));
    let place = fx.lib_place();
    let watch = watch_log();
    let request = InstallRequest {
        limit: Duration::from_millis(500),
        ..fx.lib_request(&["a"], quick())
    };

    let began = Instant::now();
    let (result, _) = install(request).await;
    let took = began.elapsed();
    let message = "The install of a did not finish within 0.5 seconds.\nbuilding a";
    assert_eq!(result, Err(InstallError::Failed(message.to_owned())));
    assert!(took < Duration::from_secs(3), "the install took {took:?}");
    let children = fx.logged("child ");
    let child: u32 = match children.as_slice() {
        [child] => child.parse().expect("the child's pid"),
        _ => panic!("not one child line in {:?}", fx.log()),
    };
    assert!(!pid_alive(child), "R's child {child} still runs");
    assert!(!place.lock.exists());
    let warning = format!("WARN {GROUP_WAIT_WARNING}");
    assert!(!watch.lines().contains(&warning), "{:?}", watch.lines());
}

/// The installer runs without `_R_INSTALL_PACKAGES_ELAPSED_TIMEOUT_`
/// whatever R's spec sets it to, since with it R starts `R CMD INSTALL`
/// outside R's process group; another run of R keeps it.
#[tokio::test]
async fn the_installer_runs_without_the_elapsed_timeout_variable() {
    let _one = ONE_AT_A_TIME.lock().await;
    let fx = Fixture::new(json!({}));
    let r = ChildSpec::new(&fx.rscript).env(ELAPSED_TIMEOUT, "5");
    let request = InstallRequest {
        r: r.clone(),
        ..fx.lib_request(&["a"], quick())
    };
    let (result, _) = install(request).await;
    assert_eq!(result, Ok(()));
    assert_eq!(fx.installers(), ["a"]);

    let code = missing_packages_code(&["x".into()]);
    let check = r.args(["-e", code.as_str()]);
    let run = timeout(LIMIT, run_tool(&check, Some(LIMIT), &Cancel::never())).await;
    let run = run.expect("the check ends in time");
    assert!(matches!(run.end, ToolEnd::Exited(_)), "{run:?}");

    let lines = fx.logged("env ");
    assert_eq!(lines.len(), 2, "{:?}", fx.log());
    let unset = format!(" {ELAPSED_TIMEOUT}=unset");
    assert!(lines[0].ends_with(&unset), "{lines:?}");
    let kept = format!(" {ELAPSED_TIMEOUT}=5");
    assert!(lines[1].ends_with(&kept), "{lines:?}");
}
