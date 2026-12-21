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
