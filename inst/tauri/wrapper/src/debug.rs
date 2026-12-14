//! The `[shinytauri]` debug lines on stderr, and the timestamped log lines,
//! which go to stderr and the run's log file.

use std::fmt;
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::logfile;
use crate::process::lock;

/// Set to `1` or `true` to print the debug lines.
const DEBUG_ENV: &str = "SHINYTAURI_DEBUG";

/// How serious a log line is, least serious first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Debug,
    Info,
    Warn,
    Error,
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Level::Debug => "DEBUG",
            Level::Info => "INFO",
            Level::Warn => "WARN",
            Level::Error => "ERROR",
        })
    }
}

/// Whether a value of `SHINYTAURI_DEBUG` turns the debug lines on: only `1`
/// and `true` do.
pub fn debug_enabled_from(value: Option<&str>) -> bool {
    matches!(value, Some("1" | "true"))
}

/// Whether the debug lines are on. Reads `SHINYTAURI_DEBUG` once.
pub fn debug_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| debug_enabled_from(std::env::var(DEBUG_ENV).ok().as_deref()))
}

/// Print `[shinytauri] <msg>` to stderr when the debug lines are on. A log
/// watch sees it either way.
pub fn debug(msg: &str) {
    to_watches(Level::Debug, msg);
    if debug_enabled() {
        print_line(&format!("[shinytauri] {msg}"));
    }
}

/// The log line `[<ISO time>] [<LEVEL>] <msg>`.
pub fn log_line(level: Level, msg: &str, at: SystemTime) -> String {
    format!("[{}] [{level}] {msg}", iso_time(at))
}

/// Log a line stamped with the current time. A log watch sees every line;
/// stderr and the run's log file take it as [`route`] says, under the
/// threshold [`set_level`] set.
pub fn log(level: Level, msg: &str) {
    to_watches(level, msg);
    let route = route(level, threshold(), debug_enabled());
    if !(route.stderr || route.file) {
        return;
    }
    let line = log_line(level, msg, SystemTime::now());
    if route.stderr {
        print_line(&line);
    }
    if route.file {
        logfile::write_line(&line);
    }
}

/// Print WARN `msg` to stderr only, under the threshold: the report that
/// the log file failed. Neither the file nor a log watch sees it, and it
/// takes no lock, so the panic hook's write can use it.
pub(crate) fn warn_on_stderr(msg: &str) {
    if route(Level::Warn, threshold(), false).stderr {
        print_line(&log_line(Level::Warn, msg, SystemTime::now()));
    }
}

/// Where a log line goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Route {
    pub stderr: bool,
    pub file: bool,
}

/// Where a line at `level` goes under `threshold`: a line at or above
/// it goes to stderr and the file. A `Debug` line goes to stderr only when
/// `debug_on`, and never to the file.
pub fn route(level: Level, threshold: Level, debug_on: bool) -> Route {
    if level == Level::Debug {
        return Route {
            stderr: debug_on,
            file: false,
        };
    }
    let on = level >= threshold;
    Route {
        stderr: on,
        file: on,
    }
}

/// The threshold for the app's `log_level`: `Debug` reads as `Info`, so no
/// DEBUG line reaches the file under any level.
pub fn threshold_for(level: Level) -> Level {
    level.max(Level::Info)
}

/// The threshold, `Info` until [`set_level`] sets it.
static THRESHOLD: AtomicU8 = AtomicU8::new(Level::Info as u8);

/// Sets the threshold from the app's `log_level`.
pub fn set_level(level: Level) {
    THRESHOLD.store(threshold_for(level) as u8, Ordering::Relaxed);
}

fn threshold() -> Level {
    match THRESHOLD.load(Ordering::Relaxed) {
        0 => Level::Debug,
        1 => Level::Info,
        2 => Level::Warn,
        _ => Level::Error,
    }
}

/// Whether stderr is kept quiet.
static QUIET: AtomicBool = AtomicBool::new(false);

/// For tests only: keep stderr quiet, so libtest's output carries
/// no stray log lines. A log watch still sees every line.
#[doc(hidden)]
pub fn set_quiet_stderr(quiet: bool) {
    QUIET.store(quiet, Ordering::Relaxed);
}

/// The lines of each live [`LogWatch`].
static WATCHES: Mutex<Vec<Arc<Mutex<Vec<String>>>>> = Mutex::new(Vec::new());

/// For tests only: what [`log`] and [`debug`] were given
/// while this watch lived, each as `<LEVEL> <message>`, whatever
/// `SHINYTAURI_DEBUG` says. Other tests running at the same moment may add
/// lines, so a test looks for a line that names its own folder or image, or
/// for the absence of one.
#[doc(hidden)]
pub struct LogWatch {
    lines: Arc<Mutex<Vec<String>>>,
}

impl LogWatch {
    /// The lines seen so far, oldest first.
    pub fn lines(&self) -> Vec<String> {
        lock(&self.lines).clone()
    }
}

impl Drop for LogWatch {
    fn drop(&mut self) {
        lock(&WATCHES).retain(|lines| !Arc::ptr_eq(lines, &self.lines));
    }
}

/// For tests only: a watch that sees every log and debug line
/// from now until it is dropped.
#[doc(hidden)]
pub fn watch_log() -> LogWatch {
    let lines = Arc::new(Mutex::new(Vec::new()));
    lock(&WATCHES).push(Arc::clone(&lines));
    LogWatch { lines }
}

