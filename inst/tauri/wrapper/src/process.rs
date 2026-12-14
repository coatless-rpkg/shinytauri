//! Child processes in their own process group (Unix) or Job Object (Windows),
//! with their stop rules and the stderr tail; the environment and working
//! folder they start with, their cancellation, the runner for tools such as
//! the R installer, and the probe helper for short engine commands.
//!
//! Two ways out of the registry and the Job Object exist, for the
//! container's `stop` and `rm`, which must outlive the wrapper:
//! [`start_detached`], whose child can be waited for, and
//! [`launch_detached`], which waits for nothing and needs no tokio runtime,
//! for the panic hook. On Unix their children lead a process group of their
//! own that is never registered, so [`kill_registered_groups`] and a
//! terminal's Ctrl+C miss them; on Windows they ask to break away from any
//! Job Object the wrapper runs in.

use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
#[cfg(unix)]
use std::sync::TryLockError;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

#[cfg(unix)]
use process_wrap::tokio::ProcessGroup;
use process_wrap::tokio::{ChildWrapper, CommandWrap};
#[cfg(windows)]
use process_wrap::tokio::{CreationFlags, JobObject, KillOnDrop};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, ChildStderr, ChildStdout, Command};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::timeout;
#[cfg(unix)]
use tokio::time::{Instant, sleep, timeout_at};

use crate::debug::{self, Level};
use crate::lines::{LineSplitter, Piece};
use crate::r_launch::Os;
use crate::readiness::format_seconds;
use crate::runtimes::appimage_scrub;

pub use crate::lines::{OUTPUT_LINE_BYTES, OUTPUT_LINES};

/// How long a stopped child's group has between SIGTERM and SIGKILL.
pub const STOP_GRACE: Duration = Duration::from_millis(500);

/// How much of a child's stderr is kept for error reports.
pub const STDERR_TAIL_BYTES: usize = 1_048_576;

/// How many bytes a pipe's reader asks for at a time.
const READ_BYTES: usize = 8192;

/// How long the readers of a child that has ended get to read the rest of
/// its pipes. A process that the child started can hold a pipe open after
/// the child ends.
pub const OUTPUT_WAIT: Duration = Duration::from_secs(1);

/// Windows' `CREATE_NO_WINDOW` process creation flag.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Windows' `CREATE_BREAKAWAY_FROM_JOB` process creation flag.
#[cfg(windows)]
const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;

/// How often a stop checks whether the rest of the group has gone.
#[cfg(unix)]
const GROUP_POLL: Duration = Duration::from_millis(20);

/// How a child ended. `code` is `None` when a signal ended it. `signal` is
/// set only on Unix, named as Node names it (`SIGKILL`).
#[derive(Clone, Debug, PartialEq)]
pub struct ExitInfo {
    pub code: Option<i64>,
    pub signal: Option<String>,
}

/// The exit of a child whose status could not be read.
const UNKNOWN_EXIT: ExitInfo = ExitInfo {
    code: None,
    signal: None,
};

/// The child's output pipes. stdin is not piped.
#[derive(Debug)]
pub struct Pipes {
    pub stdout: Option<ChildStdout>,
    pub stderr: Option<ChildStderr>,
}

/// A handle on a child that [`start_group`] started. Clones share the child.
#[derive(Clone, Debug)]
pub struct Supervised {
    pid: u32,
    exit: watch::Receiver<Option<ExitInfo>>,
    stop: Arc<watch::Sender<Option<Duration>>>,
}

impl Supervised {
    /// The child's process id, which is also its process group id on Unix.
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// How the child ended, or `None` while it runs.
    pub fn has_exited(&self) -> Option<ExitInfo> {
        self.exit.borrow().clone()
    }

    /// Waits for the child to end and says how it ended.
    pub async fn exited(&self) -> ExitInfo {
        let mut exit = self.exit.clone();
        // An error means the supervising task ended without a result, which
        // happens only when its runtime shuts down.
        let info = exit
            .wait_for(Option::is_some)
            .await
            .ok()
            .and_then(|info| info.clone());
        info.unwrap_or(UNKNOWN_EXIT)
    }

    /// Stops the child and its group, then says how the child ended.
    ///
    /// On Unix the group gets SIGTERM, then SIGKILL once `grace` has passed
    /// with any of it still running. On Windows the Job Object ends at once,
    /// as there is no SIGTERM to send. Only the first call
    /// starts a stop; later calls, and calls after the child ended by itself,
    /// wait for the same exit.
    pub async fn stop(&self, grace: Duration) -> ExitInfo {
        self.stop.send_if_modified(|request| {
            if request.is_some() {
                return false;
            }
            *request = Some(grace);
            true
        });
        self.exited().await
    }
}

/// A child process to start: its program and arguments, the changes it
/// makes to the inherited environment, its working folder, and whether it
/// keeps the environment an AppImage's `AppRun` set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChildSpec {
    pub program: OsString,
    pub args: Vec<OsString>,
    /// Changes to the inherited environment, applied in order: `Some` sets
    /// the variable, `None` removes it. A later change to a name wins.
    pub env: Vec<(OsString, Option<OsString>)>,
    /// The working folder; `None` keeps the wrapper's own. On Windows it
    /// must not start with `\\?\`, which std refuses for a child.
    pub cwd: Option<PathBuf>,
    /// Whether the child is a bundled runtime's, which lives inside the
    /// app's AppImage on Linux and keeps the environment the image's
    /// `AppRun` set. Every other child gets the user's own back
    /// ([`ChildSpec::env_on`]).
    pub keep_image_env: bool,
}

impl ChildSpec {
    /// `program` with no arguments, the inherited environment and the
    /// wrapper's working folder.
    pub fn new(program: impl Into<OsString>) -> ChildSpec {
        ChildSpec {
            program: program.into(),
            args: Vec::new(),
            env: Vec::new(),
            cwd: None,
            keep_image_env: false,
        }
    }

    /// Marks the child as a bundled runtime's, which keeps the environment
    /// an AppImage's `AppRun` set.
    pub fn keep_image_env(mut self) -> ChildSpec {
        self.keep_image_env = true;
        self
    }

    /// The changes to the inherited environment that the child starts with on
    /// `os`, with `var` reading the wrapper's environment: the spec's own,
    /// then, unless the spec keeps the image's environment, those of
    /// [`user_env_changes`] for the environment the spec's own leave the
    /// child. So a system or downloaded runtime, a venv over one, or a system
    /// tool, started from an AppImage, gets the user's own search paths and no
    /// `PYTHONHOME` under `$APPDIR`. A value the spec sets loses the image's
    /// entries too.
    pub fn env_on(
        &self,
        os: Os,
        var: impl Fn(&str) -> Option<OsString>,
    ) -> Vec<(OsString, Option<OsString>)> {
        let mut env = self.env.clone();
        if !self.keep_image_env {
            let child_var = |name: &str| match self.env_value(name) {
                Some(value) => value.map(OsStr::to_os_string),
                None => var(name),
            };
            env.extend(user_env_changes(os, child_var));
        }
        env
    }

