#![allow(dead_code)]
//! Helpers shared by the integration tests: the fake `Rscript` and the fake
//! `python3`, the release of a gated fake, a stand-in process that holds a
//! running pid, checks on the processes they start, runtime archives made with
//! the system tools, runtime manifests and what a download leaves, a
//! scripted HTTP server (`http`), the backend tests' status and process
//! helpers (`backend`), the fake container engine (`engine`), and the suite
//! controller's fixture and recording shell (`suite`).

pub mod backend;
pub mod engine;
pub mod http;
pub mod suite;

use std::env::consts::EXE_SUFFIX;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use shinytauri_wrapper::r_launch::{InstallerOptions, installer_code};

/// Puts the fake `Rscript` (the `fake_rscript` example) into `dir` as
/// `Rscript`, writes `cfg` to `dir/fake-r.json`, and returns the fake's path.
///
/// A second call on the same folder replaces both. To change only the
/// settings while the fake runs, write `fake-r.json` again: Windows cannot
/// replace a running program.
///
/// On Unix the fake is a hard link to the built example, so never change its
/// contents or permissions in place: that would change the built example too.
pub fn fake_r(dir: &Path, cfg: Value) -> PathBuf {
    let rscript = dir.join(format!("Rscript{EXE_SUFFIX}"));
    place_fake(&built_fake(), &rscript);
    let settings = serde_json::to_string_pretty(&cfg).expect("the fake's settings as JSON");
    std::fs::write(dir.join("fake-r.json"), settings).expect("write fake-r.json");
    rscript
}

/// Puts the fake `python3` (the `fake_python` example) into `dir` as
/// `python3` (`python.exe` on Windows), writes `cfg` to `dir/fake-py.json`,
/// and returns the fake's path. The notes on [`fake_r`] apply.
///
/// Every run appends to the log `cfg`'s `log` names, else to
/// `dir/fake-py.log`; [`py_log_lines`] reads it.
pub fn fake_py(dir: &Path, cfg: Value) -> PathBuf {
    let python = dir.join(if cfg!(windows) {
        "python.exe"
    } else {
        "python3"
    });
    place_fake(&built_example("fake_python"), &python);
    let settings = serde_json::to_string_pretty(&cfg).expect("the fake's settings as JSON");
    std::fs::write(dir.join("fake-py.json"), settings).expect("write fake-py.json");
    python
}

/// Links `built` to `fake`, or copies it when the link fails (for example
/// when the two folders are on different filesystems).
///
/// A link is never open for writing, and a copy is while it is written.
/// Linux refuses to start a file that any process holds open for writing
/// (ETXTBSY), and a child that another test thread starts during the copy
/// keeps a duplicate of the copy's write descriptor until it runs its own
/// program. So a copied fake can fail to start when tests run in parallel.
/// macOS gets a copy all the same: now and then it kills a program started
/// from a new link.
#[cfg(unix)]
fn place_fake(built: &Path, fake: &Path) {
    // An earlier fake here may be a link to `built`. Copying over it would
    // truncate the file both names share, so the name goes first. Unix lets a
    // running program's name be removed.
    match std::fs::remove_file(fake) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("remove the earlier fake {}: {err}", fake.display()),
    }
    if cfg!(target_os = "macos") {
        std::fs::copy(built, fake).expect("copy the fake");
    } else if let Err(err) = std::fs::hard_link(built, fake) {
        // The test harness shows this only for a failing test, which is
        // where an ETXTBSY would need explaining.
        eprintln!(
            "could not link the fake {} ({err}), so it is copied",
            fake.display()
        );
        std::fs::copy(built, fake).expect("copy the fake");
    }
}

/// Copies `built` to `fake`. Windows has no ETXTBSY rule. It also refuses
/// to remove a running program's file under any of its names, so linked fakes
/// would block each other's clean-up.
#[cfg(windows)]
fn place_fake(built: &Path, fake: &Path) {
    std::fs::copy(built, fake).expect("copy the fake");
}

/// Lets the installs a fake `Rscript` gates (`install: "gate"`) go on: it
/// writes `release-<pkg>` beside the fake for each of its packages when
/// dropped, so a test that fails between a gate and its release lets its
/// fake end.
pub struct Release {
    dir: PathBuf,
    packages: Vec<String>,
}

impl Release {
    /// A guard for the fake in `dir`, gated on `packages`.
    pub fn new(dir: &Path, packages: &[&str]) -> Release {
        Release {
            dir: dir.to_path_buf(),
            packages: packages.iter().map(|name| (*name).to_owned()).collect(),
        }
    }