/// Hands `<level> <msg>` to every live watch.
fn to_watches(level: Level, msg: &str) {
    let watches = lock(&WATCHES);
    if watches.is_empty() {
        return;
    }
    let line = format!("{level} {msg}");
    for lines in watches.iter() {
        lock(lines).push(line.clone());
    }
}

/// Write one line to stderr unless it is kept quiet, ignoring a failed
/// write: `eprintln!` would panic on a closed pipe. The line and its end go
/// in one write, so that text from a C library cannot land between them.
fn print_line(line: &str) {
    if QUIET.load(Ordering::Relaxed) {
        return;
    }
    let _ = io::stderr().write_all(format!("{line}\n").as_bytes());
}

/// The debug line `mark <name> <ms>ms`, followed by ` <detail>` when given.
pub fn mark_line(name: &str, elapsed: Duration, detail: Option<&str>) -> String {
    let mut line = format!("mark {name} {}ms", elapsed.as_millis());
    if let Some(detail) = detail {
        line.push(' ');
        line.push_str(detail);
    }
    line
}

/// Print the debug line `mark <name> <ms>ms[ <detail>]` for a start-up step,
/// timed from the first call. That first call, `main_start`, starts the clock
/// and prints `mark main_start 0ms <ISO time>`; were it any other step, its
/// own line would follow.
pub fn mark(name: &str, detail: Option<&str>) {
    static START: OnceLock<Instant> = OnceLock::new();
    if !debug_enabled() {
        return;
    }
    let mut first = false;
    let start = *START.get_or_init(|| {
        first = true;
        Instant::now()
    });
    if first {
        let now = iso_time(SystemTime::now());
        debug(&mark_line("main_start", Duration::ZERO, Some(&now)));
        if name == "main_start" {
            return;
        }
    }
    debug(&mark_line(name, start.elapsed(), detail));
}

/// `at` as `YYYY-MM-DDTHH:MM:SS.mmmZ`. A time before 1970 prints as 1970.
pub(crate) fn iso_time(at: SystemTime) -> String {
    let since = at.duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO);
    let secs = since.as_secs();
    let (year, month, day) = civil_from_days(secs / 86_400);
    let of_day = secs % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        of_day / 3600,
        of_day % 3600 / 60,
        of_day % 60,
        since.subsec_millis()
    )
}

/// The year, month and day `days` after 1970-01-01, by Howard Hinnant's
/// `civil_from_days`.
fn civil_from_days(days: u64) -> (u64, u64, u64) {
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_flag_accepts_1_and_true_only() {
        assert!(debug_enabled_from(Some("1")) && debug_enabled_from(Some("true")));
        for v in [Some("TRUE"), Some("0"), Some(""), None] {
            assert!(!debug_enabled_from(v));
        }
    }

    #[test]
    fn log_line_uses_iso_time_and_level() {
        let at = UNIX_EPOCH + Duration::from_secs(1_796_428_800);
        assert_eq!(
            log_line(Level::Info, "App starting", at),
            "[2026-12-05T00:00:00.000Z] [INFO] App starting"
        );
        let leap = UNIX_EPOCH + Duration::from_millis(951_782_400_005);
        assert_eq!(
            log_line(Level::Warn, "x", leap),
            "[2000-02-29T00:00:00.005Z] [WARN] x"
        );
    }

    /// Other tests may log while this one runs, so each line names this test's
    /// own token.
    #[test]
    fn a_log_watch_sees_every_level_while_it_lives() {
        let token = crate::download::random_hex16();
        let watch = watch_log();
        log(Level::Warn, &format!("w-{token}"));
        debug(&format!("d-{token}"));
        let lines = watch.lines();
        for line in [format!("WARN w-{token}"), format!("DEBUG d-{token}")] {
            assert!(lines.contains(&line), "no {line:?} in {lines:?}");
        }

        drop(watch);
        debug(&format!("after-{token}"));
        let later = watch_log();
        let seen: Vec<String> = later
            .lines()
            .into_iter()
            .filter(|line| line.contains(&token))
            .collect();
        assert!(seen.is_empty(), "{seen:?}");
    }

    /// Lines at or above the threshold go to stderr and the file; a
    /// DEBUG line goes to stderr only under `SHINYTAURI_DEBUG`, and never
    /// to the file.
    #[test]
    fn routes_follow_the_threshold() {
        use Level::{Debug, Error, Info, Warn};
        let both = Route {
            stderr: true,
            file: true,
        };
        let neither = Route {
            stderr: false,
            file: false,
        };
        assert_eq!(route(Debug, Info, false), neither);
        assert_eq!(
            route(Debug, Info, true),
            Route {
                stderr: true,
                file: false
            }
        );
        for debug_on in [false, true] {
            assert_eq!(route(Info, Info, debug_on), both);
            assert_eq!(route(Info, Warn, debug_on), neither);
            assert_eq!(route(Error, Error, debug_on), both);
        }
        assert_eq!(threshold_for(Debug), Info);
        assert_eq!(threshold_for(Warn), Warn);
        for level in [Debug, Info, Warn, Error] {
            for debug_on in [false, true] {
                assert!(!route(Debug, threshold_for(level), debug_on).file);
            }
        }
    }

    #[test]
    fn mark_line_names_the_step_and_the_time() {
        assert_eq!(
            mark_line("window_built", Duration::from_millis(1234), None),
            "mark window_built 1234ms"
        );
        assert_eq!(
            mark_line(
                "page_finished",
                Duration::from_millis(77),
                Some("http://127.0.0.1:5000/")
            ),
            "mark page_finished 77ms http://127.0.0.1:5000/"
        );
    }
}
