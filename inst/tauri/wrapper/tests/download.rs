//! The download client, the online check, the transfer and the install of a
//! runtime, run against the scripted server in `common::http` on 127.0.0.1.

mod common;

use std::ffi::OsString;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use shinytauri_wrapper::debug::watch_log;
use shinytauri_wrapper::download::{
    DownloadLimits, Failure, Fetched, Online, PART_MAX_AGE, check_online, client, error_chain,
    extract_command, fetch_to_file, install_runtime, is_tls_failure, move_into_place, sweep_parts,
};
use shinytauri_wrapper::process::{Cancel, cancel_pair};
use shinytauri_wrapper::r_launch::{Os, rscript_command};
use shinytauri_wrapper::runtime_manifest::{ArchiveKind, RuntimeManifest};
use shinytauri_wrapper::runtimes::{Lang, cached_executable, python_exe};
use tempfile::TempDir;
use tokio::time::{sleep, timeout};

use common::http::{Reply, Server, chunked, ok, redirect, serve, serve_tls, status};
use common::{part_siblings, sha256_hex, wait_until};

/// Default limits with plain HTTP allowed, for the server on 127.0.0.1.
fn local() -> DownloadLimits {
    DownloadLimits {
        allow_http: true,
        ..DownloadLimits::default()
    }
}

/// What one transfer gave, with every progress call it made.
struct Transfer {
    result: Result<Fetched, Failure>,
    calls: Vec<(u64, Option<u64>)>,
}

/// Fetches `url` into `dest` with a client built from `limits`.
async fn fetch_into(url: &str, limits: &DownloadLimits, dest: &Path, cancel: &Cancel) -> Transfer {
    let client = client(limits).expect("a client");
    let mut calls = Vec::new();
    let mut progress = |received: u64, total: Option<u64>| calls.push((received, total));
    let result = fetch_to_file(&client, url, limits, dest, &mut progress, cancel).await;
    Transfer { result, calls }
}

/// Fetches `url` into a new file in a new temp folder.
async fn fetch(url: &str, limits: &DownloadLimits) -> (TempDir, PathBuf, Transfer) {
    let dir = TempDir::new().unwrap();
    let dest = dir.path().join("runtime.tar.gz.download");
    let transfer = fetch_into(url, limits, &dest, &Cancel::never()).await;
    (dir, dest, transfer)
}

/// The reason and stderr of a failed transfer.
fn failed(result: Result<Fetched, Failure>) -> (String, String) {
    match result {
        Err(Failure::Failed { reason, stderr }) => (reason, stderr),
        Err(Failure::Cancelled) => panic!("cancelled, not failed"),
        Ok(fetched) => panic!("succeeded with {} bytes", fetched.bytes),
    }
}

/// A `https` URL with a typo: no port is above 65535.
const UNREADABLE: &str = "https://127.0.0.1:70000/R.tar.gz";

/// The text for [`UNREADABLE`].
fn unreadable_text() -> String {
    format!("Invalid download URL {UNREADABLE}: invalid port number")
}

/// A port on 127.0.0.1 that nothing listens on.
fn closed_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[tokio::test]
async fn plain_http_is_refused_unless_allowed() {
    let server = serve(vec![ok(b"abc")]);
    let url = server.url("/R.tar.gz");
    let (_dir, _dest, transfer) = fetch(&url, &DownloadLimits::default()).await;
    let (reason, _) = failed(transfer.result);
    assert_eq!(
        reason,
        format!("Refusing to download over plain HTTP: {url}")
    );
    assert_eq!(server.connections(), 0);
}

#[tokio::test]
async fn a_url_that_cannot_be_read_is_named() {
    for limits in [DownloadLimits::default(), local()] {
        let (_dir, dest, transfer) = fetch(UNREADABLE, &limits).await;
        let (reason, stderr) = failed(transfer.result);
        assert_eq!(reason, unreadable_text());
        assert_eq!(stderr, reason);
        assert!(!dest.exists(), "the archive was created");
    }
}

