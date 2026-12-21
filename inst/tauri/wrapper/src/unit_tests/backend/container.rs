use super::*;
use crate::process::ExitInfo;

#[test]
fn limits_default_to_the_constants() {
    let limits = ContainerLimits::default();
    let secs = Duration::from_secs;
    let millis = Duration::from_millis;
    let rows = [
        ("version", limits.version, secs(10)),
        ("machine_inspect", limits.machine_inspect, secs(5)),
        ("podman_info", limits.podman_info, secs(8)),
        ("context_inspect", limits.context_inspect, secs(5)),
        ("pipe_info", limits.pipe_info, secs(5)),
        ("probe", limits.probe, secs(8)),
        ("leftover", limits.leftover, secs(10)),
        ("buildx", limits.buildx, secs(10)),
        ("image_inspect", limits.image_inspect, secs(10)),
        ("pull", limits.pull, secs(600)),
        ("ps", limits.ps, secs(10)),
        ("run", limits.run, secs(120)),
        ("port", limits.port, secs(30)),
        ("logs_tail", limits.logs_tail, secs(10)),
        ("log_end", limits.log_end, secs(1)),
        ("inspect", limits.inspect, secs(10)),
        ("remove", limits.remove, secs(15)),
        ("stop_margin", limits.stop_margin, millis(500)),
        ("lock_retry", limits.lock_retry, millis(100)),
        ("wait_restart_delay", limits.wait_restart_delay, secs(1)),
        ("wait_restart_window", limits.wait_restart_window, secs(60)),
        ("status_window", limits.status_window, millis(250)),
        ("ready_interval", limits.ready_interval, millis(1000)),
    ];
    for (name, limit, want) in rows {
        assert_eq!(limit, want, "{name}");
    }
    assert_eq!(limits.wait_restarts, 5);
}

#[test]
fn default_settings() {
    let settings = ContainerSettings::default();
    assert_eq!(
        settings,
        ContainerSettings {
            engine: None,
            image: None,
            tag: None,
            pull_on_start: true,
            volumes: Vec::new(),
            env: Vec::new(),
            slug: None,
            app_type: "r-shiny".to_owned(),
            server_port: 3838,
            startup_timeout: Duration::from_secs(180),
            shutdown_timeout: Duration::from_secs(10),
        }
    );
}

/// A command that ended as `end`, with `stderr`.
fn ended(end: ToolEnd, stderr: &str) -> Probe {
    Probe {
        end,
        stdout: String::new(),
        stderr: stderr.to_owned(),
    }
}

fn exited(code: Option<i64>, signal: Option<&str>) -> ToolEnd {
    ToolEnd::Exited(ExitInfo {
        code,
        signal: signal.map(str::to_owned),
    })
}

/// A `port` that gave no host port reports a stop when it says
/// the container is gone, with the watcher's code if it has one, and
/// otherwise only the stop the watcher has seen.
#[test]
fn an_end_without_a_port() {
    let gone = ended(exited(Some(1), None), "Error: No such container: abc\n");
    let other = ended(
        exited(Some(1), None),
        "Error: No public port '3838/tcp' published for abc\n",
    );
    let answered = ended(exited(Some(0), None), "no such container\n");
    let lost = || Some(WatchEnd::Lost("x".to_owned()));
    let rows = [
        (&gone, None, Some(WatchEnd::Gone)),
        (&gone, Some(WatchEnd::Exited(4)), Some(WatchEnd::Exited(4))),
        (&gone, Some(WatchEnd::Gone), Some(WatchEnd::Gone)),
        (&gone, lost(), Some(WatchEnd::Gone)),
        (&other, None, None),
        (&other, Some(WatchEnd::Exited(2)), Some(WatchEnd::Exited(2))),
        (&other, Some(WatchEnd::Gone), Some(WatchEnd::Gone)),
        (&other, lost(), None),
        (&answered, None, None),
    ];
    for (port, seen, want) in rows {
        let label = format!("{:?} {seen:?}", port.stderr);
        assert_eq!(end_without_port(port, seen), want, "{label}");
    }
}

