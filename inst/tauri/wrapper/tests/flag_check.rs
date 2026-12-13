//! The flag check: every engine argument list the wrapper builds, run
//! through the real `docker` and `podman` with a host that does not exist,
//! so neither connects, and no answer may name an unknown flag. It is
//! `#[ignore]` and checks nothing unless `SHINYTAURI_FLAG_CHECK=1` is set,
//! never on CI or CRAN:
//!
//! ```text
//! SHINYTAURI_FLAG_CHECK=1 cargo test --test flag_check -- --ignored
//! ```

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use shinytauri_wrapper::container::{self, EngineKind, RunPlan};
use shinytauri_wrapper::r_launch::Os;

/// A host neither engine can reach, as `DOCKER_HOST` and `CONTAINER_HOST`.
const NOWHERE: &str = "unix:///nonexistent/shinytauri.sock";
/// The longest each command may run.
const LIMIT: Duration = Duration::from_secs(20);
/// How long to wait for a command's stderr once it has ended.
const OUTPUT_WAIT: Duration = Duration::from_secs(2);

/// Placeholder values for the lists.
const ID: &str = "0123456789ab";
const SLUG: &str = "my-app";
/// A single-instance key.
const KEY: &str = "d29fd43165f00272";
const LABEL: &str = "abc123abc123";
const IMAGE: &str = "shinytauri/my-app:4.6.2";
const SERVER_PORT: u16 = 3838;
/// The first Windows pipe.
const PIPE: &str = "npipe:////./pipe/docker_engine";

/// What a command printed on stderr, and how it ended.
struct Answer {
    stderr: String,
    /// It exited 0 within [`LIMIT`].
    succeeded: bool,
    /// It was still running at [`LIMIT`] and was killed.
    timed_out: bool,
}

/// `name` in the first folder of the PATH that holds it.
fn on_path(name: &str) -> Option<PathBuf> {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|folder| folder.join(&file))
        .find(|path| path.is_file())
}

/// Runs `program` with `args` and both host variables pointing nowhere,
/// killing it at [`LIMIT`].
fn run(program: &Path, args: &[OsString]) -> Answer {
    let mut child = Command::new(program)
        .args(args)
        .env("DOCKER_HOST", NOWHERE)
        .env("CONTAINER_HOST", NOWHERE)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| panic!("start {}: {error}", program.display()));

    // Read stderr on a thread of its own, so a full pipe never holds the
    // command, and a child of it that keeps the pipe open never holds the
    // check.
    let mut stderr = child.stderr.take().expect("a stderr pipe");
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stderr.read_to_end(&mut bytes);
        let _ = sender.send(bytes);
    });

    let started = Instant::now();
    let (succeeded, timed_out) = loop {
        if let Some(status) = child.try_wait().expect("wait for the command") {
            break (status.success(), false);
        }
        if started.elapsed() >= LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            break (false, true);
        }
        thread::sleep(Duration::from_millis(50));
    };
    let bytes = receiver.recv_timeout(OUTPUT_WAIT).unwrap_or_default();
    Answer {
        stderr: String::from_utf8_lossy(&bytes).into_owned(),
        succeeded,
        timed_out,
    }
}

/// The lists the wrapper sends to `kind` (some are picked by engine), with
/// placeholder values, apart from `buildx version` and the `buildx build` that
/// follows only when it works.
fn lists(kind: EngineKind, folder: &Path) -> Vec<Vec<OsString>> {
    let platform = container::current_platform();
    let context = folder.join("dockerfiles");
    let plan = RunPlan {
        slug: SLUG.to_owned(),
        name: "shinytauri-0123456789abcdef".to_owned(),
        server_port: SERVER_PORT,
        copy: folder.join("app-0011223344556677"),
        volumes: vec!["mydata:/data".to_owned()],
        env: vec![("MODE".to_owned(), "prod".to_owned())],
        image: IMAGE.to_owned(),
        instance: Some(KEY.to_owned()),
    };
    let mut lists = vec![
        container::version_args(),
        container::leftover_args(kind, SLUG),
        container::instance_args(KEY),
        container::running_args(SLUG),
        container::build_args(false, platform, LABEL, IMAGE, &context),
        container::image_inspect_args(IMAGE),
        container::label_inspect_args(IMAGE),
        container::pull_args(platform, IMAGE),
        container::run_args(&plan, Os::current()),
        container::port_args(ID, SERVER_PORT),
        container::logs_follow_args(ID),
        container::logs_tail_args(ID),
        container::wait_args(ID),
        container::inspect_status_args(ID),
        container::stop_args(ID),
        container::rm_args(ID),
    ];
    match kind {
        EngineKind::Docker => lists.extend([
            container::context_inspect_args(),
            container::pipe_info_args(PIPE),
            container::server_version_args(),
        ]),
        EngineKind::Podman => {
            lists.extend([container::machine_inspect_args(), container::info_args()])
        }
    }
    lists
}

/// The problem with `args`' answer, if it names an unknown flag.
fn unknown_flag(engine: &str, args: &[OsString], answer: &Answer) -> Option<String> {
    let stderr = &answer.stderr;
    (stderr.contains("unknown flag") || stderr.contains("unknown shorthand flag"))
        .then(|| format!("{engine} {}: {}", container::args_text(args), stderr.trim()))
}

#[test]
#[ignore = "runs the real docker and podman: set SHINYTAURI_FLAG_CHECK=1 and pass --ignored"]
fn flag_check_finds_no_unknown_flag() {
    if std::env::var_os("SHINYTAURI_FLAG_CHECK").is_none_or(|value| value != "1") {
        eprintln!("SHINYTAURI_FLAG_CHECK is not 1: nothing checked");
        return;
    }
    let engines: Vec<(EngineKind, PathBuf)> = [EngineKind::Docker, EngineKind::Podman]
        .into_iter()
        .filter_map(|kind| on_path(kind.name()).map(|program| (kind, program)))
        .collect();
    assert!(
        !engines.is_empty(),
        "neither docker nor podman is on the PATH"
    );

    let folder = tempfile::tempdir().expect("a temp folder");
    let mut problems = Vec::new();
    for (kind, program) in &engines {
        let engine = kind.name();
        eprintln!("checking {}", program.display());
        let mut lists = lists(*kind, folder.path());
        let buildx = container::buildx_version_args();
        let answer = run(program, &buildx);
        problems.extend(unknown_flag(engine, &buildx, &answer));
        if answer.succeeded {
            let context = folder.path().join("dockerfiles");
            let platform = container::current_platform();
            lists.push(container::build_args(
                true, platform, LABEL, IMAGE, &context,
            ));
        }
        for args in lists {
            let answer = run(program, &args);
            if answer.timed_out {
                eprintln!(
                    "{engine} {}: no answer within {LIMIT:?}",
                    container::args_text(&args)
                );
            }
            problems.extend(unknown_flag(engine, &args, &answer));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
