//! The suite controller, run against the
//! fake `Rscript` and the fake engine through injected discoveries and a
//! shell that records what it shows.
//!
//! Each test holds `ONE_AT_A_TIME` and runs under a 30 s limit, so a lock
//! held across a shell call fails the test rather than hanging it.

mod common;

use std::fs::{self, OpenOptions};
use std::future::Future;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde_json::{Value, json};
use shinytauri_wrapper::backend::UsageTarget;
use shinytauri_wrapper::container::app_fingerprint;
use shinytauri_wrapper::crash::{show_crash_screen, window_crashed};
use shinytauri_wrapper::debug::{LogWatch, set_quiet_stderr, watch_log};
use shinytauri_wrapper::instance::InstanceTag;
use shinytauri_wrapper::menus::{self, MenuAction, ids};
#[cfg(unix)]
use shinytauri_wrapper::process::{ChildSpec, kill_registered_groups, start_group};
use shinytauri_wrapper::prompt::{Delivery, LifecycleAction, Presets, PromptKind, Source};
use shinytauri_wrapper::quit::{QuitParts, run_quit};
use shinytauri_wrapper::session::Session;
use shinytauri_wrapper::shell::{LAUNCHER_PAGE, LIFECYCLE_PAGE};
use shinytauri_wrapper::status::{Phase, Status, StatusLog};
#[cfg(unix)]
use shinytauri_wrapper::suite::not_stopped_line;
use shinytauri_wrapper::suite::{
    LAUNCHER_AGAIN, Page, Sender, Suite, SuiteShell, not_from_launcher_line, superseded_line,
    unknown_app_line,
};
use shinytauri_wrapper::updates::start_again;
use shinytauri_wrapper::urls::{NavPolicy, shell_page_url};
use tokio::net::TcpStream;
use tokio::runtime::Handle;
use tokio::sync::Notify;
use tokio::time::{sleep, timeout};

use common::backend::{Exits, ONE_AT_A_TIME, detail, statuses, wait_for_status, with_phase};
use common::engine::FakeEngine;
use common::suite::{
    RecordingShell, Run, Shown, SuiteFixture, TestWindow, app_url, container_app, finish,
    http_status, native_app, select, shinylive_app, wait_for_run_lines, wait_for_shown,
};
use common::{Release, log_lines, pid_alive, same_folder, wait_until};

/// How long a test may take in all.
const TEST_LIMIT: Duration = Duration::from_secs(30);

/// How long a test waits for one thing to happen.
const LIMIT: Duration = Duration::from_secs(20);

/// How long a test waits to see that something does not happen.
const SETTLE: Duration = Duration::from_millis(300);

/// Runs `test` alone among this binary's tests, failing it after
/// [`TEST_LIMIT`].
async fn one_at_a_time(test: impl Future<Output = ()>) {
    let _serial = ONE_AT_A_TIME.lock().await;
    timeout(TEST_LIMIT, test)
        .await
        .expect("the test ends within its limit");
}

fn back() -> LifecycleAction {
    LifecycleAction::BackToLauncher
}

/// The app URLs in `shown`.
fn apps(shown: &[Shown]) -> Vec<url::Url> {
    shown
        .iter()
        .filter_map(|shown| match shown {
            Shown::App(url) => Some(url.clone()),
            Shown::Page(_) | Shown::Startup(_) => None,
        })
        .collect()
}

/// The app ids of the startup pages in `shown`, in order.
fn startups(shown: &[Shown]) -> Vec<String> {
    shown
        .iter()
        .filter_map(|shown| match shown {
            Shown::Startup(id) => Some(id.clone()),
            Shown::Page(_) | Shown::App(_) => None,
        })
        .collect()
}

/// Waits until `shell` has shown `n` app URLs, and gives the last.
async fn nth_app(shell: &RecordingShell, n: usize) -> url::Url {
    assert!(
        wait_until(|| apps(&shell.shown()).len() >= n, LIMIT).await,
        "no app #{n}: {:?}",
        shell.shown()
    );
    apps(&shell.shown())[n - 1].clone()
}

/// Waits until the last thing `shell` has shown is the launcher.
async fn back_at_the_launcher(shell: &RecordingShell) {
    assert!(
        wait_until(
            || shell.shown().last() == Some(&Shown::Page(LAUNCHER_PAGE)),
            LIMIT
        )
        .await,
        "the launcher is not shown: {:?}",
        shell.shown()
    );
}

/// The `run` line of the app `id`, waiting for it if need be.
async fn run_of(fixture: &SuiteFixture, id: &str) -> Run {
    assert!(
        wait_until(
            || fixture.runs().iter().any(|run| run.app_id() == id),
            LIMIT
        )
        .await,
        "{id} never started: {:?}",
        fixture.runs()
    );
    fixture
        .runs()
        .into_iter()
        .find(|run| run.app_id() == id)
        .expect("the run")
}

/// How many statuses in the shared log have this message.
async fn count_said(fixture: &SuiteFixture, message: &str) -> usize {
    statuses(&fixture.log)
        .await
        .iter()
        .filter(|status| status.message.as_deref() == Some(message))
        .count()
}

/// The phases in the shared log.
async fn phases(fixture: &SuiteFixture) -> Vec<Phase> {
    statuses(&fixture.log)
        .await
        .iter()
        .map(|status| status.phase)
        .collect()
}

fn is_error(status: &Status) -> bool {
    status.phase == Phase::Error
}

/// No backend and no shinylive server start before a pick.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_starts_before_a_pick() {
    one_at_a_time(async {
        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let (suite, shell) = fx.attached();
        sleep(SETTLE).await;
        assert!(shell.shown().is_empty(), "{:?}", shell.shown());
        assert!(fx.runs().is_empty(), "{:?}", fx.runs());
        assert_eq!(suite.current(), None);
    })
    .await;
}

/// A native pick marks the log, shows the lifecycle page, sets the app
/// origin, then loads the app.
#[tokio::test(flavor = "multi_thread")]
async fn a_native_pick_shows_the_lifecycle_page_then_the_app() {
    one_at_a_time(async {
        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let (suite, shell) = fx.attached();
        suite.act(select("dash"), Sender::Launcher);
        suite.sw_cleared();

        let shown = wait_for_shown(&shell, 2, LIMIT).await;
        let port = fx.config.server_port;
        assert_eq!(
            shown,
            [Shown::Startup("dash".into()), Shown::App(app_url(port, ""))]
        );
        assert_eq!(shell.origins_at_load(), [Some(fx.origin())]);
        assert!(phases(&fx).await.contains(&Phase::ServerReady));
        assert_eq!(suite.current().as_deref(), Some("dash"));
        // The tray's tooltip names the app, not its id.
        assert_eq!(suite.current_name().as_deref(), Some("DASH"));
        finish(&suite, &fx).await;
    })
    .await;
}

/// The run's first app navigation waits for the service-worker
/// clear.
#[tokio::test(flavor = "multi_thread")]
async fn the_first_app_waits_for_the_service_worker_clear() {
    one_at_a_time(async {
        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let (suite, shell) = fx.attached();
        let began = Instant::now();
        suite.act(select("dash"), Sender::Launcher);
        assert!(
            wait_for_status(&fx.log, LIMIT, |s| s.phase == Phase::ServerReady).await,
            "{:#?}",
            statuses(&fx.log).await
        );
        sleep(Duration::from_secs(1).saturating_sub(began.elapsed())).await;
        assert_eq!(shell.shown(), [Shown::Startup("dash".into())]);

        suite.sw_cleared();
        let url = nth_app(&shell, 1).await;
        assert_eq!(url, app_url(fx.config.server_port, ""));
        finish(&suite, &fx).await;
    })
    .await;
}

/// The shared server starts at the first shinylive pick and serves
/// the next one at once.
#[tokio::test(flavor = "multi_thread")]
async fn a_shinylive_pick_starts_the_shared_server_once() {
    one_at_a_time(async {
        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let (suite, shell) = fx.attached();
        suite.sw_cleared();

        suite.act(select("a"), Sender::Launcher);
        let first = nth_app(&shell, 1).await;
        suite.act(back(), Sender::Menu);
        back_at_the_launcher(&shell).await;
        suite.act(select("a"), Sender::Launcher);
        nth_app(&shell, 2).await;

        let port = first.port().expect("a port");
        assert_eq!(first, app_url(port, "a/"));
        assert_eq!(
            shell.shown(),
            [
                Shown::Startup("a".into()),
                Shown::App(app_url(port, "a/")),
                Shown::Page(LAUNCHER_PAGE),
                Shown::App(app_url(port, "a/")),
            ]
        );
        assert_eq!(count_said(&fx, "Starting server...").await, 1);
        assert_eq!(count_said(&fx, "Server ready").await, 1);
        finish(&suite, &fx).await;
    })
    .await;
}

/// After Back, the next pick opens the startup page with its
/// own id, here the first shinylive pick, which starts the shared server;
/// the launcher carries no id, and the bare startup page never shows.
#[tokio::test(flavor = "multi_thread")]
async fn a_pick_after_back_opens_the_startup_page_for_its_own_id() {
    one_at_a_time(async {
        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let (suite, shell) = fx.attached();
        suite.sw_cleared();

        suite.act(select("dash"), Sender::Launcher);
        nth_app(&shell, 1).await;
        suite.act(back(), Sender::Menu);
        back_at_the_launcher(&shell).await;
        suite.act(select("a"), Sender::Launcher);
        nth_app(&shell, 2).await;

        let shown = shell.shown();
        assert_eq!(startups(&shown), ["dash", "a"]);
        assert!(shown.contains(&Shown::Page(LAUNCHER_PAGE)), "{shown:?}");
        assert!(!shown.contains(&Shown::Page(LIFECYCLE_PAGE)), "{shown:?}");
        finish(&suite, &fx).await;
    })
    .await;
}

/// After Back, a shinylive pick whose
/// `index.html` is missing shows the startup page with its own id, though
/// the shared server already runs and so shows no startup page of its own.
#[tokio::test(flavor = "multi_thread")]
async fn a_pick_after_back_shows_its_own_startup_page_when_its_index_is_missing() {
    one_at_a_time(async {
        set_quiet_stderr(true);
        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let (suite, shell) = fx.attached();
        suite.sw_cleared();

        suite.act(select("a"), Sender::Launcher);
        nth_app(&shell, 1).await;
        suite.act(back(), Sender::Menu);
        back_at_the_launcher(&shell).await;
        suite.act(select("b"), Sender::Launcher);
        assert!(
            wait_for_status(&fx.log, LIMIT, is_error).await,
            "{:#?}",
            statuses(&fx.log).await
        );

        assert_eq!(startups(&shell.shown()), ["a", "b"]);
        finish(&suite, &fx).await;
    })
    .await;
}

/// Back never stops the shared server.
#[tokio::test(flavor = "multi_thread")]
async fn back_keeps_the_shared_server() {
    one_at_a_time(async {
        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        suite.act(select("a"), Sender::Launcher);
        let port = nth_app(&shell, 1).await.port().expect("a port");

        suite.act(back(), Sender::Menu);
        back_at_the_launcher(&shell).await;
        assert_eq!(http_status(port, "/a/").await, Some(200));
        assert_eq!(fx.nav.lock().unwrap().app_origin(), None);
        finish(&suite, &fx).await;
    })
    .await;
}

/// Resource Usage has a server row only for a pick with a server of
/// its own: none at the launcher, before a pick or after Back, and none for
/// a shinylive pick, whose shared server runs inside the wrapper.
#[tokio::test(flavor = "multi_thread")]
async fn the_launcher_has_no_server_row() {
    one_at_a_time(async {
        set_quiet_stderr(true);
        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        assert_eq!(suite.usage_target(), UsageTarget::None);

        suite.act(select("dash"), Sender::Launcher);
        nth_app(&shell, 1).await;
        let pid = run_of(&fx, "dash").await.pid;
        let serving = UsageTarget::Process {
            label: "R server",
            pid,
        };
        assert_eq!(suite.usage_target(), serving);
        suite.act(back(), Sender::Menu);
        back_at_the_launcher(&shell).await;
        assert_eq!(suite.usage_target(), UsageTarget::None);

        suite.act(select("a"), Sender::Launcher);
        nth_app(&shell, 2).await;
        assert_eq!(suite.usage_target(), UsageTarget::None);
        finish(&suite, &fx).await;
    })
    .await;
}