#[tokio::test]
async fn a_body_is_written_and_hashed() {
    let server = serve(vec![ok(b"abc")]);
    let (_dir, dest, transfer) = fetch(&server.url("/R.tar.gz"), &local()).await;
    let fetched = transfer
        .result
        .unwrap_or_else(|_| panic!("the transfer failed"));
    assert_eq!(std::fs::read(&dest).unwrap(), b"abc");
    assert_eq!(
        fetched.sha256,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(fetched.bytes, 3);
}

#[tokio::test]
async fn progress_reports_received_and_total() {
    let server = serve(vec![ok(&[7_u8; 1000])]);
    let (_dir, _dest, transfer) = fetch(&server.url("/R.tar.gz"), &local()).await;
    assert!(transfer.result.is_ok());
    assert_eq!(transfer.calls.last(), Some(&(1000, Some(1000))));
    assert!(
        transfer.calls.windows(2).all(|pair| pair[0].0 <= pair[1].0),
        "received fell: {:?}",
        transfer.calls
    );
}

#[tokio::test]
async fn no_content_length_gives_no_total() {
    let server = serve(vec![chunked(&[b"ab", b"cde", b"f"])]);
    let (_dir, dest, transfer) = fetch(&server.url("/R.tar.gz"), &local()).await;
    assert_eq!(
        transfer.result.unwrap_or_else(|_| panic!("failed")).bytes,
        6
    );
    assert_eq!(std::fs::read(&dest).unwrap(), b"abcdef");
    assert!(!transfer.calls.is_empty());
    assert!(
        transfer.calls.iter().all(|(_, total)| total.is_none()),
        "{:?}",
        transfer.calls
    );
}

#[tokio::test]
async fn five_redirects_are_followed() {
    let mut replies: Vec<Reply> = (0..5).map(|_| redirect("/next")).collect();
    replies.push(ok(b"abc"));
    let server = serve(replies);
    let (_dir, dest, transfer) = fetch(&server.url("/R.tar.gz"), &local()).await;
    assert!(transfer.result.is_ok());
    assert_eq!(std::fs::read(&dest).unwrap(), b"abc");
    assert_eq!(server.requests().len(), 6);
}

#[tokio::test]
async fn six_redirects_are_too_many() {
    let mut replies: Vec<Reply> = (0..6).map(|_| redirect("/next")).collect();
    replies.push(ok(b"abc"));
    let server = serve(replies);
    let (_dir, _dest, transfer) = fetch(&server.url("/R.tar.gz"), &local()).await;
    let (reason, stderr) = failed(transfer.result);
    assert_eq!(reason, "Too many redirects while downloading runtime");
    assert_eq!(stderr, reason);
    assert_eq!(server.requests().len(), 6);
}

#[tokio::test]
async fn a_status_other_than_200_fails() {
    for code in [404, 206] {
        let server = serve(vec![status(code)]);
        let (_dir, _dest, transfer) = fetch(&server.url("/R.tar.gz"), &local()).await;
        let (reason, stderr) = failed(transfer.result);
        assert_eq!(reason, format!("Download failed with status {code}"));
        assert_eq!(stderr, reason);
    }
}

#[tokio::test]
async fn a_stalled_body_reports_the_stall() {
    let server = serve(vec![Reply::Hold]);
    let limits = DownloadLimits {
        stall: Duration::from_millis(100),
        ..local()
    };
    let (_dir, _dest, transfer) = timeout(
        Duration::from_secs(5),
        fetch(&server.url("/R.tar.gz"), &limits),
    )
    .await
    .expect("the stall limit ends the transfer");
    let (reason, stderr) = failed(transfer.result);
    assert_eq!(reason, "Download stalled: no data for 0.1 seconds");
    assert_eq!(stderr, reason);
}

#[tokio::test]
async fn an_early_end_reports_the_bytes() {
    let server = serve(vec![Reply::Cut {
        head: b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\nConnection: close\r\n\r\n".to_vec(),
        body: vec![7_u8; 500],
    }]);
    let (_dir, _dest, transfer) = fetch(&server.url("/R.tar.gz"), &local()).await;
    let (reason, stderr) = failed(transfer.result);
    assert_eq!(reason, "Download ended early: received 500 of 1000 bytes");
    // The chain: reqwest's own text first, then its causes.
    assert!(
        stderr.starts_with("error decoding response body: "),
        "{stderr}"
    );
    assert_ne!(stderr, reason);
}

#[tokio::test]
async fn a_refused_connection_gives_the_os_cause() {
    let url = format!("http://127.0.0.1:{}/R.tar.gz", closed_port());
    let (_dir, _dest, transfer) = fetch(&url, &local()).await;
    let (reason, stderr) = failed(transfer.result);
    assert!(reason.contains("os error"), "{reason}");
    assert_eq!(stderr, reason);
}

#[tokio::test]
async fn the_user_agent_is_shinytauri() {
    let server = serve(vec![ok(b"abc")]);
    let (_dir, _dest, transfer) = fetch(&server.url("/R.tar.gz"), &local()).await;
    assert!(transfer.result.is_ok());
    let head = server.requests()[0].to_ascii_lowercase();
    assert!(head.contains("\r\nuser-agent: shinytauri\r\n"), "{head}");
}

#[tokio::test]
async fn cancel_aborts_the_transfer() {
    let server = serve(vec![Reply::Hold]);
    let dir = TempDir::new().unwrap();
    let dest = dir.path().join("runtime.tar.gz.download");
    let (handle, cancel) = cancel_pair();
    tokio::spawn(async move {
        sleep(Duration::from_millis(200)).await;
        handle.cancel();
    });
    let transfer = timeout(
        Duration::from_secs(2),
        fetch_into(&server.url("/R.tar.gz"), &local(), &dest, &cancel),
    )
    .await
    .expect("the cancel ends the transfer");
    assert!(matches!(transfer.result, Err(Failure::Cancelled)));
}

/// A `200` head announcing 1000 bytes, then the first 10 of them, then
/// nothing: the transfer waits inside the body.
fn stalled_body() -> Reply {
    Reply::Stall {
        head: b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\nConnection: close\r\n\r\n".to_vec(),
        body: vec![7_u8; 10],
    }
}

#[tokio::test]
async fn a_body_that_stops_coming_reports_the_stall() {
    let server = serve(vec![stalled_body()]);
    let limits = DownloadLimits {
        stall: Duration::from_millis(100),
        ..local()
    };
    let (_dir, _dest, transfer) = timeout(
        Duration::from_secs(5),
        fetch(&server.url("/R.tar.gz"), &limits),
    )
    .await
    .expect("the stall limit ends the transfer");
    let (reason, stderr) = failed(transfer.result);
    assert_eq!(reason, "Download stalled: no data for 0.1 seconds");
    assert_eq!(stderr, reason);
    // The first bytes arrived, so the limit struck while the body was read.
    assert_eq!(transfer.calls.last(), Some(&(10, Some(1000))));
}

/// A `200` head announcing `length` bytes.
fn head_of(length: usize) -> Vec<u8> {
    format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n").into_bytes()
}

/// Each part comes well within the stall limit, the whole body well after
/// it.
#[tokio::test]
async fn a_slow_steady_body_is_not_a_stall() {
    let server = serve(vec![Reply::Paced {
        head: head_of(20),
        head_after: Duration::ZERO,
        parts: vec![(Duration::from_millis(30), b"x".to_vec()); 20],
    }]);
    let limits = DownloadLimits {
        stall: Duration::from_millis(200),
        ..local()
    };
    let started = Instant::now();
    let (_dir, dest, transfer) = timeout(
        Duration::from_secs(5),
        fetch(&server.url("/R.tar.gz"), &limits),
    )
    .await
    .expect("the body ends the transfer");
    let took = started.elapsed();
    let fetched = transfer
        .result
        .unwrap_or_else(|failure| panic!("the transfer failed: {failure:?}"));
    assert_eq!(fetched.bytes, 20);
    assert_eq!(std::fs::read(&dest).unwrap(), [b'x'; 20]);
    assert_eq!(transfer.calls.last(), Some(&(20, Some(20))));
    // The server waited 20 x 30 ms, so the limit was passed in all.
    assert!(took >= Duration::from_millis(600), "{took:?}");
}

/// The head comes 600 ms after the request and the body 600 ms after
/// the head. Neither wait reaches the 1 s limit, but no data comes within
/// 1 s of the request, as the head does not restart the count.
#[tokio::test]
async fn a_late_head_counts_toward_the_stall() {
    let server = serve(vec![Reply::Paced {
        head: head_of(3),
        head_after: Duration::from_millis(600),
        parts: vec![(Duration::from_millis(600), b"abc".to_vec())],
    }]);
    let limits = DownloadLimits {
        stall: Duration::from_secs(1),
        ..local()
    };
    let (_dir, _dest, transfer) = timeout(
        Duration::from_secs(5),
        fetch(&server.url("/R.tar.gz"), &limits),
    )
    .await
    .expect("the stall limit ends the transfer");
    let (reason, stderr) = failed(transfer.result);
    assert_eq!(reason, "Download stalled: no data for 1 second");
    assert_eq!(stderr, reason);
    assert!(transfer.calls.is_empty(), "{:?}", transfer.calls);
    assert_eq!(server.connections(), 1);
}

#[tokio::test]
async fn cancel_aborts_the_transfer_inside_the_body() {
    let server = serve(vec![stalled_body()]);
    let dir = TempDir::new().unwrap();
    let dest = dir.path().join("runtime.tar.gz.download");
    let (handle, cancel) = cancel_pair();
    tokio::spawn(async move {
        sleep(Duration::from_millis(200)).await;
        handle.cancel();
    });
    let transfer = timeout(
        Duration::from_secs(2),
        fetch_into(&server.url("/R.tar.gz"), &local(), &dest, &cancel),
    )
    .await
    .expect("the cancel ends the transfer");
    assert!(matches!(transfer.result, Err(Failure::Cancelled)));
    assert_eq!(transfer.calls.last(), Some(&(10, Some(1000))));
}

#[tokio::test]
async fn an_existing_archive_is_not_reused() {
    let server = serve(vec![ok(b"abc")]);
    let dir = TempDir::new().unwrap();
    let dest = dir.path().join("runtime.tar.gz.download");
    std::fs::write(&dest, b"old").unwrap();
    let transfer = fetch_into(&server.url("/R.tar.gz"), &local(), &dest, &Cancel::never()).await;
    let (reason, _) = failed(transfer.result);
    let prefix = format!("Could not create {}: ", dest.display());
    assert!(reason.starts_with(&prefix), "{reason}");
    assert_eq!(std::fs::read(&dest).unwrap(), b"old");
    assert_eq!(server.connections(), 0);
}

#[tokio::test]
async fn any_http_answer_means_online() {
    let server = serve(vec![status(500)]);
    let online = check_online(&server.url("/R.tar.gz?x=1"), &local()).await;
    assert!(matches!(online, Online::Yes));
    let requests = server.requests();
    assert_eq!(requests[0].lines().next(), Some("GET / HTTP/1.1"));
}

#[tokio::test]
async fn the_online_check_does_not_follow_redirects() {
    let server = serve(vec![redirect("/x")]);
    let online = check_online(&server.url("/R.tar.gz"), &local()).await;
    assert!(matches!(online, Online::Yes));
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn the_online_check_refuses_plain_http() {
    let server = serve(vec![status(200)]);
    let url = server.url("/R.tar.gz");
    let online = check_online(&url, &DownloadLimits::default()).await;
    assert_eq!(
        online,
        Online::Failed(format!("Refusing to download over plain HTTP: {url}"))
    );
    assert_eq!(server.connections(), 0);
}

#[tokio::test]
async fn the_online_check_names_a_url_that_cannot_be_read() {
    for limits in [DownloadLimits::default(), local()] {
        assert_eq!(
            check_online(UNREADABLE, &limits).await,
            Online::Failed(unreadable_text())
        );
    }
}

#[tokio::test]
async fn nothing_listening_means_offline() {
    let url = format!("http://127.0.0.1:{}/R.tar.gz", closed_port());
    assert!(matches!(check_online(&url, &local()).await, Online::No));
}

#[tokio::test]
async fn a_silent_server_is_offline_after_the_limit() {
    let server = serve(vec![Reply::Hold]);
    let limits = DownloadLimits {
        online: Duration::from_millis(500),
        ..local()
    };
    let online = timeout(
        Duration::from_secs(3),
        check_online(&server.url("/R.tar.gz"), &limits),
    )
    .await
    .expect("the online limit ends the check");
    assert!(matches!(online, Online::No));
}

#[tokio::test]
async fn a_tls_failure_is_not_offline() {
    let server = serve_tls(status(200));
    let url = format!("https://127.0.0.1:{}/", server.port);
    let limits = DownloadLimits::default();
    match check_online(&url, &limits).await {
        // rustls's text for a refused certificate, so the failure came from
        // the handshake and not from building the client.
        Online::Failed(chain) => assert!(chain.contains("invalid peer certificate"), "{chain}"),
        Online::Yes => panic!("online, though no trust store holds the certificate"),
        Online::No => panic!("offline, though the server answered the handshake"),
    }
    // The same request with the download client: the error the check
    // classified holds the rustls error.
    let err = client(&limits)
        .expect("a client")
        .get(&url)
        .send()
        .await
        .expect_err("the fixture certificate is not trusted");
    assert!(is_tls_failure(&err), "{}", error_chain(&err));
    assert!(server.connections() >= 2);
}

// Installing a runtime: the transfer, the checksum, the extraction with the
// system tools, the staging folder and the move into place.

/// The R version every install test names.
const R_VERSION: &str = "4.6.2";

/// A temporary home whose runtime goes to `runtimes/R-4.6.2`, which does
/// not exist yet.
struct Home {
    _dir: TempDir,
    install_path: PathBuf,
}

fn home() -> Home {
    let dir = TempDir::new().unwrap();
    let install_path = dir.path().join("runtimes").join(format!("R-{R_VERSION}"));
    Home {
        _dir: dir,
        install_path,
    }
}

/// `<install_path><suffix>`, a sibling of `install_path`.
fn sibling(install_path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(install_path.as_os_str());
    name.push(suffix);
    PathBuf::from(name)
}

/// Where `Rscript` sits in an R runtime folder on this system:
/// `portable-r-4.6.2/bin/<Rscript>`, or `bin/Rscript` on Linux, the only
/// form looked for there (runtimes:105-111).
fn r_exe(folder: &Path) -> PathBuf {
    let bin = if cfg!(target_os = "linux") {
        folder.join("bin")
    } else {
        folder.join(format!("portable-r-{R_VERSION}")).join("bin")
    };
    bin.join(rscript_command(Os::current()))
}

/// Puts the fake Rscript into `folder` as an R runtime holds it.
fn r_layout(folder: &Path) {
    let exe = r_exe(folder);
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::copy(common::built_fake(), &exe).unwrap();
}

/// Where the interpreter sits in a python-build-standalone folder:
/// `python/python.exe` on Windows, `python/bin/python3` elsewhere.
fn python_exe_in(folder: &Path) -> PathBuf {
    let os = Os::current();
    let python = folder.join("python");
    match os {
        Os::Windows => python.join(python_exe(os)),
        Os::Mac | Os::Linux => python.join("bin").join(python_exe(os)),
    }
}

/// The bytes of the archive `name` of what `fill` puts into a new folder,
/// packed by `pack`. The name keeps its suffix, which `zip` would otherwise
/// add.
fn archive_of(name: &str, fill: impl FnOnce(&Path), pack: fn(&Path, &Path)) -> Vec<u8> {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("root");
    std::fs::create_dir(&root).unwrap();
    fill(&root);
    let out = dir.path().join(name);
    pack(&root, &out);
    std::fs::read(&out).unwrap()
}

/// A gzipped tarball of what `fill` puts into a new folder.
fn tarball_of(fill: impl FnOnce(&Path)) -> Vec<u8> {
    archive_of("runtime.tar.gz", fill, common::tarball)
}

/// An R manifest for the tarball at `/portable-r-4.6.2.tar.gz` on `server`.
fn r_manifest(server: &Server, install_path: &Path, sha256: Option<String>) -> RuntimeManifest {
    RuntimeManifest {
        language: Lang::R,
        version: Some(R_VERSION.to_owned()),
        download_url: server.url(&format!("/portable-r-{R_VERSION}.tar.gz")),
        install_path: install_path.to_path_buf(),
        sha256,
    }
}

/// What one install gave, with every report it sent.
struct Install {
    result: Result<PathBuf, Failure>,
    reports: Vec<(String, i64)>,
}

/// Installs `manifest` on this system within `limits`.
async fn install(manifest: &RuntimeManifest, limits: &DownloadLimits, cancel: &Cancel) -> Install {
    let client = client(limits).expect("a client");
    let mut reports = Vec::new();
    let mut report = |text: String, percent: i64| reports.push((text, percent));
    let result = install_runtime(
        manifest,
        Os::current(),
        &client,
        limits,
        &mut report,
        cancel,
    )
    .await;
    Install { result, reports }
}

/// The executable an install gave.
fn installed(result: Result<PathBuf, Failure>) -> PathBuf {
    match result {
        Ok(exe) => exe,
        Err(Failure::Failed { reason, .. }) => panic!("the install failed: {reason}"),
        Err(Failure::Cancelled) => panic!("the install was cancelled"),
    }
}

/// The reason an install failed.
fn install_failed(result: Result<PathBuf, Failure>) -> String {
    match result {
        Err(Failure::Failed { reason, .. }) => reason,
        Err(Failure::Cancelled) => panic!("cancelled, not failed"),
        Ok(exe) => panic!("installed {}", exe.display()),
    }
}

/// `(text, percent)` pairs as the reports hold them.
fn reports(list: &[(&str, i64)]) -> Vec<(String, i64)> {
    list.iter()
        .map(|(text, percent)| ((*text).to_owned(), *percent))
        .collect()
}

#[tokio::test]
async fn installs_a_tarball_with_a_checksum() {
    let archive = tarball_of(r_layout);
    let server = serve(vec![ok(&archive)]);
    let home = home();
    let manifest = r_manifest(&server, &home.install_path, Some(sha256_hex(&archive)));
    let install = install(&manifest, &local(), &Cancel::never()).await;
    assert_eq!(installed(install.result), r_exe(&home.install_path));

    let all = install.reports;
    let tail = reports(&[
        ("Verifying download integrity...", -1),
        ("Extracting R runtime...", -1),
        ("R runtime ready", 100),
    ]);
    assert!(all.len() > 1 + tail.len(), "{all:?}");
    assert_eq!(all[0], ("Downloading R runtime...".to_owned(), -1));
    let (progress, end) = all[1..].split_at(all.len() - 1 - tail.len());
    assert_eq!(end, tail);
    let percents: Vec<i64> = progress
        .iter()
        .map(|(text, percent)| {
            assert_eq!(text, &format!("Downloading R runtime... {percent}%"));
            *percent
        })
        .collect();
    assert!(
        percents.windows(2).all(|pair| pair[0] < pair[1]),
        "{percents:?}"
    );
    assert_eq!(percents.last(), Some(&100));
    assert!(part_siblings(&home.install_path).is_empty());
}

#[tokio::test]
async fn the_checksum_compare_ignores_case() {
    let archive = tarball_of(r_layout);
    let server = serve(vec![ok(&archive)]);
    let home = home();
    let upper = sha256_hex(&archive).to_ascii_uppercase();
    let manifest = r_manifest(&server, &home.install_path, Some(upper));
    let install = install(&manifest, &local(), &Cancel::never()).await;
    assert_eq!(installed(install.result), r_exe(&home.install_path));
}

#[tokio::test]
async fn a_checksum_mismatch_fails_and_cleans_up() {
    let archive = tarball_of(r_layout);
    let server = serve(vec![ok(&archive)]);
    let home = home();
    let wrong = "0123456789ABCDEF".repeat(4);
    let manifest = r_manifest(&server, &home.install_path, Some(wrong.clone()));
    let install = install(&manifest, &local(), &Cancel::never()).await;
    assert_eq!(
        install_failed(install.result),
        format!(
            "Download integrity check failed.\n\nExpected SHA-256: {wrong}\nActual SHA-256:   {}\n\n\
             The download may be corrupted or tampered with.",
            sha256_hex(&archive)
        )
    );
    assert!(!home.install_path.exists());
    assert!(part_siblings(&home.install_path).is_empty());
}

#[tokio::test]
async fn no_checksum_skips_verifying() {
    let archive = tarball_of(r_layout);
    let server = serve(vec![ok(&archive)]);
    let home = home();
    let manifest = r_manifest(&server, &home.install_path, None);
    let install = install(&manifest, &local(), &Cancel::never()).await;
    assert_eq!(installed(install.result), r_exe(&home.install_path));
    assert!(
        install
            .reports
            .iter()
            .all(|(text, _)| text != "Verifying download integrity..."),
        "{:?}",
        install.reports
    );
    assert_eq!(
        install.reports.last(),
        Some(&("R runtime ready".to_owned(), 100))
    );
}

#[tokio::test]
async fn an_archive_without_the_executable_fails() {
    let archive = tarball_of(|root| {
        std::fs::create_dir(root.join("other")).unwrap();
        std::fs::write(root.join("other").join("file"), b"x").unwrap();
    });
    let server = serve(vec![ok(&archive)]);
    let home = home();
    let manifest = r_manifest(&server, &home.install_path, None);
    let install = install(&manifest, &local(), &Cancel::never()).await;
    assert_eq!(
        install_failed(install.result),
        format!(
            "R was extracted to {} but the executable was not found",
            home.install_path.display()
        )
    );
    assert!(!home.install_path.exists());
    assert!(part_siblings(&home.install_path).is_empty());
}

#[tokio::test]
async fn a_corrupt_archive_names_the_tool() {
    let server = serve(vec![ok(b"not a tarball")]);
    let home = home();
    let manifest = r_manifest(&server, &home.install_path, None);
    let install = install(&manifest, &local(), &Cancel::never()).await;
    let reason = install_failed(install.result);
    let tar = extract_command(
        ArchiveKind::TarGz,
        Path::new("a"),
        Path::new("s"),
        Os::current(),
    )
    .program;
    let prefix = format!("{} -xzf ", Path::new(&tar).display());
    assert!(reason.starts_with(&prefix), "{reason}");
    assert!(reason.contains("Exit code: "), "{reason}");
    assert!(
        reason.contains("Output:\n") || reason.contains("(no output captured)"),
        "{reason}"
    );
    assert!(!home.install_path.exists());
    assert!(part_siblings(&home.install_path).is_empty());
}

#[tokio::test]
async fn zip_archives_extract() {
    if !common::zip_tools_exist() {
        eprintln!("skipped: no zip and unzip, or no tar.exe on Windows");
        return;
    }
    let archive = archive_of(
        "runtime.zip",
        |root| {
            let exe = python_exe_in(root);
            std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
            std::fs::write(&exe, b"python").unwrap();
        },
        common::zip_archive,
    );
    let server = serve(vec![ok(&archive)]);
    let dir = TempDir::new().unwrap();
    let install_path = dir.path().join("runtimes").join("Python-3.14.10");
    let manifest = RuntimeManifest {
        language: Lang::Python,
        version: Some("3.14.10".to_owned()),
        download_url: server.url("/cpython-3.14.10.zip"),
        install_path: install_path.clone(),
        sha256: None,
    };
    let install = install(&manifest, &local(), &Cancel::never()).await;
    assert_eq!(installed(install.result), python_exe_in(&install_path));
    assert_eq!(
        install.reports.last(),
        Some(&("Python runtime ready".to_owned(), 100))
    );
    assert!(part_siblings(&install_path).is_empty());
}

#[tokio::test]
async fn a_folder_in_the_way_is_reported() {
    let archive = tarball_of(r_layout);
    let server = serve(vec![ok(&archive)]);
    let home = home();
    std::fs::create_dir_all(&home.install_path).unwrap();
    let readme = home.install_path.join("readme");
    std::fs::write(&readme, b"mine").unwrap();
    let manifest = r_manifest(&server, &home.install_path, None);
    let install = install(&manifest, &local(), &Cancel::never()).await;
    assert_eq!(
        install_failed(install.result),
        format!(
            "R runtime folder {} exists but holds no {}. Delete it and try again.",
            home.install_path.display(),
            rscript_command(Os::current())
        )
    );
    assert_eq!(std::fs::read(&readme).unwrap(), b"mine");
    assert!(part_siblings(&home.install_path).is_empty());
}

#[tokio::test]
async fn a_runtime_that_appeared_meanwhile_is_used() {
    let home = home();
    let staging = sibling(&home.install_path, ".part-1-0000000000000001");
    r_layout(&staging);
    r_layout(&home.install_path);
    let moved = move_into_place(
        &staging,
        &home.install_path,
        Lang::R,
        Os::current(),
        &local(),
        &Cancel::never(),
    )
    .await;
    assert_eq!(installed(moved), r_exe(&home.install_path));
    assert!(!staging.exists());
}

/// Makes `folder` read-only until dropped, so that a rename or a delete
/// inside it fails with `PermissionDenied`.
#[cfg(unix)]
struct ReadOnly(PathBuf);

#[cfg(unix)]
impl ReadOnly {
    fn new(folder: &Path) -> ReadOnly {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o555)).unwrap();
        ReadOnly(folder.to_path_buf())
    }
}

