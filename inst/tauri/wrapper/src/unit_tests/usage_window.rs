use std::cell::Cell;
use std::pin::pin;

use super::*;
use crate::urls::shell_page_url;

/// A view that nothing but its uptime tells from another.
fn view(uptime: &str) -> View {
    View {
        uptime: uptime.to_owned(),
        rows: Vec::new(),
    }
}

/// The uptimes of `readings`' views.
fn uptimes(readings: &Readings) -> Vec<&str> {
    readings.items.iter().map(|v| v.uptime.as_str()).collect()
}

/// The page gets the newest view only, at once on its first call,
/// and waits for the one after it.
#[tokio::test(start_paused = true)]
async fn usage_next_answers_the_newest_view_only() {
    let feed = Feed::default();
    for uptime in ["1 s", "2 s", "3 s"] {
        feed.publish(view(uptime));
    }
    let first = timeout(Duration::ZERO, feed.next(None)).await;
    let first = first.expect("the newest view comes at once");
    assert_eq!(uptimes(&first), ["3 s"]);

    let mut next = pin!(feed.next(Some(first.seq)));
    assert!(
        timeout(LONG_POLL / 2, &mut next).await.is_err(),
        "a view came twice"
    );
    feed.publish(view("4 s"));
    let next = timeout(Duration::ZERO, next).await;
    let next = next.expect("the fourth view ends the wait");
    assert_eq!(uptimes(&next), ["4 s"]);
    assert!(next.seq > first.seq, "{next:?} after {first:?}");
}

#[tokio::test(start_paused = true)]
async fn usage_next_waits_for_a_view() {
    let feed = Feed::default();
    let mut first = pin!(feed.next(None));
    assert!(
        timeout(LONG_POLL / 2, &mut first).await.is_err(),
        "an empty feed answered"
    );
    feed.publish(view("1 s"));
    let first = timeout(Duration::ZERO, first).await;
    assert_eq!(
        uptimes(&first.expect("the first view ends the wait")),
        ["1 s"]
    );
}

/// With nothing new the long poll answers empty, and its cursor still
/// takes the next view, whatever the page had before.
#[tokio::test(start_paused = true)]
async fn a_poll_with_nothing_new_keeps_its_place() {
    let feed = Feed::default();
    for after in [None, Some(0)] {
        let empty = feed.next(after).await;
        assert_eq!(
            empty,
            Readings {
                seq: 0,
                items: Vec::new()
            }
        );
    }
    feed.publish(view("1 s"));
    assert_eq!(uptimes(&feed.next(Some(0)).await), ["1 s"]);
    let empty = feed.next(Some(1)).await;
    assert_eq!(
        empty,
        Readings {
            seq: 1,
            items: Vec::new()
        }
    );
}

/// A window opened again starts with no view of the one before.
#[tokio::test(start_paused = true)]
async fn a_new_window_gets_no_old_view() {
    let feed = Feed::default();
    feed.publish(view("1 s"));
    feed.clear();
    let empty = feed.next(None).await;
    assert_eq!(uptimes(&empty), Vec::<&str>::new());
    feed.publish(view("9 s"));
    assert_eq!(uptimes(&feed.next(Some(empty.seq)).await), ["9 s"]);
}

/// The app ends once no window is left, so the
/// usage window goes with the main one.
#[test]
fn the_usage_window_closes_with_the_main_window() {
    assert_eq!(windows_to_close("main"), ["usage"]);
    assert!(windows_to_close("usage").is_empty());
}

#[test]
fn the_usage_window_loads_its_own_page_only() {
    debug::set_quiet_stderr(true);
    let own = shell_page_url(PAGE, cfg!(windows));
    assert!(allow_navigation(&own));
    let watch = debug::watch_log();
    for other in [
        shell_page_url(shell::LIFECYCLE_PAGE, cfg!(windows)).as_str(),
        "https://usage-page.shinytauri.invalid/usage.html",
    ] {
        let url = Url::parse(other).expect("an address");
        assert!(!allow_navigation(&url), "{other}");
        let line = format!("WARN Blocked navigation to {other}");
        assert!(watch.lines().contains(&line), "{:#?}", watch.lines());
    }
}