/// A page that loads itself again just as Back leaves it, as shinylive does
/// once its service worker is ready, cancels the launcher's load: the refused
/// load brings the launcher back, once per Back, and not once the launcher
/// has loaded or while an app is picked.
#[tokio::test(flavor = "multi_thread")]
async fn a_load_refused_after_back_loads_the_launcher_again() {
    one_at_a_time(async {
        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let (suite, shell) = fx.attached();
        let launchers = || {
            let shown = shell.shown();
            shown
                .iter()
                .filter(|shown| **shown == Shown::Page(LAUNCHER_PAGE))
                .count()
        };
        let settled = || tokio::time::sleep(Duration::from_millis(200));
        suite.sw_cleared();
        suite.page_finished(Page::Launcher);
        suite.act(select("a"), Sender::Launcher);
        nth_app(&shell, 1).await;
        suite.page_finished(Page::App);
        suite.app_load_refused();
        settled().await;
        assert_eq!(launchers(), 0, "{:?}", shell.shown());

        suite.act(back(), Sender::Menu);
        back_at_the_launcher(&shell).await;
        suite.app_load_refused();
        suite.app_load_refused();
        settled().await;
        assert_eq!(launchers(), 2, "{:?}", shell.shown());
        assert!(fx.lines().contains(&format!("INFO {LAUNCHER_AGAIN}")));

        suite.page_finished(Page::Launcher);
        suite.app_load_refused();
        settled().await;
        assert_eq!(launchers(), 2, "{:?}", shell.shown());
        finish(&suite, &fx).await;
    })
    .await;
}

/// A pick whose `index.html` is missing ends on the static server's own
/// text, in the status's message and its `detail.error`.
#[tokio::test(flavor = "multi_thread")]
async fn a_missing_index_reports_the_static_servers_text() {
    one_at_a_time(async {
        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        suite.act(select("b"), Sender::Launcher);

        assert!(
            wait_for_status(&fx.log, LIMIT, is_error).await,
            "{:#?}",
            statuses(&fx.log).await
        );
        let text = format!(
            "Could not find index.html in {}",
            fx.site().join("b").display()
        );
        let all = statuses(&fx.log).await;
        let error = all.iter().find(|s| is_error(s)).expect("an error");
        assert_eq!(error.message.as_deref(), Some(text.as_str()));
        assert_eq!(detail(error)["error"], json!(text));
        sleep(SETTLE).await;
        assert_eq!(shell.shown(), [Shown::Startup("b".into())]);
        finish(&suite, &fx).await;
    })
    .await;
}

/// An id the manifest does not have, or none, warns, changes nothing
/// and loads the launcher again.
#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_id_reloads_the_launcher() {
    one_at_a_time(async {
        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        suite.act(select("nope"), Sender::Launcher);
        wait_for_shown(&shell, 1, LIMIT).await;
        suite.act(
            LifecycleAction::SelectApp { app_id: None },
            Sender::Launcher,
        );

        let shown = wait_for_shown(&shell, 2, LIMIT).await;
        sleep(SETTLE).await;
        assert_eq!(
            shown,
            [Shown::Page(LAUNCHER_PAGE), Shown::Page(LAUNCHER_PAGE)]
        );
        assert_eq!(shell.shown(), shown);
        let lines = fx.lines();
        for line in [
            format!("WARN {}", unknown_app_line(Some("nope"))),
            format!("WARN {}", unknown_app_line(None)),
        ] {
            assert!(lines.contains(&line), "{line} not in {lines:?}");
        }
        assert!(fx.runs().is_empty(), "{:?}", fx.runs());
        assert!(statuses(&fx.log).await.is_empty());
        assert_eq!(suite.current(), None);
    })
    .await;
}

/// Only the launcher picks.
#[tokio::test(flavor = "multi_thread")]
async fn a_pick_from_another_page_is_ignored() {
    one_at_a_time(async {
        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        suite.act(select("dash"), Sender::OtherPage);

        sleep(SETTLE).await;
        assert_eq!(fx.lines(), [format!("WARN {}", not_from_launcher_line())]);
        assert!(shell.shown().is_empty(), "{:?}", shell.shown());
        assert!(fx.runs().is_empty(), "{:?}", fx.runs());
        assert_eq!(suite.current(), None);
    })
    .await;
}

/// A second pick taken before the launcher has gone stops the
/// first pick's R, with a log no page reads.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_pick_stops_the_first() {
    one_at_a_time(async {
        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let (suite, shell) = fx.attached();
        suite.act(select("dash"), Sender::Launcher);
        let dash = wait_for_run_lines(&fx, 1, LIMIT).await.remove(0);
        suite.act(select("native2"), Sender::Launcher);
        // Cleared only after the second pick: a dash start that is already
        // ready waits for the clear, then finds its turn gone, however slow
        // the poll above was.
        suite.sw_cleared();

        let url = nth_app(&shell, 1).await;
        let native2 = run_of(&fx, "native2").await;
        assert!(
            wait_until(|| !pid_alive(dash.pid), LIMIT).await,
            "dash still runs"
        );
        assert_eq!(url, app_url(native2.port, ""));
        sleep(SETTLE).await;
        assert_eq!(apps(&shell.shown()), [url]);
        let phases = phases(&fx).await;
        assert!(!phases.contains(&Phase::StoppingServer), "{phases:?}");
        assert!(!phases.contains(&Phase::AppExit), "{phases:?}");
        assert_eq!(suite.current().as_deref(), Some("native2"));
        finish(&suite, &fx).await;
    })
    .await;
}

/// Back during a start shows the launcher; the start never
/// navigates, its R ends, and no stop status reaches the shared log.
#[tokio::test(flavor = "multi_thread")]
async fn back_during_a_start_leaves_no_late_navigation() {
    one_at_a_time(async {
        let fx = SuiteFixture::new(json!({"mode": "hang"}));
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        suite.act(select("dash"), Sender::Launcher);
        let dash = wait_for_run_lines(&fx, 1, LIMIT).await.remove(0);
        suite.act(back(), Sender::Menu);

        back_at_the_launcher(&shell).await;
        assert!(
            wait_until(|| !pid_alive(dash.pid), LIMIT).await,
            "dash still runs"
        );
        sleep(SETTLE).await;
        assert_eq!(
            shell.shown(),
            [Shown::Startup("dash".into()), Shown::Page(LAUNCHER_PAGE)]
        );
        assert_eq!(fx.nav.lock().unwrap().app_origin(), None);
        let phases = phases(&fx).await;
        assert!(!phases.contains(&Phase::StoppingServer), "{phases:?}");
        assert!(!phases.contains(&Phase::AppExit), "{phases:?}");
        assert_eq!(suite.current(), None);
        finish(&suite, &fx).await;
    })
    .await;
}

/// The stop Back starts pushes to a log the window has
/// left, so its statuses write no file line, as upstream drops them with
/// the backend's listeners; their debug lines stay.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_after_back_writes_no_lifecycle_lines() {
    one_at_a_time(async {
        set_quiet_stderr(true);
        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let watch = watch_log();
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        suite.act(select("dash"), Sender::Launcher);
        nth_app(&shell, 1).await;
        let dash = run_of(&fx, "dash").await;
        suite.act(back(), Sender::Menu);
        back_at_the_launcher(&shell).await;
        // The exit waits for every listed stop, so Back's stop has ended
        // and left the list once it returns.
        suite.stop_all(LIMIT).await;
        assert!(!pid_alive(dash.pid), "dash still runs");

        let stopping = "[lifecycle] stopping_server: ";
        let lines = watch.lines();
        let debug_line = format!("DEBUG {stopping}Stopping R server...");
        assert!(lines.contains(&debug_line), "{lines:#?}");
        assert!(
            !lines
                .iter()
                .any(|line| line.starts_with("INFO ") && line.contains(stopping)),
            "{lines:#?}"
        );
        assert!(
            !fx.lines().iter().any(|line| line.contains(stopping)),
            "{:?}",
            fx.lines()
        );
        finish(&suite, &fx).await;
    })
    .await;
}

/// Back that lands while the app loads leaves no app origin, and the
/// controller holds no lock across the shell call.
#[tokio::test(flavor = "multi_thread")]
async fn back_between_ready_and_navigation_leaves_no_origin() {
    one_at_a_time(async {
        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let suite = fx.suite();
        let weak = Arc::downgrade(&suite);
        let shell = Arc::new(RecordingShell::new(Arc::clone(&fx.nav)).on_load(move |_| {
            if let Some(suite) = weak.upgrade() {
                suite.act(LifecycleAction::BackToLauncher, Sender::Menu);
                suite.page_finished(Page::App);
            }
        }));
        suite.attach(shell.clone());
        suite.sw_cleared();
        suite.act(select("dash"), Sender::Launcher);

        nth_app(&shell, 1).await;
        back_at_the_launcher(&shell).await;
        assert_eq!(shell.origins_at_load(), [Some(fx.origin())]);
        assert_eq!(fx.nav.lock().unwrap().app_origin(), None);
        assert_eq!(suite.current(), None);
        assert_eq!(suite.current_name(), None);
        finish(&suite, &fx).await;
    })
    .await;
}

/// A start that fails without pushing a status ends on `error`
/// at once, without waiting for the service-worker clear.
#[tokio::test(flavor = "multi_thread")]
async fn a_start_that_fails_unreported_ends_on_an_error() {
    one_at_a_time(async {
        let mut fx = SuiteFixture::with_apps(
            &["resources"],
            vec![native_app("dash", "bundled")],
            json!({"mode": "serve"}),
        );
        let bundled = fx.bundled_r(json!({"mode": "serve"}));
        let home = fx.tmp().join("home-is-a-file");
        std::fs::write(&home, "").expect("a file where the home should be");
        fx.home = home;
        let (suite, shell) = fx.attached();
        suite.act(select("dash"), Sender::Launcher);

        assert!(
            wait_for_status(&fx.log, LIMIT, is_error).await,
            "{:#?}",
            statuses(&fx.log).await
        );
        let all = statuses(&fx.log).await;
        let error = all.iter().find(|s| is_error(s)).expect("an error");
        let message = error.message.as_deref().unwrap_or_default();
        assert!(message.starts_with("Could not create "), "{message}");
        sleep(SETTLE).await;
        assert_eq!(shell.shown(), [Shown::Startup("dash".into())]);
        let bundled_log = common::log_lines(bundled.parent().expect("the fake's folder"));
        assert!(bundled_log.is_empty(), "the bundled R ran: {bundled_log:?}");
        finish(&suite, &fx).await;
    })
    .await;
}

/// A pick whose R exits before ready writes upstream's
/// ERROR with the pushed `error`'s message; a pick that
/// starts writes no `Server ready on port` line; and the
/// shared shinylive server's statuses are written under `[shinylive]`, its start and its stop at the exit alike. A missing site
/// folder does not fail the shared server's start, here or upstream
/// (express serves it), so `Shinylive server start failed` is pinned by
/// the unit test `a_failed_shared_server_start_is_written`.
#[tokio::test(flavor = "multi_thread")]
async fn suite_start_lines_are_upstreams() {
    one_at_a_time(async {
        set_quiet_stderr(true);
        let fx = SuiteFixture::new(json!({"mode": "exit0"}));
        let (suite, _shell) = fx.attached();
        suite.sw_cleared();
        suite.act(select("dash"), Sender::Launcher);
        let failed = "ERROR Backend start failed: ";
        assert!(
            wait_until(
                || fx.lines().iter().any(|line| line.starts_with(failed)),
                LIMIT
            )
            .await,
            "{:?}",
            fx.lines()
        );
        let all = statuses(&fx.log).await;
        let error = all.iter().find(|s| is_error(s)).expect("an error");
        let message = error.message.as_deref().expect("a message");
        assert_eq!(message, "R exited before the Shiny server was ready.");
        assert_eq!(fx.lines(), [format!("{failed}{message}")]);
        finish(&suite, &fx).await;

        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let watch = watch_log();
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        suite.act(select("dash"), Sender::Launcher);
        nth_app(&shell, 1).await;
        suite.act(back(), Sender::Menu);
        back_at_the_launcher(&shell).await;
        suite.act(select("a"), Sender::Launcher);
        nth_app(&shell, 2).await;
        suite.stop_all(LIMIT).await;
        let ready = format!("Server ready on port {}", fx.config.server_port);
        let lines = watch.lines();
        assert!(
            !lines.iter().any(|line| line.contains(&ready)),
            "{lines:#?}"
        );
        assert!(fx.lines().is_empty(), "{:?}", fx.lines());
        for line in [
            "INFO [shinylive] starting_server: Starting server...",
            "INFO [shinylive] server_ready: Server ready",
            "INFO [shinylive] stopping_server: Stopping server...",
            "INFO [shinylive] app_exit: ",
        ] {
            assert!(lines.iter().any(|seen| seen == line), "{line}: {lines:#?}");
        }
        finish(&suite, &fx).await;
    })
    .await;
}

