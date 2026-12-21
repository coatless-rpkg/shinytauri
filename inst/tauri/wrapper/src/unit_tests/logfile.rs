use super::*;
use std::time::UNIX_EPOCH;

/// 2026-12-05T00:00:00Z.
fn at() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_796_428_800)
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).expect("the log file reads")
}

fn opened(dir: &Path) -> (LogFile, PathBuf) {
    let mut log = LogFile::new();
    let path = log.open(dir, at()).expect("the log file opens");
    (log, path)
}

/// A thread panics while it holds `log`, which leaves the lock poisoned.
fn poison(log: &Mutex<LogFile>) {
    std::thread::scope(|scope| {
        let poisoner = scope.spawn(|| {
            let _held = log.lock();
            // A panic that skips the panic hook, so the test prints
            // nothing.
            std::panic::resume_unwind(Box::new("poison the log"));
        });
        assert!(poisoner.join().is_err());
    });
    assert!(log.is_poisoned());
}

#[test]
fn file_names_take_the_utc_date() {
    assert_eq!(file_name(at()), "app-2026-12-05.log");
    let last_second = UNIX_EPOCH + Duration::from_secs(1_796_515_199);
    assert_eq!(file_name(last_second), "app-2026-12-05.log");
}

#[test]
fn held_lines_come_first_in_order() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let mut log = LogFile::new();
    log.write("a").expect("held");
    log.write("b").expect("held");
    assert_eq!(log.held(), 2);
    let path = log.open(tmp.path(), at()).expect("the log file opens");
    assert_eq!(path, tmp.path().join("app-2026-12-05.log"));
    assert_eq!(log.held(), 0);
    log.write("c").expect("written");
    assert_eq!(read(&path), "a\nb\nc\n");
}

#[test]
fn past_256_held_lines_the_oldest_go_with_a_warn() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let mut log = LogFile::new();
    for n in 1..=300 {
        log.write(&n.to_string()).expect("held");
    }
    assert_eq!(log.held(), HELD_LINES);
    let path = log.open(tmp.path(), at()).expect("the log file opens");
    let text = read(&path);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 257);
    assert!(
        lines[0].ends_with("[WARN] 44 log lines from before the log file opened were dropped"),
        "{:?}",
        lines[0]
    );
    let kept: Vec<String> = (45..=300).map(|n| n.to_string()).collect();
    assert_eq!(lines[1..], kept);
}

#[test]
fn the_file_is_appended_to() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    fs::write(tmp.path().join("app-2026-12-05.log"), "old\n").expect("written");
    let (mut log, path) = opened(tmp.path());
    log.write("new").expect("written");
    assert_eq!(read(&path), "old\nnew\n");
}

#[test]
fn files_more_than_30_days_old_go() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let names = [
        "app-2025-12-31.log",
        "app-2026-11-04.log",
        "app-2026-11-05.log",
        "app-2026-12-05.log",
        "app-2027-01-01.log",
    ];
    for name in names {
        fs::write(tmp.path().join(name), "x\n").expect("written");
    }
    assert_eq!(remove_old(tmp.path(), 30, at()), 2);
    let left: Vec<bool> = names.map(|name| tmp.path().join(name).exists()).into();
    assert_eq!(left, [false, false, true, true, true]);
    assert_eq!(remove_old(tmp.path(), 30, at()), 0);
    // 0 days is never, and so is a time that no clock reaches.
    assert_eq!(remove_old(tmp.path(), 0, at()), 0);
    assert_eq!(remove_old(tmp.path(), u64::MAX, at()), 0);
    assert_eq!(remove_old(tmp.path(), 1, at()), 1);
}

#[test]
fn only_files_named_like_a_log_go() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let names = [
        "app-2020-01-01.log.txt",
        "app-2020-01-01",
        "app-2020-1-01.log",
        "app-2020x01-01.log",
        "app-.log",
        "other-2020-01-01.log",
        "notes.txt",
    ];
    for name in names {
        fs::write(tmp.path().join(name), "x\n").expect("written");
    }
    let folder = tmp.path().join("app-2020-01-01.log");
    fs::create_dir(&folder).expect("a folder");
    assert_eq!(remove_old(tmp.path(), 30, at()), 0);
    assert!(names.iter().all(|name| tmp.path().join(name).exists()));
    assert!(folder.is_dir());
    assert_eq!(remove_old(&tmp.path().join("missing"), 30, at()), 0);
}

#[cfg(unix)]
#[test]
fn a_link_named_like_an_old_log_stays() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let target = tmp.path().join("notes.txt");
    fs::write(&target, "x\n").expect("written");
    let link = tmp.path().join("app-2020-01-01.log");
    std::os::unix::fs::symlink(&target, &link).expect("a link");
    assert_eq!(remove_old(tmp.path(), 30, at()), 0);
    assert!(link.exists() && target.exists());
}

#[cfg(unix)]
#[test]
fn new_folders_are_private_and_the_file_too() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let a = tmp.path().join("a");
    let b = a.join("b");
    let (_log, path) = opened(&b);
    let mode = |p: &Path| fs::metadata(p).expect("metadata").permissions().mode() & 0o777;
    assert_eq!(mode(&a), 0o700);
    assert_eq!(mode(&b), 0o700);
    assert_eq!(mode(&path), 0o600);
}

#[cfg(unix)]
#[test]
fn existing_folder_modes_stay() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let x = tmp.path().join("x");
    fs::create_dir(&x).expect("made");
    fs::set_permissions(&x, fs::Permissions::from_mode(0o755)).expect("set");
    let _opened = opened(&x);
    let mode = fs::metadata(&x).expect("metadata").permissions().mode() & 0o777;
    assert_eq!(mode, 0o755);
}

