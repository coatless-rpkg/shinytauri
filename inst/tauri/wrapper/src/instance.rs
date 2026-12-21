//! Single instance: one copy per app, user and home. The first
//! copy holds a lock file and listens on a channel; a second launch finds
//! the lock taken, asks the first copy to bring its window forward, and
//! exits. A request is the 6 bytes [`FOCUS`] and nothing else: the second
//! copy's arguments, folder and environment are never sent.

use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::runtime::Handle;
use tokio::time::{Instant, sleep, timeout};

use crate::debug;
use crate::download::hex;
use crate::logfile::{create_private_dir, open_private_file};

/// What a second launch sends: the whole request.
pub const FOCUS: &[u8] = b"focus\n";
/// How long a second launch keeps asking, since the first copy may hold
/// the lock before it listens.
pub const ASK_FOR: Duration = Duration::from_secs(2);
/// How often a second launch asks within [`ASK_FOR`].
pub const ASK_EVERY: Duration = Duration::from_millis(100);
/// How long the first copy reads one connection.
pub const READ_LIMIT: Duration = Duration::from_secs(1);
/// The most the first copy reads from one connection.
const READ_MAX: u64 = 64;
/// How many hex characters of the SHA-256 make the key.
const KEY_HEX_CHARS: usize = 16;

/// The run's instance, for the leftover-container sweep: its key, and
/// whether this run holds the lock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstanceTag {
    pub key: String,
    pub locked: bool,
}

/// The key of an app and a user: the first 16 hex characters of the
/// SHA-256 of `<identifier>\n<home>`.
pub fn instance_key(identifier: &str, home: &Path) -> String {
    let mut hasher = Sha256::new();
    hasher.update(identifier.as_bytes());
    hasher.update(b"\n");
    hasher.update(home.as_os_str().as_encoded_bytes());
    let mut key = hex(&hasher.finalize());
    key.truncate(KEY_HEX_CHARS);
    key
}

/// `<home>/.shinytauri/instances`, which holds the lock files.
pub fn instances_dir(home: &Path) -> PathBuf {
    home.join(".shinytauri").join("instances")
}

/// The lock a first copy holds for its run. The OS releases it when the
/// process ends, a crash or a kill included.
#[derive(Debug)]
pub struct InstanceLock {
    _file: File,
}

/// What [`take_lock`] found.
#[derive(Debug)]
pub enum LockOutcome {
    /// This run holds the lock: it is the first copy.
    Held(InstanceLock),
    /// Another copy holds it: this run is a second launch.
    Taken,
    /// The lock could not be taken, so the run goes on without single
    /// instance.
    Unavailable { path: PathBuf, error: String },
}

/// Takes `<home>/.shinytauri/instances/<key>.lock`, making its folder and
/// opening it. Only a lock that another process holds is
/// [`LockOutcome::Taken`]; any other failure is [`LockOutcome::Unavailable`].
pub fn take_lock(home: &Path, key: &str) -> LockOutcome {
    let dir = instances_dir(home);
    let path = dir.join(format!("{key}.lock"));
    let opened = create_private_dir(&dir).and_then(|()| open_private_file(&path, false));
    let file = match opened {
        Ok(file) => file,
        Err(error) => {
            return LockOutcome::Unavailable {
                path,
                error: error.to_string(),
            };
        }
    };
    match file.try_lock() {
        Ok(()) => LockOutcome::Held(InstanceLock { _file: file }),
        Err(TryLockError::WouldBlock) => LockOutcome::Taken,
        Err(TryLockError::Error(error)) => LockOutcome::Unavailable {
            path,
            error: error.to_string(),
        },
    }
}

/// The WARN when the lock could not be taken.
pub fn unavailable_line(path: &Path, error: &str) -> String {
    format!(
        "Could not take the single-instance lock {}: {error}; a second launch will start another copy",
        path.display()
    )
}

/// The WARN when the first copy cannot listen.
pub fn unreachable_line(error: &str) -> String {
    format!("A second launch cannot reach this window: {error}")
}

/// The stdout line from a second launch.
pub fn already_running_line(app_name: &str) -> String {
    format!("{app_name} is already running.")
}