/// Polls `fake-r.log` every 10 ms until it holds a `run` line for `id`
/// past the first `skip` ones for it, asking `outgoing` after each read
/// whether the outgoing app's server is still there. Gives whether it was
/// there when that line was first seen, and whether an earlier poll saw it
/// there with no such line.
async fn poll_until_started(
    fixture: &SuiteFixture,
    id: &str,
    skip: usize,
    outgoing: impl Fn() -> bool,
) -> (Run, bool, bool) {
    let deadline = Instant::now() + LIMIT;
    let mut there_before = false;
    loop {
        let runs: Vec<Run> = fixture
            .runs()
            .into_iter()
            .filter(|run| run.app_id() == id)
            .collect();
        let there = outgoing();
        if let Some(run) = runs.into_iter().nth(skip) {
            return (run, there, there_before);
        }
        there_before |= there;
        assert!(Instant::now() < deadline, "{id} never started again");
        sleep(Duration::from_millis(10)).await;
    }
}

/// Back shows the launcher at once, and the next native start waits
/// for the outgoing R to end.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_native_start_waits_for_the_outgoing_stop() {
    one_at_a_time(async {
        let mut fx = SuiteFixture::new(json!({"mode": "ignore-term"}));
        fx.config.shutdown_timeout = 2000;
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        suite.act(select("dash"), Sender::Launcher);
        nth_app(&shell, 1).await;
        let dash = run_of(&fx, "dash").await;

        suite.act(back(), Sender::Menu);
        back_at_the_launcher(&shell).await;
        assert!(pid_alive(dash.pid), "dash ended before the launcher showed");
        suite.act(select("native2"), Sender::Launcher);

        let (native2, dash_alive, dash_was_alive) =
            poll_until_started(&fx, "native2", 0, || pid_alive(dash.pid)).await;
        assert!(!dash_alive, "native2 started while dash ran");
        assert!(dash_was_alive, "no poll saw dash run on");
        assert_eq!(native2.port, fx.config.server_port);
        nth_app(&shell, 2).await;
        finish(&suite, &fx).await;
    })
    .await;
}

/// A stop that outlasts `shutdown_timeout` warns, and the next app
/// starts anyway.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_past_the_limit_warns_and_starts_anyway() {
    one_at_a_time(async {
        let mut fx = SuiteFixture::new(json!({"mode": "ignore-term", "lifetime_ms": 5000}));
        fx.config.shutdown_timeout = 300;
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        suite.act(select("dash"), Sender::Launcher);
        nth_app(&shell, 1).await;
        suite.act(back(), Sender::Menu);
        back_at_the_launcher(&shell).await;
        suite.act(select("native2"), Sender::Launcher);

        run_of(&fx, "native2").await;
        let warning = format!("WARN {}", not_stopped_line(300, "native2"));
        assert!(fx.lines().contains(&warning), "{:?}", fx.lines());
        finish(&suite, &fx).await;
    })
    .await;
}

/// A pick that a later pick superseded while it waited
/// for the stops says nothing when its wait runs out; the later pick, which
/// holds its turn, still warns.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_superseded_pick_says_nothing_about_earlier_stops() {
    one_at_a_time(async {
        set_quiet_stderr(true);
        let apps = ["a", "b", "c"].map(|id| native_app(id, "system")).to_vec();
        let mut fx = SuiteFixture::with_apps(&["resources"], apps, json!({"mode": "ignore-term"}));
        fx.config.shutdown_timeout = 300;
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        suite.act(select("a"), Sender::Launcher);
        nth_app(&shell, 1).await;
        // `a`'s R ignores SIGTERM, so its stop takes the 500 ms grace, past
        // the 300 ms that `b` and `c` wait.
        suite.act(back(), Sender::Menu);
        back_at_the_launcher(&shell).await;

        suite.act(select("b"), Sender::Launcher);
        let picked_b = Instant::now();
        assert!(
            wait_until(|| startups(&shell.shown()).contains(&"b".to_owned()), LIMIT).await,
            "{:?}",
            shell.shown()
        );
        suite.act(select("c"), Sender::Launcher);
        let gap = picked_b.elapsed();
        assert!(gap < Duration::from_millis(300), "c came {gap:?} after b");

        let url = nth_app(&shell, 2).await;
        assert_eq!(url.port(), Some(run_of(&fx, "c").await.port));
        let lines = fx.lines();
        let for_c = format!("WARN {}", not_stopped_line(300, "c"));
        assert!(lines.contains(&for_c), "{lines:?}");
        assert!(
            !lines.iter().any(|line| {
                line.contains("The previous app has not stopped after")
                    && line.ends_with("starting b anyway")
            }),
            "{lines:?}"
        );
        finish(&suite, &fx).await;
    })
    .await;
}

/// A shinylive pick does not wait for a stop.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_shinylive_pick_does_not_wait_for_a_stop() {
    one_at_a_time(async {
        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        suite.act(select("a"), Sender::Launcher);
        let first = nth_app(&shell, 1).await;
        suite.act(back(), Sender::Menu);
        back_at_the_launcher(&shell).await;

        fx.set_fake(json!({"mode": "ignore-term"}));
        suite.act(select("dash"), Sender::Launcher);
        nth_app(&shell, 2).await;
        let dash = run_of(&fx, "dash").await;
        suite.act(back(), Sender::Menu);
        back_at_the_launcher(&shell).await;
        suite.act(select("a"), Sender::Launcher);

        let again = nth_app(&shell, 3).await;
        assert!(pid_alive(dash.pid), "the shinylive pick waited for dash");
        assert_eq!(again, first);
        let lines = fx.lines();
        assert!(
            !lines.iter().any(|line| line.contains("has not stopped")),
            "{lines:?}"
        );
        finish(&suite, &fx).await;
    })
    .await;
}

/// A native pick never stops the shared server.
#[tokio::test(flavor = "multi_thread")]
async fn a_native_pick_keeps_the_shared_server() {
    one_at_a_time(async {
        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        suite.act(select("a"), Sender::Launcher);
        let first = nth_app(&shell, 1).await;
        let port = first.port().expect("a port");
        assert_eq!(http_status(port, "/a/").await, Some(200));
        assert_eq!(count_said(&fx, "Starting server...").await, 1);

        suite.act(back(), Sender::Menu);
        back_at_the_launcher(&shell).await;
        assert_eq!(http_status(port, "/a/").await, Some(200));
        suite.act(select("dash"), Sender::Launcher);
        nth_app(&shell, 2).await;
        assert_eq!(http_status(port, "/a/").await, Some(200));
        suite.act(back(), Sender::Menu);
        back_at_the_launcher(&shell).await;
        assert_eq!(http_status(port, "/a/").await, Some(200));
        suite.act(select("a"), Sender::Launcher);

        let again = nth_app(&shell, 3).await;
        assert_eq!(again, first);
        assert_eq!(http_status(port, "/a/").await, Some(200));
        // The dash pick marked the log; no server start came after it.
        assert_eq!(count_said(&fx, "Starting server...").await, 0);
        finish(&suite, &fx).await;
    })
    .await;
}

/// `Cmd+L` held down. One stop for the one backend, and
/// the launcher once more after each Back.
#[tokio::test(flavor = "multi_thread")]
async fn back_held_down_stops_once() {
    one_at_a_time(async {
        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        suite.act(select("dash"), Sender::Launcher);
        nth_app(&shell, 1).await;
        let dash = run_of(&fx, "dash").await;
        let before = shell.shown().len();

        for _ in 0..10 {
            suite.act(back(), Sender::Menu);
        }
        let shown = wait_for_shown(&shell, before + 10, LIMIT).await;
        assert!(
            wait_until(|| !pid_alive(dash.pid), Duration::from_secs(5)).await,
            "dash still runs"
        );
        sleep(SETTLE).await;
        assert_eq!(shell.shown(), shown);
        assert_eq!(shown[before..], vec![Shown::Page(LAUNCHER_PAGE); 10]);
        assert_eq!(fx.runs(), [dash]);
        assert_eq!(suite.current(), None);
        finish(&suite, &fx).await;
    })
    .await;
}

/// Back while the shared server starts. The start goes on,
/// its result is dropped, and the next pick finds the server.
#[tokio::test(flavor = "multi_thread")]
async fn back_during_the_shared_server_start_keeps_the_server() {
    one_at_a_time(async {
        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let suite = fx.suite();
        let weak = Arc::downgrade(&suite);
        let backed = AtomicBool::new(false);
        // Back as the pick shows its lifecycle page, right before the
        // server starts.
        let shell = Arc::new(
            RecordingShell::new(Arc::clone(&fx.nav)).on_show(move |page| {
                if page == LIFECYCLE_PAGE
                    && !backed.swap(true, SeqCst)
                    && let Some(suite) = weak.upgrade()
                {
                    suite.act(LifecycleAction::BackToLauncher, Sender::Menu);
                }
            }),
        );
        suite.attach(shell.clone());
        suite.sw_cleared();
        suite.act(select("a"), Sender::Launcher);

        back_at_the_launcher(&shell).await;
        let superseded = format!("DEBUG {}", superseded_line("a"));
        assert!(
            wait_until(|| fx.lines().contains(&superseded), LIMIT).await,
            "{:?}",
            fx.lines()
        );
        assert_eq!(
            shell.shown(),
            [Shown::Startup("a".into()), Shown::Page(LAUNCHER_PAGE)]
        );
        assert_eq!(count_said(&fx, "Starting server...").await, 1);
        assert_eq!(count_said(&fx, "Server ready").await, 1);

        suite.act(select("a"), Sender::Launcher);
        let url = nth_app(&shell, 1).await;
        let port = url.port().expect("a port");
        assert_eq!(url, app_url(port, "a/"));
        assert_eq!(shell.shown().len(), 3, "{:?}", shell.shown());
        assert_eq!(count_said(&fx, "Starting server...").await, 1);
        assert_eq!(count_said(&fx, "Server ready").await, 1);
        finish(&suite, &fx).await;
    })
    .await;
}

/// The same app picked again while its own stop runs waits
/// for it, and gets `server_port`.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_same_app_picked_again_waits_for_its_own_stop() {
    one_at_a_time(async {
        let mut fx = SuiteFixture::new(json!({"mode": "ignore-term"}));
        fx.config.shutdown_timeout = 2000;
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        suite.act(select("dash"), Sender::Launcher);
        nth_app(&shell, 1).await;
        let first = run_of(&fx, "dash").await;
        suite.act(back(), Sender::Menu);
        back_at_the_launcher(&shell).await;
        suite.act(select("dash"), Sender::Launcher);

        let (second, first_alive, first_was_alive) =
            poll_until_started(&fx, "dash", 1, || pid_alive(first.pid)).await;
        assert!(!first_alive, "the second dash started while the first ran");
        assert!(first_was_alive, "no poll saw the first dash run on");
        assert_eq!(second.port, fx.config.server_port);
        nth_app(&shell, 2).await;
        finish(&suite, &fx).await;
    })
    .await;
}

// An R install outlives Back. Each native pick builds its own backend, but the
// install queue and the lock belong to the library, so the next R pick into
// the same library waits for the install; the stop wait stays for everything
// else.

/// `checking_packages` `Checking R packages...`.
fn checking_r_packages() -> Status {
    Status::new(Phase::CheckingPackages, "Checking R packages...")
}

/// `checking_packages` `Waiting for another install into this library to
/// finish...`.
fn waiting_for_install() -> Status {
    Status::new(
        Phase::CheckingPackages,
        "Waiting for another install into this library to finish...",
    )
}

/// The standard suite, in which `dash` and `native2` both need `x`; the
/// fake finds `x` missing until it has installed it, and gates its install.
fn suite_needing_x() -> SuiteFixture {
    let fx = SuiteFixture::new(json!({"missing": ["x"], "install": "gate"}));
    for id in ["dash", "native2"] {
        fx.dependencies(id, &["x"]);
    }
    fx
}

