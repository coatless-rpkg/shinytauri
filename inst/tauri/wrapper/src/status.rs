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
mod tests {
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
            serde_json::to_string(&Status::new(Phase::StartingServer, "Starting server..."))
                .unwrap(),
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
            serde_json::to_string(&Status::new(Phase::StartingServer, "s").with_port(8123))
                .unwrap(),
            r#"{"phase":"starting_server","message":"s","port":8123}"#
        );
        assert_eq!(
            serde_json::to_string(
                &Status::new(Phase::PortConflict, "p").with_conflict(65535, 65536)
            )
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
        let versions = Status::new(Phase::RuntimeVersionsFound, "Found 2 R installations")
            .with_detail(serde_json::json!({"versions": [
                {"version": "4.6.2", "path": "/opt/R/4.6.2/bin/Rscript"},
                {"version": "4.5.0", "path": "/opt/R/4.5.0/bin/Rscript"},
            ]}));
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
}