/// Whether `bytes` is the whole request: exactly [`FOCUS`].
pub fn is_focus_request(bytes: &[u8]) -> bool {
    bytes == FOCUS
}

/// The longest socket path the system takes, its closing NUL left out:
/// `sun_path` holds 104 bytes on macOS and 108 on Linux.
#[cfg(unix)]
pub const SOCKET_PATH_MAX: usize = if cfg!(target_os = "linux") { 108 } else { 104 };

/// The socket of `key`: `<key>.sock` beside the lock,
/// or `<tmp_base>/shinytauri-<uid>/<key>.sock` when the path beside the
/// lock would be `max` bytes or more. It depends only on the home, the
/// key and the user, never on `$TMPDIR`. Nothing is made.
#[cfg(unix)]
pub fn socket_path(home: &Path, key: &str, uid: u32, max: usize, tmp_base: &Path) -> PathBuf {
    let name = format!("{key}.sock");
    let beside = instances_dir(home).join(&name);
    if beside.as_os_str().len() < max {
        beside
    } else {
        tmp_base.join(format!("shinytauri-{uid}")).join(name)
    }
}

/// The named pipe of `key`.
#[cfg(windows)]
pub fn pipe_name(key: &str) -> String {
    format!(r"\\.\pipe\shinytauri-{key}")
}

/// Where the first copy of `key` listens: [`socket_path`] for this user
/// under `/tmp`, or the pipe [`pipe_name`] on Windows.
pub fn channel_address(home: &Path, key: &str) -> PathBuf {
    #[cfg(unix)]
    {
        // SAFETY: geteuid only reads this process's user id.
        let uid = unsafe { libc::geteuid() };
        socket_path(home, key, uid, SOCKET_PATH_MAX, Path::new("/tmp"))
    }
    #[cfg(windows)]
    {
        let _ = home;
        PathBuf::from(pipe_name(key))
    }
}

/// What the first copy does when a second launch asks: set by setup once
/// the main window exists. Before that a request does
/// nothing.
pub struct FocusTarget {
    action: OnceLock<Box<dyn Fn() + Send + Sync>>,
}

impl FocusTarget {
    /// A target with nothing set yet.
    pub fn new() -> Arc<FocusTarget> {
        Arc::new(FocusTarget {
            action: OnceLock::new(),
        })
    }

    /// Sets what a request does. Only the first call counts.
    pub fn set(&self, action: Box<dyn Fn() + Send + Sync>) {
        let _ = self.action.set(action);
    }

    /// Runs the action and gives `true`, or does nothing and gives `false`
    /// while none is set.
    pub fn request(&self) -> bool {
        match self.action.get() {
            Some(action) => {
                action();
                true
            }
            None => false,
        }
    }
}

/// A second launch's request to the first copy listening at `at`:
/// it connects, retrying every [`ASK_EVERY`] for up to [`ASK_FOR`], writes
/// [`FOCUS`] and closes. On Unix the socket's folder must be a folder of
/// this user's and not a link: a refused folder fails at
/// once, and a missing one is asked again. On Windows it first lets the
/// first copy take the foreground.
pub async fn ask_first_copy(at: &Path) -> io::Result<()> {
    #[cfg(windows)]
    allow_foreground();
    let deadline = Instant::now() + ASK_FOR;
    loop {
        let error = match check_channel_folder(at) {
            Ok(()) => match send_focus(at).await {
                Ok(()) => return Ok(()),
                Err(error) => error,
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => error,
            Err(error) => return Err(error),
        };
        if Instant::now() >= deadline {
            return Err(error);
        }
        sleep(ASK_EVERY).await;
    }
}

/// Lets any process, the first copy among them, take the foreground, so
/// its window can come forward.
#[cfg(windows)]
fn allow_foreground() {
    use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
    // SAFETY: the call takes a process id and touches no memory of ours.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
}

/// The check of the folder that holds the socket: a folder, not a link, that
/// this user owns.
#[cfg(unix)]
fn check_channel_folder(at: &Path) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let Some(dir) = at.parent() else {
        return Ok(());
    };
    let meta = std::fs::symlink_metadata(dir)?;
    let refusal = |what: &str| io::Error::other(format!("{} {what}", dir.display()));
    if meta.file_type().is_symlink() {
        return Err(refusal("is a link"));
    }
    if !meta.is_dir() {
        return Err(refusal("is not a folder"));
    }
    // SAFETY: geteuid only reads this process's user id.
    if meta.uid() != unsafe { libc::geteuid() } {
        return Err(refusal("is owned by another user"));
    }
    Ok(())
}