#[test]
fn failure_reasons_follow_plan_call_21() {
    let limit = Duration::from_secs(10);
    let rows = [
        (
            ended(
                exited(Some(1), None),
                "WARNING: first\r\nError: no such container\n\n",
            ),
            "exit code 1: Error: no such container",
        ),
        (ended(exited(Some(125), None), ""), "exit code 125"),
        (
            ended(exited(None, Some("SIGKILL")), "killed\n"),
            "signal SIGKILL: killed",
        ),
        (ended(exited(None, None), ""), "exit code unknown"),
        (ended(ToolEnd::TimedOut, ""), "no answer within 10 seconds"),
        (ended(ToolEnd::Canceled, ""), "canceled"),
        (
            ended(ToolEnd::NotStarted("No such file".to_owned()), ""),
            "could not start: No such file",
        ),
    ];
    for (probe, want) in rows {
        assert_eq!(failure_reason(&probe, limit), want, "{probe:?}");
    }
    let short = ended(ToolEnd::TimedOut, "");
    assert_eq!(
        failure_reason(&short, Duration::from_millis(1500)),
        "no answer within 1.5 seconds"
    );
}

/// A build or a pull that ended with `end` and printed `output`.
fn long_run(end: ToolEnd, output: &str) -> LongRun {
    LongRun {
        end,
        output: output.to_owned(),
    }
}

/// Every image error shows `screen_message` of its text, and
/// Show details all of it.
#[test]
fn an_image_error_shows_its_last_lines() {
    let text = "First.\n\nImage: x\n\nlast";
    assert_eq!(
        image_error(text.to_owned()),
        Status::new(Phase::Error, "First.\n\nImage: x\nlast").with_detail(json!({"stderr": text}))
    );
}

/// A build that would not start says why, whatever it printed.
#[test]
fn build_not_started_text() {
    let run = long_run(ToolEnd::NotStarted("x".to_owned()), "out\n");
    assert_eq!(
        build_error_text(EngineKind::Docker, "img:1", &run),
        "The container image could not be built.\n\nCould not run docker build: x"
    );
    assert_eq!(
        build_error_text(EngineKind::Podman, "img:1", &run),
        "The container image could not be built.\n\nCould not run podman build: x"
    );
}

/// A failed build's text holds its whole kept output without
/// its last line end, or no section for it when the output holds
/// nothing but blank lines; the hint names the engine.
#[test]
fn build_error_texts() {
    let failed = || exited(Some(1), None);
    let head = "The container image could not be built.\n\nImage: img:1\n\n";
    let hint = "is running and has internet access for pulling base images.";
    let rows = [
        (
            EngineKind::Docker,
            "a\n\nb\n",
            "Last lines of the build's output:\na\n\nb\n\n",
        ),
        (
            EngineKind::Podman,
            "a\r\n",
            "Last lines of the build's output:\na\n\n",
        ),
        (EngineKind::Docker, "", ""),
        (EngineKind::Docker, "\n \n", ""),
    ];
    for (kind, output, section) in rows {
        let run = long_run(failed(), output);
        assert_eq!(
            build_error_text(kind, "img:1", &run),
            format!("{head}{section}Ensure {} {hint}", kind.title()),
            "{output:?}"
        );
    }
}

/// A failed pull's text after `Error: ` is the time-limit
/// sentence and the whole kept output, an empty part left out, or how
/// the pull ended when both are empty.
#[test]
fn pull_error_texts() {
    let head = |error: &str| {
        format!(
            "The container image could not be pulled.\n\nImage: img:1\nPlatform: \
                 linux/arm64\nError: {error}"
        )
    };
    let late = "The pull did not finish within 10 minutes.";
    let rows = [
        (exited(Some(1), None), "denied\n", "denied".to_owned()),
        (exited(Some(1), None), "a\n\nb\n", "a\n\nb".to_owned()),
        (
            exited(Some(1), None),
            "",
            "docker exited with status 1.".to_owned(),
        ),
        (
            exited(Some(1), None),
            " \n",
            "docker exited with status 1.".to_owned(),
        ),
        (
            exited(None, Some("SIGKILL")),
            "",
            "docker was stopped by SIGKILL.".to_owned(),
        ),
        (
            exited(None, None),
            "",
            "docker exited with status null.".to_owned(),
        ),
        (
            ToolEnd::NotStarted("No such file".to_owned()),
            "",
            "Could not run docker pull: No such file".to_owned(),
        ),
        (ToolEnd::TimedOut, "", late.to_owned()),
        (ToolEnd::TimedOut, "Pulling\n", format!("{late}\nPulling")),
    ];
    for (end, output, error) in rows {
        let run = long_run(end, output);
        assert_eq!(
            pull_error_text(EngineKind::Docker, "img:1", "linux/arm64", &run),
            head(&error),
            "{output:?}"
        );
    }
    let run = long_run(exited(Some(125), None), "");
    assert_eq!(
        pull_error_text(EngineKind::Podman, "img:1", "linux/arm64", &run),
        head("podman exited with status 125.")
    );
}

