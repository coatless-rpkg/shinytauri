//! Reads the process table for Resource Usage: each process's
//! parent, memory, CPU time and start, from Linux's `/proc`, macOS's
//! `proc_pidinfo` or Windows' tool help snapshot. Each call blocks on the
//! system, so async code runs it on tokio's blocking pool.

use std::io;

use crate::r_install::process_running;
use crate::usage::ProcEntry;

/// macOS: how long [`webkit_pids`] waits for the main thread.
#[cfg(target_os = "macos")]
const WEBKIT_LIMIT: std::time::Duration = std::time::Duration::from_secs(2);

/// Linux's clock ticks per second in `/proc/<pid>/stat`, as upstream has
/// them (`f22d49e:inst/electron/backends/resource-usage.js:13`).
const TICKS_PER_SECOND: f64 = 100.0;

/// The parent's id, the user plus system CPU seconds and, on a whole line,
/// the start in ticks since boot, from the text of `/proc/<pid>/stat`. The
/// name may hold spaces and parentheses, so fields are counted after the
/// last `)` (`f22d49e:inst/electron/backends/resource-usage.js:88-98`).
pub fn parse_stat(text: &str) -> Option<(u32, f64, Option<u64>)> {
    let (_, rest) = text.rsplit_once(')')?;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    let ppid = fields.get(1)?.parse().ok()?;
    let user: u64 = fields.get(11)?.parse().ok()?;
    let system: u64 = fields.get(12)?.parse().ok()?;
    let started = fields.get(19).and_then(|field| field.parse().ok());
    Some((ppid, (user + system) as f64 / TICKS_PER_SECOND, started))
}

/// The resident memory in bytes, from the text of `/proc/<pid>/status`.
/// `None` without a `VmRSS` line, as for a kernel thread.
pub fn parse_vm_rss(text: &str) -> Option<f64> {
    let line = text.lines().find_map(|line| line.strip_prefix("VmRSS:"))?;
    let kib: u64 = line.trim().strip_suffix("kB")?.trim_end().parse().ok()?;
    Some(kib as f64 * 1024.0)
}

/// Every process this one may read. One that has ended meanwhile, or that
/// the system refuses, such as another user's, is left out; any other error
/// fails the reading, so that no process goes missing by accident
/// (`f22d49e:inst/electron/backends/resource-usage.js:409-417`).
pub fn read_table() -> io::Result<Vec<ProcEntry>> {
    let mut table = Vec::new();
    for read in os::read_all()? {
        match read {
            Ok(entry) => table.extend(entry),
            Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {}
            Err(err) => return Err(err),
        }
    }
    Ok(table)
}

/// The process `pid`, for one that [`read_table`] left out: `None` once it
/// has ended, or the error that keeps it from being read. On Windows its
/// `ppid` is 0, since only the snapshot names parents.
pub fn read_process(pid: u32) -> io::Result<Option<ProcEntry>> {
    // Windows still opens a process that has ended while anything holds a
    // handle to it, as the wrapper does to its children.
    if !process_running(i64::from(pid)) {
        return Ok(None);
    }
    os::read(pid)
}

/// macOS: the processes WebKit runs for `window`, its page's first, then the
/// GPU and network ones, which are not the wrapper's children. It asks
/// on the main thread and waits up to 2 s for the answer, so nothing that
/// holds a lock, and nothing on the main thread, may wait for it. No answer,
/// and a process WebKit does not name, count nothing.
#[cfg(target_os = "macos")]
pub async fn webkit_pids(window: &tauri::WebviewWindow) -> Vec<u32> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let asked = window.with_webview(move |webview| {
        // Nobody listens any more once the 2 s have passed.
        let _ = tx.send(webkit::pids(&webview));
    });
    if asked.is_err() {
        return Vec::new();
    }
    // A closure dropped unrun, as for a window that has gone, ends the wait.
    let answer = tokio::time::timeout(WEBKIT_LIMIT, rx).await;
    answer.ok().and_then(Result::ok).unwrap_or_default()
}

/// WebKit's names for its processes, which only its private headers declare.
#[cfg(target_os = "macos")]
mod webkit {
    use objc2::rc::Retained;
    use objc2::runtime::{MessageReceiver, NSObject, NSObjectProtocol, Sel};
    use objc2::sel;
    use objc2_web_kit::WKWebView;
    use tauri::webview::PlatformWebview;

