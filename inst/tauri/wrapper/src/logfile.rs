//! The run's log file: `app-<YYYY-MM-DD>.log` in the log
//! folder, appended to, private to the user, and never fatal. Lines logged
//! before it opens are held, up to [`HELD_LINES`]. Old files are deleted
//! ([`remove_old`]). Also the escapes and the cut that keep a log line one
//! line and short.

use std::collections::VecDeque;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, TryLockError};
use std::time::{Duration, SystemTime};

use crate::debug::{self, Level};
use crate::process::lock;

/// How many lines are held until the file opens; past it the oldest go.
pub const HELD_LINES: usize = 256;

/// Where a [`LogFile`]'s lines go.
enum Sink {
    /// The file has not opened yet: the newest lines, oldest first, and how
    /// many older ones were dropped.
    Holding {
        lines: VecDeque<String>,
        dropped: usize,
    },
    /// The open file.
    File { file: File, path: PathBuf },
    /// No file for this run: lines go nowhere.
    Nowhere,
}

/// A log file, or the lines held until it opens.
pub struct LogFile {
    sink: Sink,
}

/// Why a log file did not open: the file's path, and what went wrong.
#[derive(Debug)]
pub struct OpenFailure {
    pub path: PathBuf,
    pub error: String,
}

impl Default for LogFile {
    fn default() -> LogFile {
        LogFile::new()
    }
}

impl LogFile {
    /// A log with no file yet, holding the lines written to it.
    pub fn new() -> LogFile {
        LogFile {
            sink: Sink::Holding {
                lines: VecDeque::new(),
                dropped: 0,
            },
        }
    }

    /// Opens `app-<date>.log` in `dir`, the UTC date of `now`, making `dir`
    /// as [`create_private_dir`] does, and writes the held lines first. When
    /// lines were dropped, the file first gets the WARN, stamped `now`. On
    /// a failure the held lines go, and so does the file for the rest of
    /// the run.
    pub fn open(&mut self, dir: &Path, now: SystemTime) -> Result<PathBuf, OpenFailure> {
        let path = dir.join(file_name(now));
        let held = std::mem::replace(&mut self.sink, Sink::Nowhere);
        let opened = create_private_dir(dir)
            .and_then(|()| open_private_file(&path, true))
            .and_then(|mut file| write_held(&mut file, held, now).map(|()| file));
        match opened {
            Ok(file) => {
                self.sink = Sink::File {
                    file,
                    path: path.clone(),
                };
                Ok(path)
            }
            Err(error) => Err(OpenFailure {
                path,
                error: error.to_string(),
            }),
        }
    }

    /// Writes `line` and a line feed in one write, then flushes, or holds
    /// `line` until the file opens. With no file it does nothing.
    pub fn write(&mut self, line: &str) -> io::Result<()> {
        match &mut self.sink {
            Sink::Holding { lines, dropped } => {
                if lines.len() == HELD_LINES {
                    lines.pop_front();
                    *dropped += 1;
                }
                lines.push_back(line.to_owned());
                Ok(())
            }
            Sink::File { file, .. } => write_whole(file, line),
            Sink::Nowhere => Ok(()),
        }
    }

    /// No file for this run: the held lines go, and later lines go nowhere.
    pub fn no_file(&mut self) {
        self.sink = Sink::Nowhere;
    }

    /// How many lines are held for the file.
    pub fn held(&self) -> usize {
        match &self.sink {
            Sink::Holding { lines, .. } => lines.len(),
            Sink::File { .. } | Sink::Nowhere => 0,
        }
    }

    /// The open file's path.
    fn path(&self) -> Option<&Path> {
        match &self.sink {
            Sink::File { path, .. } => Some(path),
            Sink::Holding { .. } | Sink::Nowhere => None,
        }
    }
}

/// Writes what `held` holds to `file`: the WARN when lines were dropped,
/// then the lines in order.
fn write_held(file: &mut File, held: Sink, now: SystemTime) -> io::Result<()> {
    let Sink::Holding { lines, dropped } = held else {
        return Ok(());
    };
    if dropped > 0 {
        let warning = format!("{dropped} log lines from before the log file opened were dropped");
        write_whole(file, &debug::log_line(Level::Warn, &warning, now))?;
    }
    lines.iter().try_for_each(|line| write_whole(file, line))
}