#[cfg(unix)]
impl Drop for ReadOnly {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        // The temp folder's clean-up needs to write here again.
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

/// On Windows a refused rename is tried again until `rename_retry` has passed,
/// and a cancel between tries ends it. A read-only parent folder stands in for
/// the virus scanner, as it makes the rename fail with `PermissionDenied` on
/// Unix too; the move is asked for Windows' layout.
#[cfg(unix)]
#[tokio::test]
async fn a_refused_rename_is_tried_again_on_windows() {
    // SAFETY: geteuid only reads this process's user id.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: root may rename inside a read-only folder");
        return;
    }
    let home = home();
    let staging = sibling(&home.install_path, ".part-1-0000000000000002");
    std::fs::create_dir_all(&staging).unwrap();
    let _read_only = ReadOnly::new(home.install_path.parent().unwrap());
    let limits = DownloadLimits {
        rename_retry: Duration::from_millis(300),
        ..local()
    };
    let move_for = |os: Os, cancel: Cancel| {
        let (staging, install_path, limits) = (&staging, &home.install_path, &limits);
        async move {
            let started = std::time::Instant::now();
            let moved = move_into_place(staging, install_path, Lang::R, os, limits, &cancel).await;
            (moved, started.elapsed())
        }
    };
    let prefix = format!(
        "Could not move {} to {}: ",
        staging.display(),
        home.install_path.display()
    );

