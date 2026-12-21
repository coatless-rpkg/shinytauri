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
#[path = "unit_tests/logfile.rs"]
mod tests;
