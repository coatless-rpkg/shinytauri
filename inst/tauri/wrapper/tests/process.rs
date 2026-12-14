//! Process groups and their stop rules, the child spec, the tool runner, the
//! short runner, the probe helper and the detached starts, run against the
//! fake `Rscript`.

mod common;

use std::net::TcpStream;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use shinytauri_wrapper::container::label_from_inspect;
use shinytauri_wrapper::engine::{ServerInfo, parse_server};
use shinytauri_wrapper::process::{
    self, Cancel, ChildSpec, DetachedEnd, ExitInfo, Pipes, Probe, STDERR_TAIL_BYTES, STOP_GRACE,
    Supervised, ToolEnd, ToolRun, cancel_pair, launch_detached, run_probe, run_short, run_tool,
    start_detached,
};
use shinytauri_wrapper::py_launch::parse_missing;
use shinytauri_wrapper::r_launch::{InstallerOptions, VERSION_PROBE, installer_code};
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, BufReader, Lines};
use tokio::process::ChildStderr;
use tokio::sync::RwLock;
use tokio::time::{sleep, timeout};

use common::{backend, built_fake, fake_r, log_lines, pid_alive, same_folder, wait_until};

/// `kill_registered_groups()` kills every group this test binary has
/// started, so the test that calls it holds this lock alone and every other
/// test shares it.
static GROUPS: RwLock<()> = RwLock::const_new(());

/// How long a test waits for the fake to do what its settings say.
const LIMIT: Duration = Duration::from_secs(10);

/// A fake `Rscript` started on `shiny::runApp()` code.
struct Started {
    dir: TempDir,
    child: Supervised,
    pipes: Pipes,
}

/// A port nothing listens on, another one at each call. It is below the ports
/// that a system picks from (32768 on Linux, 49152 elsewhere), so no test that
/// runs at the same time gets it before the fake does. Two runs of these tests
/// start at different ports. The check does not bind the port: a program that
/// another test starts at that moment would hold it until it runs, and the
/// fake could not bind it.
fn free_port() -> u16 {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let first = std::process::id() % 100 * 100;
    (0..1000)
        .map(|_| 20_000 + (first + NEXT.fetch_add(1, Ordering::Relaxed)) % 10_000)
        .filter_map(|port| u16::try_from(port).ok())
        .find(|port| TcpStream::connect(("127.0.0.1", *port)).is_err())
        .expect("a free port")
}

/// A fake `Rscript` in a new temporary folder, with these settings, and the
/// spec that runs `shiny::runApp()` code with it.
fn app(cfg: Value) -> (TempDir, ChildSpec) {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let rscript = fake_r(dir.path(), cfg);
    let code = format!(
        "shiny::runApp('app', port = {}, host = '127.0.0.1', launch.browser = FALSE)",
        free_port()
    );
    (dir, ChildSpec::new(rscript).arg("-e").arg(code))
}

fn start(cfg: Value) -> Started {
    let (dir, spec) = app(cfg);
    let (child, pipes) = process::start_group(&spec).expect("start the fake");
    Started { dir, child, pipes }
}

/// The child's stderr as lines. The caller keeps it, so the pipe stays open.
fn stderr_lines(started: &mut Started) -> Lines<BufReader<ChildStderr>> {
    let stderr = started.pipes.stderr.take().expect("stderr is piped");
    BufReader::new(stderr).lines()
}

async fn wait_for_line(lines: &mut Lines<BufReader<ChildStderr>>, text: &str) {
    let mut said = Vec::new();
    let found = timeout(LIMIT, async {
        while let Some(line) = lines.next_line().await.expect("read stderr") {
            let hit = line.contains(text);
            said.push(line);
            if hit {
                return true;
            }
        }
        false
    })
    .await;
    assert_eq!(found, Ok(true), "stderr never said {text:?}, but {said:?}");
}

/// The pid in the first `<kind> <pid> ...` line of the fake's log.
fn logged_pid(dir: &Path, kind: &str) -> Option<u32> {
    log_lines(dir).iter().find_map(|line| {
        let rest = line.strip_prefix(kind)?.strip_prefix(' ')?;
        rest.split(' ').next()?.parse().ok()
    })
}

#[tokio::test]
async fn exit_info_reports_the_code() {
    let _shared = GROUPS.read().await;
    let started = start(json!({"mode": "crash"}));
    let exit = timeout(LIMIT, started.child.exited())
        .await
        .expect("the fake exits");
    assert_eq!(
        exit,
        ExitInfo {
            code: Some(1),
            signal: None
        }
    );
}

#[cfg(unix)]
#[tokio::test]
async fn exit_info_reports_the_signal() {
    let _shared = GROUPS.read().await;
    let started = start(json!({"mode": "signal"}));
    let exit = timeout(LIMIT, started.child.exited())
        .await
        .expect("the fake exits");
    assert_eq!(exit.signal.as_deref(), Some("SIGKILL"));
    assert_eq!(exit.code, None);
}

