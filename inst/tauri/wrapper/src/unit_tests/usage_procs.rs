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