    /// Adds one argument.
    pub fn arg(mut self, a: impl Into<OsString>) -> ChildSpec {
        self.args.push(a.into());
        self
    }

    /// Adds each argument in turn.
    pub fn args(mut self, it: impl IntoIterator<Item = impl Into<OsString>>) -> ChildSpec {
        self.args.extend(it.into_iter().map(Into::into));
        self
    }

    /// Sets the variable `k` to `v`.
    pub fn env(mut self, k: impl Into<OsString>, v: impl Into<OsString>) -> ChildSpec {
        self.env.push((k.into(), Some(v.into())));
        self
    }

    /// Removes the variable `k`.
    pub fn env_remove(mut self, k: impl Into<OsString>) -> ChildSpec {
        self.env.push((k.into(), None));
        self
    }

    /// Adds each change in `list`, in order.
    pub fn envs(mut self, list: Vec<(OsString, Option<OsString>)>) -> ChildSpec {
        self.env.extend(list);
        self
    }

    /// Runs the child in `dir`.
    pub fn cwd(mut self, dir: impl Into<PathBuf>) -> ChildSpec {
        self.cwd = Some(dir.into());
        self
    }

    /// The last change to the variable `k`, for tests: `Some(Some(value))`
    /// when it is set, `Some(None)` when it is removed, and `None` when the
    /// spec leaves it as inherited. Names compare exactly.
    pub fn env_value(&self, k: &str) -> Option<Option<&OsStr>> {
        self.env
            .iter()
            .rev()
            .find(|(name, _)| name.as_os_str() == OsStr::new(k))
            .map(|(_, value)| value.as_deref())
    }

    /// A command for this spec, with stdin null and the environment of
    /// [`ChildSpec::env_on`] for this system.
    fn command(&self) -> Command {
        Command::from(self.std_command())
    }

    /// [`ChildSpec::command`] as a std command, which needs no tokio
    /// runtime to start.
    fn std_command(&self) -> std::process::Command {
        let mut command = std::process::Command::new(&self.program);
        command.args(&self.args).stdin(Stdio::null());
        apply_env(
            &mut command,
            &self.env_on(Os::current(), |name| std::env::var_os(name)),
        );
        if let Some(dir) = &self.cwd {
            command.current_dir(dir);
        }
        command
    }
}

/// The changes that give a child started on `os` the environment the user had
/// before an AppImage's `AppRun` changed it, with `var` reading the
/// environment the child would otherwise get: on Linux, whose bundles are
/// AppImages, those of [`appimage_scrub`] for the `APPDIR` that `var` reads;
/// elsewhere none. Every child but a bundled runtime's gets them: those of a
/// [`ChildSpec`] through [`ChildSpec::env_on`], and the launchers that open a
/// link in the browser.
pub fn user_env_changes(
    os: Os,
    var: impl Fn(&str) -> Option<OsString>,
) -> Vec<(OsString, Option<OsString>)> {
    if os != Os::Linux {
        return Vec::new();
    }
    appimage_scrub(var("APPDIR").as_deref(), var)
}

