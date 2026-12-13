//! The fake container engine (`examples/fake_docker.rs`) in a temporary folder: the fake placed as `docker` and `podman`, its
//! settings, its call log, its daemon and the daemon's containers.

use std::env::consts::EXE_SUFFIX;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use shinytauri_wrapper::container::EngineKind;
use tempfile::TempDir;

use super::{built_fake_docker, place_fake};

/// The fake's files, beside it (`examples/fake_docker.rs`).
const SETTINGS_FILE: &str = "fake-docker.json";
const LOG_FILE: &str = "fake-docker.log";
const STATE_FILE: &str = "fake-docker-state.json";
const PORT_FILE: &str = "fake-docker-daemon.port";

/// Where the daemon's stderr goes, for the panic when it fails to start.
const DAEMON_ERRORS: &str = "fake-docker-daemon.err";

/// The first argument that makes the fake its daemon.
const DAEMON_FLAG: &str = "--fake-daemon";

/// How long [`FakeEngine::new`] waits for the daemon's port file.
const DAEMON_WAIT: Duration = Duration::from_secs(10);

/// How many times a file is read or renamed again when the fake holds it
/// (Windows), 10 ms apart.
const FILE_TRIES: u32 = 100;

/// A fake engine in its own temporary folder. Dropping it ends the daemon.
pub struct FakeEngine {
    bin: PathBuf,
    daemon: Option<Child>,
    /// Kept for its clean-up, after the daemon has ended.
    _dir: TempDir,
}

impl FakeEngine {
    /// A fake engine with settings `cfg` and its daemon running: the daemon
    /// is started and its port file awaited for up to 10 s.
    pub fn new(cfg: Value) -> FakeEngine {
        let mut engine = FakeEngine::without_daemon(cfg);
        engine.daemon = Some(engine.start_daemon());
        engine
    }

    /// A fake engine with settings `cfg` and no daemon, so every server
    /// command cannot connect.
    pub fn without_daemon(cfg: Value) -> FakeEngine {
        let dir = tempfile::tempdir().expect("a temporary folder");
        let bin = dir.path().join("bin");
        fs::create_dir(&bin).expect("the fake engine's folder");
        let built = built_fake_docker();
        for kind in [EngineKind::Docker, EngineKind::Podman] {
            place_fake(&built, &bin.join(program_file(kind)));
        }
        let engine = FakeEngine {
            bin,
            daemon: None,
            _dir: dir,
        };
        assert!(
            cfg.is_object(),
            "the fake's settings must be an object: {cfg}"
        );
        engine.write_settings(&cfg);
        engine
    }

    /// The folder that holds the fake's programs and files.
    pub fn bin(&self) -> &Path {
        &self.bin
    }

    /// The fake's program for `kind`: `docker[.exe]` or `podman[.exe]`.
    pub fn program(&self, kind: EngineKind) -> PathBuf {
        self.bin.join(program_file(kind))
    }

    /// Merges `cfg`'s top-level keys into the current settings; keys it does
    /// not name keep their values. The fake reads them at its next call or
    /// request.
    pub fn set(&self, cfg: Value) {
        let Value::Object(changes) = cfg else {
            panic!("the fake's settings must be an object: {cfg}");
        };
        let mut settings = self.settings();
        settings
            .as_object_mut()
            .expect("the fake's settings as an object")
            .extend(changes);
        self.write_settings(&settings);
    }

    /// Every call so far, in order: `{"engine", "pid", "args", "env"}`.
    pub fn calls(&self) -> Vec<Value> {
        let text = fs::read_to_string(self.bin.join(LOG_FILE)).unwrap_or_default();
        // Only whole lines: a call may be writing the last one.
        let whole = text.rfind('\n').map_or("", |end| &text[..end]);
        whole
            .lines()
            .map(|line| {
                serde_json::from_str(line)
                    .unwrap_or_else(|err| panic!("a call that is not JSON ({err}): {line}"))
            })
            .collect()
    }