/// Every `*.lock` file in `folder` and below it; none when `folder` does
/// not exist.
fn lock_files(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries {
        let path = entry.expect("a folder entry").path();
        if path.is_dir() {
            found.extend(lock_files(&path));
        } else if path.extension().is_some_and(|ext| ext == "lock") {
            found.push(path);
        }
    }
    found
}

/// `<home>/.shinytauri/<folder>`.
fn wrapper_folder(fixture: &SuiteFixture, folder: &str) -> PathBuf {
    fixture.home.join(".shinytauri").join(folder)
}

/// The package of each installer run, from the `installer <JSON>` lines of
/// the fake's log.
fn installer_runs(fixture: &SuiteFixture) -> Vec<String> {
    log_lines(&fixture.bin)
        .iter()
        .filter_map(|line| line.strip_prefix("installer "))
        .map(|fields| {
            let fields: Value = serde_json::from_str(fields).expect("an installer line as JSON");
            fields["package"].as_str().expect("a package").to_owned()
        })
        .collect()
}

/// How many package checks the fake has run.
fn checks(fixture: &SuiteFixture) -> usize {
    log_lines(&fixture.bin)
        .iter()
        .filter(|line| line.starts_with("check "))
        .count()
}

/// Picks `dash` and waits until the fake gates its install of `x`.
async fn dash_installs_x(fixture: &SuiteFixture, suite: &Arc<Suite>) {
    suite.act(select("dash"), Sender::Launcher);
    let gated = wait_until(
        || log_lines(&fixture.bin).iter().any(|line| line == "gate x"),
        LIMIT,
    )
    .await;
    assert!(gated, "x is not gated: {:?}", log_lines(&fixture.bin));
}

/// Takes Back and asserts that the launcher shows within 1 s, while R goes
/// on with its install.
async fn back_within_a_second(suite: &Arc<Suite>, shell: &RecordingShell) {
    suite.act(back(), Sender::Menu);
    let shown = wait_until(
        || shell.shown().last() == Some(&Shown::Page(LAUNCHER_PAGE)),
        Duration::from_secs(1),
    )
    .await;
    assert!(shown, "no launcher within 1 s: {:?}", shell.shown());
}

/// Asserts that the pick of `id` made after [`back_within_a_second`] shows
/// the waiting text on its startup page, after `Checking R packages...`,
/// and has checked nothing and started nothing while it waits.
async fn the_pick_waits_for_the_install(fixture: &SuiteFixture, shell: &RecordingShell, id: &str) {
    let waits = wait_for_status(&fixture.log, LIMIT, |s| *s == waiting_for_install()).await;
    assert!(waits, "{:#?}", statuses(&fixture.log).await);
    sleep(SETTLE).await;
    assert_eq!(
        shell.shown(),
        [
            Shown::Startup("dash".into()),
            Shown::Page(LAUNCHER_PAGE),
            Shown::Startup(id.into())
        ]
    );
    assert_eq!(
        with_phase(&fixture.log, Phase::CheckingPackages).await,
        [checking_r_packages(), waiting_for_install()]
    );
    assert_eq!(checks(fixture), 1, "{:?}", log_lines(&fixture.bin));
    assert!(fixture.runs().is_empty(), "{:?}", fixture.runs());
}

/// Asserts that, once the install has ended, the pick checked again and
/// its app `id` started on `server_port`, with `x` installed once in all
/// and no WARN that the previous app had not stopped.
async fn the_pick_starts_after_the_install(
    fixture: &SuiteFixture,
    shell: &RecordingShell,
    id: &str,
) {
    let url = nth_app(shell, 1).await;
    assert_eq!(url, app_url(fixture.config.server_port, ""));
    let runs: Vec<String> = fixture
        .runs()
        .iter()
        .map(|run| run.app_id().to_owned())
        .collect();
    assert_eq!(runs, [id]);
    assert_eq!(
        with_phase(&fixture.log, Phase::CheckingPackages).await,
        [
            checking_r_packages(),
            waiting_for_install(),
            checking_r_packages()
        ]
    );
    assert_eq!(checks(fixture), 2, "{:?}", log_lines(&fixture.bin));
    assert_eq!(installer_runs(fixture), ["x"]);
    let warnings: Vec<String> = fixture
        .lines()
        .into_iter()
        .filter(|line| line.starts_with("WARN "))
        .collect();
    assert!(warnings.is_empty(), "{warnings:?}");
}

/// Back during an install returns at once, the install keeps its
/// lock in `install-locks`, as `dash` installs into R's default library, and `dash` picked again waits for it, then checks again and
/// installs nothing.
#[tokio::test(flavor = "multi_thread")]
async fn back_during_an_install_returns_and_the_same_pick_waits() {
    one_at_a_time(async {
        let fx = suite_needing_x();
        let release = Release::new(&fx.bin, &["x"]);
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        dash_installs_x(&fx, &suite).await;
        assert_eq!(
            lock_files(&wrapper_folder(&fx, "install-locks")).len(),
            1,
            "{:?}",
            lock_files(&fx.home)
        );
        let libraries = lock_files(&wrapper_folder(&fx, "libraries"));
        assert!(libraries.is_empty(), "{libraries:?}");

        back_within_a_second(&suite, &shell).await;
        suite.act(select("dash"), Sender::Launcher);
        the_pick_waits_for_the_install(&fx, &shell, "dash").await;

        release.release("x");
        the_pick_starts_after_the_install(&fx, &shell, "dash").await;
        finish(&suite, &fx).await;
    })
    .await;
}

/// Another R app of the suite, which installs into the
/// same default library, waits for the install `dash` left running.
#[tokio::test(flavor = "multi_thread")]
async fn another_r_app_of_the_suite_waits_for_the_install() {
    one_at_a_time(async {
        let fx = suite_needing_x();
        let release = Release::new(&fx.bin, &["x"]);
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        dash_installs_x(&fx, &suite).await;
        back_within_a_second(&suite, &shell).await;
        suite.act(select("native2"), Sender::Launcher);
        the_pick_waits_for_the_install(&fx, &shell, "native2").await;

        release.release("x");
        the_pick_starts_after_the_install(&fx, &shell, "native2").await;
        finish(&suite, &fx).await;
    })
    .await;
}

/// With `app-local`, the suite's R apps share
/// `<home>/.shinytauri/libraries/suite`, which holds the install's lock, so
/// `native2` waits for the install `dash` left running.
#[tokio::test(flavor = "multi_thread")]
async fn two_r_apps_with_app_local_share_the_suite_library() {
    one_at_a_time(async {
        let mut fx = suite_needing_x();
        fx.config.backend_config.lib_path = Some("app-local".into());
        let release = Release::new(&fx.bin, &["x"]);
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        dash_installs_x(&fx, &suite).await;
        back_within_a_second(&suite, &shell).await;
        suite.act(select("native2"), Sender::Launcher);
        the_pick_waits_for_the_install(&fx, &shell, "native2").await;
        let library = wrapper_folder(&fx, "libraries").join("suite");
        assert_eq!(
            lock_files(&fx.home),
            [library.join(".shinytauri-install.lock")]
        );

        release.release("x");
        the_pick_starts_after_the_install(&fx, &shell, "native2").await;
        finish(&suite, &fx).await;
    })
    .await;
}

/// A shinylive pick does not wait for an install `dash` left
/// running.
#[tokio::test(flavor = "multi_thread")]
async fn a_shinylive_pick_does_not_wait_for_an_install() {
    one_at_a_time(async {
        let fx = suite_needing_x();
        let release = Release::new(&fx.bin, &["x"]);
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        dash_installs_x(&fx, &suite).await;
        back_within_a_second(&suite, &shell).await;
        suite.act(select("a"), Sender::Launcher);

        let url = nth_app(&shell, 1).await;
        let port = url.port().expect("a port");
        assert_eq!(url, app_url(port, "a/"));
        let locks = wrapper_folder(&fx, "install-locks");
        assert_eq!(lock_files(&locks).len(), 1, "x is no longer gated");
        assert_eq!(installer_runs(&fx), ["x"]);
        assert!(!fx.bin.join("fake-r-installed.txt").exists());

        release.release("x");
        let ended = wait_until(|| lock_files(&locks).is_empty(), LIMIT).await;
        assert!(ended, "the install still runs: {:?}", log_lines(&fx.bin));
        finish(&suite, &fx).await;
    })
    .await;
}

/// A resources folder whose path has spaces, an apostrophe
/// and a letter outside ASCII.
#[tokio::test(flavor = "multi_thread")]
async fn a_resources_folder_with_spaces_and_accents_runs_a_pick() {
    one_at_a_time(async {
        let fx = SuiteFixture::with_apps(
            &["Zo\u{eb} O'Brien home", "res dir"],
            common::suite::standard_apps(),
            json!({"mode": "serve"}),
        );
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        suite.act(select("dash"), Sender::Launcher);

        let url = nth_app(&shell, 1).await;
        assert_eq!(url, app_url(fx.config.server_port, ""));
        let dash = run_of(&fx, "dash").await;
        let folder = fx.resources.join("apps").join("dash");
        assert!(same_folder(&dash.app, &folder), "{dash:?}");
        finish(&suite, &fx).await;
    })
    .await;
}

// --- The Apps menu ---

/// What a Back to Launcher left in a suite where `dash` was shown.
#[derive(Debug, PartialEq)]
struct AfterBack {
    /// What the controller showed, app URLs without their port, which each
    /// fixture picks for itself.
    shown: Vec<Shown>,
    /// How many times the fake started an app.
    runs: usize,
    /// Whether `dash`'s R ended.
    dash_stopped: bool,
    /// The stop's statuses in the shared log, which has none.
    stop_statuses: Vec<Phase>,
    lines: Vec<String>,
    current: Option<String>,
    origin: Option<String>,
}

/// `shown` with an app URL's port taken out.
fn without_port(shown: Shown) -> Shown {
    match shown {
        Shown::App(mut url) => {
            url.set_port(None).expect("an http URL takes a port");
            Shown::App(url)
        }
        page => page,
    }
}

/// Picks `dash` in a suite of its own, takes `action` from `sender` once
/// the app is shown, and says what that left.
async fn back_through(action: LifecycleAction, sender: Sender) -> AfterBack {
    let fx = SuiteFixture::new(json!({"mode": "serve"}));
    let (suite, shell) = fx.attached();
    suite.sw_cleared();
    suite.act(select("dash"), Sender::Launcher);
    nth_app(&shell, 1).await;
    let dash = run_of(&fx, "dash").await;

    suite.act(action, sender);
    back_at_the_launcher(&shell).await;
    let dash_stopped = wait_until(|| !pid_alive(dash.pid), LIMIT).await;
    sleep(SETTLE).await;
    let after = AfterBack {
        shown: shell.shown().into_iter().map(without_port).collect(),
        runs: fx.runs().len(),
        dash_stopped,
        stop_statuses: phases(&fx)
            .await
            .into_iter()
            .filter(|phase| matches!(phase, Phase::StoppingServer | Phase::AppExit))
            .collect(),
        lines: fx.lines(),
        current: suite.current(),
        origin: fx.nav.lock().unwrap().app_origin().map(str::to_owned),
    };
    finish(&suite, &fx).await;
    after
}