    let (moved, took) = move_for(Os::Windows, Cancel::never()).await;
    let reason = install_failed(moved);
    assert!(reason.starts_with(&prefix), "{reason}");
    assert!(reason.contains("os error"), "{reason}");
    assert!(took >= Duration::from_millis(300), "{took:?}");

    // Elsewhere the first refusal is final.
    let (moved, took) = move_for(Os::current(), Cancel::never()).await;
    assert!(install_failed(moved).starts_with(&prefix));
    assert!(took < Duration::from_millis(300), "{took:?}");

    let (handle, cancel) = cancel_pair();
    handle.cancel();
    let (moved, _) = move_for(Os::Windows, cancel).await;
    assert!(matches!(moved, Err(Failure::Cancelled)));
    assert!(staging.is_dir(), "the caller deletes the staging folder");
}

#[tokio::test]
async fn a_leftover_staging_folder_is_never_used() {
    // A first launch killed after its extraction left a staging folder
    // that holds an executable.
    let home = home();
    let leftover = sibling(&home.install_path, ".part-1-0000000000000000");
    r_layout(&leftover);
    assert_eq!(
        cached_executable(Lang::R, &home.install_path, Os::current()),
        None
    );
    let archive = tarball_of(r_layout);
    let server = serve(vec![ok(&archive)]);
    let manifest = r_manifest(&server, &home.install_path, None);
    let install = install(&manifest, &local(), &Cancel::never()).await;
    assert_eq!(installed(install.result), r_exe(&home.install_path));
    assert_eq!(server.requests().len(), 1);
    assert!(r_exe(&leftover).is_file(), "the fresh leftover was swept");
}

