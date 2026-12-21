use super::*;
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;

use crate::backend::shinylive::Shinylive;
use crate::status::Status;

const BOTH: [bool; 2] = [false, true];

/// The close goes ahead while quitting, holds while the
/// question is open, and asks while a server runs or an install does.
#[test]
fn close_steps() {
    let close_step = |quitting, open, running, installing| {
        close_step(quitting, open, running, installing, TrayClose::None)
    };
    for open in BOTH {
        for running in BOTH {
            for installing in BOTH {
                assert_eq!(
                    close_step(true, open, running, installing),
                    CloseStep::GoAhead
                );
                assert_eq!(
                    close_step(false, true, running, installing),
                    CloseStep::Hold
                );
            }
        }
    }
    assert_eq!(
        close_step(false, false, true, false),
        CloseStep::Ask { install: false }
    );
    for running in BOTH {
        assert_eq!(
            close_step(false, false, running, true),
            CloseStep::Ask { install: true }
        );
    }
    assert_eq!(close_step(false, false, false, false), CloseStep::GoAhead);
}

/// With a tray a running server never asks, and an R install
/// still does where the close would end the app.
#[test]
fn close_step_with_a_tray() {
    let install = CloseStep::Ask { install: true };
    for running in BOTH {
        let close = |installing, tray| close_step(false, false, running, installing, tray);
        assert_eq!(close(false, TrayClose::Quit), CloseStep::GoAhead);
        assert_eq!(close(true, TrayClose::Quit), install);
        assert_eq!(close(false, TrayClose::Hide), CloseStep::Hide);
        assert_eq!(close(true, TrayClose::Hide), CloseStep::Hide);
        for installing in BOTH {
            for tray in [TrayClose::None, TrayClose::Quit, TrayClose::Hide] {
                assert_eq!(
                    close_step(true, false, running, installing, tray),
                    CloseStep::GoAhead
                );
                assert_eq!(
                    close_step(false, true, running, installing, tray),
                    CloseStep::Hold
                );
            }
        }
    }
}

/// Where no tray was built, a close asks as it does
/// with no tray set, and hides nothing.
#[test]
fn no_tray_means_no_hiding() {
    assert_eq!(
        close_step(false, false, true, false, TrayClose::None),
        CloseStep::Ask { install: false }
    );
    for quitting in BOTH {
        for open in BOTH {
            for running in BOTH {
                for installing in BOTH {
                    let step = close_step(quitting, open, running, installing, TrayClose::None);
                    assert_ne!(step, CloseStep::Hide);
                }
            }
        }
    }
}

/// Every result the button does not give keeps the app, Escape and
/// a closed dialog included.
#[test]
fn quit_needs_the_quit_button() {
    let custom = |label: &str| MessageDialogResult::Custom(label.to_owned());
    for os in [Os::Mac, Os::Windows] {
        assert!(quit_chosen(&custom("Quit"), os), "{os:?}");
        for kept in [
            custom("Cancel"),
            MessageDialogResult::Cancel,
            MessageDialogResult::Ok,
            MessageDialogResult::Yes,
            MessageDialogResult::No,
        ] {
            assert!(!quit_chosen(&kept, os), "{os:?} {kept}");
        }
    }
    assert!(quit_chosen(&MessageDialogResult::Ok, Os::Linux));
    for kept in [
        MessageDialogResult::Cancel,
        custom("Quit"),
        custom("Cancel"),
        MessageDialogResult::Yes,
        MessageDialogResult::No,
    ] {
        assert!(!quit_chosen(&kept, Os::Linux), "{kept}");
    }
}

