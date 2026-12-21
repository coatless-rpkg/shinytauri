use super::*;
use tokio::time::Instant;

fn log_with(n: usize) -> Arc<StatusLog> {
    let log = StatusLog::new();
    for i in 0..n {
        log.push(Status::new(
            Phase::StartingServer,
            format!("line {}", i + 1),
        ));
    }
    log
}

fn messages(batch: &Batch) -> Vec<String> {
    batch
        .items
        .iter()
        .map(|s| s.message.clone().unwrap_or_default())
        .collect()
}

#[test]
fn long_poll_is_25_seconds() {
    assert_eq!(LONG_POLL, Duration::from_secs(25));
}

#[tokio::test]
async fn empty_log_replay_returns_seq_zero() {
    let b = StatusLog::new().next(None, Duration::ZERO).await;
    assert_eq!(b.seq, 0);
    assert!(b.items.is_empty());
}

#[tokio::test]
async fn push_returns_the_next_seq() {
    let log = StatusLog::new();
    assert_eq!(log.push(Status::bare(Phase::FindingRuntime)), 1);
    assert_eq!(log.push(Status::bare(Phase::RuntimeFound)), 2);
    log.mark_shell_load();
    assert_eq!(log.push(Status::bare(Phase::StartingServer)), 3);
}

#[tokio::test]
async fn first_load_replays_from_the_start() {
    let log = log_with(2);
    let b = log.next(None, Duration::ZERO).await;
    assert_eq!(b.seq, 2);
    assert_eq!(messages(&b), ["line 1", "line 2"]);
}

#[tokio::test]
async fn replays_everything_since_the_last_shell_load() {
    let log = log_with(3);
    log.mark_shell_load();
    assert_eq!(log.push(Status::new(Phase::StartingServer, "line 4")), 4);
    assert_eq!(log.push(Status::new(Phase::ServerReady, "line 5")), 5);
    let b = log.next(None, Duration::ZERO).await;
    assert_eq!(b.seq, 5);
    assert_eq!(messages(&b), ["line 4", "line 5"]);
}

#[tokio::test]
async fn returns_only_newer_items() {
    let log = log_with(5);
    let b = log.next(Some(4), Duration::ZERO).await;
    assert_eq!(b.seq, 5);
    assert_eq!(messages(&b), ["line 5"]);
    let b = log.next(Some(2), Duration::ZERO).await;
    assert_eq!(b.seq, 5);
    assert_eq!(messages(&b), ["line 3", "line 4", "line 5"]);
}

#[tokio::test(start_paused = true)]
async fn waits_for_the_next_item() {
    let log = log_with(5);
    let start = Instant::now();
    let waiter = tokio::spawn({
        let log = Arc::clone(&log);
        async move { log.next(Some(5), LONG_POLL).await }
    });
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(!waiter.is_finished());
    let ready = Status::new(Phase::ServerReady, "R Shiny server ready");
    log.push(ready.clone());
    let b = waiter.await.unwrap();
    assert_eq!(
        b,
        Batch {
            seq: 6,
            items: vec![ready]
        }
    );
    assert_eq!(start.elapsed(), Duration::from_secs(3));
}

#[tokio::test(start_paused = true)]
async fn a_push_wakes_every_waiter() {
    let log = log_with(5);
    log.mark_shell_load();
    let start = Instant::now();
    let waiters: Vec<_> = [Some(5), None]
        .into_iter()
        .map(|after| {
            let log = Arc::clone(&log);
            tokio::spawn(async move { log.next(after, LONG_POLL).await })
        })
        .collect();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let ready = Status::bare(Phase::ServerReady);
    log.push(ready.clone());
    for waiter in waiters {
        assert_eq!(
            waiter.await.unwrap(),
            Batch {
                seq: 6,
                items: vec![ready.clone()]
            }
        );
    }
    assert_eq!(start.elapsed(), Duration::from_secs(1));
}

#[tokio::test(start_paused = true)]
async fn an_empty_batch_keeps_the_cursor() {
    let log = log_with(5);
    let start = Instant::now();
    let b = log.next(Some(5), LONG_POLL).await;
    assert_eq!(
        b,
        Batch {
            seq: 5,
            items: vec![]
        }
    );
    assert_eq!(start.elapsed(), LONG_POLL);
    log.mark_shell_load();
    let b = log.next(None, Duration::ZERO).await;
    assert_eq!(
        b,
        Batch {
            seq: 5,
            items: vec![]
        }
    );
}

