//! The static server and the `shinylive` backend, checked with raw HTTP/1.1
//! requests.

use std::net::Ipv4Addr;
use std::path::Path;
use std::time::Duration;

use serde_json::json;
use shinytauri_wrapper::backend::shinylive::Shinylive;
use shinytauri_wrapper::backend::{Backend, StartError};
use shinytauri_wrapper::config::ShellConfig;
use shinytauri_wrapper::static_server::{RootIndex, StaticServer, serve_dir};
use shinytauri_wrapper::status::{Phase, Status, StatusLog};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

/// How long a test waits for an answer.
const LIMIT: Duration = Duration::from_secs(10);

const INDEX: &str = "<!doctype html>\n<title>Site</title>\n<p>Hello</p>\n";

/// Bytes that start like a gzip file.
const GZ: &[u8] = &[0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03];

/// A site with `index.html`, `sub/index.html` and `x.data.gz`.
fn site() -> TempDir {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let root = tmp.path();
    std::fs::write(root.join("index.html"), INDEX).expect("write index.html");
    std::fs::create_dir(root.join("sub")).expect("the sub folder");
    std::fs::write(root.join("sub").join("index.html"), "sub").expect("write sub/index.html");
    std::fs::write(root.join("x.data.gz"), GZ).expect("write x.data.gz");
    tmp
}

async fn serve(root: &Path) -> StaticServer {
    serve_dir(root, RootIndex::Required)
        .await
        .expect("the site is served")
}

/// A server's answer.
#[derive(Debug)]
struct Reply {
    status: u16,
    /// Names in lower case, in the order sent.
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

/// Sends `request` as it is to the server on `port` and reads the answer
/// until the server closes the connection.
async fn send(port: u16, request: &str) -> Reply {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .await
        .expect("connect to the server");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("send the request");
    let mut bytes = Vec::new();
    timeout(LIMIT, stream.read_to_end(&mut bytes))
        .await
        .expect("the server answers in time")
        .expect("read the answer");
    parse(&bytes)
}

fn parse(bytes: &[u8]) -> Reply {
    let end = bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or_else(|| panic!("no end of head in {:?}", String::from_utf8_lossy(bytes)));
    let head = std::str::from_utf8(&bytes[..end]).expect("the head is text");
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.split(' ').nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("no status in {head:?}"));
    let headers = lines
        .map(|line| {
            let (name, value) = line.split_once(':').expect("a header line");
            (name.to_ascii_lowercase(), value.trim().to_owned())
        })
        .collect();
    Reply {
        status,
        headers,
        body: bytes[end + 4..].to_vec(),
    }
}

/// A request that asks the server to close the connection after answering.
fn request(method: &str, target: &str, extra_headers: &str) -> String {
    format!(
        "{method} {target} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n{extra_headers}\r\n"
    )
}

async fn get(port: u16, target: &str) -> Reply {
    send(port, &request("GET", target, "")).await
}

/// The headers every answer carries.
fn assert_isolation_headers(reply: &Reply) {
    let expected = [
        ("cross-origin-opener-policy", "same-origin"),
        ("cross-origin-embedder-policy", "require-corp"),
        ("cross-origin-resource-policy", "cross-origin"),
        ("cache-control", "no-cache"),
    ];
    for (name, value) in expected {
        assert_eq!(reply.header(name), Some(value), "{name} in {reply:?}");
    }
}

#[tokio::test]
async fn get_serves_files_with_the_isolation_headers() {
    let site = site();
    let server = serve(site.path()).await;
    let reply = get(server.port, "/").await;
    assert_eq!(reply.status, 200);
    assert_isolation_headers(&reply);
    assert_eq!(
        reply.header("content-type"),
        Some("text/html; charset=utf-8")
    );
    assert_eq!(
        reply.header("content-length"),
        Some(INDEX.len().to_string().as_str())
    );
    assert_eq!(reply.body, INDEX.as_bytes());
    server.close().await;
}

#[tokio::test]
async fn head_has_the_headers_and_no_body() {
    let site = site();
    let server = serve(site.path()).await;
    let reply = send(server.port, &request("HEAD", "/", "")).await;
    assert_eq!(reply.status, 200);
    assert_isolation_headers(&reply);
    assert_eq!(
        reply.header("content-type"),
        Some("text/html; charset=utf-8")
    );
    assert_eq!(
        reply.header("content-length"),
        Some(INDEX.len().to_string().as_str())
    );
    assert!(reply.body.is_empty(), "a body: {reply:?}");
    server.close().await;
}