    /// Lets the gated install of `package` go on.
    pub fn release(&self, package: &str) {
        std::fs::write(self.file(package), "").expect("write the release file");
    }

    fn file(&self, package: &str) -> PathBuf {
        self.dir.join(format!("release-{package}"))
    }
}

impl Drop for Release {
    fn drop(&mut self) {
        for package in &self.packages {
            let _ = std::fs::write(self.file(package), "");
        }
    }
}

/// A process a test starts only to hold a running pid, as another app
/// process's install would: a copy of the fake `Rscript` in a folder of its
/// own, with its own settings and log, gated on the package `standin` until it
/// is dropped, which releases it and waits for its end.
pub struct StandIn {
    child: Child,
    release: Release,
    _dir: tempfile::TempDir,
}

impl StandIn {
    /// Starts it.
    pub fn start() -> StandIn {
        let dir = tempfile::tempdir().expect("a temporary folder");
        let rscript = fake_r(dir.path(), json!({"install": "gate"}));
        let release = Release::new(dir.path(), &["standin"]);
        let options = InstallerOptions {
            lib: None,
            repos: &[],
            pid_file: None,
            index_dir: None,
            if_still_missing: false,
        };
        let code = dir.path().join("standin.R");
        let installer = installer_code("standin", &options);
        std::fs::write(&code, format!("{installer}\n")).expect("write the stand-in's code");
        let child = Command::new(&rscript)
            .arg(&code)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start the stand-in");
        StandIn {
            child,
            release,
            _dir: dir,
        }
    }

    /// Its pid.
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Releases it and waits for its end, so its pid no longer runs.
    pub fn end(self) {}
}

impl Drop for StandIn {
    fn drop(&mut self) {
        let _ = std::fs::write(self.release.file("standin"), "");
        let _ = self.child.wait();
    }
}