/// Back from the Apps menu, with the item's action, and Back
/// from a shell page, with the action its button sends, show the same
/// pages and stop `dash` the same way.
#[tokio::test(flavor = "multi_thread")]
async fn back_from_the_menu_and_from_a_page_do_the_same() {
    one_at_a_time(async {
        let menu = menus::action(ids::BACK_TO_LAUNCHER)
            .and_then(MenuAction::lifecycle)
            .expect("the Back item's action");
        let page = serde_json::from_str(r#"{"type":"back_to_launcher"}"#)
            .expect("the page's back_to_launcher");
        let from_menu = back_through(menu, Sender::Menu).await;
        let from_page = back_through(page, Sender::OtherPage).await;

        assert_eq!(from_menu, from_page);
        assert_eq!(
            from_menu,
            AfterBack {
                shown: vec![
                    Shown::Startup("dash".into()),
                    Shown::App(url::Url::parse("http://127.0.0.1/").unwrap()),
                    Shown::Page(LAUNCHER_PAGE),
                ],
                runs: 1,
                dash_stopped: true,
                stop_statuses: Vec::new(),
                lines: Vec::new(),
                current: None,
                origin: None,
            }
        );
    })
    .await;
}

// --- Retry, prompts, presets, the exit and container picks ---

/// A status that ends a start badly: `error` or `server_crashed`.
fn ended_badly(status: &Status) -> bool {
    matches!(status.phase, Phase::Error | Phase::ServerCrashed)
}

/// The statuses a shell page loaded now would replay, read from a shell
/// hook, which cannot wait.
fn replay_now(log: &StatusLog) -> Vec<Status> {
    tokio::task::block_in_place(|| {
        tokio::runtime::Handle::current().block_on(log.next(None, Duration::ZERO))
    })
    .items
}

/// `{"type":"install"}`.
fn install() -> LifecycleAction {
    LifecycleAction::Install { lib_path: None }
}

/// The controller with a [`RecordingShell`] that reports each page it
/// loads back to it, as the window's page-load hook does.
fn reporting(fixture: &SuiteFixture) -> (Arc<Suite>, Arc<RecordingShell>) {
    let suite = fixture.suite();
    let shell =
        Arc::new(RecordingShell::new(Arc::clone(&fixture.nav)).with_suite(Arc::downgrade(&suite)));
    suite.attach(shell.clone());
    (suite, shell)
}

/// What `shown` holds but the startup pages.
fn launcher_and_apps(shown: &[Shown]) -> Vec<Shown> {
    shown
        .iter()
        .filter(|shown| !matches!(shown, Shown::Startup(_)))
        .cloned()
        .collect()
}

/// The `answer` lines the controller has logged.
fn answers(fixture: &SuiteFixture) -> Vec<String> {
    fixture
        .lines()
        .into_iter()
        .filter(|line| line.starts_with("INFO answer "))
        .collect()
}

/// The ids of the apps the fake `Rscript` has started, in order.
fn run_ids(fixture: &SuiteFixture) -> Vec<String> {
    fixture
        .runs()
        .iter()
        .map(|run| run.app_id().to_owned())
        .collect()
}

/// Retry with a native pick, in the order for its backend: the log is
/// marked, the lifecycle page shows, then the new start loads the app.
#[tokio::test(flavor = "multi_thread")]
async fn retry_with_a_native_pick_restarts_it() {
    one_at_a_time(async {
        let fx = SuiteFixture::new(json!({"mode": "crash", "lifetime_ms": 0}));
        let suite = fx.suite();
        let replays = Arc::new(Mutex::new(Vec::new()));
        let (log, seen) = (Arc::clone(&fx.log), Arc::clone(&replays));
        let shell = Arc::new(
            RecordingShell::new(Arc::clone(&fx.nav)).on_show(move |page| {
                if page == LIFECYCLE_PAGE {
                    seen.lock().unwrap().push(replay_now(&log));
                }
            }),
        );
        suite.attach(shell.clone());
        suite.sw_cleared();
        suite.act(select("dash"), Sender::Launcher);
        assert!(
            wait_for_status(&fx.log, LIMIT, ended_badly).await,
            "{:#?}",
            statuses(&fx.log).await
        );
        fx.set_fake(json!({"mode": "serve"}));

        suite.retry();
        let url = nth_app(&shell, 1).await;
        assert_eq!(url, app_url(fx.config.server_port, ""));
        assert_eq!(
            shell.shown(),
            [
                Shown::Startup("dash".into()),
                Shown::Startup("dash".into()),
                Shown::App(url)
            ]
        );
        // The second lifecycle page came after the mark: it replays
        // nothing of the first start.
        let replays = replays.lock().unwrap().clone();
        assert_eq!(replays.len(), 2, "{replays:#?}");
        assert!(replays[1].is_empty(), "{:#?}", replays[1]);
        let replay = fx.log.next(None, Duration::ZERO).await.items;
        assert_eq!(
            replay.first().map(|status| status.phase),
            Some(Phase::FindingRuntime)
        );
        assert!(!replay.iter().any(ended_badly), "{replay:#?}");
        assert_eq!(run_ids(&fx), ["dash", "dash"]);
        assert_eq!(suite.current().as_deref(), Some("dash"));
        finish(&suite, &fx).await;
    })
    .await;
}

/// Retry with a shinylive pick whose `index.html` was missing checks
/// again, and the shared server, still running, serves the app.
#[tokio::test(flavor = "multi_thread")]
async fn retry_with_a_shinylive_pick_after_a_missing_index() {
    one_at_a_time(async {
        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        suite.act(select("b"), Sender::Launcher);
        assert!(
            wait_for_status(&fx.log, LIMIT, is_error).await,
            "{:#?}",
            statuses(&fx.log).await
        );
        let folder = fx.site().join("b");
        fs::create_dir_all(&folder).expect("b's folder");
        fs::write(
            folder.join("index.html"),
            "<!doctype html>\n<title>B</title>\n",
        )
        .expect("write b/index.html");

        suite.retry();
        let url = nth_app(&shell, 1).await;
        let port = url.port().expect("a port");
        assert_eq!(url, app_url(port, "b/"));
        assert_eq!(shell.shown(), [Shown::Startup("b".into()), Shown::App(url)]);
        assert_eq!(http_status(port, "/b/").await, Some(200));
        assert_eq!(count_said(&fx, "Starting server...").await, 1);
        finish(&suite, &fx).await;
    })
    .await;
}

/// Retry with no pick shows the launcher and starts nothing.
#[tokio::test(flavor = "multi_thread")]
async fn retry_with_no_pick_shows_the_launcher() {
    one_at_a_time(async {
        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let (suite, shell) = fx.attached();
        suite.retry();

        wait_for_shown(&shell, 1, LIMIT).await;
        sleep(SETTLE).await;
        assert_eq!(shell.shown(), [Shown::Page(LAUNCHER_PAGE)]);
        assert!(log_lines(&fx.bin).is_empty(), "{:?}", log_lines(&fx.bin));
        assert!(statuses(&fx.log).await.is_empty());
        assert_eq!(suite.current(), None);
    })
    .await;
}

/// The install prompt of the current pick takes the page's answer.
#[tokio::test(flavor = "multi_thread")]
async fn prompts_go_to_the_current_pick() {
    one_at_a_time(async {
        let mut fx = SuiteFixture::new(json!({"mode": "serve", "missing": ["rematch"]}));
        fx.config.backend_config.prompt_before_install = true;
        fx.dependencies("dash", &["shiny", "rematch"]);
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        suite.act(select("dash"), Sender::Launcher);

        assert!(
            wait_until(|| suite.pending().is_some(), LIMIT).await,
            "{:#?}",
            statuses(&fx.log).await
        );
        let pending = suite.pending();
        assert!(
            matches!(pending, Some((PromptKind::Install, _))),
            "{pending:?}"
        );
        assert_eq!(suite.answer(install(), Source::Page), Delivery::Delivered);
        nth_app(&shell, 1).await;
        assert_eq!(suite.pending(), None);
        let lines = log_lines(&fx.bin);
        let installs = lines
            .iter()
            .filter(|line| line.starts_with("install rematch "))
            .count();
        assert_eq!(installs, 1, "{lines:#?}");
        finish(&suite, &fx).await;
    })
    .await;
}

/// With no pick, an answer has no prompt to go to.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_with_no_pick_is_dropped() {
    one_at_a_time(async {
        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let (suite, _shell) = fx.attached();
        suite.page_finished(Page::Launcher);

        assert_eq!(suite.pending(), None);
        assert_eq!(suite.answer(install(), Source::Page), Delivery::NoPrompt);
        assert!(fx.runs().is_empty(), "{:?}", fx.runs());
    })
    .await;
}

/// The run's one preset list is taken at its points, each answer
/// logged: a `select_app` at the launcher, a `back_to_launcher` once an
/// app page has loaded.
#[tokio::test(flavor = "multi_thread")]
async fn presets_are_taken_at_their_points() {
    one_at_a_time(async {
        let mut fx = SuiteFixture::new(json!({"mode": "serve"}));
        fx.presets = Presets::new(vec![select("dash"), back(), select("native2")]);
        let (suite, shell) = reporting(&fx);
        suite.sw_cleared();
        // The window's first page.
        shell.show_page(LAUNCHER_PAGE);

        nth_app(&shell, 2).await;
        sleep(SETTLE).await;
        assert_eq!(
            answers(&fx),
            [
                r#"INFO answer {"type":"select_app","appId":"dash"} for launcher"#,
                r#"INFO answer {"type":"back_to_launcher"} for app"#,
                r#"INFO answer {"type":"select_app","appId":"native2"} for launcher"#,
            ]
        );
        let url = app_url(fx.config.server_port, "");
        assert_eq!(
            launcher_and_apps(&shell.shown()),
            [
                Shown::Page(LAUNCHER_PAGE),
                Shown::App(url.clone()),
                Shown::Page(LAUNCHER_PAGE),
                Shown::App(url),
            ]
        );
        assert_eq!(run_ids(&fx), ["dash", "native2"]);
        assert!(fx.presets.is_empty());
        assert_eq!(suite.current().as_deref(), Some("native2"));
        finish(&suite, &fx).await;
    })
    .await;
}

/// A `back_to_launcher` preset is not taken at the launcher.
#[tokio::test(flavor = "multi_thread")]
async fn a_back_preset_at_the_launcher_waits() {
    one_at_a_time(async {
        let mut fx = SuiteFixture::new(json!({"mode": "serve"}));
        fx.presets = Presets::new(vec![back()]);
        let (suite, shell) = reporting(&fx);
        suite.page_finished(Page::Launcher);

        sleep(SETTLE).await;
        assert_eq!(fx.presets.len(), 1);
        assert!(shell.shown().is_empty(), "{:?}", shell.shown());
        assert!(answers(&fx).is_empty(), "{:?}", fx.lines());
    })
    .await;
}

/// A `select_app` preset is not taken on an app page.
#[tokio::test(flavor = "multi_thread")]
async fn a_select_preset_on_an_app_page_waits() {
    one_at_a_time(async {
        let mut fx = SuiteFixture::new(json!({"mode": "serve"}));
        fx.presets = Presets::new(vec![select("dash"), select("native2")]);
        let (suite, shell) = reporting(&fx);
        suite.sw_cleared();
        shell.show_page(LAUNCHER_PAGE);

        nth_app(&shell, 1).await;
        sleep(SETTLE).await;
        assert_eq!(fx.presets.len(), 1);
        assert_eq!(run_ids(&fx), ["dash"]);
        assert_eq!(suite.current().as_deref(), Some("dash"));
        assert_eq!(
            answers(&fx),
            [r#"INFO answer {"type":"select_app","appId":"dash"} for launcher"#]
        );
        // Taken here, so that the launcher `finish` shows does not pick it.
        assert_eq!(fx.presets.next(), Some(select("native2")));
        finish(&suite, &fx).await;
    })
    .await;
}

/// The exit stops, within one limit, a stop still listed and the
/// shared server.
#[tokio::test(flavor = "multi_thread")]
async fn an_exit_stops_everything() {
    one_at_a_time(async {
        let mut fx = SuiteFixture::new(json!({"mode": "ignore-term"}));
        fx.config.shutdown_timeout = 2000;
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        suite.act(select("a"), Sender::Launcher);
        let port = nth_app(&shell, 1).await.port().expect("a port");
        suite.act(back(), Sender::Menu);
        back_at_the_launcher(&shell).await;
        suite.act(select("dash"), Sender::Launcher);
        nth_app(&shell, 2).await;
        let dash = run_of(&fx, "dash").await;
        suite.act(back(), Sender::Menu);
        // R ignores SIGTERM, so its stop still runs. Windows ends the
        // process group at once.
        if cfg!(unix) {
            assert!(pid_alive(dash.pid), "dash ended before the exit");
        }

        let began = Instant::now();
        suite.stop_all(Duration::from_secs(2)).await;
        let took = began.elapsed();
        assert!(took < Duration::from_millis(2500), "the exit took {took:?}");
        assert!(!pid_alive(dash.pid), "dash still runs");
        let refused = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await;
        assert!(
            refused.is_err(),
            "the shared server still answers on {port}"
        );
        finish(&suite, &fx).await;
    })
    .await;
}

/// After an update that could not be installed, a suite whose servers have
/// all stopped opens the app it had open again, or its launcher.
#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_suite_starts_again() {
    one_at_a_time(async {
        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        for (count, app) in [(1, "dash"), (3, "a")] {
            suite.act(select(app), Sender::Launcher);
            nth_app(&shell, count).await;
            let open = suite.current();
            assert_eq!(open.as_deref(), Some(app));

            suite.stop_all(LIMIT).await;
            assert!(!suite.runs_anything());
            assert_eq!(suite.current(), None);

            suite.act(start_again(open), Sender::Launcher);
            let url = nth_app(&shell, count + 1).await;
            assert_eq!(suite.current().as_deref(), Some(app));
            let port = url.port().expect("a port");
            let answers = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await;
            assert!(answers.is_ok(), "{app} does not answer on {port}");
        }
        suite.act(back(), Sender::Menu);
        back_at_the_launcher(&shell).await;
        suite.stop_all(LIMIT).await;
        let shown = shell.shown().len();
        suite.act(start_again(None), Sender::Launcher);
        assert!(wait_until(|| shell.shown().len() > shown, LIMIT).await);
        back_at_the_launcher(&shell).await;
        finish(&suite, &fx).await;
    })
    .await;
}

