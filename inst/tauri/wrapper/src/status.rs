//! The lifecycle statuses, the log the shell page pulls them from, and
//! their lines in the run's log file.

use std::pin::pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use tokio::sync::Notify;
use tokio::time::{Instant, timeout_at};

use crate::debug::{self, Level};
use crate::logfile::escape_controls;

/// How long `lifecycle_next` waits for a new status before it answers with an
/// empty batch.
pub const LONG_POLL: Duration = Duration::from_secs(25);

/// A step of the app's start or stop, as the shell page names it.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    FindingRuntime,
    RuntimeFound,
    RuntimeVersionsFound,
    DownloadingRuntime,
    CheckingPackages,
    AwaitingInstallConfirmation,
    InstallingPackages,
    InstallError,
    PortConflict,
    StartingServer,
    ServerReady,
    ServerCrashed,
    /// The window's own web process ended.
    WindowCrashed,
    Error,
    /// The app is quitting and its server stops.
    ShuttingDown,
    StoppingServer,
    Cleanup,
    AppExit,
}

impl Phase {
    /// The phase's name in the JSON the page reads, such as `starting_server`.
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::FindingRuntime => "finding_runtime",
            Phase::RuntimeFound => "runtime_found",
            Phase::RuntimeVersionsFound => "runtime_versions_found",
            Phase::DownloadingRuntime => "downloading_runtime",
            Phase::CheckingPackages => "checking_packages",
            Phase::AwaitingInstallConfirmation => "awaiting_install_confirmation",
            Phase::InstallingPackages => "installing_packages",
            Phase::InstallError => "install_error",
            Phase::PortConflict => "port_conflict",
            Phase::StartingServer => "starting_server",
            Phase::ServerReady => "server_ready",
            Phase::ServerCrashed => "server_crashed",
            Phase::WindowCrashed => "window_crashed",
            Phase::Error => "error",
            Phase::ShuttingDown => "shutting_down",
            Phase::StoppingServer => "stopping_server",
            Phase::Cleanup => "cleanup",
            Phase::AppExit => "app_exit",
        }
    }
}

/// One status, as the shell page receives it. Every member but `phase` is left
/// out of the JSON when unset. `percent`, `port`, `attempted` and `next` sit
/// beside `message`, not in `detail`.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Status {
    pub phase: Phase,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<Value>,
    /// A download's progress, 0 to 100, or -1 for a step with no progress to
    /// show.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<i64>,
    /// The port a Python server starts on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// The port a Python `port_conflict` found taken.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attempted: Option<u16>,
    /// The port a Python `port_conflict` names next. 65536 follows 65535.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<u32>,
}

impl Status {
    /// A status with a message.
    pub fn new(phase: Phase, message: impl Into<String>) -> Status {
        Status {
            message: Some(message.into()),
            ..Status::bare(phase)
        }
    }

    /// A status with nothing but its phase, such as `app_exit`.
    pub fn bare(phase: Phase) -> Status {
        Status {
            phase,
            message: None,
            detail: None,
            percent: None,
            port: None,
            attempted: None,
            next: None,
        }
    }

    /// The same status with `detail` added.
    pub fn with_detail(self, detail: Value) -> Status {
        Status {
            detail: Some(detail),
            ..self
        }
    }

    /// The same status with `percent` added.
    pub fn with_percent(self, percent: i64) -> Status {
        Status {
            percent: Some(percent),
            ..self
        }
    }

    /// The same status with `port` added.
    pub fn with_port(self, port: u16) -> Status {
        Status {
            port: Some(port),
            ..self
        }
    }

    /// The same status with `attempted` and `next` added.
    pub fn with_conflict(self, attempted: u16, next: u32) -> Status {
        Status {
            attempted: Some(attempted),
            next: Some(next),
            ..self
        }
    }
}

/// The answer to one `lifecycle_next` call: the statuses after the page's
/// cursor, and the cursor to send next time.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Batch {
    pub seq: u64,
    pub items: Vec<Status>,
}

/// Called after each push or replay on a logged log, on the
/// thread that pushed, once none of the log's own locks is held, so it may
/// push to the log again.
///
/// The caller's locks may still be held. A backend pushes its starts'
/// statuses, its `server_crashed` among them, while it holds its start
/// generation's `current` lock, a std `Mutex`, which is not re-entrant:
/// through `Shared::push` and `Shared::finish` in `backend/generation.rs`,
/// the latter carrying a native backend's `server_crashed`, and through the
/// container backend's `let_go`, which carries its own. So an observer must
/// not:
/// - call into the backend that pushed where it takes that lock, as
///   `is_running` and `current_pid` do: the same thread would take it
///   again;
/// - take a lock that another thread holds while it waits for that
///   backend's lock, such as the suite's state lock, which `Suite::retry`
///   holds while it calls `is_running`;
/// - wait on the main thread, as a Tauri getter such as
///   `WebviewWindow::url` does: the main thread may be waiting for that
///   lock, and the lock stays held while the main thread is busy.
///
/// Work that needs any of these runs in a task the observer starts.
pub type StatusObserver = Arc<dyn Fn(&Status) + Send + Sync>;

