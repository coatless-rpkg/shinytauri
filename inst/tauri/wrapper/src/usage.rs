//! What Help > Resource Usage shows: the arithmetic and the words
//! of upstream's `resource-usage.js`, and one reading of the app's server.
//! [`crate::usage_procs`] reads the process table.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::backend::UsageTarget;
use crate::container::says_not_found;
use crate::process::{ChildSpec, ShortFailure, run_short_or_stderr};
use crate::usage_procs::{read_process, read_table};

const MIB: f64 = 1024.0 * 1024.0;
const GIB: f64 = 1024.0 * MIB;

/// The time from the start of one reading to the start of the next.
const REFRESH_MS: u64 = 2000;

/// The least time between the end of one reading and the start of the next,
/// so that a machine where a reading takes longer than [`REFRESH_MS`] does
/// not read all the time.
const MIN_WAIT_MS: u64 = 500;

/// How long the engine's `stats` may take.
const STATS_LIMIT: Duration = Duration::from_secs(10);

/// The one entry of a container's CPU seconds.
const CONTAINER_KEY: &str = "container";

// --- The clock ---

/// When [`start_clock`] ran.
static CLOCK: OnceLock<Instant> = OnceLock::new();

/// Starts the clock of [`uptime_s`] and [`now_ms`]; a later call changes
/// nothing. The first statement of the wrapper's `run()`.
pub fn start_clock() {
    CLOCK.get_or_init(Instant::now);
}

/// The wrapper's age in seconds.
pub fn uptime_s() -> f64 {
    CLOCK.get_or_init(Instant::now).elapsed().as_secs_f64()
}

/// The wrapper's age in milliseconds, for a [`Reading`]'s `at_ms`.
pub fn now_ms() -> f64 {
    uptime_s() * 1000.0
}

/// How long to wait, at `now_ms`, before the next reading when the last one
/// started at `started_ms`: until [`REFRESH_MS`] after that start, but at
/// least [`MIN_WAIT_MS`] and at most [`REFRESH_MS`].
pub fn next_wait_ms(started_ms: u64, now_ms: u64) -> u64 {
    started_ms
        .saturating_add(REFRESH_MS)
        .saturating_sub(now_ms)
        .clamp(MIN_WAIT_MS, REFRESH_MS)
}

// --- Processes ---

/// One process of the table.
#[derive(Clone, Debug, PartialEq)]
pub struct ProcEntry {
    pub pid: u32,
    pub ppid: u32,
    /// Resident memory, or the working set on Windows.
    pub memory_bytes: f64,
    /// User plus system CPU time.
    pub cpu_seconds: f64,
    /// When it started, in a unit of its system's own: only the order of two
    /// processes means anything.
    pub started: Option<u64>,
}

/// `root` and its descendants in `table`, each once, breadth first; none
/// when `root` is not listed. A child that started before its parent is left
/// out with its own children, since systems use process ids again.
pub fn tree(table: &[ProcEntry], root: u32) -> Vec<u32> {
    let mut children: HashMap<u32, Vec<&ProcEntry>> = HashMap::new();
    for entry in table {
        children.entry(entry.ppid).or_default().push(entry);
    }
    let mut pids = Vec::new();
    let mut seen = HashSet::new();
    let mut queue: VecDeque<&ProcEntry> =
        table.iter().find(|p| p.pid == root).into_iter().collect();
    while let Some(parent) = queue.pop_front() {
        if !seen.insert(parent.pid) {
            continue;
        }
        pids.push(parent.pid);
        let younger = |child: &&&ProcEntry| match (child.started, parent.started) {
            (Some(child), Some(parent)) => child >= parent,
            _ => true,
        };
        let named = children.get(&parent.pid).into_iter().flatten();
        queue.extend(named.filter(younger).copied());
    }
    pids
}

/// The processes of the App window row: the tree of `wrapper` without
/// the trees of the processes it `started`, with the `extra` ones, which are
/// macOS's WebKit processes, and without `leave_out`, the usage page's own.
pub fn shell_pids(
    table: &[ProcEntry],
    wrapper: u32,
    started: &[u32],
    extra: &[u32],
    leave_out: Option<u32>,
) -> Vec<u32> {
    let mut seen: HashSet<u32> = started.iter().flat_map(|&pid| tree(table, pid)).collect();
    seen.extend(leave_out);
    tree(table, wrapper)
        .into_iter()
        .chain(extra.iter().copied())
        .filter(|&pid| seen.insert(pid))
        .collect()
}