/// Writes `line` with its line feed in one `write_all`, then flushes.
fn write_whole(file: &mut File, line: &str) -> io::Result<()> {
    let mut whole = String::with_capacity(line.len() + 1);
    whole.push_str(line);
    whole.push('\n');
    file.write_all(whole.as_bytes())?;
    file.flush()
}

/// `app-<YYYY-MM-DD>.log`, the UTC date of `now`.
pub fn file_name(now: SystemTime) -> String {
    let stamp = debug::iso_time(now);
    let date = stamp
        .split_once('T')
        .map_or(stamp.as_str(), |(date, _)| date);
    format!("app-{date}.log")
}

/// Deletes the log files in `dir` that are more than `keep_days` days old, by
/// the date in their name, and gives how many went. With 0 days all stay.
/// Links, folders and files with any other name stay, and so does a file that
/// cannot be deleted.
pub fn remove_old(dir: &Path, keep_days: u64, now: SystemTime) -> usize {
    if keep_days == 0 {
        return 0;
    }
    let kept = Duration::from_secs(keep_days.saturating_mul(24 * 60 * 60));
    let (Some(oldest), Ok(entries)) = (now.checked_sub(kept), fs::read_dir(dir)) else {
        return 0;
    };
    // The names sort by their date.
    let oldest = file_name(oldest);
    entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter(|entry| {
            let name = entry.file_name();
            name.to_str()
                .is_some_and(|name| is_log_name(name) && name < oldest.as_str())
        })
        .filter(|entry| fs::remove_file(entry.path()).is_ok())
        .count()
}

/// Whether `name` is one that [`file_name`] gives.
fn is_log_name(name: &str) -> bool {
    let date = name
        .strip_prefix("app-")
        .and_then(|rest| rest.strip_suffix(".log"));
    date.is_some_and(|date| {
        date.len() == 10
            && date.bytes().enumerate().all(|(at, byte)| match at {
                4 | 7 => byte == b'-',
                _ => byte.is_ascii_digit(),
            })
    })
}

/// Makes `dir` and the folders above it that are missing, each with mode
/// 0700 on Unix; folders that exist keep their mode. `dir` itself must
/// not be a link (a Windows junction counts as one), and on Unix the
/// user must own it. Folders above it are not checked.
pub fn create_private_dir(dir: &Path) -> io::Result<()> {
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)?;
    let meta = fs::symlink_metadata(dir)?;
    if meta.file_type().is_symlink() {
        return Err(refusal(dir, "is a link"));
    }
    #[cfg(unix)]
    if !owned_by_this_user(&meta) {
        return Err(refusal(dir, "is owned by another user"));
    }
    Ok(())
}

/// Opens `path`, created with mode 0600 if missing and never truncated:
/// for appending when `append`, else for reading and writing. On Unix it
/// is never opened through a link, and must be a regular file the user
/// owns with one link; on Windows it must not be a reparse point.
pub fn open_private_file(path: &Path, append: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true);
    if append {
        options.append(true);
    } else {
        options.read(true).write(true).truncate(false);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .mode(0o600);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0);
    }
    let file = options
        .open(path)
        .map_err(|error| link_refusal(path, error))?;
    check_opened(&file, path)?;
    Ok(file)
}

/// The error `<path> <what>`, for a refused file or folder.
fn refusal(path: &Path, what: &str) -> io::Error {
    io::Error::other(format!("{} {what}", path.display()))
}

/// `O_NOFOLLOW` fails with `ELOOP` on a link.
#[cfg(unix)]
fn link_refusal(path: &Path, error: io::Error) -> io::Error {
    if error.raw_os_error() == Some(libc::ELOOP) {
        refusal(path, "is a link")
    } else {
        error
    }
}

#[cfg(not(unix))]
fn link_refusal(_path: &Path, error: io::Error) -> io::Error {
    error
}

/// The checks of the open handle.
#[cfg(unix)]
fn check_opened(file: &File, path: &Path) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(refusal(path, "is not a regular file"));
    }
    if !owned_by_this_user(&meta) {
        return Err(refusal(path, "is owned by another user"));
    }
    if meta.nlink() != 1 {
        return Err(refusal(path, "has more than one link"));
    }
    Ok(())
}