#[test]
fn sweep_removes_only_old_part_entries() {
    let home = home();
    let install_path = &home.install_path;
    let folder = sibling(install_path, ".part-1-a");
    std::fs::create_dir_all(folder.join("bin")).unwrap();
    std::fs::write(folder.join("bin").join("Rscript"), b"x").unwrap();
    let file = sibling(install_path, ".part-2-b.download");
    std::fs::write(&file, b"x").unwrap();
    let other = sibling(install_path, "-other");
    std::fs::write(&other, b"x").unwrap();
    std::fs::create_dir(install_path).unwrap();

    let now = SystemTime::now();
    assert_eq!(
        sweep_parts(install_path, PART_MAX_AGE, now),
        Vec::<PathBuf>::new()
    );
    for kept in [&folder, &file, &other, install_path] {
        assert!(kept.exists(), "{} went", kept.display());
    }

    let later = now + Duration::from_secs(25 * 60 * 60);
    let mut deleted = sweep_parts(install_path, PART_MAX_AGE, later);
    deleted.sort();
    let mut expected = vec![folder.clone(), file.clone()];
    expected.sort();
    assert_eq!(deleted, expected);
    assert!(!folder.exists());
    assert!(!file.exists());
    assert!(other.exists());
    assert!(install_path.exists());
}