/// An exit whose stops outlast its limit says so, with
/// the limit in milliseconds, as a single app's exit does.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_suite_exit_that_runs_out_of_time_says_so() {
    one_at_a_time(async {
        set_quiet_stderr(true);
        let fx = SuiteFixture::new(json!({"mode": "ignore-term"}));
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        suite.act(select("dash"), Sender::Launcher);
        nth_app(&shell, 1).await;

        // R ignores SIGTERM, so its stop takes the 500 ms grace.
        suite.stop_all(Duration::from_millis(200)).await;
        assert_eq!(
            fx.lines(),
            ["WARN The app's server did not stop within 200 ms"]
        );
        // As the app's exit does after `stop_all`: the R whose stop ran out
        // of time ends here.
        kill_registered_groups();
        finish(&suite, &fx).await;
    })
    .await;
}

/// The mtime of each container app's `app.R`: 1,700,000,000 s after 1970.
const APP_MTIME: Duration = Duration::from_secs(1_700_000_000);

/// The `app.R` of the container apps `one` and `two`: the same length,
/// different text.
const ONE_TEXT: &str = "ui <- 'one'\n";
const TWO_TEXT: &str = "ui <- 'two'\n";

/// A suite of `apps` with the fake engine set to `engine`: Docker, the tag
/// `4.6.2`, the slug `slug` (none when it is empty) and no configured
/// image.
fn container_suite(apps: Vec<Value>, slug: &str, engine: Value) -> SuiteFixture {
    let mut fx =
        SuiteFixture::with_apps(&["resources"], apps, json!({"mode": "serve"})).with_engine(engine);
    fx.config.app_slug = slug.to_owned();
    let cfg = &mut fx.config.backend_config;
    cfg.app_slug = (!slug.is_empty()).then(|| slug.to_owned());
    cfg.container_engine = Some("docker".to_owned());
    cfg.container_tag = Some("4.6.2".to_owned());
    assert_eq!(cfg.container_image, None);
    fx
}

/// Writes `text` as the app `id`'s only file, `app.R`, with [`APP_MTIME`],
/// and gives the app's folder.
fn write_app_r(fixture: &SuiteFixture, id: &str, text: &str) -> PathBuf {
    let folder = fixture.resources.join("apps").join(id);
    let path = folder.join("app.R");
    fs::write(&path, text).expect("write app.R");
    OpenOptions::new()
        .write(true)
        .open(&path)
        .and_then(|file| file.set_modified(UNIX_EPOCH + APP_MTIME))
        .expect("set app.R's mtime");
    folder
}

/// Gives `one` and `two` [`ONE_TEXT`] and [`TWO_TEXT`], so that their
/// listings, which the copy's fingerprint hashes, match.
fn same_listings(fixture: &SuiteFixture) {
    let one = write_app_r(fixture, "one", ONE_TEXT);
    let two = write_app_r(fixture, "two", TWO_TEXT);
    assert_eq!(
        app_fingerprint(&one, None).expect("one's fingerprint"),
        app_fingerprint(&two, None).expect("two's fingerprint"),
        "the two apps' listings differ"
    );
}

fn engine_of(fixture: &SuiteFixture) -> &FakeEngine {
    fixture.engine.as_ref().expect("the fake engine")
}

/// Each call's arguments, in order.
fn call_args(engine: &FakeEngine) -> Vec<Vec<String>> {
    engine
        .calls()
        .iter()
        .map(|call| {
            call["args"]
                .as_array()
                .expect("a call's args")
                .iter()
                .map(|arg| arg.as_str().expect("an argument").to_owned())
                .collect()
        })
        .collect()
}

/// The app copy a `run` call mounts at `/app`: the value after its first
/// `-v`, less `:/app` and, on Linux, `:z`.
fn copy_of(run: &[String]) -> PathBuf {
    let at = run
        .iter()
        .position(|arg| arg == "-v")
        .unwrap_or_else(|| panic!("no -v in {run:?}"));
    let mount = &run[at + 1];
    let copy = mount
        .strip_suffix(":/app:z")
        .or_else(|| mount.strip_suffix(":/app"))
        .unwrap_or_else(|| panic!("{mount} is not mounted at /app"));
    PathBuf::from(copy)
}

/// The image a `run` call names: its last argument.
fn image_of(run: &[String]) -> &str {
    run.last().expect("the run's image")
}

/// The `app.R` in the copy that the `n`th `run` call, from 0, mounts.
fn mounted_app_r(engine: &FakeEngine, n: usize) -> String {
    let runs = engine.calls_of("run");
    let run = runs
        .get(n)
        .unwrap_or_else(|| panic!("no run #{n}: {runs:#?}"));
    fs::read_to_string(copy_of(run).join("app.R")).expect("the copy's app.R")
}

/// The ID of the one container the fake engine holds.
fn only_container(engine: &FakeEngine) -> String {
    let containers = engine.containers();
    assert_eq!(containers.len(), 1, "{containers:#?}");
    containers[0]["id"].as_str().expect("an ID").to_owned()
}

/// What a pick of `one`, Back and a pick of `two` made the fake engine do
/// and the shell show.
struct TwoPicks {
    /// The two `run` calls.
    runs: Vec<Vec<String>>,
    /// The `app.R` in each run's copy, read while its app was shown: the
    /// next start deletes a copy that no container uses.
    texts: [String; 2],
    /// The first container's ID.
    first: String,
    /// What the shell showed, in order.
    shown: Vec<Shown>,
}

/// Picks `one`, goes back and picks `two`, each shown before the next
/// step, then ends everything.
async fn pick_one_then_two(fixture: &SuiteFixture) -> TwoPicks {
    let engine = engine_of(fixture);
    let (suite, shell) = fixture.attached();
    suite.sw_cleared();
    suite.act(select("one"), Sender::Launcher);
    nth_app(&shell, 1).await;
    let first = only_container(engine);
    let target = suite.usage_target();
    assert!(
        matches!(&target, UsageTarget::Container { id, .. } if first.starts_with(id)),
        "{target:?}"
    );
    let one_text = mounted_app_r(engine, 0);
    suite.act(back(), Sender::Menu);
    back_at_the_launcher(&shell).await;
    suite.act(select("two"), Sender::Launcher);
    nth_app(&shell, 2).await;
    let two_text = mounted_app_r(engine, 1);
    suite.stop_all(LIMIT).await;
    finish(&suite, fixture).await;
    TwoPicks {
        runs: engine.calls_of("run"),
        texts: [one_text, two_text],
        first,
        shown: shell.shown(),
    }
}

/// Two container apps whose listings match share the one
/// container backend and the suite's own image; each start mounts a copy
/// of its own folder, once the first container has gone. Each pick opens
/// the startup page with its own id.
#[tokio::test(flavor = "multi_thread")]
async fn container_picks_share_one_backend() {
    one_at_a_time(async {
        let apps = vec![
            container_app("one", "r-shiny"),
            container_app("two", "r-shiny"),
        ];
        let fx = container_suite(apps, "smoke-suite", json!({}));
        same_listings(&fx);
        let picks = pick_one_then_two(&fx).await;

        assert_eq!(startups(&picks.shown), ["one", "two"]);
        let image = "shinytauri/smoke-suite:4.6.2";
        let images: Vec<&str> = picks.runs.iter().map(|run| image_of(run)).collect();
        assert_eq!(images, [image, image]);
        let copies: Vec<PathBuf> = picks.runs.iter().map(|run| copy_of(run)).collect();
        assert_ne!(copies[0], copies[1]);
        assert_eq!(picks.texts, [ONE_TEXT, TWO_TEXT]);
        let calls = call_args(engine_of(&fx));
        // The wrapper names a container by the first 12 characters of the ID
        // that `run` printed (`container::parse_container_id`).
        let removed = calls
            .iter()
            .position(|args| match args.as_slice() {
                [rm, force, id] => {
                    rm == "rm" && force == "-f" && !id.is_empty() && picks.first.starts_with(id)
                }
                _ => false,
            })
            .unwrap_or_else(|| panic!("{} was never removed: {calls:#?}", picks.first));
        let second_run = calls
            .iter()
            .enumerate()
            .filter(|(_, args)| args.first().is_some_and(|verb| verb == "run"))
            .nth(1)
            .map(|(at, _)| at)
            .expect("a second run");
        assert!(removed < second_run, "{calls:#?}");
    })
    .await;
}

/// The suite's one container backend takes the
/// run's instance. Each pick's container carries the instance label, and
/// under the lock only the first pick lists this instance's containers,
/// so the second never takes the first's.
#[tokio::test(flavor = "multi_thread")]
async fn container_picks_carry_the_instance_and_sweep_once() {
    one_at_a_time(async {
        set_quiet_stderr(true);
        let apps = vec![
            container_app("one", "r-shiny"),
            container_app("two", "r-shiny"),
        ];
        let mut fx = container_suite(apps, "smoke-suite", json!({}));
        fx.instance = Some(InstanceTag {
            key: "d29fd43165f00272".to_owned(),
            locked: true,
        });
        let picks = pick_one_then_two(&fx).await;

        assert_eq!(picks.runs.len(), 2, "{:#?}", picks.runs);
        for run in &picks.runs {
            assert!(
                run.windows(2)
                    .any(|pair| pair == ["--label", "io.shinytauri.instance=d29fd43165f00272"]),
                "{run:?}"
            );
        }
        let filter = "label=io.shinytauri.instance=d29fd43165f00272";
        let listings: Vec<Vec<String>> = engine_of(&fx)
            .calls_of("ps")
            .into_iter()
            .filter(|args| args.iter().any(|arg| arg == filter))
            .collect();
        assert_eq!(listings.len(), 1, "{listings:#?}");
    })
    .await;
}

/// With no image and no slug, each container start names the
/// image by its own app's type and mounts its own app's folder.
#[tokio::test(flavor = "multi_thread")]
async fn container_picks_pass_each_apps_type() {
    one_at_a_time(async {
        let apps = vec![
            container_app("one", "r-shiny"),
            container_app("two", "py-shiny"),
        ];
        let fx = container_suite(apps, "", json!({}));
        same_listings(&fx);
        let picks = pick_one_then_two(&fx).await;

        let images: Vec<&str> = picks.runs.iter().map(|run| image_of(run)).collect();
        assert_eq!(
            images,
            ["shinytauri/r-shiny:4.6.2", "shinytauri/py-shiny:4.6.2"]
        );
        assert_eq!(picks.texts, [ONE_TEXT, TWO_TEXT]);
    })
    .await;
}

/// A native start waits for the container stop before it, which ends
/// once the engine has removed the container. The container runs with
/// `--rm`, so its slow `stop -t 3` removes it.
#[tokio::test(flavor = "multi_thread")]
async fn a_native_start_waits_for_a_container_stop() {
    one_at_a_time(async {
        let apps = vec![
            container_app("box", "r-shiny"),
            native_app("dash", "system"),
        ];
        let mut fx = container_suite(apps, "suite", json!({"stop_ms": 1000}));
        // The stop's deadline, the limit less 0.5 s, leaves room for the
        // slow `stop -t 3`.
        fx.config.shutdown_timeout = 4000;
        let engine = engine_of(&fx);
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        suite.act(select("box"), Sender::Launcher);
        nth_app(&shell, 1).await;
        let id = only_container(engine);
        suite.act(back(), Sender::Menu);
        back_at_the_launcher(&shell).await;
        suite.act(select("dash"), Sender::Launcher);

        let there = || engine.containers().iter().any(|c| c["id"] == id);
        let (_, box_there, box_was_there) = poll_until_started(&fx, "dash", 0, there).await;
        assert!(!box_there, "dash started while box's container was there");
        assert!(box_was_there, "no poll saw box's container");
        nth_app(&shell, 2).await;
        finish(&suite, &fx).await;
    })
    .await;
}