#[tokio::test]
async fn stderr_is_piped() {
    let _shared = GROUPS.read().await;
    let mut started = start(json!({"mode": "serve"}));
    let mut stderr = stderr_lines(&mut started);
    let first = timeout(LIMIT, stderr.next_line())
        .await
        .expect("a stderr line")
        .expect("read stderr");
    assert_eq!(first.as_deref(), Some("Loading required package: shiny"));
    timeout(LIMIT, started.child.stop(STOP_GRACE))
        .await
        .expect("stop");
}

#[tokio::test]
async fn stop_ends_the_child_and_its_children() {
    let _shared = GROUPS.read().await;
    let started = start(json!({"mode": "child"}));
    let dir = started.dir.path();
    assert!(
        wait_until(|| logged_pid(dir, "child").is_some(), LIMIT).await,
        "the fake never logged its child: {:?}",
        log_lines(dir)
    );
    let grandchild = logged_pid(dir, "child").expect("the child's pid");
    let pid = started.child.pid();
    assert!(pid_alive(pid) && pid_alive(grandchild));

    timeout(LIMIT, started.child.stop(STOP_GRACE))
        .await
        .expect("stop");
    assert!(
        wait_until(
            || !pid_alive(pid) && !pid_alive(grandchild),
            Duration::from_secs(2)
        )
        .await,
        "still alive: {pid} {}, {grandchild} {}",
        pid_alive(pid),
        pid_alive(grandchild)
    );
}

#[cfg(unix)]
#[tokio::test]
async fn stop_uses_sigkill_after_the_grace_period() {
    use std::time::Instant;

    let _shared = GROUPS.read().await;
    let mut started = start(json!({"mode": "ignore-term"}));
    let mut stderr = stderr_lines(&mut started);
    wait_for_line(&mut stderr, "Listening on").await;

    let began = Instant::now();
    let exit = timeout(LIMIT, started.child.stop(STOP_GRACE))
        .await
        .expect("stop");
    let took = began.elapsed();
    assert!(
        took >= Duration::from_millis(450) && took <= Duration::from_secs(3),
        "stop took {took:?}"
    );
    assert_eq!(exit.signal.as_deref(), Some("SIGKILL"));
}

#[tokio::test]
async fn stop_twice_gives_the_same_exit() {
    let _shared = GROUPS.read().await;
    let mut started = start(json!({"mode": "serve"}));
    let mut stderr = stderr_lines(&mut started);
    wait_for_line(&mut stderr, "Listening on").await;

    let first = timeout(LIMIT, started.child.stop(STOP_GRACE))
        .await
        .expect("stop");
    let second = timeout(Duration::from_millis(100), started.child.stop(STOP_GRACE))
        .await
        .expect("the second stop returns at once");
    assert_eq!(second, first);
}

#[cfg(unix)]
#[tokio::test]
async fn kill_registered_groups_ends_them() {
    let _alone = GROUPS.write().await;
    let started = start(json!({"mode": "hang"}));
    let dir = started.dir.path();
    assert!(
        wait_until(|| logged_pid(dir, "run").is_some(), LIMIT).await,
        "the fake never started: {:?}",
        log_lines(dir)
    );
    let pid = started.child.pid();
    assert!(pid_alive(pid));

    process::kill_registered_groups();
    assert!(
        wait_until(|| !pid_alive(pid), Duration::from_secs(2)).await,
        "{pid} is still alive"
    );
}

/// `fake_r` links the built example where it can, so no process ever holds
/// the fake open for writing. Linux refuses to start such a file (ETXTBSY),
/// and a child that another test thread starts during a copy keeps the
/// copy's write descriptor until it runs its own program.
/// macOS gets a copy; see `place_fake`.
#[cfg(target_os = "linux")]
#[test]
fn fake_r_links_the_built_example() {
    use std::os::unix::fs::MetadataExt;

    let dir = tempfile::tempdir().expect("a temporary folder");
    let built = std::fs::metadata(built_fake()).expect("the built fake");
    let folder = std::fs::metadata(dir.path()).expect("the temporary folder");
    if folder.dev() != built.dev() {
        eprintln!("skipped: the temporary folder and the built fake are on different filesystems");
        return;
    }
    let fake = std::fs::metadata(fake_r(dir.path(), json!({}))).expect("the fake");
    assert_eq!((fake.dev(), fake.ino()), (built.dev(), built.ino()));
}

/// A second `fake_r` on one folder replaces the fake and its settings, and
/// leaves the built example whole: copying over a link would empty the file
/// the two names share.
#[test]
fn fake_r_twice_keeps_the_built_example() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let built = built_fake();
    let size = std::fs::metadata(&built).expect("the built fake").len();
    fake_r(dir.path(), json!({"version": "4.5.0"}));
    let rscript = fake_r(dir.path(), json!({"version": "4.6.1"}));
    let after = std::fs::metadata(&built).expect("the built fake").len();
    assert_eq!(after, size, "the built example changed size");
    let out = std::process::Command::new(&rscript)
        .arg("--version")
        .output()
        .expect("run the fake");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "Rscript (R) version 4.6.1 (2026-10-29)\n"
    );
}