#[tokio::test]
async fn a_cancel_during_the_transfer_leaves_nothing() {
    let server = serve(vec![Reply::Hold]);
    let home = home();
    let manifest = r_manifest(&server, &home.install_path, None);
    let (handle, cancel) = cancel_pair();
    tokio::spawn(async move {
        sleep(Duration::from_millis(200)).await;
        handle.cancel();
    });
    let install = timeout(
        Duration::from_secs(5),
        install(&manifest, &local(), &cancel),
    )
    .await
    .expect("the cancel ends the install");
    assert!(matches!(install.result, Err(Failure::Cancelled)));
    assert!(part_siblings(&home.install_path).is_empty());
    assert!(!home.install_path.exists());
}

#[tokio::test]
async fn a_cancel_during_the_extraction_leaves_nothing() {
    let archive = tarball_of(r_layout);
    let server = serve(vec![ok(&archive)]);
    let home = home();
    let manifest = r_manifest(&server, &home.install_path, None);
    let limits = local();
    let client = client(&limits).expect("a client");
    let (handle, cancel) = cancel_pair();
    let mut sent = Vec::new();
    // The cancel comes with the extraction's report, so the staging folder
    // is made and the extractor is reached with the cancel set.
    let mut report = |text: String, percent: i64| {
        if text == "Extracting R runtime..." {
            handle.cancel();
        }
        sent.push((text, percent));
    };
    let result = timeout(
        Duration::from_secs(5),
        install_runtime(
            &manifest,
            Os::current(),
            &client,
            &limits,
            &mut report,
            &cancel,
        ),
    )
    .await
    .expect("the cancel ends the install");
    assert!(matches!(result, Err(Failure::Cancelled)));
    assert_eq!(
        sent.last(),
        Some(&("Extracting R runtime...".to_owned(), -1))
    );
    assert!(part_siblings(&home.install_path).is_empty());
    assert!(!home.install_path.exists());
}

