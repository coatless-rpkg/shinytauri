//! A Python app never runs a child in the folder the wrapper was
//! started from, and a downloaded Python never sees an inherited
//! `PYTHONHOME`.
//!
//! The test changes the working folder and the environment of its whole
//! process, so it is the only test in this binary.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use shinytauri_wrapper::backend::StartError;
use shinytauri_wrapper::backend::native::{Limits, Settings};
use shinytauri_wrapper::backend::native_py::{NativePy, PyDiscovery};
use shinytauri_wrapper::download::DownloadLimits;
use shinytauri_wrapper::py_launch::venv_python;
use shinytauri_wrapper::r_launch::Os;
use shinytauri_wrapper::runtimes::PythonRoots;
use shinytauri_wrapper::status::StatusLog;
use tokio::time::timeout;

use common::http::{ok, serve, status};
use common::{
    PyCall, home_runtime, manifest_json, py_calls, py_log_lines, python_runtime_bin,
    python_runtime_tarball, same_folder, sha256_hex, tilde_runtime,
};

/// How long the start may take.
const LIMIT: Duration = Duration::from_secs(30);

/// The downloaded Python of the runtime manifest.
const PY_RUNTIME: &str = "Python-3.14.10";

/// The wrapper starts an `auto-download` Python app from a folder holding a
/// `pip.py` and a `shiny.py`, with `PYTHONHOME` set. One of the app's packages
/// is missing, so the package check and pip run too. The fake imports nothing,
/// so the two files only mirror the setup: the `cwd` each child logs carries
/// the check (`tests/native_py.rs`'s
/// `a_planted_pip_py_does_not_break_the_real_check` runs a real interpreter).
#[test]
fn inherited_folder_and_pythonhome_are_not_used() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let inherited = tmp.path().join("inherited");
    std::fs::create_dir_all(&inherited).expect("the inherited folder");
    for module in ["pip.py", "shiny.py"] {
        std::fs::write(inherited.join(module), "raise SystemExit(3)\n").expect("a planted module");
    }
    let own_folder = std::env::current_dir().expect("the test's own folder");
    std::env::set_current_dir(&inherited).expect("move into the inherited folder");
    // SAFETY: this binary holds this one test, which has started no thread
    // yet; the harness's own thread only waits for it. So nothing reads the
    // environment while it changes.
    unsafe { std::env::set_var("PYTHONHOME", tmp.path().join("nowhere")) };

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let started = runtime.block_on(start_downloaded_python(tmp.path()));
    // Leave the folder, so it can be removed on Windows too.
    std::env::set_current_dir(own_folder).expect("move back");

    let log = tmp.path().join("fake-py.log");
    let calls = py_calls(&py_log_lines(&log));
    assert!(started.is_ok(), "{started:?}: {calls:#?}");
    let python = python_runtime_bin(&install_path(tmp.path())).join(if cfg!(windows) {
        "python.exe"
    } else {
        "python3"
    });
    let venv = venv_python(
        &home(tmp.path())
            .join(".shinytauri")
            .join("venvs")
            .join("default"),
        Os::current(),
    );
    // The version probe and the venv, by the downloaded Python; the check,
    // pip and the launch, by its venv.
    assert!(
        calls
            .iter()
            .any(|call| call.by(&python) && call.argv.contains(" -c ")),
        "{calls:#?}"
    );
    assert!(
        calls.iter().any(|call| call.by(&python) && call.is_venv()),
        "{calls:#?}"
    );
    for (what, ran) in [
        ("the check", PyCall::is_check as fn(&PyCall) -> bool),
        ("pip", PyCall::is_pip),
        ("the launch", PyCall::is_launch),
    ] {
        assert!(
            calls.iter().any(|call| call.by(&venv) && ran(call)),
            "{what} did not run: {calls:#?}"
        );
    }
    for call in &calls {
        assert!(
            call.by(&python) || call.by(&venv),
            "another Python ran: {call:#?}"
        );
        assert!(
            !same_folder(&call.cwd, &inherited),
            "ran in the inherited folder: {call:#?}"
        );
        assert!(unset_home(call), "saw PYTHONHOME: {call:#?}");
    }
}

/// Whether the call ran without `PYTHONHOME`.
fn unset_home(call: &PyCall) -> bool {
    call.env.contains(" PYTHONHOME=unset ")
}

fn home(tmp: &Path) -> PathBuf {
    tmp.join("home")
}

/// Where the wrapper puts the Python that the manifest names as
/// `~/.shinytauri/runtimes/Python-3.14.10`.
fn install_path(tmp: &Path) -> PathBuf {
    home_runtime(&home(tmp), PY_RUNTIME)
}

/// Starts an `auto-download` app in `<tmp>/app` whose runtime manifest names
/// a Python that a server on 127.0.0.1 serves, with no Python on the PATH or
/// in the common locations, and whose `pyjokes` is missing, then stops it.
async fn start_downloaded_python(tmp: &Path) -> Result<u16, StartError> {
    let app = tmp.join("app");
    std::fs::create_dir_all(&app).expect("the app folder");
    let log = tmp.join("fake-py.log");
    let archive = python_runtime_tarball(json!({
        "mode": "serve",
        "missing": ["pyjokes"],
        "log": log.to_string_lossy(),
    }));
    let server = serve(vec![status(200), ok(&archive)]);
    let manifest = manifest_json(
        "python",
        &server.url("/cpython-3.14.10.tar.gz"),
        &tilde_runtime(PY_RUNTIME),
        Some(&sha256_hex(&archive)),
    );
    std::fs::write(app.join("runtime-manifest.json"), manifest.to_string())
        .expect("write runtime-manifest.json");
    let dependencies = json!({
        "schema_version": "2",
        "language": "python",
        "packages": ["shiny", "pyjokes"],
        "requirements": ["shiny>=1.8", "pyjokes==0.8.3"],
    });
    std::fs::write(app.join("dependencies.json"), dependencies.to_string())
        .expect("write dependencies.json");
    let missing = tmp.join("no-such").join("python3").into_os_string();
    let discovery = PyDiscovery {
        commands: Vec::new(),
        roots: PythonRoots {
            windows_store: None,
            windows_dirs: Vec::new(),
            mac_fixed: Vec::new(),
            linux_fixed: Vec::new(),
        },
        fallback: missing,
        os: Os::current(),
    };
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port")
        .port();
    let py = NativePy::new(app, port, Duration::from_secs(20), discovery)
        .with_home(home(tmp))
        .with_settings(Settings {
            auto_download: true,
            system_strategy: false,
            ..Settings::default()
        })
        .with_limits(Limits {
            download: DownloadLimits {
                allow_http: true,
                ..DownloadLimits::default()
            },
            ..Limits::default()
        });
    let status_log = StatusLog::new();
    let started = timeout(LIMIT, py.start(Arc::clone(&status_log)))
        .await
        .expect("the start ends");
    py.stop(&status_log).await;
    started
}
