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
    Canceled,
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
/// `timeout` has passed, or until `canceled()`, which is checked before
/// every attempt, returns true. Any HTTP answer, a 404 included, means ready.
/// Only one attempt is open at a time: each runs under [`attempt_limit`], and
/// a failed one is followed by a pause of `interval`. Since an attempt gets
/// at least 1 s, the last one can end up to 1 s after `timeout`, as in
/// shinyelectron.
pub async fn wait_for_server(
    port: u16,
    timeout: Duration,
    interval: Duration,
    canceled: impl Fn() -> bool,
) -> Readiness {
    let start = Instant::now();
    loop {
        if canceled() {
            return Readiness::Canceled;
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
#[path = "unit_tests/readiness.rs"]
mod tests;