/// Makes each change in `changes` to `command`'s environment, in order:
/// `Some` sets the variable and `None` removes it.
pub fn apply_env(command: &mut std::process::Command, changes: &[(OsString, Option<OsString>)]) {
    for (name, value) in changes {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
}

/// Starts `spec` in a group of its own and supervises it.
///
/// stdin is null; stdout and stderr are piped. The environment is the
/// inherited one with the changes of [`ChildSpec::env_on`], and the
/// working folder is the spec's, if it names one. On Unix the child
/// leads its own process group, registered for [`kill_registered_groups`].
/// On Windows it runs in a Job Object that ends its processes when the last
/// handle to it closes, even if the wrapper crashes, and it opens no
/// console window.
///
/// Call it inside a tokio runtime: the task that waits on the child runs
/// there.
pub fn start_group(spec: &ChildSpec) -> io::Result<(Supervised, Pipes)> {
    let mut command = spec.command();
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut command = CommandWrap::from(command);
    #[cfg(unix)]
    command.wrap(ProcessGroup::leader());
    // The flags go through process-wrap's `CreationFlags`, because the Job
    // Object wrapper replaces any flags set on the command itself.
    #[cfg(windows)]
    command
        .wrap(CreationFlags(CREATE_NO_WINDOW))
        .wrap(JobObject)
        .wrap(KillOnDrop);

    let mut child = command.spawn()?;
    let pid = child
        .id()
        .ok_or_else(|| io::Error::other("the child has no process id"))?;
    let pipes = Pipes {
        stdout: child.stdout().take(),
        stderr: child.stderr().take(),
    };
    // Registered before the task starts, so its removal always comes after.
    register(pid);

    let (exit_tx, exit_rx) = watch::channel(None);
    let (stop_tx, stop_rx) = watch::channel(None);
    tokio::spawn(supervise(child, pid, stop_rx, exit_tx));
    let supervised = Supervised {
        pid,
        exit: exit_rx,
        stop: Arc::new(stop_tx),
    };
    Ok((supervised, pipes))
}

/// Owns the child: waits for it to end, or stops it when asked, then
/// publishes how it ended.
async fn supervise(
    mut child: Box<dyn ChildWrapper>,
    pid: u32,
    mut stop: watch::Receiver<Option<Duration>>,
    exit: watch::Sender<Option<ExitInfo>>,
) {
    let status = tokio::select! {
        status = child.wait() => status,
        grace = stop_requested(&mut stop) => end_group(child.as_mut(), pid, grace).await,
    };
    unregister(pid);
    exit.send_replace(Some(status.map_or(UNKNOWN_EXIT, exit_info)));
}

/// Waits for the first stop request and gives its grace period. Once every
/// [`Supervised`] handle is gone no request can come, so this never returns.
async fn stop_requested(stop: &mut watch::Receiver<Option<Duration>>) -> Duration {
    let requested = stop
        .wait_for(Option::is_some)
        .await
        .ok()
        .and_then(|grace| *grace);
    match requested {
        Some(grace) => grace,
        None => std::future::pending().await,
    }
}

/// SIGTERM to the group; SIGKILL once `grace` has passed with the leader or
/// any other member still running; then the leader's exit.
#[cfg(unix)]
async fn end_group(
    child: &mut dyn ChildWrapper,
    pid: u32,
    grace: Duration,
) -> io::Result<ExitStatus> {
    signal_group(pid, libc::SIGTERM);
    let deadline = Instant::now() + grace;
    let leader = timeout_at(deadline, child.wait()).await;
    if leader.is_ok() {
        // The leader is gone. The rest of the group gets what is left of the
        // grace period.
        while signal_group(pid, 0) && Instant::now() < deadline {
            sleep(GROUP_POLL).await;
        }
    }
    signal_group(pid, libc::SIGKILL);
    match leader {
        Ok(status) => status,
        Err(_elapsed) => child.wait().await,
    }
}

/// Ends the Job Object at once, then gives the leader's exit.
#[cfg(windows)]
async fn end_group(
    child: &mut dyn ChildWrapper,
    _pid: u32,
    _grace: Duration,
) -> io::Result<ExitStatus> {
    // process-wrap ends the whole Job Object here, not only the leader.
    let _ = child.start_kill();
    child.wait().await
}

#[cfg(unix)]
fn exit_info(status: ExitStatus) -> ExitInfo {
    use std::os::unix::process::ExitStatusExt;

    ExitInfo {
        code: status.code().map(i64::from),
        signal: status.signal().map(signal_name),
    }
}

#[cfg(windows)]
fn exit_info(status: ExitStatus) -> ExitInfo {
    ExitInfo {
        code: status.code().map(windows_exit_code),
        signal: None,
    }
}

/// A Windows exit status read as the unsigned DWORD it is, as Node reports
/// it: an access violation is `3221225477`, not `-1073741819`.
pub fn windows_exit_code(raw: i32) -> i64 {
    i64::from(raw as u32)
}

/// A signal's name as Node gives it, such as `SIGKILL`, for the signals Node
/// names; `SIG<n>` for any other. The numbers differ between macOS and
/// Linux, so this matches on the `libc` constants.
#[cfg(unix)]
pub fn signal_name(sig: i32) -> String {
    let name = match sig {
        libc::SIGHUP => "HUP",
        libc::SIGINT => "INT",
        libc::SIGQUIT => "QUIT",
        libc::SIGILL => "ILL",
        libc::SIGTRAP => "TRAP",
        libc::SIGABRT => "ABRT",
        libc::SIGBUS => "BUS",
        libc::SIGFPE => "FPE",
        libc::SIGKILL => "KILL",
        libc::SIGUSR1 => "USR1",
        libc::SIGSEGV => "SEGV",
        libc::SIGUSR2 => "USR2",
        libc::SIGPIPE => "PIPE",
        libc::SIGALRM => "ALRM",
        libc::SIGTERM => "TERM",
        libc::SIGXCPU => "XCPU",
        libc::SIGXFSZ => "XFSZ",
        libc::SIGSYS => "SYS",
        _ => return format!("SIG{sig}"),
    };
    format!("SIG{name}")
}

/// The process ids of the running children of [`start_group`], which on
/// Unix are also their process groups, for [`kill_registered_groups`] and
/// [`started_pids`].
static GROUPS: Mutex<Vec<u32>> = Mutex::new(Vec::new());

fn register(pid: u32) {
    lock(&GROUPS).push(pid);
}

fn unregister(pid: u32) {
    lock(&GROUPS).retain(|&group| group != pid);
}

/// The process ids of the running children of [`run_short`], for
/// [`started_pids`] alone: they lead no process group, so
/// [`kill_registered_groups`] must not see them.
static SHORT: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// Keeps a [`run_short`] child in [`SHORT`] until it is dropped, however the
/// run ends.
struct ShortPid(u32);

impl ShortPid {
    fn new(pid: u32) -> ShortPid {
        lock(&SHORT).push(pid);
        ShortPid(pid)
    }
}

impl Drop for ShortPid {
    fn drop(&mut self) {
        lock(&SHORT).retain(|&pid| pid != self.0);
    }
}

/// The process ids of the running children of [`start_group`] and
/// [`run_short`]: the servers, installs and engine commands, whose trees
/// Resource Usage leaves out of the app's own. A detached child is
/// not among them.
///
/// A child can start or end while the process table is read, so a reader
/// asks both before and after that and leaves out the trees of both lists.
pub fn started_pids() -> Vec<u32> {
    let mut pids = lock(&GROUPS).clone();
    pids.extend(lock(&SHORT).iter());
    pids
}

/// Sends SIGKILL to every running child's group, for the exit and panic
/// paths that cannot wait for a stop.
///
/// It never blocks: if the registry is locked elsewhere (a panic inside
/// [`start_group`] or a child's exit cleanup), it does nothing. On Windows it
/// does nothing, because each Job Object closes with the process.
pub fn kill_registered_groups() {
    #[cfg(unix)]
    {
        let groups = match GROUPS.try_lock() {
            Ok(groups) => groups,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return,
        };
        for &pgid in groups.iter() {
            signal_group(pgid, libc::SIGKILL);
        }
    }
}

/// Sends `sig` to the process group `pgid` and says whether it reached any
/// process; signal 0 only checks that the group still has one.
#[cfg(unix)]
fn signal_group(pgid: u32, sig: libc::c_int) -> bool {
    // 0 would be this process's own group and 1 is init's: never those.
    let Ok(pgid) = libc::pid_t::try_from(pgid) else {
        return false;
    };
    if pgid <= 1 {
        return false;
    }
    // SAFETY: killpg only sends a signal. A group that has gone gives ESRCH.
    unsafe { libc::killpg(pgid, sig) == 0 }
}

/// Keeps a console program that a GUI app starts from opening a console
/// window: sets `CREATE_NO_WINDOW` on Windows and does nothing elsewhere.
pub fn no_window(cmd: &mut tokio::process::Command) {
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    #[cfg(not(windows))]
    let _ = cmd;
}

/// The last bytes of a child's stderr, kept for error reports.
#[derive(Clone, Debug)]
pub struct StderrTail {
    cap: usize,
    text: String,
}

impl StderrTail {
    /// An empty tail that keeps the last `cap` bytes.
    pub fn new(cap: usize) -> StderrTail {
        StderrTail {
            cap,
            text: String::new(),
        }
    }

    /// Appends `line` and a `\n`.
    pub fn push_line(&mut self, line: &str) {
        self.push_piece(line, true);
    }

    /// Appends a piece of a line, and a `\n` when it ends its line, so the
    /// pieces of one line join again.
    pub fn push_piece(&mut self, text: &str, ended: bool) {
        self.text.push_str(text);
        if ended {
            self.text.push('\n');
        }
        // Trimming only past twice the cap keeps a long run of lines from
        // moving the whole tail on every push.
        if self.text.len() > self.cap.saturating_mul(2) {
            let start = self.start();
            self.text.drain(..start);
        }
    }

    /// The last `cap` bytes, or fewer so as not to start inside a character.
    pub fn text(&self) -> String {
        self.text[self.start()..].to_owned()
    }

    fn start(&self) -> usize {
        let mut start = self.text.len().saturating_sub(self.cap);
        while !self.text.is_char_boundary(start) {
            start += 1;
        }
        start
    }
}

/// Cancels the [`Cancel`]s of its pair. Clones cancel the same pair.
#[derive(Clone, Debug)]
pub struct CancelHandle {
    sender: watch::Sender<bool>,
}

/// Tells whether its pair's [`CancelHandle`] has cancelled. Clones share the
/// answer.
#[derive(Clone, Debug)]
pub struct Cancel {
    receiver: watch::Receiver<bool>,
}

/// A new handle and the cancel it controls.
pub fn cancel_pair() -> (CancelHandle, Cancel) {
    let (sender, receiver) = watch::channel(false);
    (CancelHandle { sender }, Cancel { receiver })
}

impl CancelHandle {
    /// Cancels the pair. Later calls change nothing.
    pub fn cancel(&self) {
        self.sender.send_replace(true);
    }
}

impl Cancel {
    /// A cancel that never comes.
    pub fn never() -> Cancel {
        cancel_pair().1
    }

    /// Whether the pair has been cancelled.
    pub fn is_cancelled(&self) -> bool {
        *self.receiver.borrow()
    }

    /// Completes once the pair is cancelled, at once if it already is. Once
    /// every handle is gone without a cancel none can come, so it never
    /// completes.
    pub fn cancelled(&self) -> impl Future<Output = ()> + Send + use<> {
        let mut receiver = self.receiver.clone();
        async move {
            if receiver.wait_for(|cancelled| *cancelled).await.is_err() {
                std::future::pending::<()>().await;
            }
        }
    }
}

/// The last [`OUTPUT_LINES`] lines of a tool's output that are not blank,
/// each cut to at most [`OUTPUT_LINE_BYTES`].
#[derive(Clone, Debug, Default)]
pub struct OutputRing {
    lines: VecDeque<String>,
}

impl OutputRing {
    /// An empty ring.
    pub fn new() -> OutputRing {
        OutputRing::default()
    }

    /// Adds `line`, cut so as not to end inside a character, and drops the
    /// oldest line once there are more than [`OUTPUT_LINES`]. A line that is
    /// blank after trimming is not kept. The cut stays after the splitter's,
    /// since a piece of bytes that are not UTF-8 grows when decoded.
    pub fn push(&mut self, line: &str) {
        if line.trim().is_empty() {
            return;
        }
        if self.lines.len() == OUTPUT_LINES {
            self.lines.pop_front();
        }
        let end = line.floor_char_boundary(OUTPUT_LINE_BYTES);
        self.lines.push_back(line[..end].to_owned());
    }

    /// The kept lines, oldest first.
    pub fn lines(&self) -> Vec<String> {
        self.lines.iter().cloned().collect()
    }

    /// The kept lines joined by `\n`.
    pub fn text(&self) -> String {
        self.lines().join("\n")
    }
}

/// How a tool run ended.
#[derive(Clone, Debug, PartialEq)]
pub enum ToolEnd {
    /// The tool ended by itself.
    Exited(ExitInfo),
    /// It ran past its limit and was stopped.
    TimedOut,
    /// It was cancelled, and stopped if it had started.
    Cancelled,
    /// It could not be started, for this reason.
    NotStarted(String),
}

/// A finished tool run.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolRun {
    pub end: ToolEnd,
    /// The tool's stdout, line by line, each line ending in `\n`: all of it,
    /// or its last [`STDERR_TAIL_BYTES`].
    pub stdout: String,
    /// The last lines of stdout and stderr together that are not blank, in
    /// the order they were read, a long line in pieces.
    pub ring: Vec<String>,
}