/// A fake `Rscript` in a new temporary folder, with these settings, and the
/// spec that runs its installer for `rematch` from a code file in that
/// folder, as the wrapper does.
fn installer(cfg: Value) -> (TempDir, ChildSpec) {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let rscript = fake_r(dir.path(), cfg);
    let options = InstallerOptions {
        lib: None,
        repos: &[],
        pid_file: None,
        index_dir: None,
        if_still_missing: false,
    };
    let file = dir.path().join("install.R");
    let code = installer_code("rematch", &options);
    std::fs::write(&file, format!("{code}\n")).expect("write the code file");
    (dir, ChildSpec::new(rscript).arg(file))
}

/// `run_tool`, failing the test if it has not ended after `LIMIT`.
async fn run_within_limit(spec: &ChildSpec, limit: Option<Duration>, cancel: &Cancel) -> ToolRun {
    timeout(LIMIT, run_tool(spec, limit, cancel))
        .await
        .expect("the tool run ends")
}

fn exited_with(code: i64) -> ToolEnd {
    ToolEnd::Exited(ExitInfo {
        code: Some(code),
        signal: None,
    })
}

#[tokio::test]
async fn start_group_uses_the_spec() {
    let _shared = GROUPS.read().await;
    let dir = tempfile::tempdir().expect("a temporary folder");
    let rscript = fake_r(dir.path(), json!({}));
    let work = dir.path().join("work");
    std::fs::create_dir(&work).expect("make the working folder");
    // R_PROFILE is set first, so the removal shows even when this process
    // has no R_PROFILE to pass on. The elapsed-time variable is removed so
    // the line does not depend on this process's environment.
    let spec = ChildSpec::new(rscript)
        .args(["-e", VERSION_PROBE])
        .env("R_PROFILE", "/p/Rprofile")
        .env("R_ENVIRON", "/e/Renviron")
        .env_remove("R_PROFILE")
        .env_remove("_R_INSTALL_PACKAGES_ELAPSED_TIMEOUT_")
        .cwd(&work);
    let (child, _pipes) = process::start_group(&spec).expect("start the fake");
    let exit = timeout(LIMIT, child.exited())
        .await
        .expect("the fake exits");
    assert_eq!(exit.code, Some(0), "{exit:?}");

    let log = log_lines(dir.path());
    let cwd = log
        .iter()
        .find_map(|line| line.strip_prefix("cwd "))
        .unwrap_or_else(|| panic!("no cwd line in {log:?}"));
    assert!(same_folder(cwd, &work), "{cwd} is not {}", work.display());
    let env =
        "env R_PROFILE=unset R_ENVIRON=/e/Renviron _R_INSTALL_PACKAGES_ELAPSED_TIMEOUT_=unset"
            .to_owned();
    assert!(log.contains(&env), "no {env:?} in {log:?}");
}

#[tokio::test]
async fn run_tool_keeps_15_lines_and_the_exit() {
    let _shared = GROUPS.read().await;
    let lines: Vec<String> = (1..=20).map(|n| format!("line {n}")).collect();
    let (_dir, spec) = installer(json!({
        "install": "fail",
        "install_lines": lines,
        "install_stream": "stderr",
    }));
    let run = run_within_limit(&spec, Some(LIMIT), &Cancel::never()).await;
    assert_eq!(run.end, exited_with(1));
    assert_eq!(run.ring, lines[5..]);
    assert_eq!(run.stdout, "");
}

#[tokio::test]
async fn run_tool_reads_both_streams() {
    let _shared = GROUPS.read().await;
    let (_dir, spec) = installer(json!({
        "install": "fail",
        "install_lines": ["out", "err"],
        "install_stream": "both",
    }));
    let run = run_within_limit(&spec, Some(LIMIT), &Cancel::never()).await;
    assert_eq!(run.end, exited_with(1));
    let mut ring = run.ring.clone();
    ring.sort();
    assert_eq!(ring, ["err", "out"], "{run:?}");
    assert_eq!(run.stdout, "out\n");
}

#[tokio::test]
async fn run_tool_without_a_limit_waits_for_the_exit() {
    let _shared = GROUPS.read().await;
    let (_dir, spec) = installer(json!({"install": "fail", "install_lines": ["x"]}));
    let run = run_within_limit(&spec, None, &Cancel::never()).await;
    assert_eq!(run.end, exited_with(1));
    assert_eq!(run.ring, ["x"]);
}

#[tokio::test]
async fn run_tool_stops_at_the_limit() {
    let _shared = GROUPS.read().await;
    let (dir, spec) = installer(json!({"install": "hang"}));
    let began = Instant::now();
    let run = run_within_limit(&spec, Some(Duration::from_secs(1)), &Cancel::never()).await;
    let took = began.elapsed();
    assert_eq!(run.end, ToolEnd::TimedOut);
    assert!(
        took >= Duration::from_secs(1) && took < Duration::from_secs(5),
        "the run took {took:?}"
    );
    assert_gone(dir.path()).await;
}

