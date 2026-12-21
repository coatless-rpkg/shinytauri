use super::*;
use std::time::Instant;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Only a `server_crashed` over the app page, while the app is not
/// quitting, brings up the screen.
#[test]
fn a_crash_shows_the_screen_only_over_the_app_page() {
    assert!(server_crash_due(Phase::ServerCrashed, true, false));
    assert!(!server_crash_due(Phase::ServerCrashed, false, false));
    assert!(!server_crash_due(Phase::ServerCrashed, true, true));
    assert!(!server_crash_due(Phase::Error, true, false));
}

/// As upstream's `shouldShowWindowCrash`: not for a clean exit, not while
/// quitting, and not while the recovery screen itself loads.
#[test]
fn window_crash_rules_are_upstreams() {
    assert!(should_show_window_crash("crashed", false, false));
    assert!(should_show_window_crash("oom", false, false));
    assert!(!should_show_window_crash("clean-exit", false, false));
    assert!(!should_show_window_crash("crashed", true, false));
    assert!(!should_show_window_crash("crashed", false, true));
}

/// The systems' reasons in Electron's words
/// (`webkit2gtk-sys-3.1.0/src/lib.rs:297-299`).
#[test]
fn reasons_take_electrons_words() {
    assert_eq!(linux_reason(0), "crashed");
    assert_eq!(linux_reason(1), "oom");
    assert_eq!(linux_reason(2), "killed");
    assert_eq!(linux_reason(7), "abnormal-exit");

    assert_eq!(windows_reason(3), "crashed");
    assert_eq!(windows_reason(5), "oom");
    assert_eq!(windows_reason(2), "killed");
    assert_eq!(windows_reason(4), "launch-failed");
    assert_eq!(windows_reason(0), "abnormal-exit");
    assert_eq!(windows_reason(6), "abnormal-exit");
}

/// The render process is the window's; the browser
/// process ends it; an unresponsive page is left alone; every other
/// kind is a helper, named as its `COREWEBVIEW2_PROCESS_FAILED_KIND_`.
#[test]
fn windows_kinds() {
    assert_eq!(windows_failure(1), WindowsFailure::Renderer);
    assert_eq!(windows_failure(0), WindowsFailure::Browser);
    assert_eq!(windows_failure(2), WindowsFailure::Ignored);
    let helpers = [
        (3, "frame-render-process-exited"),
        (4, "utility-process-exited"),
        (5, "sandbox-helper-process-exited"),
        (6, "gpu-process-exited"),
        (7, "ppapi-plugin-process-exited"),
        (8, "ppapi-broker-process-exited"),
        (9, "unknown-process-exited"),
        (42, "unknown-process-exited"),
    ];
    for (kind, name) in helpers {
        assert_eq!(
            windows_failure(kind),
            WindowsFailure::Helper(name),
            "{kind}"
        );
    }
}

/// The line for a recovery screen that did not load.
#[test]
fn recovery_failure_line() {
    assert_eq!(
        recovery_failed_line("x"),
        "[renderer] Could not load the recovery screen: x"
    );
}

/// The other lines; the Windows ones run only on Windows.
#[test]
fn window_crash_lines_are_exact() {
    assert_eq!(gone_line("crashed"), "[renderer] process gone: crashed");
    assert_eq!(
        gone_line(UNKNOWN_REASON),
        "[renderer] process gone: unknown"
    );
    assert_eq!(
        gone_line(BROWSER_GONE),
        "[renderer] process gone: browser-process-exited"
    );
    assert_eq!(
        RECOVERY_NOT_SHOWN,
        "[renderer] The recovery screen could not be shown"
    );
    assert_eq!(
        helper_line("gpu-process-exited"),
        "[renderer] A helper process of the web view ended: gpu-process-exited"
    );
    assert_eq!(CANNOT_RECOVER, "The window cannot be recovered; quitting");
    assert_eq!(RETRY_WAIT, Duration::from_millis(2000));
    assert_eq!(RETRY_INTERVAL, Duration::from_millis(200));
}

/// A server that answers gets its page back, one
/// that does not gets a restart, and a quit or a canceled wait gets
/// nothing.
#[test]
fn retry_steps() {
    assert_eq!(retry_step(Readiness::Ready, false), RetryStep::LoadCrashed);
    assert_eq!(retry_step(Readiness::TimedOut, false), RetryStep::Restart);
    assert_eq!(retry_step(Readiness::Canceled, false), RetryStep::Nothing);
    for ready in [Readiness::Ready, Readiness::TimedOut, Readiness::Canceled] {
        assert_eq!(retry_step(ready, true), RetryStep::Nothing, "{ready:?}");
    }
}

/// A server on a free port that answers every request with a 404, as
/// Shiny answers the readiness path.
async fn answering_404() -> Url {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let port = listener.local_addr().expect("its address").port();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut request = Vec::new();
                let mut buf = [0u8; 1024];
                while !request.ends_with(b"\r\n\r\n") {
                    match socket.read(&mut buf).await {
                        Ok(n) if n > 0 => request.extend_from_slice(&buf[..n]),
                        _ => return,
                    }
                }
                let _ = socket
                    .write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n")
                    .await;
            });
        }
    });
    crashed_url(port)
}

fn crashed_url(port: u16) -> Url {
    Url::parse(&format!("http://127.0.0.1:{port}/")).expect("an app URL")
}

/// Retry probes the readiness path, and any HTTP answer, a 404
/// included, brings the crashed page back.
#[tokio::test]
async fn a_retry_loads_the_crashed_page_when_its_server_answers() {
    let url = answering_404().await;
    assert_eq!(check_crashed(&url, || false).await, RetryStep::LoadCrashed);
}

/// As `f22d49e:e2e-tests/tests/hardening.spec.js:217-235`, the address
/// stays while the server answers, so a second click finds the server too.
#[tokio::test]
async fn a_second_retry_after_a_crash_finds_the_server_too() {
    let url = answering_404().await;
    let session = Session::new();
    session.set_crashed_app_url(url.clone());
    for click in 1..=2 {
        assert_eq!(
            retry_crashed(&session, || false).await,
            Some((RetryStep::LoadCrashed, url.clone())),
            "click {click}"
        );
        assert_eq!(
            session.crashed_app_url(),
            Some(url.clone()),
            "click {click}"
        );
    }
}

/// A server that does not answer within 2 s gets a restart, and
/// its address is forgotten first.
#[tokio::test]
async fn a_retry_restarts_when_nothing_answers() {
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        listener.local_addr().expect("its address").port()
    };
    let url = crashed_url(port);
    let session = Session::new();
    session.set_crashed_app_url(url.clone());
    let began = Instant::now();

    let step = retry_crashed(&session, || false).await;

    assert_eq!(step, Some((RetryStep::Restart, url)));
    assert!(began.elapsed() >= RETRY_WAIT, "{:?}", began.elapsed());
    assert_eq!(session.crashed_app_url(), None);
    assert_eq!(retry_crashed(&session, || false).await, None);
}