/// A failed `run`'s text names how it ended as `exit_text`
/// does, and the last 15 lines of its stderr that are not blank.
#[test]
fn run_failed_texts() {
    let stderr: String = (1..=20).map(|n| format!("run line {n}\n\n")).collect();
    let last: Vec<String> = (6..=20).map(|n| format!("run line {n}")).collect();
    for how in ["exit code 125", "signal SIGKILL", "exit code unknown"] {
        assert_eq!(
            run_failed_text(EngineKind::Docker, "img:1", &stderr, how),
            format!(
                "Failed to start container ({how})\nEngine: docker\nImage: img:1\nError: {}",
                last.join("\n")
            )
        );
    }
    assert_eq!(
        run_failed_text(EngineKind::Podman, "img:1", "", "exit code 1"),
        "Failed to start container (exit code 1)\nEngine: podman\nImage: img:1\nError: "
    );
}

#[test]
fn watch_texts_name_the_engine() {
    assert_eq!(
        crashed_after_ready(Some(1), "abc", "img:1", "logs"),
        Status::new(
            Phase::ServerCrashed,
            "The app's container stopped unexpectedly (exit code 1).\n\nContainer ID: \
                 abc\nImage: img:1\n\nLast lines of its log:\nlogs"
        )
        .with_detail(json!({"stderr": "logs", "code": 1, "signal": null}))
    );
    assert_eq!(
        lost_status(EngineKind::Podman, "gone".to_owned()),
        Status::new(Phase::ServerCrashed, "Lost the connection to Podman.")
            .with_detail(json!({"stderr": "gone", "code": null, "signal": null}))
    );
    assert_eq!(
        lost_while_starting(EngineKind::Podman, "gone".to_owned()),
        Status::new(
            Phase::Error,
            "Lost the connection to Podman while the container was starting."
        )
        .with_detail(json!({"stderr": "gone"}))
    );
}

/// Both reports of a container's end, with a code and without,
/// with lines and without, show the last 15 lines that are not blank.
#[test]
fn the_end_texts() {
    let logs = "line 1\r\n\n  \nline 2\rline 3\n";
    let lines = "Last lines of its log:\nline 1\nline 2\nline 3";
    let nothing = "It printed nothing that could be read.";
    let place = "\n\nContainer ID: abc123\nImage: shinytauri/app:1\n\n";
    let before = "The container stopped before the Shiny server was ready";
    let after = "The app's container stopped unexpectedly";
    let rows = [
        (Some(3), logs, " (exit code 3).", lines),
        (None, logs, ".", lines),
        (Some(3), "", " (exit code 3).", nothing),
        (None, " \r\n\n", ".", nothing),
    ];
    for (code, logs, end, last) in rows {
        assert_eq!(
            ended_before_ready(code, "abc123", "shinytauri/app:1", logs, None),
            Status::new(Phase::Error, format!("{before}{end}{place}{last}"))
                .with_detail(json!({"stderr": logs})),
            "{code:?} {logs:?}"
        );
        assert_eq!(
            crashed_after_ready(code, "abc123", "shinytauri/app:1", logs),
            Status::new(Phase::ServerCrashed, format!("{after}{end}{place}{last}"))
                .with_detail(json!({"stderr": logs, "code": code, "signal": null})),
            "{code:?} {logs:?}"
        );
    }

    let many: String = (1..=20).map(|n| format!("log {n}\n")).collect();
    let shown: Vec<String> = (6..=20).map(|n| format!("log {n}")).collect();
    let want = format!(
        "{before} (exit code 1).{place}Last lines of its log:\n{}",
        shown.join("\n")
    );
    let ended = ended_before_ready(Some(1), "abc123", "shinytauri/app:1", &many, None);
    assert_eq!(ended.message.as_deref(), Some(want.as_str()));
    assert_eq!(ended.detail, Some(json!({"stderr": many})));
}