/// What a tool's two readers collect.
struct ToolOutput {
    ring: OutputRing,
    stdout: StderrTail,
}

/// Runs a tool such as the R installer to its end.
///
/// It starts `spec` with [`start_group`], reads stdout and stderr line by
/// line, a long line in pieces, into one [`OutputRing`], logs each
/// line or piece at DEBUG as `<program file name>: <line>`, and keeps
/// stdout with the pieces of each line joined. It waits for the exit,
/// for `limit` to pass (`None`: no limit) or for the cancel; on the limit or
/// the cancel it stops the group with [`STOP_GRACE`]. A spec already
/// cancelled is not started.
pub async fn run_tool(spec: &ChildSpec, limit: Option<Duration>, cancel: &Cancel) -> ToolRun {
    run_tool_started(spec, limit, cancel, |_| {}).await
}

/// [`run_tool`], which also hands the child's process id to `started` as
/// soon as the child has started, so the install lock can
/// name R. A child that does not start calls nothing.
pub async fn run_tool_started(
    spec: &ChildSpec,
    limit: Option<Duration>,
    cancel: &Cancel,
    started: impl FnOnce(u32) + Send,
) -> ToolRun {
    let unstarted = |end| ToolRun {
        end,
        stdout: String::new(),
        ring: Vec::new(),
    };
    if cancel.is_cancelled() {
        return unstarted(ToolEnd::Cancelled);
    }
    let (child, pipes) = match start_group(spec) {
        Ok(group) => group,
        Err(err) => return unstarted(ToolEnd::NotStarted(err.to_string())),
    };
    started(child.pid());
    let output = Arc::new(Mutex::new(ToolOutput {
        ring: OutputRing::new(),
        stdout: StderrTail::new(STDERR_TAIL_BYTES),
    }));
    let name: Arc<str> = program_name(&spec.program).into();
    let stdout = spawn_reader(pipes.stdout, {
        let (output, name) = (Arc::clone(&output), Arc::clone(&name));
        move |line: &str, ended: bool| {
            debug::log(Level::Debug, &format!("{name}: {line}"));
            let mut output = lock(&output);
            output.ring.push(line);
            output.stdout.push_piece(line, ended);
        }
    });
    let stderr = spawn_reader(pipes.stderr, {
        let (output, name) = (Arc::clone(&output), Arc::clone(&name));
        move |line: &str, _ended: bool| {
            debug::log(Level::Debug, &format!("{name}: {line}"));
            lock(&output).ring.push(line);
        }
    });

    let end = run_end(&child, limit, cancel).await;
    finish_readers(stdout, stderr).await;

    let output = lock(&output);
    ToolRun {
        end,
        stdout: output.stdout.text(),
        ring: output.ring.lines(),
    }
}

/// A finished short command: how it ended, and the last
/// [`STDERR_TAIL_BYTES`] of its stdout and of its stderr, read line by line,
/// each line ending in `\n`.
#[derive(Clone, Debug, PartialEq)]
pub struct Probe {
    pub end: ToolEnd,
    pub stdout: String,
    pub stderr: String,
}

impl Probe {
    /// Whether the command ended by itself with code 0.
    pub fn succeeded(&self) -> bool {
        self.code() == Some(0)
    }

    /// The command's exit code, when it ended by itself with one.
    pub fn code(&self) -> Option<i64> {
        match &self.end {
            ToolEnd::Exited(exit) => exit.code,
            _ => None,
        }
    }
}