    /// The arguments of each call whose first argument is `verb`, in order.
    pub fn calls_of(&self, verb: &str) -> Vec<Vec<String>> {
        self.calls()
            .iter()
            .map(|call| {
                call["args"]
                    .as_array()
                    .expect("a call's args")
                    .iter()
                    .map(|arg| arg.as_str().expect("an argument").to_owned())
                    .collect::<Vec<String>>()
            })
            .filter(|args| args.first().is_some_and(|first| first == verb))
            .collect()
    }

    /// The daemon's containers, from `fake-docker-state.json`: `{"id",
    /// "name", "labels", "image", "state", "host_port", "code",
    /// "requests"}`. None without a daemon.
    pub fn containers(&self) -> Vec<Value> {
        let path = self.bin.join(STATE_FILE);
        let mut tries = 0;
        loop {
            match fs::read_to_string(&path).map(|text| serde_json::from_str(&text)) {
                Ok(Ok(containers)) => return containers,
                Err(err) if err.kind() == ErrorKind::NotFound => return Vec::new(),
                failed if tries >= FILE_TRIES => {
                    panic!("cannot read {}: {failed:?}", path.display())
                }
                _ => {
                    tries += 1;
                    thread::sleep(Duration::from_millis(10));
                }
            }
        }
    }

    /// Runs the fake's `kind` program with `args` and waits for it.
    pub fn cli(&self, kind: EngineKind, args: &[&str]) -> Output {
        Command::new(self.program(kind))
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap_or_else(|err| panic!("run the fake {}: {err}", kind.name()))
    }

    /// The settings in `fake-docker.json`.
    fn settings(&self) -> Value {
        let path = self.bin.join(SETTINGS_FILE);
        let text = fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("read {}: {err}", path.display()));
        serde_json::from_str(&text).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
    }

    /// Writes `fake-docker.json` through a `.part` file and a rename, so the
    /// fake never reads half of it.
    fn write_settings(&self, cfg: &Value) {
        let path = self.bin.join(SETTINGS_FILE);
        let mut part = OsString::from(path.as_os_str());
        part.push(".part");
        let text = serde_json::to_string_pretty(cfg).expect("the fake's settings as JSON");
        fs::write(&part, text).expect("write the fake's settings");
        let mut tries = 0;
        while let Err(err) = fs::rename(&part, &path) {
            tries += 1;
            assert!(tries < FILE_TRIES, "replace {}: {err}", path.display());
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// Starts the daemon and waits until it has written its port file. Its
    /// stdin stays open in the returned child: the daemon ends when it
    /// closes.
    fn start_daemon(&self) -> Child {
        let errors_path = self.bin.join(DAEMON_ERRORS);
        let errors = File::create(&errors_path).expect("the daemon's stderr file");
        let mut daemon = Command::new(self.program(EngineKind::Docker))
            .arg(DAEMON_FLAG)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(errors)
            .spawn()
            .expect("start the fake daemon");
        let port_file = self.bin.join(PORT_FILE);
        let deadline = Instant::now() + DAEMON_WAIT;
        loop {
            let port = fs::read_to_string(&port_file)
                .ok()
                .and_then(|text| text.trim().parse::<u16>().ok());
            if port.is_some() {
                return daemon;
            }
            if let Ok(Some(status)) = daemon.try_wait() {
                let said = fs::read_to_string(&errors_path).unwrap_or_default();
                panic!("the fake daemon ended ({status}): {said}");
            }
            if Instant::now() >= deadline {
                let _ = daemon.kill();
                let _ = daemon.wait();
                panic!("the fake daemon wrote no port within {DAEMON_WAIT:?}");
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for FakeEngine {
    fn drop(&mut self) {
        if let Some(mut daemon) = self.daemon.take() {
            let _ = daemon.kill();
            let _ = daemon.wait();
        }
    }
}

/// The fake's file name for `kind`, as the engine's program is named.
fn program_file(kind: EngineKind) -> String {
    format!("{}{EXE_SUFFIX}", kind.name())
}