/// The pid of a process that has ended: a child this test started and
/// waited for, the test binary itself asked to list no tests.
pub fn ended_pid() -> u32 {
    let exe = std::env::current_exe().expect("the test binary");
    let mut child = Command::new(exe)
        .args(["--list", "--exact", "no-such-test"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("a child");
    let pid = child.id();
    child.wait().expect("the child's end");
    pid
}

/// The `fake_rscript` example that cargo built.
pub fn built_fake() -> PathBuf {
    built_example("fake_rscript")
}

/// The `fake_docker` example that cargo built.
pub fn built_fake_docker() -> PathBuf {
    built_example("fake_docker")
}

/// The example `stem` that cargo built.
///
/// It is found from the test binary, so this works under any
/// `CARGO_TARGET_DIR`: cargo puts the example in `<target>/<profile>/examples`
/// and the test binary below `<target>/<profile>`, in `deps/` (older cargo)
/// or `build/<package>/<hash>/out/` (cargo 1.100). The nearest folder above
/// the test binary that holds `examples/<stem>` is that profile folder.
fn built_example(stem: &str) -> PathBuf {
    let test_binary = std::env::current_exe().expect("the test binary's path");
    let name = format!("{stem}{EXE_SUFFIX}");
    test_binary
        .ancestors()
        .skip(1)
        .map(|folder| folder.join("examples").join(&name))
        .find(|path| path.is_file())
        .unwrap_or_else(|| {
            panic!(
                "no examples/{name} above {}: run `cargo build --examples` first",
                test_binary.display()
            )
        })
}

/// Whether a process with this id exists.
#[cfg(unix)]
pub fn pid_alive(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    // SAFETY: signal 0 sends nothing; it only checks that the process exists.
    if unsafe { libc::kill(pid, 0) } == 0 {
        return true;
    }
    // EPERM: the process exists but belongs to someone else.
    std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// Whether a process with this id exists.
#[cfg(windows)]
pub fn pid_alive(pid: u32) -> bool {
    let out = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH"])
        .output()
        .expect("run tasklist");
    let pid = pid.to_string();
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .any(|word| word == pid)
}

/// Whether the working folder a fake logged is `expected`: both sides go
/// through `std::fs::canonicalize`, since the fake learns its folder from the
/// OS, which resolves links (`/var/folders` reads back as
/// `/private/var/folders` on macOS). A side that cannot be resolved is no
/// match.
pub fn same_folder(logged: &str, expected: &Path) -> bool {
    match (
        std::fs::canonicalize(logged),
        std::fs::canonicalize(expected),
    ) {
        (Ok(logged), Ok(expected)) => logged == expected,
        _ => false,
    }
}

/// The lines of `dir/fake-r.log`, or none if the fake has not run yet.
pub fn log_lines(dir: &Path) -> Vec<String> {
    lines_of(&dir.join("fake-r.log"))
}

/// The lines of the fake `python3`'s log `log`, or none if no fake has
/// written to it yet.
pub fn py_log_lines(log: &Path) -> Vec<String> {
    lines_of(log)
}

/// The lines of the file `path`, or none when it cannot be read.
fn lines_of(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .map(|text| text.lines().map(str::to_owned).collect())
        .unwrap_or_default()
}

/// One run of the fake `python3`, from the four lines it logs first.
#[derive(Clone, Debug)]
pub struct PyCall {
    /// Its working folder, as the OS gave it.
    pub cwd: String,
    /// `PYTHONPATH=<v> PYTHONHOME=<v> PYTHONDONTWRITEBYTECODE=<v>`, each
    /// `unset` when absent.
    pub env: String,
    pub pid: u32,
    /// Its whole argument list, its own path first, joined by spaces.
    pub argv: String,
}

impl PyCall {
    /// Whether the fake at `program` ran with exactly these arguments.
    pub fn is(&self, program: &Path, args: &str) -> bool {
        self.argv == format!("{} {args}", program.to_string_lossy())
    }

    /// Whether the fake at `program` ran this call.
    pub fn by(&self, program: &Path) -> bool {
        self.argv
            .strip_prefix(&*program.to_string_lossy())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
    }

    /// Whether this call started the app: `-m shiny run`.
    pub fn is_launch(&self) -> bool {
        self.argv.contains(" -m shiny run ")
    }

    /// Whether this call made a venv: `-m venv`.
    pub fn is_venv(&self) -> bool {
        self.argv.contains(" -m venv ")
    }

    /// Whether this call ran the package check: `<folder>/check.py`.
    pub fn is_check(&self) -> bool {
        self.argv.ends_with("check.py")
    }

    /// Whether this call installed packages: `-m pip install`.
    pub fn is_pip(&self) -> bool {
        self.argv.contains(" -m pip install ")
    }

    /// The value of `PYTHONPATH` this call saw, or `unset`.
    pub fn pythonpath(&self) -> &str {
        let value = self.env.strip_prefix("PYTHONPATH=").unwrap_or_default();
        value
            .rsplit_once(" PYTHONHOME=")
            .map_or(value, |(path, _)| path)
    }
}

/// Each run of the fake `python3` in its log's `lines`. A run writes its
/// `cwd`, `env`, `pid` and `argv` lines in one write, so they are always
/// together.
pub fn py_calls(lines: &[String]) -> Vec<PyCall> {
    lines
        .windows(4)
        .filter_map(|run| {
            Some(PyCall {
                cwd: run[0].strip_prefix("cwd ")?.to_owned(),
                env: run[1].strip_prefix("env ")?.to_owned(),
                pid: run[2].strip_prefix("pid ")?.parse().ok()?,
                argv: run[3].strip_prefix("argv ")?.to_owned(),
            })
        })
        .collect()
}

/// The folder that holds the interpreter of a Python runtime laid out as
/// python-build-standalone's `install_only` archive: `python/bin`, or
/// `python` on Windows.
pub fn python_runtime_bin(root: &Path) -> PathBuf {
    if cfg!(windows) {
        root.join("python")
    } else {
        root.join("python").join("bin")
    }
}

/// A gzipped tarball of a Python runtime holding a fake `python3` with
/// these settings in [`python_runtime_bin`].
pub fn python_runtime_tarball(cfg: Value) -> Vec<u8> {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let root = dir.path().join("root");
    let bin = python_runtime_bin(&root);
    std::fs::create_dir_all(&bin).expect("the runtime's folder");
    fake_py(&bin, cfg);
    let out = dir.path().join("python.tar.gz");
    tarball(&root, &out);
    std::fs::read(&out).expect("the tarball")
}

/// Packs the contents of `root` into the gzipped tarball `out` with the
/// system `tar -czf`, as a runtime archive is packed.
pub fn tarball(root: &Path, out: &Path) {
    archive_with(
        &system_tar(),
        &[
            OsStr::new("-czf"),
            out.as_os_str(),
            OsStr::new("-C"),
            root.as_os_str(),
        ],
        root,
        None,
    );
}

/// Packs the contents of `root` into the zip `out`, a full path ending in
/// `.zip`: with `zip -qr`, or with `tar -a -cf` on Windows, whose `tar.exe`
/// picks the format from that suffix. Check [`zip_tools_exist`] first.
pub fn zip_archive(root: &Path, out: &Path) {
    if cfg!(windows) {
        archive_with(
            &system_tar(),
            &[
                OsStr::new("-a"),
                OsStr::new("-cf"),
                out.as_os_str(),
                OsStr::new("-C"),
                root.as_os_str(),
            ],
            root,
            None,
        );
    } else {
        archive_with(
            OsStr::new("zip"),
            &[OsStr::new("-qr"), out.as_os_str()],
            root,
            Some(root),
        );
    }
}

/// Whether this machine can make a zip and the wrapper can open it: the
/// system `tar.exe` on Windows; `zip` and `unzip` elsewhere.
pub fn zip_tools_exist() -> bool {
    if cfg!(windows) {
        return Path::new(&system_tar()).is_file();
    }
    ["zip", "unzip"].iter().all(|tool| {
        Command::new(tool)
            .arg("-v")
            .output()
            .is_ok_and(|out| out.status.success())
    })
}

/// The tar a runtime archive is packed with: `<SystemRoot>\System32\tar.exe`
/// on Windows, since a `tar` on the PATH there may be GNU tar, which reads
/// `C:` as a remote host; `tar` elsewhere.
fn system_tar() -> OsString {
    if cfg!(windows) {
        let mut tar = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        tar.push("\\System32\\tar.exe");
        tar
    } else {
        OsString::from("tar")
    }
}

/// Runs `tool` with `args` followed by the names of `root`'s entries, in
/// `cwd` if given, and panics unless it succeeds. The entries are named one
/// by one so the archive holds no `./` entry.
fn archive_with(tool: &OsStr, args: &[&OsStr], root: &Path, cwd: Option<&Path>) {
    let mut entries: Vec<OsString> = std::fs::read_dir(root)
        .expect("read the folder to pack")
        .map(|entry| entry.expect("an entry of the folder to pack").file_name())
        .collect();
    entries.sort();
    let mut command = Command::new(tool);
    command.args(args).args(&entries);
    if let Some(dir) = cwd {
        command.current_dir(dir);
    }
    let out = command
        .output()
        .unwrap_or_else(|err| panic!("run {}: {err}", tool.to_string_lossy()));
    assert!(
        out.status.success(),
        "{} failed: {}",
        tool.to_string_lossy(),
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A `runtime-manifest.json` as the R side writes it: schema `"2"`,
/// `language`, `download_url`, `install_path` as given, and `sha256` only
/// when there is one.
pub fn manifest_json(lang: &str, url: &str, install_path: &str, sha256: Option<&str>) -> Value {
    let mut manifest = json!({
        "schema_version": "2",
        "language": lang,
        "download_url": url,
        "install_path": install_path,
    });
    if let Some(sha256) = sha256 {
        manifest["sha256"] = Value::from(sha256);
    }
    manifest
}

/// The `install_path` of a runtime manifest in the R side's form,
/// `~/.shinytauri/runtimes/<name>` (`R/install-r.R:316`,
/// `R/install-python.R:374`), but with this system's separators, so that
/// the paths the wrapper gives back equal [`home_runtime`]`(home, name)` as
/// text.
///
/// Only a leading `~` before a separator of the running system is the home
/// folder (`runtime_manifest::expand_install_path`), so on Windows the
/// `~\` this gives is the home too. A `~` in the home, as in a runner's
/// `C:\Users\RUNNER~1`, is kept as it is.
pub fn tilde_runtime(name: &str) -> String {
    let sep = std::path::MAIN_SEPARATOR;
    format!("~{sep}.shinytauri{sep}runtimes{sep}{name}")
}

/// Where the wrapper with home `home` puts the runtime that a manifest
/// names as [`tilde_runtime`]`(name)`.
pub fn home_runtime(home: &Path, name: &str) -> PathBuf {
    home.join(".shinytauri").join("runtimes").join(name)
}

/// The SHA-256 of `bytes` in lower-case hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The entries beside `install_path` whose names start with
/// `<its name>.part-`: what a download leaves while it runs.
pub fn part_siblings(install_path: &Path) -> Vec<PathBuf> {
    let prefix = format!(
        "{}.part-",
        install_path.file_name().unwrap().to_string_lossy()
    );
    let Ok(entries) = std::fs::read_dir(install_path.parent().unwrap()) else {
        return Vec::new();
    };
    entries
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(&prefix)
        })
        .collect()
}

/// Checks `pred` every 20 ms until it holds or `limit` has passed, and says
/// whether it held.
pub async fn wait_until(mut pred: impl FnMut() -> bool, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        if pred() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