/// Runs a short command, such as an engine command, to its end.
///
/// As [`run_tool`] does, it starts `spec` with [`start_group`] and waits for
/// the exit, for `limit` to pass (`None`: no limit) or for the cancel,
/// stopping the group with [`STOP_GRACE`] on the limit or the cancel. It
/// keeps the last [`STDERR_TAIL_BYTES`] of stdout and of stderr apart and
/// logs nothing. A spec already cancelled is not started.
pub async fn run_probe(spec: &ChildSpec, limit: Option<Duration>, cancel: &Cancel) -> Probe {
    let unstarted = |end| Probe {
        end,
        stdout: String::new(),
        stderr: String::new(),
    };
    if cancel.is_cancelled() {
        return unstarted(ToolEnd::Cancelled);
    }
    let (child, pipes) = match start_group(spec) {
        Ok(started) => started,
        Err(err) => return unstarted(ToolEnd::NotStarted(err.to_string())),
    };
    let stdout = Arc::new(Mutex::new(StderrTail::new(STDERR_TAIL_BYTES)));
    let stderr = Arc::new(Mutex::new(StderrTail::new(STDERR_TAIL_BYTES)));
    let stdout_reader = spawn_reader(pipes.stdout, keep_in(&stdout));
    let stderr_reader = spawn_reader(pipes.stderr, keep_in(&stderr));

    let end = run_end(&child, limit, cancel).await;
    finish_readers(stdout_reader, stderr_reader).await;

    Probe {
        end,
        stdout: lock(&stdout).text(),
        stderr: lock(&stderr).text(),
    }
}

/// A reader's handler that adds each line to `tail`, with the pieces of a
/// long line joined.
fn keep_in(tail: &Arc<Mutex<StderrTail>>) -> impl FnMut(&str, bool) + Send + 'static {
    let tail = Arc::clone(tail);
    move |text, ended| lock(&tail).push_piece(text, ended)
}

/// How a run of `child` ends: its exit, or the cancel or `limit` (`None`: no
/// limit), on either of which the group is stopped with [`STOP_GRACE`]. An
/// exit that is already there wins.
async fn run_end(child: &Supervised, limit: Option<Duration>, cancel: &Cancel) -> ToolEnd {
    tokio::select! {
        biased;
        exit = child.exited() => ToolEnd::Exited(exit),
        () = cancel.cancelled() => {
            child.stop(STOP_GRACE).await;
            ToolEnd::Cancelled
        }
        () = run_out(limit) => {
            child.stop(STOP_GRACE).await;
            ToolEnd::TimedOut
        }
    }
}

/// Waits until the process group that `leader` led has no process left, as after a run of `leader` stopped at its limit: until
/// `kill(-leader, 0)` fails with `ESRCH`, looking every 50 ms. Gives
/// `false` when `limit` passes first. A `leader` that cannot name a group
/// of its own (0, 1, or too large for `pid_t`) has none to wait for.
#[cfg(unix)]
pub async fn wait_for_group_end(leader: u32, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        if !group_has_a_process(leader) {
            return true;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return false;
        }
        sleep(GROUP_END_POLL.min(left)).await;
    }
}

/// [`wait_for_group_end`] on Windows gives `true` at once: a run's Job
/// Object is already empty when the run ends, since its stop waits until
/// no process is left in it.
#[cfg(windows)]
pub async fn wait_for_group_end(_leader: u32, _limit: Duration) -> bool {
    true
}

/// How often [`wait_for_group_end`] looks at the group.
#[cfg(unix)]
const GROUP_END_POLL: Duration = Duration::from_millis(50);

/// Whether the process group `pgid` still holds a process: `kill(-pgid, 0)`
/// succeeds, or fails other than with `ESRCH`, as with `EPERM` for a
/// process that is another user's.
#[cfg(unix)]
fn group_has_a_process(pgid: u32) -> bool {
    // 0 would be this process's own group and 1 is init's: never those.
    let Ok(pgid) = libc::pid_t::try_from(pgid) else {
        return false;
    };
    if pgid <= 1 {
        return false;
    }
    // SAFETY: signal 0 sends nothing; it only checks that the group has a
    // process.
    if unsafe { libc::kill(-pgid, 0) } == 0 {
        return true;
    }
    io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

/// Gives the readers of a child that has ended up to [`OUTPUT_WAIT`] to read
/// the rest of its pipes, then ends them.
pub(crate) async fn finish_readers(mut stdout: JoinHandle<()>, mut stderr: JoinHandle<()>) {
    let _ = timeout(OUTPUT_WAIT, async {
        let _ = (&mut stdout).await;
        let _ = (&mut stderr).await;
    })
    .await;
    stdout.abort();
    stderr.abort();
}

/// Completes once `limit` has passed, or never when there is none.
pub(crate) async fn run_out(limit: Option<Duration>) {
    match limit {
        Some(limit) => tokio::time::sleep(limit).await,
        None => std::future::pending().await,
    }
}

/// Runs `spec` for at most `limit`, without a console window, and gives its
/// stdout. A child that could not start, ran too long or failed gives the
/// reason instead. Only the child itself is killed at the limit, not any
/// process it started.
pub async fn run_short(spec: &ChildSpec, limit: Duration) -> Result<String, String> {
    run_short_or_stderr(spec, limit)
        .await
        .map_err(|failed| failed.reason)
}

/// Why a [`run_short_or_stderr`] child gave no stdout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortFailure {
    /// [`run_short`]'s reason.
    pub reason: String,
    /// What a child that failed printed on stderr; empty for one that did
    /// not start or ran too long.
    pub stderr: String,
}