    /// The page, GPU and network processes of `webview`, those it names.
    pub(super) fn pids(webview: &PlatformWebview) -> Vec<u32> {
        // SAFETY: `inner` is the window's WKWebView, alive while
        // `with_webview` runs this on the main thread.
        let Some(view) = (unsafe { Retained::retain(webview.inner().cast::<WKWebView>()) }) else {
            return Vec::new();
        };
        // SAFETY: on the main thread, as above.
        let store = unsafe { view.configuration().websiteDataStore() };
        // SAFETY: WebKit declares each of the three as a read-only `pid_t`
        // property (WKWebViewPrivate.h, WKWebsiteDataStorePrivate.h).
        let found = unsafe {
            [
                pid_of(&view, sel!(_webProcessIdentifier)),
                pid_of(&view, sel!(_gpuProcessIdentifier)),
                pid_of(&store, sel!(_networkProcessIdentifier)),
            ]
        };
        found.into_iter().flatten().collect()
    }

    /// The process id that `object`'s `property` gives; `None` when it has
    /// no such property, or gives no process.
    ///
    /// # Safety
    ///
    /// A `property` that `object` has must take no arguments and give a
    /// `pid_t`.
    pub(super) unsafe fn pid_of(object: &NSObject, property: Sel) -> Option<u32> {
        if !object.respondsToSelector(property) {
            return None;
        }
        // SAFETY: the caller's promise.
        let pid: libc::pid_t = unsafe { object.send_message(property, ()) };
        u32::try_from(pid).ok().filter(|pid| *pid > 0)
    }
}

/// What one process's reading gave: its entry, or `None` once it has ended.
type Read = io::Result<Option<ProcEntry>>;

/// The reader of a `/proc` folder, which the tests point at one of theirs.
#[cfg(any(target_os = "linux", all(test, unix)))]
mod proc_fs {
    use std::io;
    use std::path::Path;

    use super::{ProcEntry, Read, parse_stat, parse_vm_rss};

    /// The processes `proc` lists.
    pub fn list(proc: &Path) -> io::Result<Vec<u32>> {
        let mut pids = Vec::new();
        for entry in std::fs::read_dir(proc)? {
            let name = entry?.file_name();
            pids.extend(name.to_str().and_then(|name| name.parse::<u32>().ok()));
        }
        Ok(pids)
    }

    /// The process `pid`, whose `stat` and `status` are both there.
    pub fn read(proc: &Path, pid: u32) -> Read {
        let folder = proc.join(pid.to_string());
        let Some(stat) = text(&folder.join("stat"))? else {
            return Ok(None);
        };
        let Some(status) = text(&folder.join("status"))? else {
            return Ok(None);
        };
        Ok(
            parse_stat(&stat).map(|(ppid, cpu_seconds, started)| ProcEntry {
                pid,
                ppid,
                memory_bytes: parse_vm_rss(&status).unwrap_or(0.0),
                cpu_seconds,
                started,
            }),
        )
    }

    /// The text of `file`, or `None` when its process has ended, before the
    /// file was opened or while it was read. A name need not be UTF-8.
    fn text(file: &Path) -> io::Result<Option<String>> {
        match std::fs::read(file) {
            Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
            Err(err)
                if err.kind() == io::ErrorKind::NotFound
                    || err.raw_os_error() == Some(libc::ESRCH) =>
            {
                Ok(None)
            }
            Err(err) => Err(err),
        }
    }
}

#[cfg(target_os = "linux")]
mod os {
    use std::io;
    use std::path::Path;

    use super::{Read, proc_fs};

    pub fn read_all() -> io::Result<impl Iterator<Item = Read>> {
        Ok(proc_fs::list(Path::new("/proc"))?.into_iter().map(read))
    }

    pub fn read(pid: u32) -> Read {
        proc_fs::read(Path::new("/proc"), pid)
    }
}

#[cfg(target_os = "macos")]
mod os {
    use std::ffi::c_int;
    use std::io;
    use std::mem::MaybeUninit;
    use std::sync::OnceLock;

    use super::{ProcEntry, Read};

    /// Mach's `mach_timebase_info_data_t`. libc marks its own deprecated.
    #[repr(C)]
    struct Timebase {
        numer: u32,
        denom: u32,
    }