/// The time limit ends the processes R started too, as it ends R: its
/// process group on Unix, its Job Object on Windows.
#[tokio::test]
async fn run_tool_stops_the_installers_children_at_the_limit() {
    let _shared = GROUPS.read().await;
    let (dir, spec) = installer(json!({"install": "child"}));
    let run = run_within_limit(&spec, Some(Duration::from_secs(1)), &Cancel::never()).await;
    assert_eq!(run.end, ToolEnd::TimedOut, "{run:?}");
    let log = log_lines(dir.path());
    let pid = logged_pid(dir.path(), "pid").unwrap_or_else(|| panic!("no pid in {log:?}"));
    let child = logged_pid(dir.path(), "child").unwrap_or_else(|| panic!("no child in {log:?}"));
    assert!(
        wait_until(
            || !pid_alive(pid) && !pid_alive(child),
            Duration::from_secs(2)
        )
        .await,
        "still alive: {pid} {}, {child} {}",
        pid_alive(pid),
        pid_alive(child)
    );
}

/// The group wait gives `false` once its limit passes with a process
/// still in the group, and `true` once the group has ended.
#[cfg(unix)]
#[tokio::test]
async fn the_group_wait_ends_with_the_group_or_its_limit() {
    let _shared = GROUPS.read().await;
    let (dir, spec) = installer(json!({"install": "hang"}));
    let (child, _pipes) = process::start_group(&spec).expect("start the fake");
    assert!(
        wait_until(|| logged_pid(dir.path(), "pid").is_some(), LIMIT).await,
        "the fake never started: {:?}",
        log_lines(dir.path())
    );
    let began = Instant::now();
    let ended = process::wait_for_group_end(child.pid(), Duration::from_millis(200)).await;
    let took = began.elapsed();
    assert!(!ended, "the group ended while the fake ran");
    assert!(
        took >= Duration::from_millis(200) && took < Duration::from_secs(2),
        "the wait took {took:?}"
    );

    timeout(LIMIT, child.stop(STOP_GRACE)).await.expect("stop");
    let ended = process::wait_for_group_end(child.pid(), Duration::from_secs(2)).await;
    assert!(ended, "the group did not end");
}

#[tokio::test]
async fn run_tool_stops_when_cancelled() {
    let _shared = GROUPS.read().await;
    let (dir, spec) = installer(json!({"install": "hang"}));
    let (handle, cancel) = cancel_pair();
    let canceller = async {
        sleep(Duration::from_millis(300)).await;
        // The fake must be running, so that the cancel is what ends it.
        assert!(
            wait_until(|| logged_pid(dir.path(), "pid").is_some(), LIMIT).await,
            "the fake never started: {:?}",
            log_lines(dir.path())
        );
        handle.cancel();
        Instant::now()
    };
    let (run, cancelled_at) = timeout(LIMIT, async {
        tokio::join!(run_tool(&spec, None, &cancel), canceller)
    })
    .await
    .expect("the cancel ends the run");
    let took = cancelled_at.elapsed();
    assert_eq!(run.end, ToolEnd::Cancelled);
    assert!(took < Duration::from_secs(3), "the cancel took {took:?}");
    assert_gone(dir.path()).await;
}

#[tokio::test]
async fn run_tool_does_not_start_when_already_cancelled() {
    let _shared = GROUPS.read().await;
    let (dir, spec) = installer(json!({"install": "hang"}));
    let (handle, cancel) = cancel_pair();
    handle.cancel();
    let run = run_within_limit(&spec, None, &cancel).await;
    assert_eq!(run.end, ToolEnd::Cancelled);
    assert!(run.ring.is_empty() && run.stdout.is_empty(), "{run:?}");
    assert_eq!(log_lines(dir.path()), Vec::<String>::new());
}

#[tokio::test]
async fn run_tool_reports_a_program_that_will_not_start() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let missing = dir.path().join("no-such");
    let expected = std::process::Command::new(&missing)
        .spawn()
        .expect_err("a missing program does not start")
        .to_string();
    let run = run_within_limit(&ChildSpec::new(&missing), None, &Cancel::never()).await;
    assert_eq!(run.end, ToolEnd::NotStarted(expected));
    assert!(run.ring.is_empty() && run.stdout.is_empty(), "{run:?}");
}

#[tokio::test]
async fn run_short_returns_stdout() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let rscript = fake_r(dir.path(), json!({}));
    let probe = ChildSpec::new(&rscript).args(["-e", VERSION_PROBE]);
    assert_eq!(run_short(&probe, LIMIT).await, Ok("4.6.2".to_owned()));

    fake_r(dir.path(), json!({"version_fails": true}));
    let failed = run_short(&probe, LIMIT).await;
    let why = failed.expect_err("a failed probe gives the reason");
    assert!(why.starts_with("it ended with "), "{why}");
}

