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
        [0.0, 310.0 * MIB, 1023.7 * MIB, 1.4 * GIB, 2048.0 * GIB].map(|b| format_memory(Some(b))),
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