/// The reading at `at_ms` of the processes `pids`; one that `table` does not
/// list counts nothing.
pub fn sum(table: &[ProcEntry], pids: &[u32], at_ms: f64) -> Reading {
    let mut wanted: HashSet<u32> = pids.iter().copied().collect();
    let mut reading = Reading {
        at_ms,
        cpu_seconds: BTreeMap::new(),
        cpu_percent: None,
        memory_bytes: 0.0,
    };
    for entry in table {
        if wanted.remove(&entry.pid) {
            let id = entry.pid.to_string();
            reading.cpu_seconds.insert(id, entry.cpu_seconds);
            reading.memory_bytes += entry.memory_bytes;
        }
    }
    reading
}

// --- Readings ---

/// One reading of the app window's or the server's processes.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    /// When it was taken, on [`now_ms`]'s clock.
    pub at_ms: f64,
    /// Each process's CPU seconds so far, by its id.
    pub cpu_seconds: BTreeMap<String, f64>,
    /// The CPU use, when the source has worked it out, as Docker has.
    pub cpu_percent: Option<f64>,
    pub memory_bytes: f64,
}

/// `n` when it is an amount: finite and not negative.
fn amount(n: Option<f64>) -> Option<f64> {
    n.filter(|n| n.is_finite() && *n >= 0.0)
}

/// CPU use between two readings, where 100 is one full core. A process new
/// in `next`, or whose time fell, which is another one with the same id,
/// counts its whole time, and one missing from `next` counts nothing.
/// `None` without an earlier reading, or with one that is not earlier,
/// unless `next` has its percent already.
pub fn cpu_percent(prev: Option<&Reading>, next: &Reading) -> Option<f64> {
    if next.cpu_percent.is_some() {
        return amount(next.cpu_percent);
    }
    let prev = prev?;
    let elapsed_ms = amount(Some(next.at_ms - prev.at_ms)).filter(|ms| *ms > 0.0)?;
    let used: f64 = next
        .cpu_seconds
        .iter()
        .filter_map(|(id, now)| {
            let now = amount(Some(*now))?;
            let before = amount(prev.cpu_seconds.get(id).copied());
            Some(now - before.filter(|before| *before <= now).unwrap_or(0.0))
        })
        .sum();
    Some(used / (elapsed_ms / 1000.0) * 100.0)
}

