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
mod tests {
    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::time::Duration;

    use tokio::io::AsyncWriteExt;
    use tokio::runtime::Handle;
    use tokio::time::Instant;

    /// A focus target that counts its requests, and the count.
    fn counting() -> (Arc<FocusTarget>, Arc<AtomicUsize>) {
        let count = Arc::new(AtomicUsize::new(0));
        let target = FocusTarget::new();
        let seen = Arc::clone(&count);
        target.set(Box::new(move || {
            seen.fetch_add(1, SeqCst);
        }));
        (target, count)
    }

    /// Whether `count` reaches `n` within `limit`.
    async fn reaches(count: &AtomicUsize, n: usize, limit: Duration) -> bool {
        let began = Instant::now();
        while count.load(SeqCst) < n {
            if began.elapsed() >= limit {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        true
    }

    /// The channel a test listens on: a socket directly in its temporary
    /// folder on Unix.
    #[cfg(unix)]
    fn address(tmp: &Path, _test: &str) -> PathBuf {
        tmp.join("s.sock")
    }

    /// The channel a test listens on: a pipe named for the test and this
    /// process on Windows.
    #[cfg(windows)]
    fn address(_tmp: &Path, test: &str) -> PathBuf {
        PathBuf::from(pipe_name(&format!("test-{}-{test}", std::process::id())))
    }

    /// A client of the channel at `at` that sends what the test writes.
    #[cfg(unix)]
    async fn client(at: &Path) -> tokio::net::UnixStream {
        tokio::net::UnixStream::connect(at)
            .await
            .expect("connected")
    }

    #[cfg(windows)]
    async fn client(at: &Path) -> tokio::net::windows::named_pipe::NamedPipeClient {
        tokio::net::windows::named_pipe::ClientOptions::new()
            .open(at.as_os_str())
            .expect("connected")
    }

    #[test]
    fn the_key_is_sha256_of_identifier_and_home() {
        // printf 'com.shinytauri.demo-app\n/Users/zoe' | shasum -a 256
        assert_eq!(
            instance_key("com.shinytauri.demo-app", Path::new("/Users/zoe")),
            "d29fd43165f00272"
        );
    }

    #[test]
    fn the_lock_and_its_folder_are_under_the_home() {
        assert_eq!(
            instances_dir(Path::new("/Users/zoe")),
            Path::new("/Users/zoe")
                .join(".shinytauri")
                .join("instances")
        );
    }

    #[test]
    fn one_holder_at_a_time() {
        let tmp = tempfile::tempdir().expect("a temporary folder");
        let first = take_lock(tmp.path(), "k");
        assert!(matches!(first, LockOutcome::Held(_)), "{first:?}");
        let second = take_lock(tmp.path(), "k");
        assert!(matches!(second, LockOutcome::Taken), "{second:?}");
        drop(first);
        let third = take_lock(tmp.path(), "k");
        assert!(matches!(third, LockOutcome::Held(_)), "{third:?}");
    }

    #[test]
    fn a_lock_that_cannot_be_taken_is_unavailable() {
        let tmp = tempfile::tempdir().expect("a temporary folder");
        let home = tmp.path().join("plain");
        fs::write(&home, "").expect("written");
        let LockOutcome::Unavailable { path, error } = take_lock(&home, "k") else {
            panic!("the lock is unavailable");
        };
        assert_eq!(path, instances_dir(&home).join("k.lock"));
        assert!(!error.is_empty());
        assert_eq!(
            unavailable_line(&path, &error),
            format!(
                "Could not take the single-instance lock {}: {error}; a second launch will start another copy",
                path.display()
            )
        );
        assert_eq!(
            unavailable_line(Path::new("/h/k.lock"), "denied"),
            "Could not take the single-instance lock /h/k.lock: denied; a second launch will start another copy"
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_instances_folder_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().expect("a temporary folder");
        let held = take_lock(tmp.path(), "k");
        assert!(matches!(held, LockOutcome::Held(_)), "{held:?}");
        let dir = instances_dir(tmp.path());
        let mode = fs::metadata(&dir).expect("metadata").permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_lock_file_is_refused() {
        let tmp = tempfile::tempdir().expect("a temporary folder");
        let target = tmp.path().join("target");
        fs::write(&target, "").expect("written");
        let dir = instances_dir(tmp.path());
        fs::create_dir_all(&dir).expect("made");
        let lock = dir.join("k.lock");
        std::os::unix::fs::symlink(&target, &lock).expect("linked");
        let LockOutcome::Unavailable { path, error } = take_lock(tmp.path(), "k") else {
            panic!("a linked lock file is refused");
        };
        assert_eq!(path, lock);
        assert_eq!(error, format!("{} is a link", lock.display()));
    }

    #[cfg(unix)]
    #[test]
    fn long_homes_put_the_socket_in_tmp() {
        let key = "d29fd43165f00272";
        let tail = format!("/.shinytauri/instances/{key}.sock").len();
        let home = |len: usize| PathBuf::from(format!("/{}", "h".repeat(len - 1)));
        let tmp = Path::new("/tmp");

        let short = home(40);
        assert_eq!(
            socket_path(&short, key, 501, 104, tmp),
            short.join(".shinytauri/instances/d29fd43165f00272.sock")
        );
        let under = home(103 - tail);
        let beside = socket_path(&under, key, 501, 104, tmp);
        assert_eq!(beside.as_os_str().len(), 103);
        assert!(beside.starts_with(&under));
        let at_max = home(104 - tail);
        assert_eq!(
            socket_path(&at_max, key, 501, 104, tmp),
            Path::new("/tmp/shinytauri-501/d29fd43165f00272.sock")
        );
        assert!(!Path::new("/tmp/shinytauri-501/d29fd43165f00272.sock").exists());
    }

    #[cfg(unix)]
    #[test]
    fn the_socket_limit_is_the_systems() {
        let expected = if cfg!(target_os = "linux") { 108 } else { 104 };
        assert_eq!(SOCKET_PATH_MAX, expected);
    }

    #[cfg(windows)]
    #[test]
    fn the_pipe_is_named_for_the_key() {
        assert_eq!(
            pipe_name("d29fd43165f00272"),
            r"\\.\pipe\shinytauri-d29fd43165f00272"
        );
        assert_eq!(
            channel_address(Path::new(r"C:\Users\zoe"), "d29fd43165f00272"),
            PathBuf::from(r"\\.\pipe\shinytauri-d29fd43165f00272")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_socket_folder_is_made_private() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().expect("a temporary folder");
        let dir = tmp.path().join("s");
        let (target, _count) = counting();
        listen(&Handle::current(), &dir.join("x.sock"), target).expect("listening");
        let mode = fs::metadata(&dir).expect("metadata").permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_socket_folder_that_is_a_link_is_refused() {
        let tmp = tempfile::tempdir().expect("a temporary folder");
        let elsewhere = tmp.path().join("elsewhere");
        fs::create_dir(&elsewhere).expect("made");
        let dir = tmp.path().join("s");
        std::os::unix::fs::symlink(&elsewhere, &dir).expect("linked");
        let at = dir.join("x.sock");
        let (target, _count) = counting();

        let listened = listen(&Handle::current(), &at, target).expect_err("refused");
        assert!(listened.to_string().contains("is a link"), "{listened}");
        let began = Instant::now();
        let asked = ask_first_copy(&at).await.expect_err("refused");
        assert!(asked.to_string().contains("is a link"), "{asked}");
        assert!(began.elapsed() < ASK_FOR, "{:?}", began.elapsed());
        assert_eq!(fs::read_dir(&elsewhere).expect("listed").count(), 0);
    }

    #[test]
    fn only_focus_counts() {
        assert_eq!(FOCUS, b"focus\n");
        assert!(is_focus_request(b"focus\n"));
        assert!(!is_focus_request(b"focus"));
        assert!(!is_focus_request(b"focus\n\n"));
        assert!(!is_focus_request(b"FOCUS\n"));
        assert!(!is_focus_request(b""));
    }

    #[test]
    fn the_lines_name_the_app_and_the_error() {
        assert_eq!(
            already_running_line("Zoë's Dash"),
            "Zoë's Dash is already running."
        );
        assert_eq!(
            unreachable_line("x"),
            "A second launch cannot reach this window: x"
        );
    }

    #[test]
    fn the_timings_are_fixed() {
        assert_eq!(ASK_FOR, Duration::from_secs(2));
        assert_eq!(ASK_EVERY, Duration::from_millis(100));
        assert_eq!(READ_LIMIT, Duration::from_secs(1));
    }

    #[test]
    fn a_focus_request_before_setup_does_nothing() {
        let count = Arc::new(AtomicUsize::new(0));
        let target = FocusTarget::new();
        assert!(!target.request());
        let seen = Arc::clone(&count);
        target.set(Box::new(move || {
            seen.fetch_add(1, SeqCst);
        }));
        assert_eq!(count.load(SeqCst), 0);
        assert!(target.request());
        assert_eq!(count.load(SeqCst), 1);
    }

    #[tokio::test]
    async fn a_second_launch_reaches_the_listener() {
        let tmp = tempfile::tempdir().expect("a temporary folder");
        let at = address(tmp.path(), "reaches");
        let (target, count) = counting();
        listen(&Handle::current(), &at, target).expect("listening");
        ask_first_copy(&at).await.expect("asked");
        assert!(reaches(&count, 1, Duration::from_secs(1)).await);
    }

    /// A double click asks before the first copy listens.
    #[tokio::test]
    async fn a_second_launch_waits_for_the_first_copy_to_listen() {
        let tmp = tempfile::tempdir().expect("a temporary folder");
        let at = address(tmp.path(), "waits");
        let (target, count) = counting();
        let asking = tokio::spawn({
            let at = at.clone();
            async move { ask_first_copy(&at).await }
        });
        tokio::time::sleep(Duration::from_millis(500)).await;
        listen(&Handle::current(), &at, target).expect("listening");
        asking.await.expect("the ask ran").expect("asked");
        assert!(reaches(&count, 1, Duration::from_secs(1)).await);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(count.load(SeqCst), 1);
    }

    #[tokio::test]
    async fn a_client_that_sends_nothing_holds_up_no_one() {
        let tmp = tempfile::tempdir().expect("a temporary folder");
        let at = address(tmp.path(), "silent");
        let (target, count) = counting();
        listen(&Handle::current(), &at, target).expect("listening");
        let silent = client(&at).await;
        let began = Instant::now();
        ask_first_copy(&at).await.expect("asked");
        assert!(reaches(&count, 1, Duration::from_millis(1500)).await);
        // Read one after the other, the ask would wait out the silent
        // client's READ_LIMIT.
        assert!(began.elapsed() < READ_LIMIT, "{:?}", began.elapsed());
        drop(silent);
    }

    #[tokio::test]
    async fn anything_but_focus_is_dropped() {
        let tmp = tempfile::tempdir().expect("a temporary folder");
        let at = address(tmp.path(), "dropped");
        let (target, count) = counting();
        listen(&Handle::current(), &at, target).expect("listening");
        let mut sender = client(&at).await;
        sender.write_all(b"focus\nmore").await.expect("written");
        drop(sender);
        tokio::time::sleep(READ_LIMIT + Duration::from_millis(200)).await;
        assert_eq!(count.load(SeqCst), 0);
    }

    #[tokio::test]
    async fn an_ask_with_no_listener_fails_after_two_seconds() {
        let tmp = tempfile::tempdir().expect("a temporary folder");
        let at = address(tmp.path(), "nobody");
        let began = Instant::now();
        assert!(ask_first_copy(&at).await.is_err());
        let took = began.elapsed();
        assert!(
            took >= Duration::from_secs(2) && took <= Duration::from_secs(3),
            "{took:?}"
        );
    }

    /// A force quit or a crash leaves the lock file and the
    /// socket on disk.
    #[tokio::test]
    async fn a_lock_and_socket_left_by_a_killed_run_do_not_block_the_next_launch() {
        let tmp = tempfile::tempdir().expect("a temporary folder");
        let dir = instances_dir(tmp.path());
        fs::create_dir_all(&dir).expect("made");
        fs::write(dir.join("k.lock"), "4242\n").expect("written");
        let at = address(tmp.path(), "killed");
        #[cfg(unix)]
        {
            drop(std::os::unix::net::UnixListener::bind(&at).expect("bound"));
            assert!(at.exists(), "the stale socket is on disk");
        }

        let held = take_lock(tmp.path(), "k");
        assert!(matches!(held, LockOutcome::Held(_)), "{held:?}");
        let (target, count) = counting();
        listen(&Handle::current(), &at, target).expect("listening");
        ask_first_copy(&at).await.expect("asked");
        assert!(reaches(&count, 1, Duration::from_secs(1)).await);
    }

    #[test]
    fn listen_works_from_outside_a_runtime() {
        let tmp = tempfile::tempdir().expect("a temporary folder");
        let at = address(tmp.path(), "outside");
        let (target, count) = counting();
        listen(tauri::async_runtime::handle().inner(), &at, target).expect("listening");
        tauri::async_runtime::block_on(ask_first_copy(&at)).expect("asked");
        let began = std::time::Instant::now();
        while count.load(SeqCst) < 1 && began.elapsed() < Duration::from_secs(1) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(count.load(SeqCst), 1);
    }
}