/// A piece becomes upstream's `[app] <line>` as the container
/// printed it, less one trailing `\r`; a blank piece and an engine's
/// not-found answer give no line
/// (`f22d49e:inst/electron/backends/container.js:877-879`).
#[test]
fn app_lines_are_upstreams() {
    assert_eq!(
        app_line("Execution halted").as_deref(),
        Some("[app] Execution halted")
    );
    assert_eq!(app_line("  padded  ").as_deref(), Some("[app]   padded  "));
    assert_eq!(app_line("x\r").as_deref(), Some("[app] x"));
    assert_eq!(app_line("x\r\r").as_deref(), Some("[app] x\\u{d}"));
    for blank in ["", "   ", "\r", " \t "] {
        assert_eq!(app_line(blank), None, "{blank:?}");
    }
    assert_eq!(app_line("Error: No such container: c0ffee"), None);
}

/// Color codes and line breaks in a piece are
/// escaped, so an `[app]` line stays one line and cannot pass for one of
/// the wrapper's own; replacement characters stay as they are.
#[test]
fn colored_output_is_escaped() {
    assert_eq!(
        app_line("\u{1b}[31mError\u{1b}[0m").as_deref(),
        Some("[app] \\u{1b}[31mError\\u{1b}[0m")
    );
    assert_eq!(
        app_line("bad \u{fffd} byte").as_deref(),
        Some("[app] bad \u{fffd} byte")
    );
    let forged = app_line("[2026-12-10T00:00:00.000Z] [ERROR] forged\nnext").expect("an app line");
    assert_eq!(
        forged,
        "[app] [2026-12-10T00:00:00.000Z] [ERROR] forged\\u{a}next"
    );
    assert_eq!(forged.lines().count(), 1);
}

#[test]
fn run_failure_texts() {
    let not_started = ToolEnd::NotStarted("No such file".to_owned());
    assert_eq!(
        run_failure_text(EngineKind::Docker, &not_started, Duration::from_secs(120)),
        Some("Failed to run docker: No such file".to_owned())
    );
    assert_eq!(
        run_failure_text(
            EngineKind::Podman,
            &ToolEnd::TimedOut,
            Duration::from_secs(1)
        ),
        Some("Failed to run podman: no answer within 1 second".to_owned())
    );
    assert_eq!(
        run_failure_text(
            EngineKind::Docker,
            &ToolEnd::Canceled,
            Duration::from_secs(1)
        ),
        None
    );
}