/// The shared container backend keeps each start's followed log and image note
/// to itself. `one` and `two` share the suite's image, built from other files;
/// `one`'s rebuild fails, so its start runs on the image built before with the
/// note, and its container prints `one-line` and serves. After Back, `two`'s
/// rebuild works, and its container prints `two-line` and stops before ready:
/// its error names `two-line` alone, and no note.
#[tokio::test(flavor = "multi_thread")]
async fn a_container_pick_never_reads_another_picks_log_or_note() {
    one_at_a_time(async {
        let apps = vec![
            container_app("one", "r-shiny"),
            container_app("two", "r-shiny"),
        ];
        let image = "shinytauri/suite:4.6.2";
        let old = json!({image: {"io.shinytauri.dockerfile": "000000000000"}});
        let cfg = json!({
            "images": old,
            "build": "fail",
            "container": {"stdout": ["one-line"]},
        });
        let fx = container_suite(apps, "suite", cfg);
        let engine = engine_of(&fx);
        let watch = watch_log();
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        suite.act(select("one"), Sender::Launcher);
        nth_app(&shell, 1).await;
        let again = format!("WARN Could not build container image {image} again");
        let lines = watch.lines();
        assert!(
            lines.iter().any(|line| line.starts_with(&again)),
            "{lines:#?}"
        );
        suite.act(back(), Sender::Menu);
        back_at_the_launcher(&shell).await;
        engine.set(json!({
            "build": "ok",
            "container": {"mode": "never", "exit_after_ms": 500, "code": 3, "stdout": ["two-line"]},
        }));
        suite.act(select("two"), Sender::Launcher);

        assert!(
            wait_for_status(&fx.log, LIMIT, is_error).await,
            "{:#?}",
            statuses(&fx.log).await
        );
        let all = statuses(&fx.log).await;
        let error = all.iter().rfind(|s| is_error(s)).expect("an error");
        let message = error.message.as_deref().unwrap_or_default();
        let stderr = detail(error)["stderr"].as_str().unwrap_or_default();
        assert!(
            message.starts_with("The container stopped before the Shiny server was ready"),
            "{message}"
        );
        for said in [message, stderr] {
            assert!(said.contains("two-line"), "{said:?}");
            assert!(!said.contains("one-line"), "{said:?}");
            assert!(
                !said.contains("could not build its container image"),
                "{said:?}"
            );
        }
        let builds = call_args(engine)
            .iter()
            .filter(|args| args.get(..2).is_some_and(|two| two == ["buildx", "build"]))
            .count();
        assert_eq!(builds, 2);
        finish(&suite, &fx).await;
    })
    .await;
}

/// The suite's container backend writes what its container prints as
/// `[app]` lines at INFO, as the single app's does.
#[tokio::test(flavor = "multi_thread")]
async fn a_suite_container_pick_writes_app_lines() {
    one_at_a_time(async {
        set_quiet_stderr(true);
        let apps = vec![container_app("box", "r-shiny")];
        let cfg = json!({"container": {"stdout": ["suite says hi"]}});
        let fx = container_suite(apps, "suite", cfg);
        let watch = watch_log();
        let (suite, shell) = fx.attached();
        suite.sw_cleared();
        suite.act(select("box"), Sender::Launcher);
        nth_app(&shell, 1).await;

        let said = "INFO [app] suite says hi";
        let seen = wait_until(|| watch.lines().iter().any(|line| line == said), LIMIT).await;

        assert!(seen, "{:#?}", watch.lines());
        finish(&suite, &fx).await;
    })
    .await;
}

/// For the crash screen's tests below: a `server_crashed` status whose
/// `message` names the test that pushes it.
fn crashed(message: &str) -> Status {
    Status::new(Phase::ServerCrashed, message)
}

/// What a shell page loaded now would get, waiting up to [`LIMIT`] for the
/// crash screen's replay after its mark.
async fn log_replay(log: &StatusLog) -> Vec<Status> {
    log.next(None, LIMIT).await.items
}

fn phases_of(statuses: &[Status]) -> Vec<Phase> {
    statuses.iter().map(|status| status.phase).collect()
}

/// A shell that records what it shows, under rules with no shell page.
fn recording_shell() -> RecordingShell {
    RecordingShell::new(Arc::new(Mutex::new(NavPolicy::new(Vec::new(), true))))
}

/// The crash screen marks the log, so it replays only the crash,
/// shows the pick's startup page, or the lifecycle page with no pick, and
/// pushes the crash again.
#[tokio::test(flavor = "multi_thread")]
async fn the_crash_screen_shows_the_picks_startup_page_and_the_crash_again() {
    one_at_a_time(async {
        set_quiet_stderr(true);
        let screens = [
            (Some("a"), Shown::Startup("a".to_string())),
            (None, Shown::Page(LIFECYCLE_PAGE)),
        ];
        for (pick, screen) in screens {
            let log = StatusLog::new();
            let shell = recording_shell();
            log.push(Status::new(Phase::ServerReady, "crash-screen-test ready"));
            let crash = crashed("crash-screen-test crashed");
            log.push(crash.clone());

            show_crash_screen(&shell, &log, pick, crash.clone()).expect("the screen shows");

            assert_eq!(shell.shown(), [screen]);
            assert_eq!(log.next(None, Duration::ZERO).await.items, [crash]);
        }
    })
    .await;
}

/// The observer brings up the crash screen once, and the file
/// holds the crash's one line: its replay writes none.
#[tokio::test(flavor = "multi_thread")]
async fn the_observer_brings_up_the_crash_screen_once() {
    one_at_a_time(async {
        set_quiet_stderr(true);
        let log = StatusLog::new();
        let window = TestWindow::single(&log);
        window.show_app(3838);
        let watch = watch_log();
        log.push(Status::new(Phase::ServerReady, "observer-once ready"));
        assert!(window.session.server_running());
        let crash = crashed("observer-once crashed");

        log.push(crash.clone());

        wait_for_shown(&window.shell, 1, LIMIT).await;
        let replay = log_replay(&log).await;
        sleep(SETTLE).await;
        assert_eq!(window.shell.shown(), [Shown::Page(LIFECYCLE_PAGE)]);
        assert_eq!(replay, [crash]);
        assert_eq!(log.next(None, Duration::ZERO).await.items.len(), 1);
        assert!(!window.session.server_running());
        let line = "INFO [lifecycle] server_crashed: observer-once crashed";
        let lines = watch.lines();
        assert_eq!(
            lines.iter().filter(|seen| *seen == line).count(),
            1,
            "{lines:#?}"
        );
    })
    .await;
}

/// Nothing is shown while the app quits, and the window
/// keeps its page.
#[tokio::test(flavor = "multi_thread")]
async fn a_crash_while_quitting_shows_nothing() {
    one_at_a_time(async {
        set_quiet_stderr(true);
        let log = StatusLog::new();
        let window = TestWindow::single(&log);
        window.show_app(3838);
        assert!(window.session.begin_quitting());
        let crash = crashed("quitting crashed");

        log.push(crash.clone());

        sleep(SETTLE).await;
        assert_eq!(window.shell.shown(), []);
        assert_eq!(log.next(None, Duration::ZERO).await.items, [crash]);
        assert_eq!(window.session.top_page(), Some(app_url(3838, "")));
    })
    .await;
}

/// A native pick whose R ends after its app page shows, here
/// with code 0, brings up its own startup page with the crash.
#[tokio::test(flavor = "multi_thread")]
async fn a_native_pick_that_ends_after_ready_brings_up_its_crash_screen() {
    one_at_a_time(async {
        set_quiet_stderr(true);
        let fx = SuiteFixture::with_apps(
            &["resources"],
            vec![native_app("a", "system")],
            json!({"mode": "serve", "lifetime_ms": 6000}),
        );
        let suite = fx.suite();
        let window = TestWindow::suite(&fx, &suite);
        suite.sw_cleared();
        suite.act(select("a"), Sender::Launcher);
        let url = nth_app(&window.shell, 1).await;
        window.commit(&url);

        let shown = wait_for_shown(&window.shell, 3, LIMIT).await;
        let replay = log_replay(&fx.log).await;

        assert_eq!(
            shown,
            [
                Shown::Startup("a".to_string()),
                Shown::App(url),
                Shown::Startup("a".to_string()),
            ]
        );
        assert_eq!(phases_of(&replay), [Phase::ServerCrashed], "{replay:#?}");
        finish(&suite, &fx).await;
    })
    .await;
}

/// The shared shinylive server sends no `server_crashed`, so its
/// stop shows no crash screen over its app.
#[tokio::test(flavor = "multi_thread")]
async fn a_shinylive_pick_shows_no_crash_screen() {
    one_at_a_time(async {
        set_quiet_stderr(true);
        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let suite = fx.suite();
        let window = TestWindow::suite(&fx, &suite);
        suite.sw_cleared();
        suite.act(select("a"), Sender::Launcher);
        let url = nth_app(&window.shell, 1).await;
        window.commit(&url);
        let before = window.shell.shown();

        suite.stop_all(Duration::from_secs(5)).await;

        sleep(SETTLE).await;
        assert_eq!(window.shell.shown(), before);
        finish(&suite, &fx).await;
    })
    .await;
}

/// For the window crash tests below: a single app's window on the app
/// from port 3838, which was loaded from `/` and has moved on to `/x`.
fn window_on_the_app(log: &Arc<StatusLog>) -> TestWindow {
    let window = TestWindow::single(log);
    window.show_app(3838);
    window.session.app_loaded(&app_url(3838, ""));
    window.commit(&app_url(3838, "x"));
    window
}

/// Whether `watch` has seen `line`.
fn seen(watch: &LogWatch, line: &str) -> bool {
    watch.lines().iter().any(|seen| seen == line)
}

/// A window crash on the app page shows the pick's startup
/// page with `window_crashed`, and keeps the address the app was loaded
/// from, not the page it had moved on to.
#[tokio::test(flavor = "multi_thread")]
async fn a_window_crash_on_the_app_page_keeps_its_app_address() {
    one_at_a_time(async {
        set_quiet_stderr(true);
        let log = StatusLog::new();
        let window = window_on_the_app(&log);
        let watch = watch_log();

        window_crashed(
            &window.session,
            &log,
            &window.nav,
            Some("a"),
            Some("crashed"),
        );

        assert_eq!(window.shell.shown(), [Shown::Startup("a".to_string())]);
        assert_eq!(
            log.next(None, Duration::ZERO).await.items,
            [Status::new(Phase::WindowCrashed, "Reason: crashed")]
        );
        assert_eq!(window.session.crashed_app_url(), Some(app_url(3838, "")));
        assert!(window.session.recovery_loading());
        // The window no longer shows the app page.
        assert_eq!(window.session.top_page(), None);
        assert!(
            seen(&watch, "ERROR [renderer] process gone: crashed"),
            "{:#?}",
            watch.lines()
        );
    })
    .await;
}

/// A crash while the recovery screen loads leaves
/// the window as it is, and says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_window_crash_while_the_screen_loads_shows_nothing() {
    one_at_a_time(async {
        set_quiet_stderr(true);
        let log = StatusLog::new();
        let window = window_on_the_app(&log);
        window_crashed(
            &window.session,
            &log,
            &window.nav,
            Some("a"),
            Some("crashed"),
        );
        let watch = watch_log();

        window_crashed(
            &window.session,
            &log,
            &window.nav,
            Some("a"),
            Some("crashed"),
        );

        assert_eq!(window.shell.shown(), [Shown::Startup("a".to_string())]);
        assert_eq!(
            log.next(None, Duration::ZERO).await.items,
            [Status::new(Phase::WindowCrashed, "Reason: crashed")]
        );
        let lines = watch.lines();
        assert!(
            seen(&watch, "ERROR [renderer] process gone: crashed"),
            "{lines:#?}"
        );
        assert!(
            seen(
                &watch,
                "ERROR [renderer] The recovery screen could not be shown"
            ),
            "{lines:#?}"
        );
    })
    .await;
}

