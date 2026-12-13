//! The slow case: a quit whose stop never ends exits at the deadline, and the
//! exit's `shutdown()` then starts no second stop and kills every process
//! group still registered. A test binary of its own, with this one test, since
//! `kill_registered_groups()` reaches every group in its process.

#![cfg(unix)]

use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use shinytauri_wrapper::process::{ChildSpec, kill_registered_groups, start_group};
use shinytauri_wrapper::quit::{QuitRun, finish_after_quit};
use tokio::runtime::Handle;
use tokio::time::timeout;

#[tokio::test(flavor = "multi_thread")]
async fn a_quit_whose_stop_never_ends_exits_at_the_deadline() {
    let (child, _pipes) = start_group(&ChildSpec::new("sleep").arg("30")).expect("sleep starts");
    let began = Instant::now();
    let run = QuitRun::new(began + Duration::from_millis(300), Handle::current());
    assert!(run.start_stop(std::future::pending()));
    let exits = Arc::new(Mutex::new(Vec::new()));
    let exit = {
        let exits = Arc::clone(&exits);
        move || exits.lock().unwrap().push(Instant::now())
    };

    Arc::clone(&run).exit_when_done(exit).await;

    let calls = exits.lock().unwrap().clone();
    assert_eq!(calls.len(), 1);
    let after = calls[0] - began;
    assert!(after >= Duration::from_millis(300), "{after:?}");
    assert!(after < Duration::from_secs(1), "{after:?}");
    assert!(!run.stop_finished());

    // The exit's `shutdown()`: no second stop, and no wait past the
    // deadline, which has passed.
    let starts = AtomicUsize::new(0);
    let waited = Instant::now();
    finish_after_quit(&run, || {
        starts.fetch_add(1, SeqCst);
        async {}
    })
    .await;
    assert!(waited.elapsed() < Duration::from_millis(100));
    assert_eq!(starts.load(SeqCst), 0);
    kill_registered_groups();
    let end = timeout(Duration::from_secs(5), child.exited())
        .await
        .expect("the group is killed");
    assert_eq!(end.signal.as_deref(), Some("SIGKILL"));
}