/// Every status since the wrapper last loaded a shell page, numbered from 1.
/// The page pulls them with [`StatusLog::next`]; nothing is pushed into a
/// document. Each push is also a `[<prefix>] ` line in the run's log
/// file, unless the log is [`StatusLog::unlogged`].
///
/// A view made by [`StatusLog::with_prefix`] shares the statuses, the
/// waiters and the observer, and writes its own prefix.
pub struct StatusLog {
    shared: Arc<Shared>,
    /// The file lines' `[<prefix>]`: `lifecycle`, or `shinylive` for a
    /// suite's shared server.
    prefix: &'static str,
    /// Whether a push writes its file line and calls the observer.
    logged: bool,
}

/// What every view of one log shares.
struct Shared {
    state: Mutex<LogState>,
    pushed: Notify,
    observer: Mutex<Option<StatusObserver>>,
}

struct LogState {
    /// The kept statuses with their `seq`, oldest first. All are `>= mark`.
    items: Vec<(u64, Status)>,
    /// The first `seq` a replay (`after` is `None`) returns.
    mark: u64,
    /// The `seq` the next push takes.
    next_seq: u64,
}

impl StatusLog {
    /// An empty log whose file lines say `[lifecycle]`: the first status is
    /// seq 1, and a replay before any push returns seq 0.
    pub fn new() -> Arc<StatusLog> {
        StatusLog::made(true)
    }

    /// An empty log whose pushes write no file line and call no observer, for
    /// a stop the window has left, whose statuses upstream drops with the
    /// backend's listeners. The debug line stays.
    pub fn unlogged() -> Arc<StatusLog> {
        StatusLog::made(false)
    }

    fn made(logged: bool) -> Arc<StatusLog> {
        Arc::new(StatusLog {
            shared: Arc::new(Shared {
                state: Mutex::new(LogState {
                    items: Vec::new(),
                    mark: 1,
                    next_seq: 1,
                }),
                pushed: Notify::new(),
                observer: Mutex::new(None),
            }),
            prefix: "lifecycle",
            logged,
        })
    }

    /// A view of this log whose file lines say `[<prefix>]`.
    pub fn with_prefix(&self, prefix: &'static str) -> Arc<StatusLog> {
        Arc::new(StatusLog {
            shared: Arc::clone(&self.shared),
            prefix,
            logged: self.logged,
        })
    }

    /// Sets the observer every view of this log calls after a push, in
    /// place of any earlier one. [`StatusObserver`] says what
    /// it may do.
    pub fn set_observer(&self, observer: StatusObserver) {
        *lock(&self.shared.observer) = Some(observer);
    }

    /// Record a status, write its file line, print its `[lifecycle]`
    /// debug line, wake every waiting [`StatusLog::next`], then call the
    /// observer. Returns the status's seq.
    pub fn push(&self, s: Status) -> u64 {
        let file_line = self.logged.then(|| status_log_line(self.prefix, &s));
        self.record(s, file_line)
    }

    /// [`StatusLog::push`] with no file line: a status pushed again after
    /// the wrapper has loaded a shell page for it, which the file already
    /// holds. The observer is still called.
    pub fn replay(&self, s: Status) -> u64 {
        self.record(s, None)
    }

    /// The file text of the newest kept `error`, `install_error` or
    /// `server_crashed` status: what a start that reported its failure
    /// failed with.
    pub fn last_terminal_message(&self) -> Option<String> {
        let state = self.lock();
        let (_, s) = state.items.iter().rev().find(|(_, s)| {
            matches!(
                s.phase,
                Phase::Error | Phase::InstallError | Phase::ServerCrashed
            )
        })?;
        Some(status_file_text(s))
    }

    /// Record `s`, write `file_line` at INFO when given, print the debug
    /// line, which the smoke harness reads, wake the waiters, then call the
    /// observer. None of this log's locks is held by then, so the observer
    /// may push to it, but the caller's locks are: a backend's push or
    /// finish calls this under its generation lock ([`StatusObserver`]).
    fn record(&self, s: Status, file_line: Option<String>) -> u64 {
        let line = lifecycle_line(&s);
        let seq = {
            let mut state = self.lock();
            let seq = state.next_seq;
            state.next_seq += 1;
            state.items.push((seq, s.clone()));
            seq
        };
        if let Some(file_line) = file_line {
            debug::log(Level::Info, &file_line);
        }
        debug::debug(&line);
        self.shared.pushed.notify_waiters();
        if self.logged {
            let observer = lock(&self.shared.observer).clone();
            if let Some(observer) = observer {
                observer(&s);
            }
        }
        seq
    }

