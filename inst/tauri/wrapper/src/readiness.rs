//! Waiting for the app's server to answer HTTP.

use std::io;
use std::net::Ipv4Addr;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::{Instant, sleep};

/// The path the probe asks for. No app serves it, so Shiny answers at once
/// with a 404 instead of running the app's UI function, which could take
/// longer than one attempt.
pub const READY_PATH: &str = "/__shinytauri_ready__";

/// The pause after a failed attempt.
pub const POLL_INTERVAL: Duration = Duration::from_millis(500);

/// The shortest and longest time one attempt may take.
const ATTEMPT_FLOOR: Duration = Duration::from_millis(1000);
const ATTEMPT_CAP: Duration = Duration::from_millis(8000);

/// How [`wait_for_server`] ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Readiness {
    Ready,
    TimedOut,
    Cancelled,
}

/// How long one attempt may take when `remaining` is left before the
/// deadline: the time left, but at least 1 s and at most 8 s.
pub fn attempt_limit(remaining: Duration) -> Duration {
    remaining.clamp(ATTEMPT_FLOOR, ATTEMPT_CAP)
}

/// A duration for messages, as shinyelectron's `formatSeconds` writes it:
/// rounded to a tenth of a second, as in `1.5 seconds` or `1 second`.
pub fn format_seconds(ms: u64) -> String {
    // Math.round(ms / 100), with a half rounded up, in whole numbers.
    let tenths = ms / 100 + u64::from(ms % 100 >= 50);
    let (whole, tenth) = (tenths / 10, tenths % 10);
    let number = if tenth == 0 {
        whole.to_string()
    } else {
        format!("{whole}.{tenth}")
    };
    let unit = if tenths == 10 { "second" } else { "seconds" };
    format!("{number} {unit}")
}

/// Ask `127.0.0.1:<port>` for [`READY_PATH`] until it answers HTTP, until
/// `timeout` has passed, or until `cancelled()`, which is checked before
/// every attempt, returns true. Any HTTP answer, a 404 included, means ready.
/// Only one attempt is open at a time: each runs under [`attempt_limit`], and
/// a failed one is followed by a pause of `interval`. Since an attempt gets
/// at least 1 s, the last one can end up to 1 s after `timeout`, as in
/// shinyelectron.
pub async fn wait_for_server(
    port: u16,
    timeout: Duration,
    interval: Duration,
    cancelled: impl Fn() -> bool,
) -> Readiness {
    let start = Instant::now();
    loop {
        if cancelled() {
            return Readiness::Cancelled;
        }
        let remaining = timeout.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            return Readiness::TimedOut;
        }
        let attempt = tokio::time::timeout(attempt_limit(remaining), answers_http(port));
        if let Ok(Ok(true)) = attempt.await {
            return Readiness::Ready;
        }
        sleep(interval).await;
    }
}