    unsafe extern "C" {
        fn mach_timebase_info(info: *mut Timebase) -> c_int;
    }

    pub fn read_all() -> io::Result<impl Iterator<Item = Read>> {
        Ok(list()?.into_iter().map(read))
    }

    /// The ids of every process.
    fn list() -> io::Result<Vec<u32>> {
        // SAFETY: with no buffer it only gives the number of processes.
        let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
        let mut room = usize::try_from(count).unwrap_or(0) + 64;
        loop {
            let mut pids = vec![0 as libc::pid_t; room];
            let bytes = c_int::try_from(size_of_val(pids.as_slice())).unwrap_or(c_int::MAX);
            // SAFETY: the buffer holds `bytes` bytes, the most it writes.
            let got = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
            let got = usize::try_from(got).unwrap_or(0);
            if got == 0 {
                return Err(io::Error::last_os_error());
            }
            if got < room {
                pids.truncate(got);
                return Ok(pids.into_iter().filter_map(|p| p.try_into().ok()).collect());
            }
            // A full buffer may have left some out.
            room *= 2;
        }
    }

    pub fn read(pid: u32) -> Read {
        // SAFETY: each struct is its flavor's.
        let bsd: Option<libc::proc_bsdinfo> = unsafe { info(pid, libc::PROC_PIDTBSDINFO) }?;
        let Some(bsd) = bsd else { return Ok(None) };
        // SAFETY: as above.
        let task: Option<libc::proc_taskinfo> = unsafe { info(pid, libc::PROC_PIDTASKINFO) }?;
        Ok(task.map(|task| {
            let ticks = task.pti_total_user + task.pti_total_system;
            ProcEntry {
                pid,
                ppid: bsd.pbi_ppid,
                memory_bytes: task.pti_resident_size as f64,
                cpu_seconds: ticks as f64 * seconds_per_tick(),
                started: Some(bsd.pbi_start_tvsec),
            }
        }))
    }

    /// `proc_pidinfo`'s answer for `pid`, or `None` once it has ended.
    ///
    /// # Safety
    ///
    /// `T` must be the plain C struct that `flavor` fills.
    unsafe fn info<T>(pid: u32, flavor: c_int) -> io::Result<Option<T>> {
        let Ok(pid) = c_int::try_from(pid) else {
            return Ok(None);
        };
        let mut info = MaybeUninit::<T>::uninit();
        let size = size_of::<T>() as c_int;
        // SAFETY: the buffer holds `size` bytes, the most it writes.
        let got = unsafe { libc::proc_pidinfo(pid, flavor, 0, info.as_mut_ptr().cast(), size) };
        if got == size {
            // SAFETY: the call has filled all of it.
            return Ok(Some(unsafe { info.assume_init() }));
        }
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ESRCH) {
            Ok(None)
        } else {
            Err(err)
        }
    }

    /// The length of the tick that task times count, which on Apple silicon
    /// is not a nanosecond.
    fn seconds_per_tick() -> f64 {
        static SECONDS: OnceLock<f64> = OnceLock::new();
        *SECONDS.get_or_init(|| {
            let mut base = Timebase { numer: 0, denom: 0 };
            // SAFETY: it fills the struct it is given.
            let failed = unsafe { mach_timebase_info(&raw mut base) } != 0;
            if failed || base.denom == 0 {
                1e-9
            } else {
                f64::from(base.numer) / f64::from(base.denom) / 1e9
            }
        })
    }
}

#[cfg(windows)]
mod os {
    use std::io;