/// The checks of the open handle: a file opened with
/// `FILE_FLAG_OPEN_REPARSE_POINT` is the reparse point itself, if it is one.
#[cfg(windows)]
fn check_opened(file: &File, path: &Path) -> io::Result<()> {
    use std::os::windows::fs::MetadataExt;
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    let meta = file.metadata()?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(refusal(path, "is a reparse point"));
    }
    if !meta.is_file() {
        return Err(refusal(path, "is not a regular file"));
    }
    Ok(())
}

/// Whether this process's effective user owns the entry `meta` describes.
#[cfg(unix)]
fn owned_by_this_user(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: geteuid only reads this process's user id.
    meta.uid() == unsafe { libc::geteuid() }
}

/// `text` with every control character but tab (C0, DEL and C1), and
/// U+2028 and U+2029, written as a `\u{<hex>}` escape, so it stays one line
/// and cannot move a terminal's cursor.
pub fn escape_controls(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        if c != '\t' && (c.is_control() || c == '\u{2028}' || c == '\u{2029}') {
            escaped.extend(c.escape_unicode());
        } else {
            escaped.push(c);
        }
    }
    escaped
}

/// `text` with its line feeds kept, every other control character escaped
/// as [`escape_controls`] does, and each line indented by two spaces, so
/// no line of it starts like a log line.
pub fn escape_block(text: &str) -> String {
    text.split('\n')
        .map(|line| format!("  {}", escape_controls(line)))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `text` when it has at most `max` characters, else its first `max`
/// followed by `... (cut from <n> characters)`, as upstream's
/// `shortenForLog`. Characters, not bytes, are counted.
pub fn cut(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_owned();
    }
    let end = text
        .char_indices()
        .nth(max)
        .map_or(text.len(), |(at, _)| at);
    format!("{}... (cut from {count} characters)", &text[..end])
}

/// The run's log.
static LOG: OnceLock<Mutex<LogFile>> = OnceLock::new();

fn run_log() -> &'static Mutex<LogFile> {
    LOG.get_or_init(|| Mutex::new(LogFile::new()))
}

/// Opens the run's file in `dir`, as [`LogFile::open`] does, and gives its
/// path. On a failure it prints the WARN to stderr and gives `None`; the
/// run then has no file.
pub fn open(dir: &Path, now: SystemTime) -> Option<PathBuf> {
    let opened = lock(run_log()).open(dir, now);
    match opened {
        Ok(path) => Some(path),
        Err(failure) => {
            debug::warn_on_stderr(&failure_text(&failure.path, &failure.error));
            None
        }
    }
}

/// Writes `line`, a whole log line, to the run's file, or holds it until
/// the file opens.
pub fn write_line(line: &str) {
    write_locked(run_log(), line);
}

/// [`write_line`] for the panic hook: it never waits for the lock.
pub fn write_line_in_panic(line: &str) {
    write_in_panic(run_log(), line);
}

/// The run has no file: the held lines go, and so do later ones.
pub fn no_file() {
    lock(run_log()).no_file();
}

/// Writes `line` to `log`, also through a lock a panic poisoned.
pub(crate) fn write_locked(log: &Mutex<LogFile>, line: &str) {
    let failure = write_or_drop(&mut lock(log), line);
    if let Some(text) = failure {
        debug::warn_on_stderr(&text);
    }
}

/// Writes `line` to `log` from the panic hook: it gives up when the lock is
/// held, so a panic inside a write cannot deadlock the hook, and writes
/// through a poisoned lock.
pub(crate) fn write_in_panic(log: &Mutex<LogFile>, line: &str) {
    let mut guard = match log.try_lock() {
        Ok(guard) => guard,
        Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(TryLockError::WouldBlock) => return,
    };
    let failure = write_or_drop(&mut guard, line);
    drop(guard);
    if let Some(text) = failure {
        debug::warn_on_stderr(&text);
    }
}

/// Writes `line`. After a failed write the log has no file, and the text
/// of the stderr WARN comes back.
fn write_or_drop(log: &mut LogFile, line: &str) -> Option<String> {
    let error = log.write(line).err()?;
    let text = log
        .path()
        .map(|path| failure_text(path, &error.to_string()));
    log.no_file();
    text
}

/// The WARN: `Could not write the log file <path>: <error>`.
fn failure_text(path: &Path, error: &str) -> String {
    format!("Could not write the log file {}: {error}", path.display())
}

#[cfg(test)]
mod tests {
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
}