/// One attempt: send the probe request, then read the answer's first bytes.
async fn answers_http(port: u16) -> io::Result<bool> {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await?;
    let request =
        format!("GET {READY_PATH} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await?;
    let mut start = [0u8; 5];
    stream.read_exact(&mut start).await?;
    Ok(&start == b"HTTP/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use tokio::net::TcpListener;

    #[test]
    fn pinned_values() {
        assert_eq!(POLL_INTERVAL, Duration::from_millis(500));
        assert_eq!(READY_PATH, "/__shinytauri_ready__");
    }

    #[test]
    fn attempt_limit_bounds() {
        let ms = Duration::from_millis;
        assert_eq!(attempt_limit(ms(500)), ms(1000));
        assert_eq!(attempt_limit(ms(3000)), ms(3000));
        assert_eq!(attempt_limit(ms(20000)), ms(8000));
    }

    #[test]
    fn format_seconds_matches_shinyelectron() {
        assert_eq!(format_seconds(180000), "180 seconds");
        assert_eq!(format_seconds(1000), "1 second");
        assert_eq!(format_seconds(1500), "1.5 seconds");
        assert_eq!(format_seconds(150), "0.2 seconds");
        // Math.round rounds a half up; 1049 ms is 1 second, 1050 ms is not.
        assert_eq!(format_seconds(1049), "1 second");
        assert_eq!(format_seconds(1050), "1.1 seconds");
        assert_eq!(format_seconds(49), "0 seconds");
    }

    async fn listener() -> (TcpListener, u16) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        (listener, port)
    }

    /// Counts of the connections a test server has seen.
    #[derive(Default)]
    struct Connections {
        total: AtomicUsize,
        open: AtomicUsize,
        most_open: AtomicUsize,
    }

    /// Accepts every connection and never writes. With `hold_open`, each
    /// connection stays open until the client closes it; otherwise it is
    /// closed at once.
    fn serve_silently(listener: TcpListener, hold_open: bool) -> Arc<Connections> {
        let counts = Arc::new(Connections::default());
        let seen = counts.clone();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                seen.total.fetch_add(1, SeqCst);
                let open = seen.open.fetch_add(1, SeqCst) + 1;
                seen.most_open.fetch_max(open, SeqCst);
                let seen = seen.clone();
                tokio::spawn(async move {
                    if hold_open {
                        let mut buf = [0u8; 256];
                        while matches!(socket.read(&mut buf).await, Ok(n) if n > 0) {}
                    }
                    drop(socket);
                    seen.open.fetch_sub(1, SeqCst);
                });
            }
        });
        counts
    }

    #[tokio::test]
    async fn any_http_answer_is_ready() {
        let (listener, port) = listener().await;
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 1024];
            while !request.ends_with(b"\r\n\r\n") {
                let n = socket.read(&mut buf).await.unwrap();
                assert!(n > 0, "the probe closed before its request ended");
                request.extend_from_slice(&buf[..n]);
            }
            socket
                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                .await
                .unwrap();
            String::from_utf8(request).unwrap()
        });

        let result = wait_for_server(port, Duration::from_secs(5), POLL_INTERVAL, || false).await;
        assert_eq!(result, Readiness::Ready);
        let request = server.await.unwrap();
        assert_eq!(
            request.lines().next(),
            Some("GET /__shinytauri_ready__ HTTP/1.1")
        );
        assert_eq!(
            request,
            format!(
                "GET /__shinytauri_ready__ HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
            )
        );
    }

    #[tokio::test]
    async fn nothing_listening_times_out() {
        let port = listener().await.1;
        let started = std::time::Instant::now();
        let result =
            wait_for_server(port, Duration::from_millis(1200), POLL_INTERVAL, || false).await;
        assert_eq!(result, Readiness::TimedOut);
        let took = started.elapsed();
        assert!(
            took >= Duration::from_millis(1200),
            "gave up early: {took:?}"
        );
        assert!(took < Duration::from_secs(3), "took {took:?}");
    }

    #[tokio::test]
    async fn a_silent_server_gets_one_attempt_at_a_time() {
        let (listener, port) = listener().await;
        let counts = serve_silently(listener, true);
        let result =
            wait_for_server(port, Duration::from_millis(2500), POLL_INTERVAL, || false).await;
        assert_eq!(result, Readiness::TimedOut);
        let total = counts.total.load(SeqCst);
        assert!((1..=3).contains(&total), "{total} connections");
        assert_eq!(counts.most_open.load(SeqCst), 1);
    }

    #[tokio::test]
    async fn retries_every_interval() {
        let (listener, port) = listener().await;
        let counts = serve_silently(listener, false);
        let result =
            wait_for_server(port, Duration::from_millis(2200), POLL_INTERVAL, || false).await;
        assert_eq!(result, Readiness::TimedOut);
        // Give the server a moment to count the last connection.
        tokio::time::sleep(Duration::from_millis(100)).await;
        let total = counts.total.load(SeqCst);
        assert!((4..=6).contains(&total), "{total} connections");
    }

    #[tokio::test]
    async fn cancelled_stops_polling() {
        let (listener, port) = listener().await;
        let counts = serve_silently(listener, false);
        let result = wait_for_server(port, Duration::from_secs(5), POLL_INTERVAL, || true).await;
        assert_eq!(result, Readiness::Cancelled);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(counts.total.load(SeqCst), 0);
    }

    #[tokio::test]
    async fn cancelled_is_checked_before_each_attempt() {
        let (listener, port) = listener().await;
        let counts = serve_silently(listener, false);
        let checks = Cell::new(0);
        let cancelled = || {
            checks.set(checks.get() + 1);
            checks.get() == 3
        };
        let result = wait_for_server(port, Duration::from_secs(5), POLL_INTERVAL, cancelled).await;
        assert_eq!(result, Readiness::Cancelled);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(counts.total.load(SeqCst), 2);
    }
}