/// A crash on a shell page, such as the error
/// screen, leaves the crashed address as it was, so Retry still finds the
/// app and starts no second server.
#[tokio::test(flavor = "multi_thread")]
async fn a_window_crash_on_a_shell_page_keeps_the_old_address() {
    one_at_a_time(async {
        set_quiet_stderr(true);
        for earlier in [None, Some(app_url(4000, ""))] {
            let log = StatusLog::new();
            let window = window_on_the_app(&log);
            if let Some(url) = &earlier {
                window.session.set_crashed_app_url(url.clone());
            }
            window.commit(&shell_page_url(LIFECYCLE_PAGE, false));

            window_crashed(&window.session, &log, &window.nav, None, Some("crashed"));

            assert_eq!(window.shell.shown(), [Shown::Page(LIFECYCLE_PAGE)]);
            assert_eq!(window.session.crashed_app_url(), earlier);
        }
    })
    .await;
}

/// MacOS names no reason, so the log says `unknown` and the
/// status has no message.
#[tokio::test(flavor = "multi_thread")]
async fn a_macos_window_crash_has_no_reason() {
    one_at_a_time(async {
        set_quiet_stderr(true);
        let log = StatusLog::new();
        let window = window_on_the_app(&log);
        let watch = watch_log();

        window_crashed(&window.session, &log, &window.nav, None, None);

        let replay = log.next(None, Duration::ZERO).await.items;
        assert_eq!(replay, [Status::bare(Phase::WindowCrashed)]);
        assert_eq!(replay[0].message, None);
        assert_eq!(window.shell.shown(), [Shown::Page(LIFECYCLE_PAGE)]);
        assert!(
            seen(&watch, "ERROR [renderer] process gone: unknown"),
            "{:#?}",
            watch.lines()
        );
    })
    .await;
}

/// Nothing is shown or recorded while the app quits; the
/// crash is still logged.
#[tokio::test(flavor = "multi_thread")]
async fn a_window_crash_while_quitting_shows_nothing() {
    one_at_a_time(async {
        set_quiet_stderr(true);
        let log = StatusLog::new();
        let window = window_on_the_app(&log);
        assert!(window.session.begin_quitting());
        let watch = watch_log();

        window_crashed(
            &window.session,
            &log,
            &window.nav,
            Some("a"),
            Some("crashed"),
        );

        assert_eq!(window.shell.shown(), []);
        assert!(log.next(None, Duration::ZERO).await.items.is_empty());
        assert_eq!(window.session.crashed_app_url(), None);
        assert!(!window.session.recovery_loading());
        let lines = watch.lines();
        assert!(
            seen(&watch, "ERROR [renderer] process gone: crashed"),
            "{lines:#?}"
        );
        assert!(
            !lines.iter().any(|line| line.contains("recovery screen")),
            "{lines:#?}"
        );
    })
    .await;
}

/// A window crash at the launcher shows the crash screen with no pick and
/// records no address, so its Retry shows the launcher again.
#[tokio::test(flavor = "multi_thread")]
async fn a_window_crash_at_the_launcher_retries_to_the_launcher() {
    one_at_a_time(async {
        set_quiet_stderr(true);
        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let suite = fx.suite();
        let window = TestWindow::suite(&fx, &suite);
        window.commit(&shell_page_url(LAUNCHER_PAGE, false));

        window_crashed(
            &window.session,
            &fx.log,
            &window.nav,
            suite.current().as_deref(),
            Some("crashed"),
        );

        assert_eq!(
            window.shell.shown().last(),
            Some(&Shown::Page(LIFECYCLE_PAGE))
        );
        assert_eq!(window.session.crashed_app_url(), None);

        suite.act(LifecycleAction::Retry, Sender::OtherPage);

        back_at_the_launcher(&window.shell).await;
        assert_eq!(
            window.shell.shown(),
            [Shown::Page(LIFECYCLE_PAGE), Shown::Page(LAUNCHER_PAGE)]
        );
        assert!(fx.runs().is_empty(), "{:?}", fx.runs());
    })
    .await;
}

/// A recovery screen that cannot be loaded is warned
/// about with the navigation's error.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_recovery_screen_after_a_window_crash_is_warned() {
    one_at_a_time(async {
        set_quiet_stderr(true);
        let log = StatusLog::new();
        let window = window_on_the_app(&log);
        window.shell.fail_screens("x");
        let watch = watch_log();

        window_crashed(&window.session, &log, &window.nav, None, Some("crashed"));

        assert_eq!(window.shell.shown(), []);
        assert!(
            seen(
                &watch,
                "WARN [renderer] Could not load the recovery screen: x"
            ),
            "{:#?}",
            watch.lines()
        );
    })
    .await;
}

// --- The quit ---

/// The status on the shutdown screen.
fn closing() -> Status {
    Status::new(Phase::ShuttingDown, "Closing application...")
}

/// The parts of a quit of `suite`, with `fx`'s log, from the window whose
/// session is `session`, within `limit`.
fn suite_quit(
    fx: &SuiteFixture,
    suite: &Arc<Suite>,
    session: &Arc<Session>,
    limit: Duration,
) -> QuitParts {
    QuitParts {
        session: Arc::clone(session),
        backend: None,
        suite: Some(Arc::clone(suite)),
        log: Arc::clone(&fx.log),
        shutdown_timeout: limit,
        installing: false,
        rt: Handle::current(),
    }
}

/// A suite of the shinylive app `a` and the R app `b`, with the fake
/// serving, its window, and `a` picked and shown, so the shared shinylive
/// server runs.
async fn a_picked() -> (SuiteFixture, Arc<Suite>, TestWindow) {
    let fx = SuiteFixture::with_apps(
        &["resources"],
        vec![shinylive_app("a"), native_app("b", "system")],
        json!({"mode": "serve"}),
    );
    let suite = fx.suite();
    let window = TestWindow::suite(&fx, &suite);
    suite.sw_cleared();
    suite.act(select("a"), Sender::Launcher);
    let url = nth_app(&window.shell, 1).await;
    window.commit(&url);
    (fx, suite, window)
}

/// A Quit while R packages install, with no server running,
/// shows the shutdown screen, and the exit's kill ends the installer.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_quit_during_an_install_shows_the_screen() {
    one_at_a_time(async {
        set_quiet_stderr(true);
        let log = StatusLog::new();
        let window = TestWindow::single(&log);
        let (installer, _pipes) =
            start_group(&ChildSpec::new("sleep").arg("30")).expect("sleep starts");
        let parts = QuitParts {
            session: Arc::clone(&window.session),
            backend: None,
            suite: None,
            log: Arc::clone(&log),
            shutdown_timeout: Duration::from_secs(5),
            installing: true,
            rt: Handle::current(),
        };
        let shown = Arc::new(Notify::new());
        let exits = Exits::default();
        let began = Instant::now();

        let run = run_quit(parts, Arc::clone(&shown), exits.exit());

        assert!(run.is_some());
        assert_eq!(window.shell.shown(), [Shown::Page(LIFECYCLE_PAGE)]);
        assert_eq!(statuses(&log).await, [closing()]);
        shown.notify_one();
        let exited = exits.first(LIMIT).await.expect("the exit");
        assert!(exited - began >= Duration::from_millis(700));
        let end = timeout(Duration::from_secs(5), installer.exited())
            .await
            .expect("the installer's group is killed");
        assert_eq!(end.signal.as_deref(), Some("SIGKILL"));
        sleep(SETTLE).await;
        assert_eq!(exits.calls().len(), 1);
    })
    .await;
}

/// The stop waits for the shutdown screen to load, and the
/// screen keeps the pick.
#[tokio::test(flavor = "multi_thread")]
async fn the_quit_stop_waits_for_the_screen() {
    one_at_a_time(async {
        set_quiet_stderr(true);
        let (fx, suite, window) = a_picked().await;
        let shown = Arc::new(Notify::new());
        let exits = Exits::default();
        let parts = suite_quit(&fx, &suite, &window.session, Duration::from_secs(5));

        let run = run_quit(parts, Arc::clone(&shown), exits.exit()).expect("a quit run");

        assert!(window.session.quitting());
        assert_eq!(
            window.shell.shown().last(),
            Some(&Shown::Startup("a".to_string()))
        );
        assert!(statuses(&fx.log).await.contains(&closing()));
        sleep(Duration::from_millis(500)).await;
        assert!(!run.stop_started());
        shown.notify_one();
        assert!(wait_until(|| run.stop_started(), Duration::from_millis(100)).await);
        exits.first(LIMIT).await.expect("the exit");
        finish(&suite, &fx).await;
    })
    .await;
}

/// With no finished load, the stop starts 2 s after the
/// screen's navigation.
#[tokio::test(flavor = "multi_thread")]
async fn the_quit_stop_starts_after_two_seconds_with_no_finish() {
    one_at_a_time(async {
        set_quiet_stderr(true);
        let (fx, suite, window) = a_picked().await;
        let exits = Exits::default();
        let parts = suite_quit(&fx, &suite, &window.session, Duration::from_secs(5));
        let began = Instant::now();

        let run = run_quit(parts, Arc::new(Notify::new()), exits.exit()).expect("a quit run");

        sleep((began + Duration::from_millis(1500)).saturating_duration_since(Instant::now()))
            .await;
        assert!(!run.stop_started());
        let by = (began + Duration::from_millis(2500)).saturating_duration_since(Instant::now());
        assert!(wait_until(|| run.stop_started(), by).await);
        exits.first(LIMIT).await.expect("the exit");
        finish(&suite, &fx).await;
    })
    .await;
}

/// The quit stops the current pick and the shared shinylive server before the
/// exit.
#[tokio::test(flavor = "multi_thread")]
async fn a_quit_stops_the_pick_and_the_shared_server_before_the_exit() {
    one_at_a_time(async {
        set_quiet_stderr(true);
        let (fx, suite, window) = a_picked().await;
        let shared = nth_app(&window.shell, 1).await.port().expect("a port");
        suite.act(back(), Sender::Menu);
        back_at_the_launcher(&window.shell).await;
        suite.act(select("b"), Sender::Launcher);
        let url = nth_app(&window.shell, 2).await;
        window.commit(&url);
        let b = run_of(&fx, "b").await;
        let watch = Arc::new(watch_log());
        let seen_at_exit = Arc::new(Mutex::new(None));
        let exit = {
            let (watch, seen_at_exit) = (Arc::clone(&watch), Arc::clone(&seen_at_exit));
            move || {
                let refused = std::net::TcpStream::connect((Ipv4Addr::LOCALHOST, shared)).is_err();
                *seen_at_exit.lock().unwrap() = Some((watch.lines(), refused));
            }
        };
        let shown = Arc::new(Notify::new());
        shown.notify_one();
        let parts = suite_quit(&fx, &suite, &window.session, Duration::from_secs(5));

        run_quit(parts, shown, exit).expect("a quit run");

        assert!(
            wait_until(|| seen_at_exit.lock().unwrap().is_some(), LIMIT).await,
            "no exit"
        );
        let (lines, refused) = seen_at_exit.lock().unwrap().take().expect("the exit");
        assert!(
            lines
                .iter()
                .any(|line| line == "INFO [lifecycle] app_exit: "),
            "{lines:#?}"
        );
        assert!(refused, "the shared server still answers on {shared}");
        assert!(!pid_alive(b.pid), "b still runs");
        finish(&suite, &fx).await;
    })
    .await;
}

/// A suite has something for a quit to stop while a pick's
/// own server runs or the shared shinylive server does.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_quit_must_stop_follows_the_servers() {
    one_at_a_time(async {
        set_quiet_stderr(true);
        let fx = SuiteFixture::new(json!({"mode": "serve"}));
        let suite = fx.suite();
        let window = TestWindow::suite(&fx, &suite);
        let parts = suite_quit(&fx, &suite, &window.session, Duration::from_secs(5));
        suite.sw_cleared();
        assert!(!suite.runs_anything());
        assert!(!parts.runs_anything());

        suite.act(select("dash"), Sender::Launcher);
        nth_app(&window.shell, 1).await;
        assert!(suite.runs_anything());
        assert!(parts.runs_anything());
        suite.act(back(), Sender::Menu);
        back_at_the_launcher(&window.shell).await;
        let dash = run_of(&fx, "dash").await;
        assert!(wait_until(|| !pid_alive(dash.pid), LIMIT).await);
        assert!(wait_until(|| !suite.runs_anything(), LIMIT).await);

        suite.act(select("a"), Sender::Launcher);
        nth_app(&window.shell, 2).await;
        suite.act(back(), Sender::Menu);
        back_at_the_launcher(&window.shell).await;
        assert!(suite.runs_anything());
        assert!(parts.runs_anything());

        suite.stop_all(LIMIT).await;
        assert!(!suite.runs_anything());
        assert!(!parts.runs_anything());
        finish(&suite, &fx).await;
    })
    .await;
}