#[tokio::test]
async fn other_methods_get_405() {
    let site = site();
    let server = serve(site.path()).await;
    let reply = send(server.port, &request("POST", "/", "Content-Length: 0\r\n")).await;
    assert_eq!(reply.status, 405);
    assert_isolation_headers(&reply);
    server.close().await;
}

#[tokio::test]
async fn missing_files_get_404() {
    let site = site();
    let server = serve(site.path()).await;
    let reply = get(server.port, "/missing.js").await;
    assert_eq!(reply.status, 404);
    assert_isolation_headers(&reply);
    server.close().await;
}

#[tokio::test]
async fn a_traversal_gets_403() {
    let site = site();
    let server = serve(site.path()).await;
    let reply = send(
        server.port,
        "GET /../x HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert_eq!(reply.status, 403);
    assert_isolation_headers(&reply);
    assert_eq!(reply.header("content-length"), Some("0"));
    assert!(reply.body.is_empty(), "a body: {reply:?}");
    server.close().await;
}

#[tokio::test]
async fn a_folder_without_its_slash_is_redirected() {
    let site = site();
    let server = serve(site.path()).await;
    let reply = get(server.port, "/sub").await;
    assert_eq!(reply.status, 301);
    assert_eq!(reply.header("location"), Some("/sub/"));
    assert_isolation_headers(&reply);
    server.close().await;
}

#[tokio::test]
async fn compressed_files_are_sent_as_bytes() {
    let site = site();
    let server = serve(site.path()).await;
    let reply = send(
        server.port,
        &request("GET", "/x.data.gz", "Accept-Encoding: gzip, br\r\n"),
    )
    .await;
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.header("content-type"),
        Some("application/octet-stream")
    );
    assert_eq!(reply.header("content-encoding"), None);
    assert_eq!(reply.body, GZ);
    server.close().await;
}

#[tokio::test]
async fn range_is_ignored() {
    let site = site();
    let server = serve(site.path()).await;
    let reply = send(server.port, &request("GET", "/", "Range: bytes=0-1\r\n")).await;
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("content-range"), None);
    assert_eq!(reply.body, INDEX.as_bytes());
    server.close().await;
}

#[tokio::test]
async fn a_site_without_index_html_is_refused() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let err = serve_dir(tmp.path(), RootIndex::Required)
        .await
        .err()
        .expect("serve_dir refuses the site");
    assert!(err.to_string().contains("index.html"), "{err}");
}

/// The page of the app `a` in [`suite_site`].
const APP_INDEX: &str = "<!doctype html>\n<title>A</title>\n";

/// A suite's `shinylive-site`: `a/index.html` and
/// `shinylive/x.js`, and no `index.html` at its root.
fn suite_site() -> TempDir {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let root = tmp.path();
    for folder in ["a", "shinylive"] {
        std::fs::create_dir(root.join(folder)).expect("a site folder");
    }
    std::fs::write(root.join("a").join("index.html"), APP_INDEX).expect("write a/index.html");
    std::fs::write(root.join("shinylive").join("x.js"), "x").expect("write shinylive/x.js");
    tmp
}

/// A suite's site is served without a root `index.html`; its root
/// answers 404, as serve-static's did.
#[tokio::test]
async fn a_suite_site_serves_its_apps_without_a_root_index() {
    let site = suite_site();
    let server = serve_dir(site.path(), RootIndex::NotRequired)
        .await
        .expect("the suite's site is served");

    let root = get(server.port, "/").await;
    assert_eq!(root.status, 404);
    assert_isolation_headers(&root);
    let app = get(server.port, "/a/").await;
    assert_eq!(app.status, 200);
    assert_eq!(app.body, APP_INDEX.as_bytes());
    let bare = get(server.port, "/a").await;
    assert_eq!(bare.status, 301);
    assert_eq!(bare.header("location"), Some("/a/"));
    server.close().await;
}