    /// Note that the wrapper is loading a shell page: a replay starts at the
    /// next status, and the older ones are dropped.
    pub fn mark_shell_load(&self) {
        let mut state = self.lock();
        state.mark = state.next_seq;
        // Every kept status is older than the new mark.
        state.items.clear();
    }

    /// The statuses after `after`, or every kept one when `after` is `None`.
    /// When there are none yet, waits up to `wait` for a push, then answers
    /// with an empty batch that keeps the cursor: `after`, or `mark - 1` for
    /// a replay.
    pub async fn next(&self, after: Option<u64>, wait: Duration) -> Batch {
        let deadline = Instant::now() + wait;
        loop {
            // Listen before looking, so a push between the two is not missed.
            let mut pushed = pin!(self.shared.pushed.notified());
            pushed.as_mut().enable();
            let batch = self.batch(after);
            if !batch.items.is_empty() {
                return batch;
            }
            if timeout_at(deadline, pushed).await.is_err() {
                return self.batch(after);
            }
        }
    }

    fn batch(&self, after: Option<u64>) -> Batch {
        let state = self.lock();
        let (start, cursor) = match after {
            Some(a) => (state.items.partition_point(|(seq, _)| *seq <= a), a),
            // Every kept status is a replay's.
            None => (0, state.mark - 1),
        };
        let newer = &state.items[start..];
        Batch {
            seq: newer.last().map_or(cursor, |(seq, _)| *seq),
            items: newer.iter().map(|(_, s)| s.clone()).collect(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, LogState> {
        lock(&self.shared.state)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A status's text in the file: its message with control characters escaped,
/// so one status is one line, or nothing. An `install_error` keeps only its
/// first line, which holds none of the installer's output, then
/// ` (1 more line on screen)` or ` (<n> more lines on screen)` when it has
/// more.
pub fn status_file_text(s: &Status) -> String {
    let message = s.message.as_deref().unwrap_or("");
    if s.phase != Phase::InstallError {
        return escape_controls(message);
    }
    let mut lines = message.lines();
    let first = escape_controls(lines.next().unwrap_or(""));
    match lines.count() {
        0 => first,
        1 => format!("{first} (1 more line on screen)"),
        more => format!("{first} ({more} more lines on screen)"),
    }
}

/// A status's INFO line in the file: `[<prefix>] <phase>: <text>`, with
/// [`status_file_text`] and never the detail, as shinyelectron writes it.
pub fn status_log_line(prefix: &str, s: &Status) -> String {
    format!("[{prefix}] {}: {}", s.phase.as_str(), status_file_text(s))
}

/// The debug line for a status, whatever its log's prefix:
/// `[lifecycle] <phase>: <message>`, as shinyelectron logs it, then a detail
/// for four phases: ` (<N>%)` for `downloading_runtime` when `percent` is 0 or
/// more; ` missing=<a,b> system_deps=<c,d>` for
/// `awaiting_install_confirmation`; ` versions=<v1,v2>` for
/// `runtime_versions_found`; and ` <index+1>/<total>` for
/// `installing_packages`.
fn lifecycle_line(s: &Status) -> String {
    let mut line = format!(
        "[lifecycle] {}: {}",
        s.phase.as_str(),
        s.message.as_deref().unwrap_or("")
    );
    let detail = |key: &str| s.detail.as_ref().and_then(|d| d.get(key));
    match s.phase {
        Phase::DownloadingRuntime => {
            if let Some(percent) = s.percent.filter(|p| *p >= 0) {
                line.push_str(&format!(" ({percent}%)"));
            }
        }
        Phase::AwaitingInstallConfirmation => line.push_str(&format!(
            " missing={} system_deps={}",
            joined(detail("missing"), None),
            joined(detail("system_deps"), None)
        )),
        Phase::RuntimeVersionsFound => line.push_str(&format!(
            " versions={}",
            joined(detail("versions"), Some("version"))
        )),
        Phase::InstallingPackages => {
            let index = detail("index").and_then(Value::as_u64);
            let total = detail("total").and_then(Value::as_u64);
            if let (Some(index), Some(total)) = (index, total) {
                line.push_str(&format!(" {}/{total}", index.saturating_add(1)));
            }
        }
        _ => {}
    }
    line
}

/// The strings of a detail list, joined by commas: each item itself, or its
/// `member` when the items are objects. Anything else is left out.
fn joined(list: Option<&Value>, member: Option<&str>) -> String {
    let items = list.and_then(Value::as_array).map(Vec::as_slice);
    items
        .unwrap_or_default()
        .iter()
        .filter_map(|item| match member {
            Some(key) => item.get(key)?.as_str(),
            None => item.as_str(),
        })
        .collect::<Vec<_>>()
        .join(",")
}

#[cfg(test)]
#[path = "unit_tests/status.rs"]
mod tests;