#[test]
fn the_lines_are_d24s() {
    assert_eq!(gone_line("crashed"), "[usage] process gone: crashed");
    assert_eq!(not_opened_line("x"), "Could not open Resource Usage: x");
    assert_eq!(not_loaded_line("x"), "Could not load Resource Usage: x");
    assert_eq!(
        unreadable_line("x"),
        "[usage] Could not read resource usage: x"
    );
}

/// Each cell of the row `key`, or `None` without that row.
fn row(readings: &Readings, key: &str) -> Option<[String; 3]> {
    let rows = readings.items.iter().flat_map(|view| &view.rows);
    rows.filter(|row| row.key == key)
        .map(|row| [&row.label, &row.cpu, &row.memory].map(String::clone))
        .next()
}

/// A reading of one process that has used `cpu_seconds`.
fn reading(cpu_seconds: f64) -> Reading {
    Reading {
        at_ms: now_ms(),
        cpu_seconds: [("1".to_owned(), cpu_seconds)].into(),
        cpu_percent: None,
        memory_bytes: 10.0 * 1024.0 * 1024.0,
    }
}

/// The readings go on, one view each, with the first view's CPU
/// unknown.
#[tokio::test(start_paused = true)]
async fn the_sampler_publishes_a_view_for_each_reading() {
    let feed = Feed::default();
    let taken = Cell::new(0.0);
    let window = || {
        taken.set(taken.get() + 1.0);
        let reading = reading(taken.get());
        async { Ok(reading) }
    };
    let target = || UsageTarget::NotServing("R server");
    let page = async {
        let first = feed.next(None).await;
        (first.clone(), feed.next(Some(first.seq)).await)
    };
    let (first, second) = tokio::select! {
        _ = take_readings(&feed, window, target) => unreachable!("the readings ended"),
        both = page => both,
    };
    let text = |cells: [&str; 3]| Some(cells.map(str::to_owned));
    assert_eq!(row(&first, "window"), text(["App window", "...", "10 MB"]));
    assert_eq!(row(&first, "server"), text(["R server", "not running", ""]));
    let second = row(&second, "window").expect("the window's row");
    assert!(second[1].ends_with(" %"), "{second:?}");
}

/// A failed reading is a WARN once per window, shows no numbers,
/// and the readings go on.
#[tokio::test(start_paused = true)]
async fn a_failed_reading_warns_once() {
    debug::set_quiet_stderr(true);
    let watch = debug::watch_log();
    let feed = Feed::default();
    let failing = || async { Err(io::Error::other("no table in this test")) };
    let page = async {
        let mut after = None;
        for _ in 0..3 {
            let next = feed.next(after).await;
            assert_eq!(
                row(&next, "window"),
                Some(["App window", "...", ""].map(str::to_owned))
            );
            after = Some(next.seq);
        }
    };
    tokio::select! {
        _ = take_readings(&feed, failing, || UsageTarget::None) => unreachable!("the readings ended"),
        () = page => {}
    }
    let lines = watch.lines();
    let warned = lines
        .iter()
        .filter(|line| line.contains("no table in this test"))
        .collect::<Vec<_>>();
    assert_eq!(
        warned,
        ["WARN [usage] Could not read resource usage: no table in this test"]
    );
}

/// The wrapper itself is in the App window row, and a process
/// counted as the main window's is added to its tree.
#[test]
fn the_app_window_row_counts_the_wrapper() {
    let own = std::process::id().to_string();
    let reading = read_app_window(&[], None).expect("a reading");
    assert!(reading.cpu_seconds.contains_key(&own), "{reading:?}");
    assert!(reading.memory_bytes > 0.0, "{reading:?}");

    let left_out = read_app_window(&[], Some(std::process::id())).expect("a reading");
    assert!(!left_out.cpu_seconds.contains_key(&own), "{left_out:?}");
}

/// The usage page's own process, unless the main page
/// runs in it too.
#[test]
fn only_a_page_process_of_its_own_is_left_out() {
    assert_eq!(own_page_process(&[10, 20, 30], &[11, 20, 30]), Some(11));
    assert_eq!(own_page_process(&[10, 20, 30], &[10, 20, 30]), None);
    assert_eq!(own_page_process(&[10, 20, 30], &[]), None);
}