#[test]
fn serializes_without_empty_members() {
    assert_eq!(
        serde_json::to_string(&Status::new(Phase::StartingServer, "Starting server...")).unwrap(),
        r#"{"phase":"starting_server","message":"Starting server..."}"#
    );
    assert_eq!(
        serde_json::to_string(&Status::bare(Phase::AppExit)).unwrap(),
        r#"{"phase":"app_exit"}"#
    );
    let crashed = Status::new(
        Phase::ServerCrashed,
        "R process exited unexpectedly (code 1)",
    )
    .with_detail(serde_json::json!({"code": 1, "signal": null, "stderr": "x"}));
    assert_eq!(
        serde_json::to_string(&crashed).unwrap(),
        r#"{"phase":"server_crashed","message":"R process exited unexpectedly (code 1)","detail":{"code":1,"signal":null,"stderr":"x"}}"#
    );
}

#[test]
fn phase_names_match_the_json() {
    let all = [
        Phase::FindingRuntime,
        Phase::RuntimeFound,
        Phase::CheckingPackages,
        Phase::PortConflict,
        Phase::StartingServer,
        Phase::ServerReady,
        Phase::ServerCrashed,
        Phase::Error,
        Phase::StoppingServer,
        Phase::AppExit,
    ];
    for phase in all {
        assert_eq!(
            serde_json::to_value(phase).unwrap(),
            serde_json::Value::from(phase.as_str())
        );
    }
    assert_eq!(Phase::FindingRuntime.as_str(), "finding_runtime");
    assert_eq!(Phase::Error.as_str(), "error");
}

#[test]
fn batch_serializes_seq_and_items() {
    let b = Batch {
        seq: 3,
        items: vec![Status::bare(Phase::StoppingServer)],
    };
    assert_eq!(
        serde_json::to_string(&b).unwrap(),
        r#"{"seq":3,"items":[{"phase":"stopping_server"}]}"#
    );
}

#[test]
fn new_phases_have_their_names() {
    let named = [
        (Phase::RuntimeVersionsFound, "runtime_versions_found"),
        (Phase::DownloadingRuntime, "downloading_runtime"),
        (
            Phase::AwaitingInstallConfirmation,
            "awaiting_install_confirmation",
        ),
        (Phase::InstallingPackages, "installing_packages"),
        (Phase::InstallError, "install_error"),
        // The phases that `ui/lifecycle.html` already shows.
        (Phase::WindowCrashed, "window_crashed"),
        (Phase::ShuttingDown, "shutting_down"),
    ];
    for (phase, name) in named {
        assert_eq!(phase.as_str(), name);
        assert_eq!(
            serde_json::to_value(phase).unwrap(),
            serde_json::Value::from(name)
        );
    }
}

/// The container's stop reports `cleanup` while it removes the
/// container.
#[test]
fn cleanup_is_named_cleanup() {
    assert_eq!(Phase::Cleanup.as_str(), "cleanup");
    assert_eq!(
        serde_json::to_value(Phase::Cleanup).unwrap(),
        serde_json::Value::from("cleanup")
    );
}

#[test]
fn top_level_fields_serialize_beside_the_message() {
    assert_eq!(
        serde_json::to_string(&Status::new(Phase::DownloadingRuntime, "x").with_percent(42))
            .unwrap(),
        r#"{"phase":"downloading_runtime","message":"x","percent":42}"#
    );
    assert_eq!(
        serde_json::to_string(&Status::new(Phase::StartingServer, "s").with_port(8123)).unwrap(),
        r#"{"phase":"starting_server","message":"s","port":8123}"#
    );
    assert_eq!(
        serde_json::to_string(&Status::new(Phase::PortConflict, "p").with_conflict(65535, 65536))
            .unwrap(),
        r#"{"phase":"port_conflict","message":"p","attempted":65535,"next":65536}"#
    );
}

#[test]
fn unset_fields_are_left_out() {
    let value = serde_json::to_value(Status::new(Phase::Error, "e")).unwrap();
    let mut keys: Vec<&String> = value.as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(keys, ["message", "phase"]);
}