/// Cancel comes first, and is the default, on macOS and Windows;
/// Quit takes the OK slot on Linux.
#[test]
fn cancel_comes_first_on_mac_and_windows() {
    assert_eq!(button_labels(Os::Mac), ("Cancel", "Quit"));
    assert_eq!(button_labels(Os::Windows), ("Cancel", "Quit"));
    assert_eq!(button_labels(Os::Linux), ("Quit", "Cancel"));
    assert!(matches!(
        buttons(Os::Mac),
        MessageButtons::OkCancelCustom(a, b) if a == "Cancel" && b == "Quit"
    ));
    assert!(matches!(
        buttons(Os::Linux),
        MessageButtons::OkCancelCustom(a, b) if a == "Quit" && b == "Cancel"
    ));
}

/// The title names the app, and an install is named.
#[test]
fn the_question_texts() {
    assert_eq!(
        question("Zoë's Dash", false),
        (
            "Close Zoë's Dash".to_owned(),
            "Are you sure you want to quit?".to_owned()
        )
    );
    assert_eq!(
        question("Zoë's Dash", true),
        (
            "Close Zoë's Dash".to_owned(),
            "Are you sure you want to quit? R packages are still being installed, \
                 and quitting stops the install."
                .to_owned()
        )
    );
}

/// When each call of an `exit` closure came, oldest first.
#[derive(Clone, Default)]
struct Exits(Arc<Mutex<Vec<Instant>>>);

impl Exits {
    /// An `exit` closure that records its call.
    fn exit(&self) -> impl FnOnce() + Send + 'static {
        let calls = Arc::clone(&self.0);
        move || calls.lock().unwrap().push(Instant::now())
    }

    fn calls(&self) -> Vec<Instant> {
        self.0.lock().unwrap().clone()
    }
}

/// The exit comes once, 700 ms after the stop has ended.
#[tokio::test]
async fn the_exit_follows_the_stop_by_700_ms() {
    let began = Instant::now();
    let run = QuitRun::new(began + Duration::from_secs(5), Handle::current());
    assert!(run.start_stop(tokio::time::sleep(Duration::from_millis(100))));
    let exits = Exits::default();

    Arc::clone(&run).exit_when_done(exits.exit()).await;

    let calls = exits.calls();
    assert_eq!(calls.len(), 1);
    let after = calls[0] - began;
    assert!(after >= Duration::from_millis(800), "{after:?}");
    assert!(after < Duration::from_millis(1300), "{after:?}");
    assert!(run.stop_finished());
}

/// One stop per quit; a second one is dropped unrun.
#[tokio::test]
async fn the_stop_starts_once() {
    let run = QuitRun::new(Instant::now() + Duration::from_secs(5), Handle::current());
    assert!(!run.stop_started());
    assert!(run.start_stop(async {}));
    assert!(run.stop_started());
    let second = Arc::new(AtomicBool::new(false));
    let ran = Arc::clone(&second);

    assert!(!run.start_stop(async move { ran.store(true, SeqCst) }));

    assert!(run.wait_finished().await);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!second.load(SeqCst));
}

/// The exit's `shutdown()` starts a stop only when the quit has
/// not started one.
#[tokio::test]
async fn shutdown_after_a_quit_starts_no_second_stop() {
    let calls = AtomicUsize::new(0);
    let count = || {
        calls.fetch_add(1, SeqCst);
        async {}
    };
    let run = QuitRun::new(Instant::now() + Duration::from_secs(5), Handle::current());
    assert!(run.start_stop(async {}));
    finish_after_quit(&run, count).await;
    assert_eq!(calls.load(SeqCst), 0);
    assert!(run.stop_finished());

    let run = QuitRun::new(Instant::now() + Duration::from_secs(5), Handle::current());
    finish_after_quit(&run, count).await;
    assert_eq!(calls.load(SeqCst), 1);
    assert!(run.stop_started());
    assert!(run.stop_finished());
    assert!(!run.start_stop(async {}));
}