/// A pipe has no folder.
#[cfg(windows)]
fn check_channel_folder(_at: &Path) -> io::Result<()> {
    Ok(())
}

/// Connects to the first copy, writes [`FOCUS`] and closes.
#[cfg(unix)]
async fn send_focus(at: &Path) -> io::Result<()> {
    let mut stream = tokio::net::UnixStream::connect(at).await?;
    stream.write_all(FOCUS).await
}

/// Connects to the first copy, writes [`FOCUS`] and closes.
#[cfg(windows)]
async fn send_focus(at: &Path) -> io::Result<()> {
    use tokio::net::windows::named_pipe::ClientOptions;
    let mut client = ClientOptions::new().open(at.as_os_str())?;
    client.write_all(FOCUS).await
}

/// The first copy's channel: makes the socket's folder private, removes any socket a killed run left at `at`, binds inside
/// `rt`, and answers each connection in its own task on `rt`. Call it only
/// while the lock is held. It needs no runtime of its own, so `run()` calls
/// it from the main thread.
#[cfg(unix)]
pub fn listen(rt: &Handle, at: &Path, target: Arc<FocusTarget>) -> io::Result<()> {
    if let Some(dir) = at.parent() {
        create_private_dir(dir)?;
    }
    match std::fs::remove_file(at) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let listener = {
        let _entered = rt.enter();
        tokio::net::UnixListener::bind(at)?
    };
    rt.spawn(async move {
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    tokio::spawn(answer(stream, Arc::clone(&target)));
                }
                // Such as too many open files: wait, rather than spin.
                Err(_) => sleep(ASK_EVERY).await,
            }
        }
    });
    Ok(())
}

/// The first copy's channel: the pipe at `at`, made first, with
/// remote clients refused, inside `rt`. Each connection is answered in its
/// own task on `rt`, once the next instance exists, so a later client does
/// not find the pipe busy.
#[cfg(windows)]
pub fn listen(rt: &Handle, at: &Path, target: Arc<FocusTarget>) -> io::Result<()> {
    let name = at.as_os_str().to_owned();
    let mut server = {
        let _entered = rt.enter();
        pipe_options(true).create(&name)?
    };
    rt.spawn(async move {
        loop {
            let connected = server.connect().await;
            let next = loop {
                match pipe_options(false).create(&name) {
                    Ok(next) => break next,
                    Err(_) => sleep(ASK_EVERY).await,
                }
            };
            let client = std::mem::replace(&mut server, next);
            if connected.is_ok() {
                tokio::spawn(answer(client, Arc::clone(&target)));
            }
        }
    });
    Ok(())
}

/// The options of the first copy's pipe: the first instance must be the
/// pipe's first, and remote clients are refused.
#[cfg(windows)]
fn pipe_options(first: bool) -> tokio::net::windows::named_pipe::ServerOptions {
    let mut options = tokio::net::windows::named_pipe::ServerOptions::new();
    options
        .first_pipe_instance(first)
        .reject_remote_clients(true);
    options
}

/// Reads one connection, at most [`READ_MAX`] bytes until it closes,
/// within [`READ_LIMIT`]. Exactly [`FOCUS`] brings the window forward;
/// anything else is dropped with no line.
async fn answer<S: AsyncRead + Unpin>(stream: S, target: Arc<FocusTarget>) {
    let mut bytes = Vec::new();
    let read = timeout(READ_LIMIT, stream.take(READ_MAX).read_to_end(&mut bytes)).await;
    if matches!(read, Ok(Ok(_))) && is_focus_request(&bytes) {
        debug::debug("A second launch asked for the window");
        target.request();
    }
}

#[cfg(test)]
#[path = "unit_tests/instance.rs"]
mod tests;