#[test]
fn debug_lines_carry_the_detail() {
    let downloading = Status::new(
        Phase::DownloadingRuntime,
        "[Runtime] Downloading R runtime... 42%",
    )
    .with_percent(42);
    assert_eq!(
        lifecycle_line(&downloading),
        "[lifecycle] downloading_runtime: [Runtime] Downloading R runtime... 42% (42%)"
    );
    let awaiting = Status::new(
        Phase::AwaitingInstallConfirmation,
        "2 packages need to be installed",
    )
    .with_detail(serde_json::json!({
        "missing": ["rematch", "shiny"],
        "all": ["shiny", "rematch", "bslib"],
        "system_deps": ["libx-dev"],
    }));
    assert_eq!(
        lifecycle_line(&awaiting),
        "[lifecycle] awaiting_install_confirmation: 2 packages need to be installed \
             missing=rematch,shiny system_deps=libx-dev"
    );
    let versions = Status::new(Phase::RuntimeVersionsFound, "Found 2 R installations").with_detail(
        serde_json::json!({"versions": [
            {"version": "4.6.2", "path": "/opt/R/4.6.2/bin/Rscript"},
            {"version": "4.5.0", "path": "/opt/R/4.5.0/bin/Rscript"},
        ]}),
    );
    assert_eq!(
        lifecycle_line(&versions),
        "[lifecycle] runtime_versions_found: Found 2 R installations versions=4.6.2,4.5.0"
    );
    let installing = Status::new(Phase::InstallingPackages, "Installing rematch...")
        .with_detail(serde_json::json!({"index": 0, "total": 2}));
    assert_eq!(
        lifecycle_line(&installing),
        "[lifecycle] installing_packages: Installing rematch... 1/2"
    );
    let unknown =
        Status::new(Phase::DownloadingRuntime, "Downloading R runtime...").with_percent(-1);
    assert_eq!(
        lifecycle_line(&unknown),
        "[lifecycle] downloading_runtime: Downloading R runtime..."
    );
}

#[test]
fn lifecycle_line_names_the_phase_and_the_message() {
    assert_eq!(
        lifecycle_line(&Status::new(Phase::ServerReady, "R Shiny server ready")),
        "[lifecycle] server_ready: R Shiny server ready"
    );
    assert_eq!(
        lifecycle_line(&Status::bare(Phase::AppExit)),
        "[lifecycle] app_exit: "
    );
}

/// A file line names the prefix, the phase and the message, never
/// the detail.
#[test]
fn file_lines_name_the_prefix_and_no_detail() {
    let installing = Status::new(Phase::InstallingPackages, "Installing shiny...")
        .with_detail(serde_json::json!({"index": 0, "total": 2}));
    assert_eq!(
        status_log_line("lifecycle", &installing),
        "[lifecycle] installing_packages: Installing shiny..."
    );
    assert_eq!(
        status_log_line("lifecycle", &Status::bare(Phase::AppExit)),
        "[lifecycle] app_exit: "
    );
    let ready = Status::new(Phase::ServerReady, "Server ready");
    assert!(status_log_line("shinylive", &ready).starts_with("[shinylive] "));
}

/// An `install_error` line keeps only its first line, and every status
/// line is one line.
#[test]
fn status_file_lines_keep_tool_output_out() {
    let failed = Status::new(
        Phase::InstallError,
        "Failed to install shiny:\ntrying URL 'https://u:t@repo.example/src/contrib/shiny.tar.gz'",
    );
    assert_eq!(
        status_log_line("lifecycle", &failed),
        "[lifecycle] install_error: Failed to install shiny: (1 more line on screen)"
    );
    let three = Status::new(Phase::InstallError, "Failed to install shiny:\na\nb");
    assert_eq!(
        status_file_text(&three),
        "Failed to install shiny: (2 more lines on screen)"
    );
    let one = Status::new(Phase::InstallError, "Failed to install shiny");
    assert_eq!(
        status_log_line("lifecycle", &one),
        "[lifecycle] install_error: Failed to install shiny"
    );
    let error = Status::new(Phase::Error, "a\nb\u{1b}");
    assert_eq!(
        status_log_line("lifecycle", &error),
        "[lifecycle] error: a\\u{a}b\\u{1b}"
    );
}

/// A prefixed view records into the same log, and its file
/// lines carry its own prefix.
#[tokio::test]
async fn a_prefixed_view_shares_the_log() {
    crate::debug::set_quiet_stderr(true);
    let watch = crate::debug::watch_log();
    let log = StatusLog::new();
    let ready = Status::new(Phase::ServerReady, "Server ready");
    assert_eq!(log.with_prefix("shinylive").push(ready.clone()), 1);
    let b = log.next(None, Duration::ZERO).await;
    assert_eq!(b.items, [ready]);
    let line = "INFO [shinylive] server_ready: Server ready".to_owned();
    assert!(watch.lines().contains(&line), "{:#?}", watch.lines());
}