// A failed download is tried three times in all, 2 s apart; the tests
// shorten the wait.

/// The retry tests' limits: a 100 ms stall and a 10 ms wait between tries,
/// with plain HTTP allowed.
fn retrying() -> DownloadLimits {
    DownloadLimits {
        stall: Duration::from_millis(100),
        retry_delay: Duration::from_millis(10),
        ..local()
    }
}

/// Installs an R runtime from a new server that gives `replies`, within
/// [`retrying`]'s limits, checked against `sha256` if any; gives the server,
/// the home and the install.
async fn install_from(replies: Vec<Reply>, sha256: Option<String>) -> (Server, Home, Install) {
    let server = serve(replies);
    let home = home();
    let manifest = r_manifest(&server, &home.install_path, sha256);
    let install = timeout(
        Duration::from_secs(10),
        install(&manifest, &retrying(), &Cancel::never()),
    )
    .await
    .expect("the install ends");
    (server, home, install)
}

/// The reports that announce another try.
fn retry_reports(all: &[(String, i64)]) -> Vec<(String, i64)> {
    all.iter()
        .filter(|(text, _)| text.contains("Trying again"))
        .cloned()
        .collect()
}

/// A stalled download is tried again and says so.
#[tokio::test]
async fn a_stalled_download_is_tried_again_and_says_so() {
    let archive = tarball_of(r_layout);
    let watch = watch_log();
    let (server, home, install) =
        install_from(vec![Reply::Hold, ok(&archive)], Some(sha256_hex(&archive))).await;
    assert_eq!(
        retry_reports(&install.reports),
        reports(&[(
            "Download stalled: no data for 0.1 seconds. Trying again (attempt 2 of 3)...",
            -1
        )])
    );
    assert_eq!(installed(install.result), r_exe(&home.install_path));
    assert_eq!(server.connections(), 2);
    assert!(part_siblings(&home.install_path).is_empty());
    // The log names the try that failed.
    let failed =
        "DEBUG Runtime download attempt 1 failed: Download stalled: no data for 0.1 seconds";
    let lines = watch.lines();
    assert!(lines.iter().any(|line| line == failed), "{lines:?}");
}

/// A download gives up after three tries.
#[tokio::test]
async fn a_download_gives_up_after_three_tries() {
    let (server, home, install) = install_from(vec![Reply::Hold], None).await;
    assert_eq!(
        retry_reports(&install.reports),
        reports(&[
            (
                "Download stalled: no data for 0.1 seconds. Trying again (attempt 2 of 3)...",
                -1
            ),
            (
                "Download stalled: no data for 0.1 seconds. Trying again (attempt 3 of 3)...",
                -1
            ),
        ])
    );
    match install.result {
        Err(Failure::Failed { reason, stderr }) => {
            assert_eq!(
                reason,
                "Download stalled: no data for 0.1 seconds (tried 3 times)"
            );
            // The details hold the last try's cause.
            assert_eq!(stderr, "Download stalled: no data for 0.1 seconds");
        }
        other => panic!("not a failure: {other:?}"),
    }
    assert_eq!(server.connections(), 3);
    assert!(part_siblings(&home.install_path).is_empty());
}

/// A body cut short, then a server error, are each tried again; so is a
/// request whose answer breaks off inside its head.
#[tokio::test]
async fn cut_bodies_failed_requests_and_server_errors_are_tried_again() {
    let archive = tarball_of(r_layout);
    let total = archive.len();
    let cut = Reply::Cut {
        head: head_of(total),
        body: archive[..10].to_vec(),
    };
    let (server, home, install) = install_from(
        vec![cut, status(503), ok(&archive)],
        Some(sha256_hex(&archive)),
    )
    .await;
    assert_eq!(
        retry_reports(&install.reports),
        [
            (
                format!(
                    "Download ended early: received 10 of {total} bytes. \
                     Trying again (attempt 2 of 3)..."
                ),
                -1
            ),
            (
                "Download failed with status 503. Trying again (attempt 3 of 3)...".to_owned(),
                -1
            ),
        ]
    );
    assert_eq!(installed(install.result), r_exe(&home.install_path));
    assert_eq!(server.connections(), 3);
    assert!(part_siblings(&home.install_path).is_empty());

    // No blank line ends this head, so `send()` itself fails.
    let partial_head = Reply::Raw(b"HTTP/1.1 200 OK\r\nContent-Len".to_vec());
    let (server, home, install) =
        install_from(vec![partial_head, ok(&archive)], Some(sha256_hex(&archive))).await;
    let retries = retry_reports(&install.reports);
    assert_eq!(retries.len(), 1, "{retries:?}");
    let (text, percent) = &retries[0];
    assert!(text.starts_with("error sending request for url "), "{text}");
    assert!(
        text.ends_with(". Trying again (attempt 2 of 3)..."),
        "{text}"
    );
    assert_eq!(*percent, -1);
    assert_eq!(installed(install.result), r_exe(&home.install_path));
    assert_eq!(server.connections(), 2);
    assert!(part_siblings(&home.install_path).is_empty());
}

/// Forbidden and missing are not tried again.
#[tokio::test]
async fn forbidden_and_missing_are_not_tried_again() {
    for code in [403, 404] {
        let (server, home, install) = install_from(vec![status(code)], None).await;
        assert_eq!(retry_reports(&install.reports), Vec::new());
        assert_eq!(
            install_failed(install.result),
            format!("Download failed with status {code}")
        );
        assert_eq!(server.connections(), 1);
        assert!(part_siblings(&home.install_path).is_empty());
    }
}