/// The engine's error text tells a container that has gone from an
/// engine that fails, and `run_short` alone drops it.
#[cfg(unix)]
#[tokio::test]
async fn a_short_run_can_keep_the_error_text() {
    use shinytauri_wrapper::process::run_short_or_stderr;

    let spec = |script: &str| ChildSpec::new("/bin/sh").args(["-c", script]);
    assert_eq!(
        run_short_or_stderr(&spec("echo out; echo err >&2"), LIMIT).await,
        Ok("out\n".to_owned())
    );
    let failed = run_short_or_stderr(&spec("echo out; echo err >&2; exit 3"), LIMIT).await;
    let failed = failed.expect_err("a failed run gives the reason");
    assert_eq!(failed.reason, "it ended with exit status: 3");
    assert_eq!(failed.stderr, "err\n");

    let limit = Duration::from_millis(100);
    let late = run_short_or_stderr(&spec("echo err >&2; exec sleep 30"), limit).await;
    let late = late.expect_err("a run past its limit gives the reason");
    assert_eq!(late.reason, "no answer within 0.1 seconds");
    assert_eq!(late.stderr, "");
}

/// A short run that prints one `stats` line once the file `go` is in its
/// folder.
#[cfg(unix)]
fn waiting_stats() -> (TempDir, ChildSpec) {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let script = "echo $$ >pid.new; mv pid.new pid
        while [ ! -e go ]; do sleep 0.02; done
        echo '12.5%;100MiB / 1GiB'";
    let spec = ChildSpec::new("/bin/sh")
        .args(["-c", script])
        .cwd(dir.path());
    (dir, spec)
}

/// The process id of the [`waiting_stats`] in `dir`, once it runs.
#[cfg(unix)]
async fn waiting_pid(dir: &Path) -> u32 {
    let file = dir.join("pid");
    assert!(wait_until(|| file.exists(), LIMIT).await, "it never ran");
    let pid = std::fs::read_to_string(file).expect("its process id");
    pid.trim().parse().expect("a process id")
}

/// The App window row leaves the engine's `stats` and every other
/// short run out while they run. One that has ended, run too long or been
/// dropped is no longer listed.
#[cfg(unix)]
#[tokio::test]
async fn the_app_window_row_leaves_out_a_short_run() {
    use shinytauri_wrapper::backend::UsageTarget;
    use shinytauri_wrapper::process::started_pids;
    use shinytauri_wrapper::usage::{ServerReading, read_server, shell_pids};
    use shinytauri_wrapper::usage_procs::read_table;

    let (dir, spec) = waiting_stats();
    let reading = tokio::spawn(read_server(UsageTarget::Container {
        label: "Container",
        spec,
        id: "c1".to_owned(),
    }));
    let pid = waiting_pid(dir.path()).await;
    let table = read_table().expect("the process table");
    let app = |started: &[u32]| shell_pids(&table, std::process::id(), started, &[], None);
    assert!(app(&[]).contains(&pid), "{pid} is not this process's child");
    let started = started_pids();
    assert!(!app(&started).contains(&pid), "{pid} is not in {started:?}");
    std::fs::write(dir.path().join("go"), "").expect("let it end");
    let reading = reading.await.expect("the reading ends");
    assert!(
        matches!(&reading, ServerReading::Running { reading, .. }
            if reading.cpu_percent == Some(12.5)),
        "{reading:?}"
    );
    assert!(!started_pids().contains(&pid), "{pid} has ended");

    let (dir, spec) = waiting_stats();
    let limit = Duration::from_secs(2);
    let late = tokio::spawn(async move { run_short(&spec, limit).await });
    let pid = waiting_pid(dir.path()).await;
    assert!(started_pids().contains(&pid), "{pid} runs");
    let late = late.await.expect("the run ends");
    assert_eq!(late, Err("no answer within 2 seconds".to_owned()));
    assert!(!started_pids().contains(&pid), "{pid} ran too long");

    let (dir, spec) = waiting_stats();
    let dropped = tokio::spawn(async move { run_short(&spec, LIMIT).await });
    let pid = waiting_pid(dir.path()).await;
    assert!(started_pids().contains(&pid), "{pid} runs");
    dropped.abort();
    assert!(dropped.await.is_err_and(|end| end.is_cancelled()));
    assert!(!started_pids().contains(&pid), "{pid} was dropped");
}

/// On Linux, a child that the tool runner or the short runner starts inside an
/// AppImage gets the user's own search paths and no `PYTHONHOME` under APPDIR,
/// unless it is a bundled runtime's; elsewhere nothing changes. The spec
/// carries the AppImage's variables, since the change reads the environment
/// the child would get.
#[cfg(unix)]
#[tokio::test]
async fn a_child_in_an_appimage_gets_the_users_search_paths() {
    let _shared = GROUPS.read().await;
    let script = r#"printf '%s|%s\n' "${LD_LIBRARY_PATH-unset}" "${PYTHONHOME-unset}""#;
    let spec = ChildSpec::new("/bin/sh")
        .args(["-c", script])
        .env("APPDIR", "/tmp/.mount_t")
        .env("LD_LIBRARY_PATH", "/tmp/.mount_t/usr/lib/:/opt/mine:")
        .env("PYTHONHOME", "/tmp/.mount_t/usr/");
    let image = "/tmp/.mount_t/usr/lib/:/opt/mine:|/tmp/.mount_t/usr/\n";
    let expected = if cfg!(target_os = "linux") {
        "/opt/mine|unset\n"
    } else {
        image
    };
    assert_eq!(run_short(&spec, LIMIT).await.as_deref(), Ok(expected));
    let run = run_within_limit(&spec, Some(LIMIT), &Cancel::never()).await;
    assert_eq!(run.end, exited_with(0));
    assert_eq!(run.stdout, expected);

    let bundled = spec.keep_image_env();
    assert_eq!(run_short(&bundled, LIMIT).await.as_deref(), Ok(image));
    let run = run_within_limit(&bundled, Some(LIMIT), &Cancel::never()).await;
    assert_eq!(run.stdout, image);
}