/// Opens the log in `dir` and expects `failure`; the log then holds
/// nothing and has no file.
fn refused(dir: &Path, error: String) -> OpenFailure {
    let mut log = LogFile::new();
    log.write("held").expect("held");
    let failure = log.open(dir, at()).expect_err("the open is refused");
    assert_eq!(failure.error, error);
    assert_eq!(failure.path, dir.join("app-2026-12-05.log"));
    assert_eq!(log.held(), 0);
    failure
}

#[cfg(unix)]
#[test]
fn a_linked_file_is_refused() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let target = tmp.path().join("target");
    fs::write(&target, "").expect("written");
    let path = tmp.path().join("app-2026-12-05.log");
    std::os::unix::fs::symlink(&target, &path).expect("linked");
    refused(tmp.path(), format!("{} is a link", path.display()));
    assert_eq!(read(&target), "");
}

#[cfg(unix)]
#[test]
fn a_hard_linked_file_is_refused() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let target = tmp.path().join("target");
    fs::write(&target, "").expect("written");
    let path = tmp.path().join("app-2026-12-05.log");
    fs::hard_link(&target, &path).expect("linked");
    refused(
        tmp.path(),
        format!("{} has more than one link", path.display()),
    );
    assert_eq!(read(&target), "");
}

#[cfg(unix)]
#[test]
fn a_linked_folder_is_refused() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let target = tmp.path().join("target");
    fs::create_dir(&target).expect("made");
    let link = tmp.path().join("link");
    std::os::unix::fs::symlink(&target, &link).expect("linked");
    refused(&link, format!("{} is a link", link.display()));
    assert_eq!(fs::read_dir(&target).expect("listed").count(), 0);
}

/// Std counts a junction as a link, so the text is the same as
/// for a Unix link. Runs first in CI's Windows crate row.
#[cfg(windows)]
#[test]
fn a_junction_folder_is_refused() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let target = tmp.path().join("target");
    fs::create_dir(&target).expect("made");
    let link = tmp.path().join("link");
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&link)
        .arg(&target)
        .output()
        .expect("mklink runs");
    assert!(made.status.success(), "{made:?}");
    refused(&link, format!("{} is a link", link.display()));
    assert_eq!(fs::read_dir(&target).expect("listed").count(), 0);
}

#[cfg(unix)]
#[test]
fn a_folder_another_user_owns_gets_no_file() {
    // SAFETY: geteuid only reads this process's user id.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    refused(Path::new("/"), "/ is owned by another user".to_owned());
}

#[test]
fn a_failed_open_leaves_no_file_for_the_run() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let dir = tmp.path().join("plain");
    fs::write(&dir, "").expect("written");
    let mut log = LogFile::new();
    log.write("held").expect("held");
    assert!(log.open(&dir, at()).is_err());
    assert_eq!(log.held(), 0);
    log.write("x").expect("goes nowhere");
    assert_eq!(log.held(), 0);
    assert_eq!(read(&dir), "");
}

#[test]
fn no_file_drops_held_lines() {
    let mut log = LogFile::new();
    log.write("a").expect("held");
    log.no_file();
    assert_eq!(log.held(), 0);
    log.write("b").expect("goes nowhere");
    assert_eq!(log.held(), 0);
}

#[test]
fn a_poisoned_lock_still_writes() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let (log, path) = opened(tmp.path());
    let log = Mutex::new(log);
    poison(&log);
    write_locked(&log, "after");
    assert_eq!(read(&path), "after\n");
}

#[test]
fn the_panic_path_gives_up_while_the_lock_is_held() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let (log, path) = opened(tmp.path());
    let log = Mutex::new(log);
    let held = log.lock().expect("not poisoned");
    write_in_panic(&log, "x");
    drop(held);
    assert!(!read(&path).contains('x'));
}

#[test]
fn the_panic_path_writes_through_a_poisoned_lock() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let (log, path) = opened(tmp.path());
    let log = Mutex::new(log);
    poison(&log);
    write_in_panic(&log, "x");
    assert_eq!(read(&path), "x\n");
}

#[test]
fn controls_are_escaped_and_tab_kept() {
    assert_eq!(
        escape_controls("a\nb\tc\r\u{1b}[31m\u{7f}\u{85}\u{2028}\u{2029}"),
        "a\\u{a}b\tc\\u{d}\\u{1b}[31m\\u{7f}\\u{85}\\u{2028}\\u{2029}"
    );
    assert_eq!(escape_controls("plain é text"), "plain é text");
}

#[test]
fn blocks_keep_line_feeds_and_indent() {
    assert_eq!(
        escape_block("a\n[2026-12-10T00:00:00.000Z] [ERROR] x\u{1b}"),
        "  a\n  [2026-12-10T00:00:00.000Z] [ERROR] x\\u{1b}"
    );
    assert_eq!(escape_block("a\r\nb"), "  a\\u{d}\n  b");
}

/// The cases of upstream's `shortenForLog`.
#[test]
fn cut_keeps_short_text_and_marks_long_text() {
    let fits = format!("https://example.com/{}", "a".repeat(180));
    assert_eq!(fits.chars().count(), 200);
    assert_eq!(cut(&fits, 200), fits);

    let page = format!("data:text/html,{}", "x".repeat(5000));
    let first: String = page.chars().take(200).collect();
    assert_eq!(
        cut(&page, 200),
        format!("{first}... (cut from 5015 characters)")
    );

    let accents = "é".repeat(201);
    assert_eq!(
        cut(&accents, 200),
        format!("{}... (cut from 201 characters)", "é".repeat(200))
    );
}