    use windows::Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES, FILETIME, HANDLE,
    };
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::core::Owned;

    use super::{ProcEntry, Read};

    pub fn read_all() -> io::Result<impl Iterator<Item = Read>> {
        Ok(list()?
            .into_iter()
            .map(|(pid, ppid)| Ok(read(pid)?.map(|entry| ProcEntry { ppid, ..entry }))))
    }

    /// The id and the parent's id of every process.
    fn list() -> io::Result<Vec<(u32, u32)>> {
        // SAFETY: it only makes a snapshot, whose handle is closed when its
        // owner is dropped.
        let snapshot: Owned<HANDLE> = unsafe {
            let handle = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            Owned::new(handle.map_err(|err| told(&err))?)
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut listed = Vec::new();
        // SAFETY: the snapshot is open, and the entry gives its own size.
        let mut step = unsafe { Process32FirstW(*snapshot, &raw mut entry) };
        loop {
            match step {
                Ok(()) => listed.push((entry.th32ProcessID, entry.th32ParentProcessID)),
                Err(err) if err.code() == ERROR_NO_MORE_FILES.to_hresult() => return Ok(listed),
                Err(err) => return Err(told(&err)),
            }
            // SAFETY: as above.
            step = unsafe { Process32NextW(*snapshot, &raw mut entry) };
        }
    }

    pub fn read(pid: u32) -> Read {
        // SAFETY: it only opens a handle, which is closed when its owner is
        // dropped.
        let process: Owned<HANDLE> =
            match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
                // SAFETY: nothing else closes this handle.
                Ok(handle) => unsafe { Owned::new(handle) },
                // No process has this id.
                Err(err) if err.code() == ERROR_INVALID_PARAMETER.to_hresult() => return Ok(None),
                Err(err) => return Err(told(&err)),
            };
        let mut memory = PROCESS_MEMORY_COUNTERS::default();
        let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        // SAFETY: the process is open, and the struct holds `size` bytes.
        unsafe { GetProcessMemoryInfo(*process, &raw mut memory, size) }
            .map_err(|err| told(&err))?;
        let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
        // SAFETY: the process is open, and it fills the four times.
        unsafe {
            GetProcessTimes(
                *process,
                &raw mut created,
                &raw mut exited,
                &raw mut kernel,
                &raw mut user,
            )
        }
        .map_err(|err| told(&err))?;
        Ok(Some(ProcEntry {
            pid,
            ppid: 0,
            memory_bytes: memory.WorkingSetSize as f64,
            cpu_seconds: (ticks(kernel) + ticks(user)) as f64 / 1e7,
            started: Some(ticks(created)),
        }))
    }

    /// A time in units of 100 ns.
    fn ticks(time: FILETIME) -> u64 {
        u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
    }

    /// `err` with its own text and the kind [`super::read_table`] looks at,
    /// which std does not read from an `HRESULT`.
    fn told(err: &windows::core::Error) -> io::Error {
        let kind = if err.code() == ERROR_ACCESS_DENIED.to_hresult() {
            io::ErrorKind::PermissionDenied
        } else {
            io::ErrorKind::Other
        };
        io::Error::new(kind, err.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_stat_reads_a_name_with_spaces_and_parens() {
        let stat = "1234 (a (b) c) S 1 1234 1234 0 -1 4194304 52311 0 2 0 1234 56 0 0 20 0 3 0 \
                    987654 1234567890 45678";
        assert_eq!(parse_stat(stat), Some((1, 12.9, Some(987_654))));
        // Without its later fields a line still gives the parent and times.
        let short = "4250 (R worker (1)) R 4242 4242 4200 0 -1 4194560 100 0 0 0 300 20";
        assert_eq!(parse_stat(short), Some((4242, 3.2, None)));
        for bad in [
            "",
            "garbage",
            "4242 (R) S 4200 4242 4200 0 -1 4194304 52311 0 2 0 1234",
            "4242 (R) S x 4242 4200 0 -1 4194304 52311 0 2 0 1234 56",
        ] {
            assert_eq!(parse_stat(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn parse_vm_rss_reads_kilobytes() {
        let status = "Name:\tR\nVmPeak:\t 9 kB\nVmRSS:\t  1433600 kB\nThreads:\t3\n";
        assert_eq!(parse_vm_rss(status), Some(1_433_600.0 * 1024.0));
        assert_eq!(parse_vm_rss("Name:\tkthreadd\n"), None);
        assert_eq!(parse_vm_rss("VmRSS:\tmany kB\n"), None);
    }

    #[test]
    fn the_table_holds_this_process() {
        let table = read_table().expect("the process table");
        let own = std::process::id();
        let entry = table
            .iter()
            .find(|p| p.pid == own)
            .unwrap_or_else(|| panic!("{own} is not among {} processes", table.len()));
        assert!(entry.memory_bytes > 0.0, "{entry:?}");
        assert!(
            entry.cpu_seconds.is_finite() && entry.cpu_seconds >= 0.0,
            "{entry:?}"
        );
        assert!(entry.started.is_some(), "{entry:?}");
        #[cfg(unix)]
        assert_eq!(entry.ppid, std::os::unix::process::parent_id());
    }

    /// The readers scale each system's own unit: ticks, 100 ns or, on
    /// macOS, Mach's, which Apple silicon counts in 125/3 ns.
    #[cfg(unix)]
    #[test]
    fn cpu_seconds_are_seconds() {
        fn used() -> f64 {
            // SAFETY: all zeros is a valid rusage, and getrusage fills it.
            let usage = unsafe {
                let mut usage: libc::rusage = std::mem::zeroed();
                assert_eq!(libc::getrusage(libc::RUSAGE_SELF, &raw mut usage), 0);
                usage
            };
            [usage.ru_utime, usage.ru_stime]
                .map(|t| t.tv_sec as f64 + t.tv_usec as f64 / 1e6)
                .iter()
                .sum()
        }
        while used() < 0.2 {
            std::hint::black_box((0..10_000_u64).sum::<u64>());
        }
        let before = used();
        let read = read_process(std::process::id());
        let after = used();
        let cpu = read
            .expect("this process reads")
            .expect("this process runs")
            .cpu_seconds;
        assert!(
            (before - 0.05..=after + 0.05).contains(&cpu),
            "{cpu} is not between {before} and {after}"
        );
    }

    #[test]
    fn a_process_that_has_gone_reads_as_none() {
        // No system gives a process this id.
        let gone = read_process(u32::MAX - 1).expect("no error");
        assert_eq!(gone, None);
    }

    /// A private property is asked for only where it is, so a WebKit
    /// that drops one counts nothing for it.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_process_is_read_only_from_a_property_that_is_there() {
        use objc2::rc::Retained;
        use objc2::runtime::NSObject;
        use objc2::{class, msg_send, sel};

        let plain = NSObject::new();
        // SAFETY: an NSObject has no such property.
        let missing = unsafe { webkit::pid_of(&plain, sel!(_webProcessIdentifier)) };
        assert_eq!(missing, None);

        // SAFETY: `processInfo` gives the process's one NSProcessInfo, whose
        // `processIdentifier` is an `int`, as `pid_t` is.
        let own = unsafe {
            let info: Retained<NSObject> = msg_send![class!(NSProcessInfo), processInfo];
            webkit::pid_of(&info, sel!(processIdentifier))
        };
        assert_eq!(own, Some(std::process::id()));
    }

    /// `f22d49e:tests/js/resource-usage.test.js`, "Linux counts only a
    /// missing process as gone": a stand-in for `/proc`, on any Unix.
    #[cfg(unix)]
    #[test]
    fn the_proc_reader_tells_a_gone_process_from_one_it_may_not_read() {
        use std::os::unix::fs::PermissionsExt;

        let proc = tempfile::tempdir().expect("a temporary folder");
        let folder = proc.path().join("4242");
        std::fs::create_dir(&folder).expect("the process's folder");
        std::fs::write(proc.path().join("uptime"), "1 1\n").expect("another file");
        let stat = "4242 (R) S 1 4242 4200 0 -1 4194304 52311 0 2 0 1234 56 0 0 20 0 3 0 99 1 1";
        std::fs::write(folder.join("stat"), stat).expect("write stat");

        assert_eq!(proc_fs::list(proc.path()).expect("the list"), [4242]);
        // Ended between the two reads.
        assert_eq!(proc_fs::read(proc.path(), 4242).expect("no error"), None);
        assert_eq!(proc_fs::read(proc.path(), 7).expect("no error"), None);

        let status = folder.join("status");
        std::fs::write(&status, "VmRSS:\t 2 kB\n").expect("write status");
        let entry = ProcEntry {
            pid: 4242,
            ppid: 1,
            memory_bytes: 2048.0,
            cpu_seconds: 12.9,
            started: Some(99),
        };
        assert_eq!(
            proc_fs::read(proc.path(), 4242).expect("no error"),
            Some(entry)
        );

        std::fs::set_permissions(&status, std::fs::Permissions::from_mode(0o000)).expect("chmod");
        // root reads the file whatever its mode.
        if std::fs::read(&status).is_err() {
            let err = proc_fs::read(proc.path(), 4242).expect_err("a refused read");
            assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        }
    }
}