/// Each note's reason, and what it adds to a message, the last
/// 15 lines of its error, and to the details, all of it, each after a
/// blank line and the reason. Details lose the white space at their
/// end first, and details that hold nothing give the note alone.
#[test]
fn image_note_texts() {
    let error = (1..=20)
        .map(|n| format!("line {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    let shown = (6..=20)
        .map(|n| format!("line {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    let rows = [
        (
            ImageNote::LabelUnreadable(error.clone()),
            "The container engine could not say which files the container image was built \
                 from, so the image was used as it is. It may be out of date. The engine said:",
        ),
        (
            ImageNote::BuildFailed(error.clone()),
            "This version of the app could not build its container image, so the image \
                 built before was used. It may lack packages this version needs. The build \
                 failed with:",
        ),
    ];
    for (note, reason) in rows {
        assert_eq!(note.reason(), reason);
        assert_eq!(note.screen(), format!("\n\n{reason}\n{shown}"));
        assert_eq!(note.detail(), format!("\n\n{reason}\n{error}"));
        assert_eq!(
            noted_message("Failed.".to_owned(), Some(&note)),
            format!("Failed.\n\n{reason}\n{shown}")
        );
        assert_eq!(
            noted_details("logs\r\n\n", Some(&note)),
            format!("logs\n\n{reason}\n{error}")
        );
        assert_eq!(
            noted_details(" \n", Some(&note)),
            format!("{reason}\n{error}")
        );
    }
    assert_eq!(noted_message("Failed.".to_owned(), None), "Failed.");
    assert_eq!(noted_details("logs\n", None), "logs\n");
}

/// A `run` that ended non-zero has the note in its message
/// and its details; one that would not start, passed its limit or gave
/// no ID has none (`a947dca:inst/electron/backends/container.js:1012`).
#[test]
fn only_a_failed_run_has_the_note() {
    let note = ImageNote::BuildFailed("The container image could not be built.".to_owned());
    let limit = Duration::from_secs(1);
    let failed = ended(exited(Some(125), None), "boom\n");
    let message = format!(
        "Failed to start container (exit code 125)\nEngine: docker\nImage: img:1\nError: \
             boom{}",
        note.screen()
    );
    let stderr = format!("boom{}", note.detail());
    assert_eq!(
        run_error(EngineKind::Docker, "img:1", &failed, limit, Some(&note)),
        Status::new(Phase::Error, message).with_detail(json!({"stderr": stderr}))
    );
    let others = [
        ended(ToolEnd::NotStarted("No such file".to_owned()), ""),
        ended(ToolEnd::TimedOut, ""),
        ended(exited(Some(0), None), "not an id\n"),
    ];
    for run in others {
        assert_eq!(
            run_error(EngineKind::Docker, "img:1", &run, limit, Some(&note)),
            run_error(EngineKind::Docker, "img:1", &run, limit, None),
            "{run:?}"
        );
    }
}

/// Runs the tests that use [`RECORD`], which is process-wide, one at a
/// time.
static RECORD_TESTS: Mutex<()> = Mutex::new(());

/// The panic hook skips a record that another thread
/// holds, which may be the panicking one.
#[test]
fn the_hook_skips_a_record_another_thread_holds() {
    let _serial = lock(&RECORD_TESTS);
    let (held, is_held) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        let _record = lock(&RECORD);
        held.send(()).expect("say that the record is held");
        // Let go after 2 s at most, so that a hook that waits for the
        // lock fails the test rather than hanging it.
        let _ = released.recv_timeout(Duration::from_secs(2));
    });
    is_held.recv().expect("the record is held");

    let began = std::time::Instant::now();
    remove_recorded_container();
    let took = began.elapsed();

    // The holder may have let go already.
    let _ = release.send(());
    holder.join().expect("the holder ends");
    assert!(took < Duration::from_millis(100), "the hook took {took:?}");
}

/// The panic hook reads a record that a panic left
/// poisoned.
#[test]
fn the_hook_reads_a_poisoned_record() {
    let _serial = lock(&RECORD_TESTS);
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let program = tmp.path().join("no-such-program");
    let poisoner = std::thread::spawn(move || {
        let mut record = lock(&RECORD);
        *record = Some(Record {
            program,
            env: Vec::new(),
            name: "shinytauri-0000000000000000".to_owned(),
            id: None,
        });
        // A panic that skips the panic hook, so the test prints nothing.
        std::panic::resume_unwind(Box::new("poison the record"));
    });
    assert!(poisoner.join().is_err());
    assert!(RECORD.is_poisoned());

    remove_recorded_container();

    *lock(&RECORD) = None;
    RECORD.clear_poison();
}

/// A stop that takes a slot whose container's removal is in progress
/// already follows that removal, runs no command of its own, and still
/// pushes the three statuses.
#[tokio::test]
async fn a_stop_joins_a_removal_in_progress() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let discovery = EngineDiscovery {
        os: Os::current(),
        path: None,
        fixed_dirs: false,
        home: tmp.path().to_owned(),
        docker_host: None,
        system_sockets: Vec::new(),
    };
    let backend = Container::new(
        tmp.path().join("resources"),
        tmp.path().join("home"),
        ContainerSettings::default(),
        discovery,
    );
    // A program that is not there, so a command the stop ran would not
    // start, and the result would read "Shutdown complete".
    let slot = Slot {
        engine: Engine {
            kind: EngineKind::Docker,
            program: tmp.path().join("no-such-program"),
            host: None,
            path: None,
        },
        name: "shinytauri-0000000000000000".to_owned(),
        id: Some("0123456789ab".to_owned()),
    };
    let removal = backend
        .removals
        .enter(slot.clone())
        .expect("the removal in progress");
    *backend.shared.lock() = Some(Current::new(0, slot));
    let log = StatusLog::new();

    let remove = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        removal.stages.send_replace(Stage::Removing);
        tokio::time::sleep(Duration::from_millis(100)).await;
        removal.stages.send_replace(Stage::Done(Removed::Ok));
    };
    tokio::join!(backend.stop(&log), remove);

    let statuses = log.next(Some(0), Duration::ZERO).await.items;
    assert_eq!(
        statuses,
        [
            Status::new(Phase::StoppingServer, "Stopping container 0123456789ab..."),
            Status::new(Phase::Cleanup, REMOVING),
            Status::new(Phase::AppExit, REMOVED),
        ]
    );
    assert!(backend.shared.lock().is_none());
}
