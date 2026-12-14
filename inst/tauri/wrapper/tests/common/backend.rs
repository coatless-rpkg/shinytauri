//! Helpers for the backend tests (`tests/native_r.rs`, `tests/native_py.rs`):
//! the lock that runs them one at a time, free ports, reading the status
//! log, ending a fake by its pid, and the calls of a quit's `exit`.

use std::net::TcpListener;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::Value;
use shinytauri_wrapper::status::{Phase, Status, StatusLog};

use super::{pid_alive, wait_until};

/// Held by each test while it runs, so the tests of a binary run one at a
/// time. In parallel, a port that [`free_port`] has just closed, or one the
/// backend picked, can be taken by another test's fake, or be the local port
/// of another test's readiness probe, before this test's fake binds it (1
/// run in 12 failed that way). Each test binary has its own.
pub static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A port nothing listens on: the OS picks it, and it is closed again. Each
/// test has its own, so no test sees an earlier test's server on its port,
/// which would add `port_conflict` statuses.
pub fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port")
        .port()
}

/// Every status in the log.
pub async fn statuses(log: &StatusLog) -> Vec<Status> {
    log.next(Some(0), Duration::ZERO).await.items
}

/// The seq of the last status in the log.
pub async fn last_seq(log: &StatusLog) -> u64 {
    log.next(Some(0), Duration::ZERO).await.seq
}

/// The statuses after `seq`.
pub async fn statuses_after(log: &StatusLog, seq: u64) -> Vec<Status> {
    log.next(Some(seq), Duration::ZERO).await.items
}

/// The last status in the log, which must have one.
pub async fn last_status(log: &StatusLog) -> Status {
    statuses(log).await.pop().expect("a status")
}

/// The statuses in the log that have this phase.
pub async fn with_phase(log: &StatusLog, phase: Phase) -> Vec<Status> {
    statuses(log)
        .await
        .into_iter()
        .filter(|s| s.phase == phase)
        .collect()
}

/// Checks the log every 20 ms until a status matches `pred` or `limit` has
/// passed, and says whether one matched.
pub async fn wait_for_status(
    log: &StatusLog,
    limit: Duration,
    pred: impl Fn(&Status) -> bool,
) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        if statuses(log).await.iter().any(&pred) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Whether `status` has this message.
pub fn says(status: &Status, message: &str) -> bool {
    status.message.as_deref() == Some(message)
}

/// A status's detail, which must be an object.
pub fn detail(status: &Status) -> &serde_json::Map<String, Value> {
    status
        .detail
        .as_ref()
        .and_then(Value::as_object)
        .unwrap_or_else(|| panic!("no detail object in {status:?}"))
}

/// Waits until `pid` has gone, for up to 2 s.
pub async fn ends(pid: u32) -> bool {
    wait_until(|| !pid_alive(pid), Duration::from_secs(2)).await
}

/// Ends the process `pid`, here a fake, at once. One that has ended by itself
/// is no error.
#[cfg(unix)]
pub fn kill(pid: u32) {
    let signalled = libc::pid_t::try_from(pid).expect("a pid");
    // SAFETY: kill only sends a signal, here to a fake.
    let sent = unsafe { libc::kill(signalled, libc::SIGKILL) };
    assert!(sent == 0 || !pid_alive(pid), "kill {pid}");
}

/// Ends the process `pid`, here a fake, at once. One that has ended by itself
/// is no error.
#[cfg(windows)]
pub fn kill(pid: u32) {
    let status = std::process::Command::new("taskkill")
        .args(["/F", "/PID", &pid.to_string()])
        .status()
        .expect("run taskkill");
    assert!(
        status.success() || !pid_alive(pid),
        "taskkill {pid}: {status}"
    );
}

/// The calls of a quit's `exit` closure, each as the moment it
/// came.
#[derive(Clone, Default)]
pub struct Exits(Arc<Mutex<Vec<Instant>>>);

impl Exits {
    /// An `exit` closure for `quit::run_quit`, which records its call.
    pub fn exit(&self) -> impl FnOnce() + Send + 'static {
        let calls = Arc::clone(&self.0);
        move || lock(&calls).push(Instant::now())
    }

    /// When each call came, oldest first.
    pub fn calls(&self) -> Vec<Instant> {
        lock(&self.0).clone()
    }

    /// Waits up to `limit` for the first call, and gives when it came.
    pub async fn first(&self, limit: Duration) -> Option<Instant> {
        wait_until(|| !self.calls().is_empty(), limit).await;
        self.calls().first().copied()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