/// What one read of the server gives.
#[derive(Clone, Debug, PartialEq)]
pub enum ServerReading {
    /// The app has no server of its own.
    None,
    /// Nothing is serving, or it has gone.
    NotRunning(&'static str),
    /// It could not be read, for `reason`, one line for the log.
    Unavailable { label: &'static str, reason: String },
    Running {
        label: &'static str,
        reading: Reading,
    },
}

/// What the view shows of the server.
#[derive(Clone, Debug, PartialEq)]
pub enum Server {
    None,
    NotRunning(&'static str),
    Unavailable(&'static str),
    Running {
        label: &'static str,
        cpu: Option<f64>,
        memory: Option<f64>,
    },
}

/// Keeps the last reading of the app window and of the server, since a CPU
/// percent needs two.
#[derive(Debug, Default)]
pub struct Sampler {
    shell: Option<Reading>,
    server: Option<(&'static str, Reading)>,
}

impl Sampler {
    /// The view of these readings, `shell` being `None` when the app
    /// window's failed. Each CPU is worked out against the reading kept,
    /// which the new one replaces. A server that does not run, or one with
    /// another label, starts over, as a failed reading does.
    pub fn view(&mut self, uptime_s: f64, shell: Option<Reading>, server: ServerReading) -> View {
        let window = (
            shell
                .as_ref()
                .and_then(|next| cpu_percent(self.shell.as_ref(), next)),
            shell.as_ref().map(|next| next.memory_bytes),
        );
        self.shell = shell;
        let before = self.server.take();
        let server = match server {
            ServerReading::None => Server::None,
            ServerReading::NotRunning(label) => Server::NotRunning(label),
            ServerReading::Unavailable { label, .. } => Server::Unavailable(label),
            ServerReading::Running { label, reading } => {
                let before = before.filter(|(kept, _)| *kept == label);
                let cpu = cpu_percent(before.as_ref().map(|(_, kept)| kept), &reading);
                let memory = Some(reading.memory_bytes);
                self.server = Some((label, reading));
                Server::Running { label, cpu, memory }
            }
        };
        build_view(uptime_s, window, &server)
    }
}

// --- The server ---

/// One reading of the server `target` names now. A server that `target` no
/// longer names once the reading is done, which takes a container a second
/// or two, has stopped or been replaced meanwhile, and is not running
/// whatever the reading gave.
pub async fn read_serving(target: impl Fn() -> UsageTarget) -> ServerReading {
    let asked = target();
    let label = match &asked {
        UsageTarget::None => return ServerReading::None,
        UsageTarget::NotServing(label)
        | UsageTarget::Process { label, .. }
        | UsageTarget::Container { label, .. } => *label,
    };
    let reading = read_server(asked.clone()).await;
    if target() == asked {
        reading
    } else {
        ServerReading::NotRunning(label)
    }
}

/// One reading of the server `target`; [`Sampler`] turns two into a CPU
/// percent. A process or container that has gone is not running.
pub async fn read_server(target: UsageTarget) -> ServerReading {
    let (label, read) = match target {
        UsageTarget::None => return ServerReading::None,
        UsageTarget::NotServing(label) => return ServerReading::NotRunning(label),
        UsageTarget::Process { label, pid } => {
            let read = tokio::task::spawn_blocking(move || read_tree(pid)).await;
            let read = read.unwrap_or_else(|panicked| Err(io::Error::other(panicked)));
            (label, read.map_err(|err| err.to_string()))
        }
        UsageTarget::Container { label, spec, .. } => (label, read_container(&spec).await),
    };
    match read {
        Ok(Some(reading)) => ServerReading::Running { label, reading },
        Ok(None) => ServerReading::NotRunning(label),
        Err(reason) => ServerReading::Unavailable { label, reason },
    }
}

/// The reading of `root` and its descendants, or `None` once `root` has
/// ended. A `root` that the table leaves out while it runs is an error.
fn read_tree(root: u32) -> io::Result<Option<Reading>> {
    let mut table = read_table()?;
    if table.iter().all(|entry| entry.pid != root) {
        match read_process(root)? {
            Some(entry) => table.push(entry),
            None => return Ok(None),
        }
    }
    Ok(Some(sum(&table, &tree(&table, root), now_ms())))
}

/// The reading that the engine's `stats` command `spec` prints, or `None`
/// when the engine no longer knows the container or prints no reading, as
/// for one that has stopped.
async fn read_container(spec: &ChildSpec) -> Result<Option<Reading>, String> {
    match run_short_or_stderr(spec, STATS_LIMIT).await {
        Ok(stdout) => Ok(parse_container_stats(&stdout).map(|reading| Reading {
            at_ms: now_ms(),
            ..reading
        })),
        Err(failed) if says_not_found(&failed.stderr) => Ok(None),
        Err(ShortFailure { reason, stderr }) => {
            let last = stderr.lines().map(str::trim).rfind(|line| !line.is_empty());
            Err(match last {
                Some(last) => format!("{reason}: {last}"),
                None => reason,
            })
        }
    }
}

// --- The engine's stats ---

/// The arguments of one `stats` call for the container `id`. Podman's own
/// percent covers only the call's 100 ms or so, so its CPU time is asked for.
pub fn stats_args(podman: bool, id: &str) -> Vec<String> {
    let template = if podman {
        "{{.CPUNano}};{{.MemUsage}}"
    } else {
        "{{.CPUPerc}};{{.MemUsage}}"
    };
    ["stats", "--no-stream", "--format", template, id]
        .map(str::to_owned)
        .to_vec()
}

/// The number at the start of `text`, such as `12`, `1.5` or, in some
/// locales, `1,5`, and what follows it.
fn leading_number(text: &str) -> Option<(f64, &str)> {
    let end = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ','))
        .unwrap_or(text.len());
    let (number, rest) = text.split_at(end);
    let mut parts = number.split(['.', ',']);
    let whole = parts.next().is_some_and(|digits| !digits.is_empty());
    let fraction = parts.next().is_none_or(|digits| !digits.is_empty());
    if !whole || !fraction || parts.next().is_some() {
        return None;
    }
    let number = number.replace(',', ".").parse().ok()?;
    Some((number, rest))
}

/// The bytes of a size as Docker and Podman print it, such as `12.5MiB`,
/// `512kB` or `1.2 GB`; `None` for `--` and anything else.
pub fn parse_size(text: &str) -> Option<f64> {
    let (number, unit) = leading_number(text.trim())?;
    let bytes = match unit.trim_start().to_ascii_lowercase().as_str() {
        "b" => 1.0,
        "kb" => 1e3,
        "mb" => 1e6,
        "gb" => 1e9,
        "tb" => 1e12,
        "kib" => 1024.0,
        "mib" => MIB,
        "gib" => GIB,
        "tib" => 1024.0 * GIB,
        _ => return None,
    };
    Some((number * bytes).round())
}

/// The reading in the first line of what a `stats` call printed, taken at
/// 0 ms: Docker's percent, or Podman's nanoseconds as the CPU seconds of
/// one process. `None` for anything else, and for a memory limit of 0, which
/// Docker prints only for a container that is not running.
pub fn parse_container_stats(stdout: &str) -> Option<Reading> {
    let line = stdout.lines().find(|line| !line.trim().is_empty())?;
    let (cpu, memory) = line.split_once(';')?;
    if memory.contains(';') {
        return None;
    }
    let mut sizes = memory.split('/');
    let memory_bytes = parse_size(sizes.next()?)?;
    if sizes.next().and_then(parse_size) == Some(0.0) {
        return None;
    }
    let (number, unit) = leading_number(cpu.trim())?;
    let (cpu_seconds, cpu_percent) = match unit.trim_start() {
        "%" => (BTreeMap::new(), Some(number)),
        "" if cpu.trim().bytes().all(|b| b.is_ascii_digit()) => {
            let seconds = BTreeMap::from([(CONTAINER_KEY.to_owned(), number / 1e9)]);
            (seconds, None)
        }
        _ => return None,
    };
    Some(Reading {
        at_ms: 0.0,
        cpu_seconds,
        cpu_percent,
        memory_bytes,
    })
}

// --- The words ---

/// `n` with one decimal, as JavaScript's `toFixed(1)`: both round the exact
/// value, but Rust rounds a tie to the even digit and JavaScript rounds it
/// up. A tie is an odd number of quarters, such as 0.25.
fn one_decimal(n: f64) -> String {
    let tie = (n * 4.0) % 2.0 == 1.0;
    format!("{:.1}", if tie { n + 0.01 } else { n })
}

/// `38.0 %`, or `...` without an amount.
pub fn format_cpu(percent: Option<f64>) -> String {
    amount(percent).map_or_else(|| "...".to_owned(), |p| format!("{} %", one_decimal(p)))
}

/// Whole megabytes until they round to 1024, then gigabytes with one
/// decimal, both in powers of 1024 as upstream's; blank without an amount.
pub fn format_memory(bytes: Option<f64>) -> String {
    let Some(bytes) = amount(bytes) else {
        return String::new();
    };
    let mb = (bytes / MIB).round();
    if mb < 1024.0 {
        format!("{mb} MB")
    } else {
        format!("{} GB", one_decimal(bytes / GIB))
    }
}

/// `45 s`, `14 min`, `2 h 14 min` or `1 d 2 h`; blank without an amount.
pub fn format_uptime(seconds: Option<f64>) -> String {
    let Some(seconds) = amount(seconds) else {
        return String::new();
    };
    let seconds = seconds as u64;
    let (minutes, hours) = (seconds / 60, seconds / 3600);
    if seconds < 60 {
        format!("{seconds} s")
    } else if minutes < 60 {
        format!("{minutes} min")
    } else if hours < 24 {
        format!("{hours} h {} min", minutes % 60)
    } else {
        format!("{} d {} h", hours / 24, hours % 24)
    }
}

/// What the usage page shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct View {
    pub uptime: String,
    pub rows: Vec<Row>,
}

/// One row of the usage page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Row {
    pub key: String,
    pub label: String,
    pub cpu: String,
    pub memory: String,
}

impl Row {
    fn new(key: &str, label: &str, cpu: String, memory: String) -> Row {
        Row {
            key: key.to_owned(),
            label: label.to_owned(),
            cpu,
            memory,
        }
    }
}

/// The view of the app window's CPU percent and memory, `shell`, and of the
/// server's. `Total` comes only with a server that was measured.
pub fn build_view(uptime_s: f64, shell: (Option<f64>, Option<f64>), server: &Server) -> View {
    let (shell_cpu, shell_memory) = shell;
    let words = |label: &str, cpu: &str| Row::new("server", label, cpu.to_owned(), String::new());
    let measured = |key: &str, label: &str, cpu, memory| {
        Row::new(key, label, format_cpu(cpu), format_memory(memory))
    };
    let mut rows = vec![measured("window", "App window", shell_cpu, shell_memory)];
    match *server {
        Server::None => {}
        Server::NotRunning(label) => rows.push(words(label, "not running")),
        Server::Unavailable(label) => rows.push(words(label, "unavailable")),
        Server::Running { label, cpu, memory } => {
            let both = |a, b| Some(amount(a)? + amount(b)?);
            rows.push(measured("server", label, cpu, memory));
            rows.push(measured(
                "total",
                "Total",
                both(shell_cpu, cpu),
                both(shell_memory, memory),
            ));
        }
    }
    View {
        uptime: format_uptime(Some(uptime_s)),
        rows,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    const KIB: f64 = 1024.0;

    /// A process with 1 CPU second and 10 bytes.
    fn process(pid: u32, ppid: u32) -> ProcEntry {
        ProcEntry {
            pid,
            ppid,
            memory_bytes: 10.0,
            cpu_seconds: 1.0,
            started: None,
        }
    }

    /// A process that started at `started`.
    fn process_at(pid: u32, ppid: u32, started: u64) -> ProcEntry {
        ProcEntry {
            started: Some(started),
            ..process(pid, ppid)
        }
    }

    /// A reading at `at_ms` of these processes' CPU seconds.
    fn times(at_ms: f64, cpu: &[(&str, f64)]) -> Reading {
        Reading {
            at_ms,
            cpu_seconds: cpu.iter().map(|(id, s)| ((*id).to_owned(), *s)).collect(),
            cpu_percent: None,
            memory_bytes: 10.0 * MIB,
        }
    }

    /// The server's `Running` reading `reading`, as an R app's.
    fn r_server(reading: Reading) -> ServerReading {
        ServerReading::Running {
            label: "R server",
            reading,
        }
    }

    /// The CPU cell of the row `key`.
    fn cpu_of(view: &View, key: &str) -> String {
        let row = view.rows.iter().find(|row| row.key == key);
        row.unwrap_or_else(|| panic!("no {key} row in {view:?}"))
            .cpu
            .clone()
    }

    /// Each row as its key, label, CPU and memory.
    fn cells(view: &View) -> Vec<[&str; 4]> {
        view.rows
            .iter()
            .map(|r| [&*r.key, &*r.label, &*r.cpu, &*r.memory])
            .collect()
    }

    fn near(got: Option<f64>, want: f64) {
        assert!(
            got.is_some_and(|got| (got - want).abs() < 1e-9),
            "{got:?} is not {want}"
        );
    }

    /// `f22d49e:tests/js/resource-usage.test.js`, "wording".
    #[test]
    fn the_words_are_upstreams() {
        let uptime = [45.0, 840.0, 7200.0, 8040.0, 93784.0, 59.9, 86400.0];
        assert_eq!(
            uptime.map(|s| format_uptime(Some(s))),
            [
                "45 s",
                "14 min",
                "2 h 0 min",
                "2 h 14 min",
                "1 d 2 h",
                "59 s",
                "1 d 0 h"
            ]
        );
        assert_eq!(
            [None, Some(1.234), Some(38.0), Some(412.66)].map(format_cpu),
            ["...", "1.2 %", "38.0 %", "412.7 %"]
        );
        assert_eq!(
            [0.0, 310.0 * MIB, 1023.7 * MIB, 1.4 * GIB, 2048.0 * GIB]
                .map(|b| format_memory(Some(b))),
            ["0 MB", "310 MB", "1.0 GB", "1.4 GB", "2048.0 GB"]
        );
        for bad in [None, Some(f64::NAN), Some(-1.0), Some(f64::INFINITY)] {
            assert_eq!(format_cpu(bad), "...", "{bad:?}");
            assert_eq!(format_memory(bad), "", "{bad:?}");
            assert_eq!(format_uptime(bad), "", "{bad:?}");
        }
    }

    /// Each value checked with node's `toFixed(1)`.
    #[test]
    fn ties_round_as_javascript_does() {
        for (percent, want) in [
            (0.25, "0.3 %"),
            (1.25, "1.3 %"),
            (0.75, "0.8 %"),
            (0.35, "0.3 %"),
            (0.15, "0.1 %"),
            (1.45, "1.4 %"),
            (2.55, "2.5 %"),
        ] {
            assert_eq!(format_cpu(Some(percent)), want, "{percent}");
        }
        assert_eq!(format_memory(Some(1_342_177_280.0)), "1.3 GB");
        assert_eq!(format_memory(Some(1_556_925_644.8)), "1.4 GB");
    }

    #[test]
    fn cpu_percent_counts_new_and_reused_pids_in_full() {
        let percent = |prev: &[(&str, f64)], next: &[(&str, f64)]| {
            cpu_percent(Some(&times(0.0, prev)), &times(2000.0, next))
        };
        near(
            percent(&[("1", 100.0), ("2", 10.0)], &[("1", 101.5), ("2", 10.5)]),
            100.0,
        );
        near(percent(&[("1", 0.0)], &[("1", 8.0)]), 400.0);
        // A process that ended counts nothing, a new one its whole time, and
        // so does one whose time fell, whose id was used again.
        near(percent(&[("1", 50.0), ("2", 500.0)], &[("1", 51.0)]), 50.0);
        near(percent(&[("1", 50.0)], &[("1", 50.0), ("3", 0.4)]), 20.0);
        near(percent(&[("1", 50.0)], &[("1", 0.2)]), 10.0);
        // A time that is no amount counts nothing.
        let odd = [
            ("1", f64::NAN),
            ("2", -3.0),
            ("3", f64::INFINITY),
            ("4", 1.0),
        ];
        near(percent(&[("1", 5.0)], &odd), 50.0);
    }

    #[test]
    fn cpu_percent_needs_two_readings_and_a_later_clock() {
        let at = |ms: f64| times(ms, &[("1", 1.0)]);
        assert_eq!(cpu_percent(None, &at(2000.0)), None);
        assert_eq!(cpu_percent(Some(&at(2000.0)), &at(2000.0)), None);
        assert_eq!(cpu_percent(Some(&at(2000.0)), &at(1000.0)), None);
        assert_eq!(cpu_percent(Some(&at(0.0)), &at(f64::NAN)), None);
        near(cpu_percent(Some(&at(0.0)), &at(2000.0)), 0.0);
        // A percent the engine worked out needs no earlier reading.
        let ready = |percent| Reading {
            cpu_percent: Some(percent),
            ..times(1.0, &[])
        };
        assert_eq!(cpu_percent(None, &ready(38.0)), Some(38.0));
        for bad in [f64::NAN, -5.0, f64::INFINITY] {
            assert_eq!(cpu_percent(None, &ready(bad)), None, "{bad}");
        }
    }

    /// The sampler keeps the server's last reading, and starts over
    /// after a server that did not run and for another server.
    #[test]
    fn two_readings_give_a_server_cpu() {
        let mut sampler = Sampler::default();
        let mut cpu = |server| cpu_of(&sampler.view(1.0, None, server), "server");
        assert_eq!(cpu(r_server(times(0.0, &[("7", 2.0)]))), "...");
        assert_eq!(cpu(r_server(times(1000.0, &[("7", 2.5)]))), "50.0 %");

        assert_eq!(cpu(ServerReading::NotRunning("R server")), "not running");
        assert_eq!(cpu(r_server(times(2000.0, &[("7", 3.0)]))), "...");
        assert_eq!(cpu(r_server(times(3000.0, &[("7", 3.1)]))), "10.0 %");

        let podman = |at_ms, seconds| ServerReading::Running {
            label: "Container",
            reading: times(at_ms, &[("container", seconds)]),
        };
        assert_eq!(cpu(podman(4000.0, 1.0)), "...");
        assert_eq!(cpu(podman(5000.0, 1.2)), "20.0 %");
        let docker = ServerReading::Running {
            label: "Container",
            reading: Reading {
                cpu_percent: Some(12.5),
                ..times(6000.0, &[])
            },
        };
        assert_eq!(cpu(docker), "12.5 %");
    }

    #[test]
    fn two_readings_give_the_shells_cpu() {
        let mut sampler = Sampler::default();
        let mut cpu = |shell| cpu_of(&sampler.view(1.0, shell, ServerReading::None), "window");
        assert_eq!(cpu(Some(times(0.0, &[("1", 1.0)]))), "...");
        assert_eq!(cpu(Some(times(2000.0, &[("1", 1.5)]))), "25.0 %");
        // A reading that failed has no words, and starts the CPU over.
        assert_eq!(cpu(None), "...");
        assert_eq!(cpu(Some(times(4000.0, &[("1", 2.0)]))), "...");
    }

    /// `f22d49e:tests/js/resource-usage.test.js`, "containers".
    #[test]
    fn container_stats_parse_as_upstream() {
        let ready = |percent, memory_bytes| {
            Some(Reading {
                at_ms: 0.0,
                cpu_seconds: BTreeMap::new(),
                cpu_percent: Some(percent),
                memory_bytes,
            })
        };
        assert_eq!(
            parse_container_stats("12.5%;100MiB / 1GiB"),
            ready(12.5, 104_857_600.0)
        );
        assert_eq!(
            parse_container_stats("\n5,5 %;1MiB / 2MiB\r\nsecond line"),
            ready(5.5, MIB)
        );
        assert_eq!(
            parse_container_stats("0.00%;0B / 1.944GiB\n"),
            ready(0.0, 0.0)
        );
        assert_eq!(parse_container_stats("1.00%;12MiB"), ready(1.0, 12.0 * MIB));

        let podman = parse_container_stats("2500000000;1,5GB / 2GB").expect("Podman's line");
        assert_eq!(
            podman.cpu_seconds,
            BTreeMap::from([("container".to_owned(), 2.5)])
        );
        assert_eq!((podman.cpu_percent, podman.memory_bytes), (None, 1.5e9));

        for bad in [
            "0.00%;0B / 0B",
            "0;0B / 0B",
            "--",
            "--;-- / --",
            "--;12MiB / 1GiB",
            "a;b;c",
            "1.0%;1MiB / 2MiB;3",
            "",
            "\r\n",
            ";",
            "12MiB / 1GiB",
            "1.0%;--",
            "1.0%;-1MiB / 2MiB",
            "-5.0%;1MiB / 2MiB",
            "NaN%;1MiB / 2MiB",
        ] {
            assert_eq!(parse_container_stats(bad), None, "{bad:?}");
        }

        assert_eq!(
            stats_args(false, "abc"),
            [
                "stats",
                "--no-stream",
                "--format",
                "{{.CPUPerc}};{{.MemUsage}}",
                "abc"
            ]
        );
        assert_eq!(
            stats_args(true, "abc"),
            [
                "stats",
                "--no-stream",
                "--format",
                "{{.CPUNano}};{{.MemUsage}}",
                "abc"
            ]
        );
    }

    #[test]
    fn sizes_read_as_docker_and_podman_print_them() {
        for (text, want) in [
            ("0B", 0.0),
            ("512kB", 512_000.0),
            ("12.5KB", 12_500.0),
            ("12 MB", 12e6),
            ("1.2GB", 1.2e9),
            ("3.5TB", 3.5e12),
            ("512KiB", 512.0 * KIB),
            ("12,5MiB", 12.5 * MIB),
            (" 1.4GiB ", (1.4 * GIB).round()),
            ("2TiB", 2048.0 * GIB),
        ] {
            assert_eq!(parse_size(text), Some(want), "{text:?}");
        }
        for bad in [
            "--", "", "12", "MiB", "12XB", "-1MiB", "1.MiB", ".5MiB", "1.2.3MiB", "1 2MiB", "12é",
        ] {
            assert_eq!(parse_size(bad), None, "{bad:?}");
        }
    }

    /// `f22d49e:tests/js/resource-usage.test.js`, "a cut-off stat line, a
    /// parent cycle, a repeated pid" and "an older process naming a reused
    /// parent id is left out".
    #[test]
    fn tree_skips_cycles_repeats_and_older_children() {
        assert_eq!(tree(&[process(1, 2), process(2, 1)], 1), [1, 2]);
        assert_eq!(
            tree(&[process(5, 0), process(6, 5), process(6, 5)], 5),
            [5, 6]
        );
        // Id 0 is its own parent on Windows.
        assert_eq!(tree(&[process(0, 0), process(4, 0)], 0), [0, 4]);
        let table = [
            process_at(4200, 3000, 50),
            process_at(4242, 4200, 60),
            process_at(4250, 4242, 60),
            process_at(4251, 4250, 70),
            // 7777 names 4242 as its parent but started before it.
            process_at(7777, 4242, 10),
            process_at(7778, 7777, 80),
        ];
        assert_eq!(tree(&table, 4242), [4242, 4250, 4251]);
        assert!(tree(&table, 9999).is_empty());
        assert!(tree(&[], 1).is_empty());
    }

    /// The wrapper's tree without the trees of what it started, with
    /// WebKit's processes, and without the usage page's own.
    #[test]
    fn shell_pids_leave_out_started_trees_and_the_usage_page() {
        let table = [
            process(100, 1),
            process(101, 100), // a page process
            process(102, 100), // R
            process(103, 102), // R's worker
            process(104, 100), // an engine command
            process(200, 1),   // a WebKit process, launchd's child
            process(201, 1),   // the usage page's
            process(300, 1),   // another app
        ];
        let pids = |leave_out| shell_pids(&table, 100, &[102, 104, 999], &[200, 201], leave_out);
        assert_eq!(pids(Some(201)), [100, 101, 200]);
        assert_eq!(pids(None), [100, 101, 200, 201]);
        assert_eq!(pids(Some(101)), [100, 200, 201]);
        // A WebKit process that is the wrapper's child too counts once.
        assert_eq!(
            shell_pids(&table, 100, &[102, 104], &[101, 101], None),
            [100, 101]
        );
    }

    #[test]
    fn a_sum_adds_each_listed_process_once() {
        let mut table = vec![process(7, 1), process(8, 7), process(9, 1)];
        table.push(process(8, 7));
        let reading = sum(&table, &[7, 8, 4040], 5.0);
        assert_eq!(
            reading,
            Reading {
                at_ms: 5.0,
                cpu_seconds: BTreeMap::from([("7".to_owned(), 1.0), ("8".to_owned(), 1.0)]),
                cpu_percent: None,
                memory_bytes: 20.0,
            }
        );
    }

    #[test]
    fn the_cadence_waits_at_least_500_ms_and_at_most_2000() {
        assert_eq!(next_wait_ms(0, 100), 1900);
        assert_eq!(next_wait_ms(0, 1900), 500);
        assert_eq!(next_wait_ms(0, 5000), 500);
        assert_eq!(next_wait_ms(5000, 0), 2000);
    }

    #[test]
    fn views_follow_upstreams_rows() {
        let shell = (Some(1.2), Some(310.0 * MIB));
        let window = ["window", "App window", "1.2 %", "310 MB"];
        let view = |server| build_view(8040.0, shell, &server);

        let none = view(Server::None);
        assert_eq!(none.uptime, "2 h 14 min");
        assert_eq!(cells(&none), [window]);
        assert_eq!(
            cells(&view(Server::NotRunning("R server"))),
            [window, ["server", "R server", "not running", ""]]
        );
        assert_eq!(
            cells(&view(Server::Unavailable("Container"))),
            [window, ["server", "Container", "unavailable", ""]]
        );
        let running = |cpu, memory| Server::Running {
            label: "Python server",
            cpu,
            memory,
        };
        assert_eq!(
            cells(&view(running(Some(38.0), Some(1.4 * GIB)))),
            [
                window,
                ["server", "Python server", "38.0 %", "1.4 GB"],
                ["total", "Total", "39.2 %", "1.7 GB"]
            ]
        );
        // Total adds only two amounts.
        assert_eq!(
            cells(&view(running(None, Some(MIB))))[2],
            ["total", "Total", "...", "311 MB"]
        );
        assert_eq!(
            cells(&view(running(Some(1.0), Some(-5.0 * MIB))))[2],
            ["total", "Total", "2.2 %", ""]
        );
        assert_eq!(
            cells(&build_view(f64::NAN, (None, None), &Server::None)),
            [["window", "App window", "...", ""]]
        );
    }

    /// What the Resource Usage page reads, as shinyelectron's does.
    #[test]
    fn a_view_is_json_as_upstreams() {
        let view = build_view(45.0, (None, Some(0.0)), &Server::None);
        assert_eq!(
            serde_json::to_value(&view).expect("a view as JSON"),
            serde_json::json!({
                "uptime": "45 s",
                "rows": [{"key": "window", "label": "App window", "cpu": "...", "memory": "0 MB"}]
            })
        );
    }

    #[tokio::test]
    async fn a_native_server_is_read_from_the_table() {
        let target = |pid| UsageTarget::Process {
            label: "R server",
            pid,
        };
        let own = std::process::id();
        let ServerReading::Running { label, reading } = read_server(target(own)).await else {
            panic!("this process is not running");
        };
        assert_eq!(label, "R server");
        assert!(reading.memory_bytes > 0.0, "{reading:?}");
        assert!(reading.cpu_seconds.contains_key(&own.to_string()));

        // No system gives a process this id.
        assert_eq!(
            read_server(target(u32::MAX - 1)).await,
            ServerReading::NotRunning("R server")
        );
        assert_eq!(
            read_server(UsageTarget::NotServing("R server")).await,
            ServerReading::NotRunning("R server")
        );
        assert_eq!(read_server(UsageTarget::None).await, ServerReading::None);
    }

    /// A server that stopped or was replaced while it was read is not
    /// running, whatever the reading gave.
    #[tokio::test]
    async fn a_server_that_changed_meanwhile_reads_not_running() {
        let serving = UsageTarget::Process {
            label: "R server",
            pid: std::process::id(),
        };
        assert!(matches!(
            read_serving(|| serving.clone()).await,
            ServerReading::Running { .. }
        ));
        let asked = Cell::new(0);
        let stops = || {
            asked.set(asked.get() + 1);
            if asked.get() == 1 {
                serving.clone()
            } else {
                UsageTarget::NotServing("R server")
            }
        };
        assert_eq!(
            read_serving(stops).await,
            ServerReading::NotRunning("R server")
        );
        assert_eq!(
            read_serving(|| UsageTarget::None).await,
            ServerReading::None
        );
    }

    #[test]
    fn the_uptime_is_the_clocks() {
        start_clock();
        let first = uptime_s();
        std::thread::sleep(Duration::from_millis(20));
        let next = uptime_s();
        assert!(next - first >= 0.02, "{first} {next}");
        start_clock();
        assert!(uptime_s() >= next, "a second start set the clock back");
    }
}