/// The observer is called once per push, with none of the
/// log's own locks held, so it may push again from inside. A backend's
/// generation lock is still held around it
/// (`generation::tests::a_backend_push_calls_the_observer_under_its_lock`).
#[test]
fn the_observer_sees_each_push_once_with_no_lock_held() {
    use std::sync::Weak;
    use std::sync::atomic::{AtomicBool, Ordering};
    crate::debug::set_quiet_stderr(true);
    let log = StatusLog::new();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (weak, seen_by, pushed) = (
        Arc::downgrade(&log),
        Arc::clone(&seen),
        Arc::new(AtomicBool::new(false)),
    );
    log.set_observer(Arc::new(move |s: &Status| {
        seen_by.lock().unwrap().push(s.phase);
        if s.phase == Phase::ServerCrashed
            && !pushed.swap(true, Ordering::SeqCst)
            && let Some(log) = Weak::upgrade(&weak)
        {
            log.push(Status::new(Phase::Error, "pushed from the observer"));
        }
    }));
    let (done, finished) = std::sync::mpsc::channel();
    let pusher = Arc::clone(&log);
    std::thread::spawn(move || {
        pusher.push(Status::new(Phase::ServerCrashed, "R exited"));
        let _ = done.send(());
    });
    finished
        .recv_timeout(Duration::from_secs(5))
        .expect("a push from the observer does not deadlock");
    assert_eq!(*seen.lock().unwrap(), [Phase::ServerCrashed, Phase::Error]);
    let phases: Vec<Phase> = log.batch(None).items.iter().map(|s| s.phase).collect();
    assert_eq!(phases, [Phase::ServerCrashed, Phase::Error]);
}

/// A replay is recorded and pulled, and the file gets no second line.
#[tokio::test]
async fn a_replay_writes_no_file_line() {
    crate::debug::set_quiet_stderr(true);
    let watch = crate::debug::watch_log();
    let log = StatusLog::new();
    let crashed = Status::new(Phase::ServerCrashed, "replayed-x");
    assert_eq!(log.replay(crashed.clone()), 1);
    assert_eq!(log.next(None, Duration::ZERO).await.items, [crashed]);
    let line = "INFO [lifecycle] server_crashed: replayed-x".to_owned();
    assert!(!watch.lines().contains(&line), "{:#?}", watch.lines());
}

/// An unlogged log: nothing in the file, no observer.
#[test]
fn an_unlogged_log_writes_nothing_and_calls_no_observer() {
    crate::debug::set_quiet_stderr(true);
    let watch = crate::debug::watch_log();
    let log = StatusLog::unlogged();
    let called = Arc::new(Mutex::new(0));
    let count = Arc::clone(&called);
    log.set_observer(Arc::new(move |_: &Status| *count.lock().unwrap() += 1));
    log.push(Status::new(Phase::StoppingServer, "unlogged-x"));
    log.with_prefix("shinylive")
        .push(Status::new(Phase::AppExit, "unlogged-x"));
    let lines = watch.lines();
    assert!(
        !lines
            .iter()
            .any(|line| line.starts_with("INFO ") && line.contains("unlogged-x")),
        "{lines:#?}"
    );
    assert_eq!(*called.lock().unwrap(), 0);
    assert_eq!(log.batch(None).items.len(), 2);
}

/// The newest kept `error`, `install_error` or
/// `server_crashed`, as its file text.
#[test]
fn the_last_terminal_message_is_the_newest_one() {
    crate::debug::set_quiet_stderr(true);
    let log = StatusLog::new();
    assert_eq!(log.last_terminal_message(), None);
    log.push(Status::new(Phase::StartingServer, "Starting server..."));
    assert_eq!(log.last_terminal_message(), None);
    log.push(Status::new(Phase::Error, "a"));
    log.push(Status::new(Phase::ServerCrashed, "b"));
    log.push(Status::bare(Phase::AppExit));
    assert_eq!(log.last_terminal_message().as_deref(), Some("b"));
    let failed = Status::new(Phase::InstallError, "Failed to install x:\nlast line");
    log.push(failed.clone());
    assert_eq!(log.last_terminal_message(), Some(status_file_text(&failed)));
    log.mark_shell_load();
    assert_eq!(log.last_terminal_message(), None);
}