/// Each try reports its percent from the start. Both tries reach 0%
/// with their first byte, and the second shows it again.
#[tokio::test]
async fn each_try_reports_its_percent_from_the_start() {
    let archive = tarball_of(r_layout);
    let total = archive.len();
    assert!(total > 200, "one byte must round to 0%: {total}");
    let cut = Reply::Cut {
        head: head_of(total),
        body: archive[..1].to_vec(),
    };
    // The first byte alone, then the rest well after it but within the
    // stall limit.
    let paced = Reply::Paced {
        head: head_of(total),
        head_after: Duration::ZERO,
        parts: vec![
            (Duration::ZERO, archive[..1].to_vec()),
            (Duration::from_millis(300), archive[1..].to_vec()),
        ],
    };
    let server = serve(vec![cut, paced]);
    let home = home();
    let manifest = r_manifest(&server, &home.install_path, Some(sha256_hex(&archive)));
    let limits = DownloadLimits {
        stall: Duration::from_secs(1),
        ..retrying()
    };
    let install = timeout(
        Duration::from_secs(10),
        install(&manifest, &limits, &Cancel::never()),
    )
    .await
    .expect("the second try ends the install");
    let retry = format!(
        "Download ended early: received 1 of {total} bytes. Trying again (attempt 2 of 3)..."
    );
    let all = &install.reports;
    let at = all
        .iter()
        .position(|(text, _)| *text == retry)
        .unwrap_or_else(|| panic!("no retry report: {all:?}"));
    let zero = ("Downloading R runtime... 0%".to_owned(), 0);
    assert_eq!(all[at - 1], zero, "{all:?}");
    assert_eq!(all[at + 1], zero, "{all:?}");
    assert_eq!(installed(install.result), r_exe(&home.install_path));
    assert_eq!(server.connections(), 2);
}

/// Whether this test process can keep a file from being deleted: root may
/// delete inside a read-only folder (upstream's `canChmod`).
#[cfg(unix)]
fn can_keep_a_file() -> bool {
    // SAFETY: geteuid only reads this process's user id.
    unsafe { libc::geteuid() != 0 }
}

/// Whether this test process can keep a file from being deleted: Windows
/// refuses a delete while a handle without `FILE_SHARE_DELETE` is open.
#[cfg(windows)]
fn can_keep_a_file() -> bool {
    true
}

/// Keeps `archive` from being deleted until dropped: its folder is made
/// read-only.
#[cfg(unix)]
fn undeletable(archive: &Path) -> ReadOnly {
    ReadOnly::new(archive.parent().expect("the archive's folder"))
}

/// Keeps `archive` from being deleted until dropped: it is held open with
/// `FILE_SHARE_READ | FILE_SHARE_WRITE` and no `FILE_SHARE_DELETE`. That
/// allows the downloader's own write handle, which a share mode of 0 would
/// refuse with `ERROR_SHARING_VIOLATION`.
#[cfg(windows)]
fn undeletable(archive: &Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1 | 2)
        .open(archive)
        .expect("the partial archive opens")
}

/// A partial archive that cannot be deleted ends the retries with the
/// failed try's reason, since the next try could not make it again. The
/// archive is kept while the server holds the first try, which the stall
/// of 1 s leaves time for.
#[tokio::test]
async fn an_undeletable_partial_archive_ends_the_retries() {
    if !can_keep_a_file() {
        eprintln!("skipped: root may delete inside a read-only folder");
        return;
    }
    let held = Reply::Paced {
        head: head_of(3),
        head_after: Duration::from_secs(30),
        parts: Vec::new(),
    };
    let server = serve(vec![held, ok(b"abc")]);
    let home = home();
    let manifest = r_manifest(&server, &home.install_path, None);
    let limits = DownloadLimits {
        stall: Duration::from_secs(1),
        rename_retry: Duration::from_millis(50),
        ..retrying()
    };
    let keep = async {
        let asked = wait_until(|| !server.requests().is_empty(), Duration::from_secs(5)).await;
        assert!(asked, "the first try sent no request");
        let parts = part_siblings(&home.install_path);
        assert_eq!(parts.len(), 1, "{parts:?}");
        let archive = parts[0].clone();
        (undeletable(&archive), archive)
    };
    let never = Cancel::never();
    let (install, (kept, archive)) = tokio::join!(
        timeout(Duration::from_secs(10), install(&manifest, &limits, &never)),
        keep,
    );
    // The folder is writable again before anything is asserted.
    #[cfg(unix)]
    drop(kept);
    let install = install.expect("the stall ends the install");
    assert_eq!(retry_reports(&install.reports), Vec::new());
    match install.result {
        Err(Failure::Failed { reason, stderr }) => {
            assert_eq!(reason, "Download stalled: no data for 1 second");
            let note = format!("Could not delete {}: ", archive.display());
            assert!(stderr.contains(&note), "{stderr}");
        }
        other => panic!("not a failure: {other:?}"),
    }
    assert_eq!(server.connections(), 1);
    // The handle is let go only after the asserts.
    #[cfg(windows)]
    drop(kept);
}

/// A stop while the download waits for its next try ends
/// the install at once, with no further connection and no `.part` left.
#[tokio::test]
async fn a_stop_during_the_retry_wait_ends_at_once() {
    let server = serve(vec![Reply::Hold]);
    let home = home();
    let manifest = r_manifest(&server, &home.install_path, None);
    let limits = DownloadLimits {
        retry_delay: Duration::from_secs(5),
        ..retrying()
    };
    let client = client(&limits).expect("a client");
    let (handle, cancel) = cancel_pair();
    let mut stopped_at = None;
    let mut report = |text: String, _percent: i64| {
        if stopped_at.is_none() && text.contains("Trying again") {
            handle.cancel();
            stopped_at = Some(Instant::now());
        }
    };
    // Less than the wait, so only the stop can end the install in time.
    let result = timeout(
        Duration::from_secs(3),
        install_runtime(
            &manifest,
            Os::current(),
            &client,
            &limits,
            &mut report,
            &cancel,
        ),
    )
    .await
    .expect("the stop ends the install");
    let took = stopped_at.expect("a report of the next try").elapsed();
    assert!(matches!(result, Err(Failure::Cancelled)), "{result:?}");
    assert!(took < Duration::from_secs(1), "{took:?}");
    assert_eq!(server.connections(), 1);
    assert!(part_siblings(&home.install_path).is_empty());
}