/// A Quit answered once the quit or the exit has begun,
/// as after Cmd+Q, a quit signal or a second close, does nothing.
#[test]
fn an_answer_after_the_exit_began_does_nothing() {
    assert_eq!(answer_step(true, false, true), AnswerStep::Nothing);
    assert_eq!(answer_step(true, true, false), AnswerStep::Nothing);
    assert_eq!(answer_step(false, false, false), AnswerStep::Nothing);
    assert_eq!(answer_step(true, false, false), AnswerStep::Quit);
}

/// The parts of a single app's quit with `backend`, a fresh session and
/// a fresh log.
fn single_parts(backend: Option<Arc<Backend>>, installing: bool) -> QuitParts {
    QuitParts {
        session: Session::new(),
        backend,
        suite: None,
        log: StatusLog::new(),
        shutdown_timeout: Duration::from_secs(5),
        installing,
        rt: Handle::current(),
    }
}

/// With nothing to stop the exit comes at once, with no
/// screen and no status.
#[tokio::test]
async fn nothing_to_stop_exits_at_once() {
    let parts = single_parts(None, false);
    let log = Arc::clone(&parts.log);
    let exits = Exits::default();
    let began = Instant::now();

    let run = run_quit(parts, Arc::new(Notify::new()), exits.exit());

    assert!(run.is_none());
    let calls = exits.calls();
    assert_eq!(calls.len(), 1);
    assert!(calls[0] - began < Duration::from_millis(100));
    let pushed = log.next(None, Duration::ZERO).await.items;
    assert!(
        pushed.iter().all(|s| s.phase != Phase::ShuttingDown),
        "{pushed:?}"
    );
}

/// The shutdown screen starts with its message, on a log that the screen
/// reads from there.
#[tokio::test(start_paused = true)]
async fn the_shutdown_screen_gets_its_message() {
    let log = StatusLog::new();
    log.push(Status::bare(Phase::ServerReady));
    show_shutdown(&Session::new(), None, &log, "Installing the update...");
    let pushed = log.next(None, Duration::ZERO).await.items;
    assert_eq!(
        pushed,
        [Status::new(Phase::ShuttingDown, "Installing the update...")]
    );

    let shown = Notify::new();
    let began = tokio::time::Instant::now();
    screen_shown(&shown).await;
    assert_eq!(began.elapsed(), STOP_START_LIMIT);
    shown.notify_one();
    screen_shown(&shown).await;
    assert_eq!(began.elapsed(), STOP_START_LIMIT);
}

/// A single app has something to stop while its
/// server runs or an install does.
#[tokio::test]
async fn a_single_app_stops_its_server_or_its_install() {
    let site = tempfile::tempdir().expect("a temporary folder");
    let backend = Arc::new(Backend::Shinylive(Shinylive::new(site.path().to_owned())));
    let parts = single_parts(Some(backend), false);
    assert!(!parts.runs_anything());
    parts
        .session
        .status_pushed(&Status::bare(Phase::ServerReady));
    assert!(parts.runs_anything());
    parts
        .session
        .status_pushed(&Status::bare(Phase::StoppingServer));
    assert!(!parts.runs_anything());
    assert!(single_parts(None, true).runs_anything());
}

/// The stop runs on the runtime it is given, from a
/// thread outside any runtime, as the main thread is.
#[test]
fn start_stop_works_from_outside_a_runtime() {
    let rt = tauri::async_runtime::handle().inner().clone();
    let run = QuitRun::new(Instant::now() + Duration::from_secs(1), rt);

    assert!(run.start_stop(async {}));

    let limit = Instant::now() + Duration::from_secs(1);
    while !run.stop_finished() {
        assert!(Instant::now() < limit, "the stop never finished");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The debug line.
#[test]
fn the_answer_line() {
    assert_eq!(
        quit_answer_line(QuitAnswer::Quit),
        "quit question answered from SHINYTAURI_QUIT_ANSWER: quit"
    );
    assert_eq!(
        quit_answer_line(QuitAnswer::Cancel),
        "quit question answered from SHINYTAURI_QUIT_ANSWER: cancel"
    );
}