/// [`run_short`], whose failure also keeps the child's stderr, for a command
/// whose error text says more than its code.
pub async fn run_short_or_stderr(
    spec: &ChildSpec,
    limit: Duration,
) -> Result<String, ShortFailure> {
    let failed = |reason| ShortFailure {
        reason,
        stderr: String::new(),
    };
    let mut command = spec.command();
    command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    no_window(&mut command);
    let child = command.spawn().map_err(|err| failed(err.to_string()))?;
    let _listed = child.id().map(ShortPid::new);
    let output = match timeout(limit, child.wait_with_output()).await {
        Ok(Ok(output)) => output,
        Ok(Err(err)) => return Err(failed(err.to_string())),
        Err(_) => {
            let ms = u64::try_from(limit.as_millis()).unwrap_or(u64::MAX);
            let reason = format!("no answer within {}", format_seconds(ms));
            return Err(failed(reason));
        }
    };
    if !output.status.success() {
        return Err(ShortFailure {
            reason: format!("it ended with {}", output.status),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// A child that [`start_detached`] started. Dropping it lets the child run
/// on, and tokio reaps it once it ends.
#[derive(Debug)]
pub struct Detached {
    child: Child,
    /// With `keep_stderr`: what the stderr reader has kept so far, and the
    /// reader.
    stderr: Option<(Arc<Mutex<StderrTail>>, JoinHandle<()>)>,
}

/// How the wait for a [`Detached`] child ended.
#[derive(Clone, Debug, PartialEq)]
pub enum DetachedEnd {
    /// The child ended. `code` is `None` when a signal ended it or its
    /// status could not be read. `stderr` holds the last
    /// [`STDERR_TAIL_BYTES`] of its stderr when that was kept, each line
    /// ending in `\n`, and is empty otherwise.
    Exited { code: Option<i64>, stderr: String },
    /// The wait's limit passed with the child still running. The child and
    /// its stderr reader go on.
    Running,
}

impl Detached {
    /// The child's process id, until a wait has reaped it.
    pub fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    /// Waits for the child to end, for at most `limit` (`None`: no limit).
    /// Once it has ended, the stderr reader gets up to [`OUTPUT_WAIT`] to
    /// read the rest of the pipe, and is left reading after that, since a
    /// process the child started may still write to it.
    pub async fn wait(mut self, limit: Option<Duration>) -> DetachedEnd {
        let status = tokio::select! {
            biased;
            status = self.child.wait() => status,
            () = run_out(limit) => return DetachedEnd::Running,
        };
        let code = status.ok().and_then(|status| exit_info(status).code);
        let stderr = match self.stderr {
            Some((tail, reader)) => {
                let _ = timeout(OUTPUT_WAIT, reader).await;
                lock(&tail).text()
            }
            None => String::new(),
        };
        DetachedEnd::Exited { code, stderr }
    }
}

/// Starts `spec` outside the registry and the Job Object, for a command
/// that must outlive the wrapper, such as the container's `stop` and `rm`.
///
/// The child gets null stdin and stdout, and the environment and working
/// folder [`start_group`] gives. With `keep_stderr` its stderr is piped,
/// and a task of its own reads it until the pipe closes, keeping the last
/// [`STDERR_TAIL_BYTES`], whether or not anything waits: a Go client such as
/// `docker` exits on a write to a closed stderr. Without, stderr is null.
/// On Unix the child leads a process group of its own that is never
/// registered. On Windows it opens no console window and asks to break away
/// from any Job Object the wrapper runs in, and starts once more without
/// asking when that start fails.
///
/// Call it inside a tokio runtime: the reader runs there.
pub fn start_detached(spec: &ChildSpec, keep_stderr: bool) -> io::Result<Detached> {
    let mut command = spec.command();
    command
        .stdout(Stdio::null())
        .stderr(if keep_stderr {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .kill_on_drop(false);
    #[cfg(unix)]
    let started = command.process_group(0).spawn();
    #[cfg(windows)]
    let started = spawn_breaking_away(|flags| command.creation_flags(flags).spawn());
    let mut child = started?;
    let stderr = child.stderr.take().map(|pipe| {
        let tail = Arc::new(Mutex::new(StderrTail::new(STDERR_TAIL_BYTES)));
        let reader = spawn_reader(Some(pipe), keep_in(&tail));
        (tail, reader)
    });
    Ok(Detached { child, stderr })
}

/// Starts `spec` as [`start_detached`] does, but with null stdin, stdout and
/// stderr, and waits for nothing: for the panic hook, which may run with no
/// tokio runtime. The child is never reaped.
pub fn launch_detached(spec: &ChildSpec) -> io::Result<()> {
    let mut command = spec.std_command();
    command.stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    let started = {
        use std::os::unix::process::CommandExt;
        command.process_group(0).spawn()
    };
    #[cfg(windows)]
    let started = {
        use std::os::windows::process::CommandExt;
        spawn_breaking_away(|flags| command.creation_flags(flags).spawn())
    };
    started.map(drop)
}

/// Starts a detached child with `spawn`, which is given the creation flags
/// to start it with: `CREATE_NO_WINDOW` with `CREATE_BREAKAWAY_FROM_JOB`,
/// then, when that start fails with any error, `CREATE_NO_WINDOW` alone. A
/// Job Object without `JOB_OBJECT_LIMIT_BREAKAWAY_OK` refuses the breakaway,
/// and Microsoft names no error code for that. A failed start makes no
/// process, so the retry never makes a second.
#[cfg(windows)]
fn spawn_breaking_away<T>(mut spawn: impl FnMut(u32) -> io::Result<T>) -> io::Result<T> {
    spawn(CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB).or_else(|_| spawn(CREATE_NO_WINDOW))
}

/// The file name of `program`, or all of it when it has none, for log lines.
fn program_name(program: &OsStr) -> String {
    Path::new(program)
        .file_name()
        .unwrap_or(program)
        .to_string_lossy()
        .into_owned()
}

/// A task that reads `pipe`, when there is one, line by line until it ends,
/// as [`read_lines`] does.
pub(crate) fn spawn_reader<R>(
    pipe: Option<R>,
    mut each: impl FnMut(&str, bool) + Send + 'static,
) -> JoinHandle<()>
where
    R: AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        if let Some(pipe) = pipe {
            read_lines(pipe, &mut each).await;
        }
    })
}

/// A task that reads `pipe`, when there is one, as [`spawn_reader`] does,
/// and keeps in `pending` the text of the line whose end has not come yet: after each read it holds [`LineSplitter::pending_text`],
/// and once the pipe has ended, whose last line goes to `each`, it is
/// empty. A read's lines go to `each` while `pending` is locked, and
/// `pending` changes before the lock goes, so one that locks `pending`
/// before what `each` fills never sees text in both, or in neither.
pub(crate) fn start_reader_keeping<R>(
    pipe: Option<R>,
    pending: Arc<Mutex<String>>,
    mut each: impl FnMut(&str, bool) + Send + 'static,
) -> JoinHandle<()>
where
    R: AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let Some(pipe) = pipe else { return };
        let mut each_read = |pieces: Vec<Piece>, splitter: &LineSplitter| {
            let mut kept = lock(&pending);
            for piece in pieces {
                each(&piece.text(), piece.ended);
            }
            *kept = splitter.pending_text();
        };
        read_pieces(pipe, &mut each_read).await;
    })
}

/// Hands each line of `pipe`, or each piece of a long one, to `each` with
/// whether it ends its line, until the pipe ends, as [`read_pieces`] reads
/// them.
async fn read_lines(pipe: impl AsyncRead + Unpin, each: &mut impl FnMut(&str, bool)) {
    let mut each_read = |pieces: Vec<Piece>, _: &LineSplitter| {
        for piece in pieces {
            each(&piece.text(), piece.ended);
        }
    };
    read_pieces(pipe, &mut each_read).await;
}