/// Waits until the fake's process, by the pid it logged, is gone.
async fn assert_gone(dir: &Path) {
    let pid = logged_pid(dir, "pid")
        .unwrap_or_else(|| panic!("the fake logged no pid: {:?}", log_lines(dir)));
    assert!(
        wait_until(|| !pid_alive(pid), Duration::from_secs(2)).await,
        "{pid} is still alive"
    );
}

/// `run_probe`, failing the test if it has not ended after `LIMIT`.
async fn probe_within_limit(spec: &ChildSpec, limit: Option<Duration>, cancel: &Cancel) -> Probe {
    timeout(LIMIT, run_probe(spec, limit, cancel))
        .await
        .expect("the probe ends")
}

#[tokio::test]
async fn run_probe_keeps_stdout_stderr_and_the_code() {
    let _shared = GROUPS.read().await;
    let (_dir, spec) = installer(json!({
        "install": "fail",
        "install_lines": ["a", "b"],
        "install_stream": "stdout",
    }));
    let probe = probe_within_limit(&spec, Some(LIMIT), &Cancel::never()).await;
    assert_eq!(probe.end, exited_with(1));
    assert!(probe.stdout.ends_with("a\nb\n"), "{probe:?}");
    assert!(!probe.succeeded());
    assert_eq!(probe.code(), Some(1));

    let (_dir, spec) = installer(json!({
        "install": "fail",
        "install_lines": ["a", "b"],
        "install_stream": "stderr",
    }));
    let probe = probe_within_limit(&spec, Some(LIMIT), &Cancel::never()).await;
    assert_eq!(probe.end, exited_with(1));
    assert!(probe.stderr.ends_with("a\nb\n"), "{probe:?}");
}

#[tokio::test]
async fn run_probe_keeps_the_last_mib_of_each_stream() {
    let _shared = GROUPS.read().await;
    let line = "x".repeat(1000);
    let last = format!("{line}\n");
    for stream in ["stdout", "stderr"] {
        let (_dir, spec) = installer(json!({
            "install_lines": vec![line.as_str(); 1200],
            "install_stream": stream,
        }));
        let probe = probe_within_limit(&spec, Some(LIMIT), &Cancel::never()).await;
        assert!(probe.succeeded(), "{stream}: {:?}", probe.end);
        let kept = if stream == "stdout" {
            &probe.stdout
        } else {
            &probe.stderr
        };
        // 1200 lines of 1001 bytes are more than 1 MiB, so the start is cut.
        assert!(
            kept.len() <= STDERR_TAIL_BYTES && kept.len() > STDERR_TAIL_BYTES - last.len(),
            "{stream}: {} bytes",
            kept.len()
        );
        assert!(
            kept.ends_with(&last),
            "{stream} does not end with the last line"
        );
    }
}

