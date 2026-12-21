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
#[path = "unit_tests/usage.rs"]
mod tests;