/// Reads `pipe` until it ends, whatever bytes it holds, and hands
/// `each_read` the lines and pieces of lines each read completes, with the
/// splitter after it: a line ends at `\n`, `\r\n` or a lone `\r`, and comes
/// without its end. At the pipe's end, text without an end comes as the
/// last piece, with the splitter emptied. tokio's `lines()` would stop at
/// the first byte that is not UTF-8, and the child would then block on a
/// full pipe.
async fn read_pieces(
    mut pipe: impl AsyncRead + Unpin,
    each_read: &mut impl FnMut(Vec<Piece>, &LineSplitter),
) {
    let mut splitter = LineSplitter::new();
    let mut buffer = vec![0; READ_BYTES];
    loop {
        match pipe.read(&mut buffer).await {
            Ok(0) => break,
            Ok(read) => {
                let pieces = splitter.push(&buffer[..read]);
                each_read(pieces, &splitter);
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    let last = splitter.finish();
    each_read(last.into_iter().collect(), &splitter);
}

/// Locks `mutex`, also after a panic elsewhere left it poisoned.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;
    use tokio::time::{Instant, sleep};

    #[test]
    fn stderr_tail_keeps_the_last_bytes() {
        let mut t = StderrTail::new(10);
        t.push_line("abcdef");
        t.push_line("ghijkl");
        assert_eq!(t.text(), "ef\nghijkl\n");
    }

    #[test]
    fn stderr_tail_never_splits_a_character() {
        let mut t = StderrTail::new(2);
        t.push_line("aé");
        assert_eq!(t.text(), "\n");
    }

    /// The pieces of one line join again, with a `\n` only after the
    /// piece that ends it, and the cap still holds.
    #[test]
    fn a_tail_joins_the_pieces_of_a_line() {
        let mut t = StderrTail::new(100);
        t.push_piece("ab", false);
        t.push_piece("cd", true);
        t.push_piece("e", true);
        assert_eq!(t.text(), "abcd\ne\n");

        let mut t = StderrTail::new(4);
        t.push_piece("abcdef", false);
        t.push_piece("gh", false);
        assert_eq!(t.text(), "efgh");
    }

    /// Waits up to 5 s for `pending` to hold `want`, and says whether it did.
    async fn pending_becomes(pending: &Mutex<String>, want: &str) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while *lock(pending) != want {
            if Instant::now() >= deadline {
                return false;
            }
            sleep(Duration::from_millis(10)).await;
        }
        true
    }

    /// After each read the shared text holds the line whose end has not come
    /// yet, as `pending_text` gives it, and it is empty once the pipe ends,
    /// whose last line goes to `each`.
    #[tokio::test]
    async fn a_kept_reader_shares_the_pending_line() {
        let (mut writer, pipe) = tokio::io::duplex(64);
        let pending = Arc::new(Mutex::new(String::new()));
        let pieces = Arc::new(Mutex::new(Vec::new()));
        let reader = start_reader_keeping(Some(pipe), Arc::clone(&pending), {
            let pieces = Arc::clone(&pieces);
            move |text: &str, ended: bool| lock(&pieces).push((text.to_owned(), ended))
        });
        let got = |want: &[(&str, bool)]| {
            let want: Vec<(String, bool)> =
                want.iter().map(|(t, e)| ((*t).to_owned(), *e)).collect();
            assert_eq!(*lock(&pieces), want);
        };

        writer.write_all(b"first\nsec").await.expect("a write");
        assert!(
            pending_becomes(&pending, "sec").await,
            "{:?}",
            lock(&pending)
        );
        got(&[("first", true)]);
        writer.write_all(b"ond\rthi").await.expect("a write");
        assert!(
            pending_becomes(&pending, "thi").await,
            "{:?}",
            lock(&pending)
        );
        got(&[("first", true), ("second", true)]);
        drop(writer);
        reader.await.expect("the reader ends");

        assert_eq!(*lock(&pending), "");
        got(&[("first", true), ("second", true), ("thi", true)]);
    }

    #[cfg(unix)]
    #[test]
    fn signal_names() {
        assert_eq!(signal_name(libc::SIGKILL), "SIGKILL");
        assert_eq!(signal_name(libc::SIGTERM), "SIGTERM");
        assert_eq!(signal_name(libc::SIGSEGV), "SIGSEGV");
        assert_eq!(signal_name(libc::SIGBUS), "SIGBUS");
        assert_eq!(signal_name(64), "SIG64");
    }

    /// A start that asks to break away and fails, for any reason, is
    /// tried once more without asking; one that works is not.
    #[cfg(windows)]
    #[test]
    fn a_refused_breakaway_starts_once_more_without_it() {
        let breakaway = CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB;
        let mut tries = Vec::new();
        let started = spawn_breaking_away(|flags| {
            tries.push(flags);
            if flags == breakaway {
                Err(io::Error::from_raw_os_error(5))
            } else {
                Ok(())
            }
        });
        assert!(started.is_ok());
        assert_eq!(tries, [breakaway, CREATE_NO_WINDOW]);

        let mut tries = Vec::new();
        let started = spawn_breaking_away(|flags| {
            tries.push(flags);
            Ok(())
        });
        assert!(started.is_ok());
        assert_eq!(tries, [breakaway]);

        let failed = spawn_breaking_away(|_| Err::<(), _>(io::Error::other("no")));
        assert_eq!(failed.map_err(|err| err.to_string()), Err("no".to_owned()));
    }

    #[test]
    fn windows_exit_codes_are_unsigned() {
        assert_eq!(windows_exit_code(0xC0000005_u32 as i32), 3221225477);
        assert_eq!(windows_exit_code(1), 1);
    }

    #[test]
    fn handles_and_their_waits_can_move_between_tasks() {
        fn shared<T: Clone + Send + Sync + 'static>() {}
        fn send<T: Send>(_: &T) {}
        fn waits_are_send(child: &Supervised) {
            send(&child.exited());
            send(&child.stop(STOP_GRACE));
        }
        shared::<Supervised>();
        let _ = waits_are_send;
    }

    #[test]
    fn pinned_values() {
        assert_eq!(STOP_GRACE, Duration::from_millis(500));
        assert_eq!(STDERR_TAIL_BYTES, 1_048_576);
        assert_eq!(OUTPUT_LINES, 15);
        assert_eq!(OUTPUT_LINE_BYTES, 4096);
        assert_eq!(OUTPUT_WAIT, Duration::from_secs(1));
    }

    #[test]
    fn child_spec_records_environment_and_folder() {
        let spec = ChildSpec::new("r")
            .arg("-e")
            .env("A", "1")
            .env_remove("R_PROFILE")
            .cwd("/w");
        assert_eq!(spec.program, "r");
        assert_eq!(spec.args, ["-e"]);
        assert_eq!(spec.env_value("A"), Some(Some(OsStr::new("1"))));
        assert_eq!(spec.env_value("R_PROFILE"), Some(None));
        assert_eq!(spec.env_value("B"), None);
        assert_eq!(spec.cwd, Some(PathBuf::from("/w")));
    }

    #[test]
    fn the_last_setting_of_a_variable_counts() {
        let spec = ChildSpec::new("r")
            .args(["a", "b"])
            .env("A", "1")
            .envs(vec![
                (OsString::from("A"), None),
                (OsString::from("B"), Some(OsString::from("2"))),
            ]);
        assert_eq!(spec.args, ["a", "b"]);
        assert_eq!(spec.env_value("A"), Some(None));
        assert_eq!(spec.env_value("B"), Some(Some(OsStr::new("2"))));
        let spec = spec.env("A", "3");
        assert_eq!(spec.env_value("A"), Some(Some(OsStr::new("3"))));
        assert_eq!(spec.cwd, None);
    }

    /// The wrapper's environment in an AppImage mounted at
    /// `/tmp/.mount_abc`, whose `AppRun` put its folders in front of
    /// `LD_LIBRARY_PATH` and set `PYTHONHOME`.
    fn appimage_env(name: &str) -> Option<OsString> {
        match name {
            "APPDIR" => Some("/tmp/.mount_abc"),
            "LD_LIBRARY_PATH" => Some("/tmp/.mount_abc/usr/lib/:/opt/mine:"),
            "PYTHONHOME" => Some("/tmp/.mount_abc/usr/"),
            _ => None,
        }
        .map(OsString::from)
    }

    fn set(name: &str, value: &str) -> (OsString, Option<OsString>) {
        (OsString::from(name), Some(OsString::from(value)))
    }

    /// A system or downloaded R and the system tools the wrapper runs from an
    /// AppImage get the user's own search paths and no `PYTHONHOME` under
    /// APPDIR, after their own changes; on Linux only, whose bundles are
    /// AppImages.
    #[test]
    fn system_children_get_the_users_environment_on_linux_only() {
        use crate::backend::native_r::r_child;
        use crate::download::extract_command;
        use crate::r_launch::rscript_command;
        use crate::runtime_manifest::ArchiveKind;
        use crate::runtimes::RuntimeSource;

        let scrub = [
            set("LD_LIBRARY_PATH", "/opt/mine"),
            (OsString::from("PYTHONHOME"), None),
        ];
        let (archive, staging) = (Path::new("/d/R.tar.gz"), Path::new("/d/staging"));
        for os in [Os::Windows, Os::Mac, Os::Linux] {
            let rscript = OsStr::new(rscript_command(os));
            let specs = [
                r_child(rscript, RuntimeSource::System, Path::new("/w")),
                r_child(rscript, RuntimeSource::Downloaded, Path::new("/w")),
                extract_command(ArchiveKind::TarGz, archive, staging, os),
                extract_command(ArchiveKind::Zip, archive, staging, os),
                ChildSpec::new("dpkg").args(["-s", "libcurl4-openssl-dev"]),
            ];
            for spec in specs {
                let mut expected = spec.env.clone();
                if os == Os::Linux {
                    expected.extend(scrub.clone());
                }
                assert_eq!(spec.env_on(os, appimage_env), expected, "{os:?}: {spec:?}");
            }
        }
    }

    /// The scrub works on the environment the spec leaves the child: a
    /// value the spec sets loses the image's entries too, and a variable it
    /// removes stays removed.
    #[test]
    fn the_scrub_reads_what_the_spec_leaves() {
        let own = "/h/lib:/tmp/.mount_abc/usr/share/pyshared/:";
        let spec = ChildSpec::new("python3")
            .env("PYTHONPATH", own)
            .env_remove("PYTHONHOME");
        assert_eq!(
            spec.env_on(Os::Linux, appimage_env),
            [
                set("PYTHONPATH", own),
                (OsString::from("PYTHONHOME"), None),
                set("LD_LIBRARY_PATH", "/opt/mine"),
                set("PYTHONPATH", "/h/lib"),
            ]
        );
    }

    /// A spec marked as a bundled runtime's keeps the environment the
    /// image's `AppRun` set, through every builder.
    #[test]
    fn a_marked_spec_keeps_the_image_environment() {
        let spec = ChildSpec::new("python3").env("A", "1");
        assert!(!spec.keep_image_env);
        let kept = spec.keep_image_env().arg("-c").env("B", "2").cwd("/w");
        assert!(kept.keep_image_env);
        assert_eq!(
            kept.env_on(Os::Linux, appimage_env),
            [set("A", "1"), set("B", "2")]
        );
    }

    #[test]
    fn the_ring_keeps_the_last_lines_cut_at_4_kib() {
        let long = "é".repeat(2500);
        assert_eq!(long.len(), 5000);
        let line = |n: usize| {
            if n == 18 {
                long.clone()
            } else {
                format!("line {n}")
            }
        };
        let mut ring = OutputRing::new();
        for n in 1..=20 {
            ring.push(&line(n));
        }
        let lines = ring.lines();
        assert_eq!(lines.len(), 15);
        for (kept, n) in lines.iter().zip(6..=20) {
            if n == 18 {
                assert!(kept.len() <= OUTPUT_LINE_BYTES, "{} bytes", kept.len());
                assert!(long.starts_with(kept.as_str()));
                assert_eq!(kept.len(), 4096);
            } else {
                assert_eq!(kept, &line(n));
            }
        }
        assert_eq!(ring.text(), lines.join("\n"));
    }

    /// A line that is blank after trimming is not kept.
    #[test]
    fn the_ring_keeps_15_lines_that_are_not_blank() {
        let mut ring = OutputRing::new();
        for n in 1..=20 {
            ring.push(&format!("line {n}"));
            ring.push("  ");
        }
        let last: Vec<String> = (6..=20).map(|n| format!("line {n}")).collect();
        assert_eq!(ring.lines(), last);
    }

    #[test]
    fn a_cut_line_never_ends_inside_a_character() {
        let line = format!("a{}", "é".repeat(2500));
        let mut ring = OutputRing::new();
        ring.push(&line);
        assert_eq!(ring.lines(), [&line[..4095]]);
        assert_eq!(OutputRing::new().text(), "");
    }

    #[tokio::test]
    async fn cancel_pairs() {
        let (handle, cancel) = cancel_pair();
        let copy = cancel.clone();
        let waiting = tokio::spawn(cancel.cancelled());
        assert!(!cancel.is_cancelled());
        handle.cancel();
        assert!(cancel.is_cancelled());
        assert!(copy.is_cancelled());
        timeout(Duration::from_millis(100), cancel.cancelled())
            .await
            .expect("cancelled() completes after a cancel");
        timeout(Duration::from_millis(100), waiting)
            .await
            .expect("a wait made before the cancel completes")
            .expect("the wait ran");

        let never = Cancel::never();
        assert!(!never.is_cancelled());
        let waited = timeout(Duration::from_millis(200), never.cancelled()).await;
        assert!(waited.is_err(), "Cancel::never() was cancelled");
    }

    #[tokio::test]
    async fn a_dropped_handle_never_cancels() {
        let (handle, cancel) = cancel_pair();
        drop(handle);
        let waited = timeout(Duration::from_millis(200), cancel.cancelled()).await;
        assert!(waited.is_err(), "cancelled without a cancel");
        assert!(!cancel.is_cancelled());
    }

    #[tokio::test]
    async fn lines_are_read_past_bytes_that_are_not_utf8() {
        let mut lines = Vec::new();
        read_lines(
            &b"one\r\nt\xffo\n\nlast"[..],
            &mut |line: &str, ended: bool| {
                lines.push((line.to_owned(), ended));
            },
        )
        .await;
        let expected = [
            ("one", true),
            ("t\u{fffd}o", true),
            ("", true),
            ("last", true),
        ];
        assert_eq!(
            lines,
            expected.map(|(text, ended)| (text.to_owned(), ended))
        );
    }

    #[test]
    fn program_names_are_file_names() {
        assert_eq!(program_name(OsStr::new("/opt/R/bin/Rscript")), "Rscript");
        assert_eq!(program_name(OsStr::new("python3")), "python3");
    }
}