/// A one-line JSON text far longer than a piece,
/// which the fake's version probe prints with no line end, reaches the
/// parsers whole through both runners.
#[tokio::test]
async fn a_long_json_line_reaches_the_parsers_whole() {
    let _shared = GROUPS.read().await;
    let pad = "x".repeat(10_000);
    let label = format!(r#"{{"io.shinytauri.dockerfile":"abc123","pad":"{pad}"}}"#);
    let server = format!(r#"{{"Os":"linux","Version":"29.0.0","pad":"{pad}"}}"#);
    let names: Vec<String> = (0..1000).map(|n| format!("pkg{n:04}")).collect();
    let missing = serde_json::to_string(&names).expect("a JSON list");

    let mut outputs = Vec::new();
    for json in [&label, &server, &missing] {
        assert!(json.len() >= 10_000, "{} bytes", json.len());
        let dir = tempfile::tempdir().expect("a temporary folder");
        let rscript = fake_r(dir.path(), json!({"version": json}));
        let spec = ChildSpec::new(rscript).args(["-e", VERSION_PROBE]);
        let run = run_within_limit(&spec, Some(LIMIT), &Cancel::never()).await;
        assert_eq!(run.end, exited_with(0));
        let probe = probe_within_limit(&spec, Some(LIMIT), &Cancel::never()).await;
        assert_eq!(probe.end, exited_with(0));
        let line = format!("{json}\n");
        assert!(run.stdout == line, "run_tool's stdout differs");
        assert!(probe.stdout == line, "run_probe's stdout differs");
        outputs.push([run.stdout, probe.stdout]);
    }

    let server_info = ServerInfo {
        os: Some("linux".to_owned()),
        version: Some("29.0.0".to_owned()),
    };
    for stdout in &outputs[0] {
        assert_eq!(label_from_inspect(stdout).as_deref(), Some("abc123"));
    }
    for stdout in &outputs[1] {
        assert_eq!(parse_server(stdout), server_info);
    }
    for stdout in &outputs[2] {
        assert_eq!(parse_missing(stdout).as_ref(), Some(&names));
    }
}

#[tokio::test]
async fn run_probe_stops_at_the_limit() {
    let _shared = GROUPS.read().await;
    let (dir, spec) = installer(json!({"install": "hang"}));
    let began = Instant::now();
    let probe = probe_within_limit(&spec, Some(Duration::from_secs(1)), &Cancel::never()).await;
    let took = began.elapsed();
    assert_eq!(probe.end, ToolEnd::TimedOut);
    assert_eq!(probe.code(), None);
    assert!(
        took >= Duration::from_secs(1) && took < Duration::from_secs(5),
        "the probe took {took:?}"
    );
    assert_gone(dir.path()).await;
}

#[tokio::test]
async fn run_probe_stops_when_cancelled() {
    let _shared = GROUPS.read().await;
    let (dir, spec) = installer(json!({"install": "hang"}));
    let (handle, cancel) = cancel_pair();
    let canceller = async {
        sleep(Duration::from_millis(300)).await;
        // The fake must be running, so that the cancel is what ends it.
        assert!(
            wait_until(|| logged_pid(dir.path(), "pid").is_some(), LIMIT).await,
            "the fake never started: {:?}",
            log_lines(dir.path())
        );
        handle.cancel();
    };
    let (probe, ()) = timeout(LIMIT, async {
        tokio::join!(run_probe(&spec, None, &cancel), canceller)
    })
    .await
    .expect("the cancel ends the probe");
    assert_eq!(probe.end, ToolEnd::Cancelled);
    assert_gone(dir.path()).await;
}

#[tokio::test]
async fn run_probe_does_not_start_when_already_cancelled() {
    let _shared = GROUPS.read().await;
    let (dir, spec) = installer(json!({"install": "hang"}));
    let (handle, cancel) = cancel_pair();
    handle.cancel();
    let probe = probe_within_limit(&spec, None, &cancel).await;
    assert_eq!(probe.end, ToolEnd::Cancelled);
    assert!(
        probe.stdout.is_empty() && probe.stderr.is_empty(),
        "{probe:?}"
    );
    assert_eq!(log_lines(dir.path()), Vec::<String>::new());
}

#[tokio::test]
async fn run_probe_reports_a_program_that_will_not_start() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let missing = ChildSpec::new(dir.path().join("no-such-program"));
    let probe = probe_within_limit(&missing, None, &Cancel::never()).await;
    assert!(matches!(probe.end, ToolEnd::NotStarted(_)), "{probe:?}");
    assert_eq!(probe.code(), None);
    assert!(
        probe.stdout.is_empty() && probe.stderr.is_empty(),
        "{probe:?}"
    );
}

/// The installer of a fake `Rscript` that prints `boom` to stderr and
/// exits with code 1.
fn failing_installer() -> (TempDir, ChildSpec) {
    installer(json!({
        "install": "fail",
        "install_stream": "stderr",
        "install_lines": ["boom"],
    }))
}

#[tokio::test]
async fn a_detached_child_gives_its_code_and_stderr() {
    let _shared = GROUPS.read().await;
    let (_dir, spec) = failing_installer();
    let detached = start_detached(&spec, true).expect("start the fake");
    assert_eq!(
        detached.wait(Some(LIMIT)).await,
        DetachedEnd::Exited {
            code: Some(1),
            stderr: "boom\n".to_owned()
        }
    );
}

/// A detached child whose stderr is not kept writes it to the null
/// device, so its wait gives the code alone.
#[tokio::test]
async fn a_detached_child_without_stderr_gives_its_code_only() {
    let _shared = GROUPS.read().await;
    let (_dir, spec) = failing_installer();
    let detached = start_detached(&spec, false).expect("start the fake");
    assert_eq!(
        detached.wait(Some(LIMIT)).await,
        DetachedEnd::Exited {
            code: Some(1),
            stderr: String::new()
        }
    );
}

#[tokio::test]
async fn a_detached_child_runs_on_past_the_wait() {
    let _shared = GROUPS.read().await;
    let (_dir, spec) = app(json!({"mode": "hang"}));
    let detached = start_detached(&spec, true).expect("start the fake");
    let pid = detached.pid().expect("the fake's pid");
    assert_eq!(
        detached.wait(Some(Duration::from_millis(300))).await,
        DetachedEnd::Running
    );
    sleep(Duration::from_secs(1)).await;
    assert!(pid_alive(pid), "{pid} has gone");
    backend::kill(pid);
}

/// `kill_registered_groups` ends only the groups `start_group` made,
/// so the container's `stop` and `rm` outlive an exit that calls it.
#[cfg(unix)]
#[tokio::test]
async fn registered_groups_do_not_reach_a_detached_child() {
    let _alone = GROUPS.write().await;
    let (dir, spec) = app(json!({"mode": "hang"}));
    let detached = start_detached(&spec, true).expect("start the fake");
    let pid = detached.pid().expect("the fake's pid");
    assert!(
        wait_until(|| logged_pid(dir.path(), "run").is_some(), LIMIT).await,
        "the fake never started: {:?}",
        log_lines(dir.path())
    );
    process::kill_registered_groups();
    // The wait reaps the fake if it has ended, so a dead fake cannot pass
    // for a live one.
    assert_eq!(
        detached.wait(Some(Duration::from_secs(1))).await,
        DetachedEnd::Running,
        "{pid} has gone"
    );
    backend::kill(pid);
}

#[tokio::test]
async fn launch_detached_returns_at_once() {
    let _shared = GROUPS.read().await;
    let (dir, spec) = app(json!({"mode": "hang"}));
    let began = Instant::now();
    launch_detached(&spec).expect("launch the fake");
    let took = began.elapsed();
    assert!(took < Duration::from_secs(1), "the launch took {took:?}");
    assert!(
        wait_until(|| logged_pid(dir.path(), "pid").is_some(), LIMIT).await,
        "the fake never started: {:?}",
        log_lines(dir.path())
    );
    let pid = logged_pid(dir.path(), "pid").expect("the fake's pid");
    assert!(pid_alive(pid), "{pid} has gone");
    backend::kill(pid);
}

/// A detached child that nothing waits for keeps writing to
/// stderr. With its stderr kept, a reader drains the pipe after the
/// `Detached` is dropped; without, the child writes to the null device.
/// Either way a closed pipe would end it at its first line.
#[cfg(unix)]
#[tokio::test]
async fn a_dropped_detached_child_can_still_write_to_stderr() {
    let _shared = GROUPS.read().await;
    let dir = tempfile::tempdir().expect("a temporary folder");
    let script = "sleep 1; i=0; while [ $i -lt 2000 ]; do echo line >&2; i=$((i+1)); done; \
                  echo done > \"$1\"";
    for (keep_stderr, file) in [(true, "done.txt"), (false, "done2.txt")] {
        let done = dir.path().join(file);
        let spec = ChildSpec::new("/bin/sh")
            .args(["-c", script, "sh"])
            .arg(&done);
        drop(start_detached(&spec, keep_stderr).expect("start the shell"));
        let wrote = wait_until(
            || std::fs::read_to_string(&done).is_ok_and(|text| text == "done\n"),
            Duration::from_secs(5),
        )
        .await;
        assert!(wrote, "keep_stderr {keep_stderr}: {file} never said done");
    }
}

/// For the probe helper and the detached starts: on Linux, a child started
/// from an AppImage gets the user's own search paths and no `PYTHONHOME` under
/// APPDIR; elsewhere nothing changes. As in
/// `a_child_in_an_appimage_gets_the_users_search_paths`, the spec carries the
/// AppImage's variables.
#[cfg(unix)]
#[tokio::test]
async fn detached_children_in_an_appimage_get_the_users_search_paths() {
    let _shared = GROUPS.read().await;
    let dir = tempfile::tempdir().expect("a temporary folder");
    let print = r#"printf '%s|%s\n' "${LD_LIBRARY_PATH-unset}" "${PYTHONHOME-unset}""#;
    let spec = |script: String| {
        ChildSpec::new("/bin/sh")
            .args(["-c", &script, "sh"])
            .arg(dir.path().join("env.txt"))
            .env("APPDIR", "/tmp/.mount_t")
            .env("LD_LIBRARY_PATH", "/tmp/.mount_t/usr/lib/:/opt/mine:")
            .env("PYTHONHOME", "/tmp/.mount_t/usr/")
    };
    let expected = if cfg!(target_os = "linux") {
        "/opt/mine|unset\n"
    } else {
        "/tmp/.mount_t/usr/lib/:/opt/mine:|/tmp/.mount_t/usr/\n"
    };

    let detached = start_detached(&spec(format!("{print} >&2")), true).expect("start the shell");
    assert_eq!(
        detached.wait(Some(LIMIT)).await,
        DetachedEnd::Exited {
            code: Some(0),
            stderr: expected.to_owned()
        }
    );

    let env_txt = dir.path().join("env.txt");
    launch_detached(&spec(format!(
        "{print} > \"$1.part\"; mv \"$1.part\" \"$1\""
    )))
    .expect("launch the shell");
    let written = wait_until(|| env_txt.is_file(), LIMIT).await;
    assert!(written, "env.txt was never written");
    assert_eq!(
        std::fs::read_to_string(&env_txt).expect("read env.txt"),
        expected
    );

    let probe = probe_within_limit(&spec(print.to_owned()), Some(LIMIT), &Cancel::never()).await;
    assert!(probe.succeeded(), "{probe:?}");
    assert_eq!(probe.stdout, expected);
}