/// `Shinylive::suite_site` serves the suite's site that
/// `Shinylive::new` refuses, and `port()` gives the bound server's port
/// until the stop.
#[tokio::test]
async fn the_suite_site_backend_needs_no_root_index() {
    let site = suite_site();
    let single = Shinylive::new(site.path().to_path_buf());
    let log = StatusLog::new();
    assert_eq!(single.start(log.clone()).await, Err(StartError::Reported));
    assert_eq!(single.port(), None);

    let suite = Shinylive::suite_site(site.path().to_path_buf());
    assert_eq!(suite.port(), None);
    let log = StatusLog::new();
    let port = suite.start(log.clone()).await.expect("the server starts");
    assert_eq!(suite.port(), Some(port));
    assert_eq!(get(port, "/a/").await.body, APP_INDEX.as_bytes());
    suite.stop(&log).await;
    assert_eq!(suite.port(), None);
    assert!(refuses_connections(port), "port {port} still answers");
}

/// Every status in the log.
async fn statuses(log: &StatusLog) -> Vec<Status> {
    log.next(Some(0), Duration::ZERO).await.items
}

/// Whether nothing listens on `port` any more. The connect blocks and so
/// gives the server's tasks no turn: the kernel completes it for a listener
/// that is still open, so only a server that is closed already refuses it.
fn refuses_connections(port: u16) -> bool {
    std::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err()
}

#[tokio::test]
async fn shinylive_backend_statuses() {
    let site = site();
    let backend = Backend::Shinylive(Shinylive::new(site.path().to_path_buf()));
    let log = StatusLog::new();
    assert!(!backend.is_running());

    let port = backend.start(log.clone()).await.expect("the server starts");
    assert_eq!(
        statuses(&log).await,
        [
            Status::new(Phase::StartingServer, "Starting server..."),
            Status::new(Phase::ServerReady, "Server ready"),
        ]
    );
    let reply = get(port, "/").await;
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, INDEX.as_bytes());
    assert!(backend.is_running());

    backend.stop(&log).await;
    assert_eq!(
        statuses(&log).await[2..],
        [
            Status::new(Phase::StoppingServer, "Stopping server..."),
            Status::bare(Phase::AppExit),
        ]
    );
    assert!(!backend.is_running());
    assert!(refuses_connections(port), "port {port} still answers");
}

fn shell_config(backend: &str) -> ShellConfig {
    serde_json::from_value(json!({
        "app_name": "Demo App",
        "app_slug": "demo-app",
        "backend": backend,
    }))
    .expect("a valid config")
}

#[tokio::test]
async fn backend_new_picks_the_backend_kind() {
    // The shinylive backend serves `<resources>/app`.
    let resources = tempfile::tempdir().expect("a temporary folder");
    let app = resources.path().join("app");
    std::fs::create_dir(&app).expect("the app folder");
    std::fs::write(app.join("index.html"), INDEX).expect("write index.html");
    let backend = Backend::new(
        &shell_config("shinylive"),
        resources.path(),
        resources.path(),
    );
    assert!(matches!(backend, Backend::Shinylive(_)));
    let log = StatusLog::new();
    let port = backend.start(log.clone()).await.expect("the server starts");
    assert_eq!(get(port, "/").await.body, INDEX.as_bytes());
    backend.stop(&log).await;

    let backend = Backend::new(
        &shell_config("native-r"),
        resources.path(),
        resources.path(),
    );
    assert!(matches!(backend, Backend::NativeR(_)));
}

#[tokio::test]
async fn shinylive_backend_reports_a_missing_site() {
    let empty = tempfile::tempdir().expect("a temporary folder");
    let backend = Shinylive::new(empty.path().to_path_buf());
    let log = StatusLog::new();
    assert_eq!(backend.start(log.clone()).await, Err(StartError::Reported));
    let all = statuses(&log).await;
    assert_eq!(all.len(), 2, "{all:?}");
    assert_eq!(
        all[0],
        Status::new(Phase::StartingServer, "Starting server...")
    );
    let error = &all[1];
    assert_eq!(error.phase, Phase::Error);
    let message = error.message.as_deref().expect("a message");
    assert!(message.contains("index.html"), "{message}");
    assert_eq!(error.detail, Some(json!({"error": message})), "{error:?}");
    assert!(!backend.is_running());
}
