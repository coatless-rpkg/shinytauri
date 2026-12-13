//! Runtime downloads: the HTTP client, the online check against the
//! download's host, the transfer of one archive into a file, hashed as it is
//! written, and the install that unpacks it with the system tools into a
//! staging folder and moves that into place.

use std::collections::hash_map::RandomState;
use std::error::Error;
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::future::Future;
use std::hash::{BuildHasher, Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use reqwest::redirect::Policy;
use reqwest::{Client, ClientBuilder, StatusCode, Url};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio::time::{Instant, timeout_at};

use crate::debug::{self, Level};
use crate::process::{Cancel, ChildSpec, ExitInfo, ToolEnd, ToolRun, run_tool};
use crate::r_launch::{Os, rscript_command};
use crate::readiness::format_seconds;
use crate::runtime_manifest::{ArchiveKind, RuntimeManifest, archive_kind};
use crate::runtimes::{Lang, cached_executable, python_exe};

/// How long a download may go with no data, from the request's start and
/// again from each part of the body, and its connect timeout; there
/// is no total limit.
pub const STALL_LIMIT: Duration = Duration::from_secs(60);

/// How many times a runtime download is tried in all.
pub const DOWNLOAD_ATTEMPTS: u32 = 3;

/// How long a runtime download waits before its next try.
pub const RETRY_DELAY: Duration = Duration::from_secs(2);

/// How long the online check may take, in all.
pub const ONLINE_LIMIT: Duration = Duration::from_secs(5);

/// How many redirects a download follows; the next one fails.
pub const MAX_REDIRECTS: usize = 5;

/// About how long a rename on Windows is retried, in all.
pub const RENAME_RETRY_LIMIT: Duration = Duration::from_secs(30);

/// Leftover `.part` entries older than this are deleted before a download.
pub const PART_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// The first wait before Windows is asked again to rename or delete; each
/// later wait is the sum of the two before it.
const RENAME_FIRST_WAIT: Duration = Duration::from_millis(10);

/// The longest single wait between those tries.
const RENAME_LONGEST_WAIT: Duration = Duration::from_secs(2);

/// The `User-Agent` of every request.
pub const USER_AGENT: &str = "shinytauri";

/// The text for one redirect too many.
const TOO_MANY_REDIRECTS: &str = "Too many redirects while downloading runtime";

/// The WARN line for a manifest without a checksum.
const NO_CHECKSUM: &str = "No SHA-256 checksum in manifest -- skipping integrity verification";

/// The limits of a download. Tests shorten them and allow plain HTTP for
/// their server on 127.0.0.1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadLimits {
    /// How long a download may go with no data, and the connect timeout.
    pub stall: Duration,
    /// How many times a download is tried in all.
    pub attempts: u32,
    /// How long a download waits before its next try.
    pub retry_delay: Duration,
    /// The online check's limit, in all.
    pub online: Duration,
    /// How long a rename on Windows is retried, in all.
    pub rename_retry: Duration,
    /// Whether `http` URLs are allowed. Only tests set it.
    pub allow_http: bool,
}

impl Default for DownloadLimits {
    fn default() -> DownloadLimits {
        DownloadLimits {
            stall: STALL_LIMIT,
            attempts: DOWNLOAD_ATTEMPTS,
            retry_delay: RETRY_DELAY,
            online: ONLINE_LIMIT,
            rename_retry: RENAME_RETRY_LIMIT,
            allow_http: false,
        }
    }
}

/// Makes ring the process's TLS provider. reqwest built with
/// `rustls-no-provider` panics when it builds a client without one
/// (reqwest-0.13.5/src/async_impl/client.rs:2499-2507). A second call, or a
/// provider installed elsewhere first, changes nothing.
pub fn install_crypto_provider() {
    // rustls 0.23.48 deprecates ring's provider for having no post-quantum key
    // exchange. The wrapper chooses ring anyway: aws-lc-rs, which has one,
    // needs NASM or clang-cl to build on Windows.
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let _ = provider.install_default();
}

/// Whether a redirect to `next` may be followed, when `previous` URLs have
/// been requested so far, the first one included, as reqwest's
/// `Attempt::previous()` counts them. More than
/// [`MAX_REDIRECTS`] is one too many; a `next` that is not `https`
/// is refused unless `allow_http`, and one that cannot be parsed
/// gives `Invalid download URL <next>: <error>`.
pub fn redirect_check(next: &str, previous: usize, allow_http: bool) -> Result<(), String> {
    if previous > MAX_REDIRECTS {
        return Err(TOO_MANY_REDIRECTS.to_owned());
    }
    download_url(next, allow_http).map(drop)
}

/// `url`, parsed once for every use. One that cannot be parsed gives
/// `Invalid download URL <url>: <error>`, so a typo in a `https` URL is not
/// called plain HTTP. A scheme that is not `https` gives the refusal,
/// unless `allow_http`. Neither makes a connection.
fn download_url(url: &str, allow_http: bool) -> Result<Url, String> {
    let parsed = Url::parse(url).map_err(|err| format!("Invalid download URL {url}: {err}"))?;
    if parsed.scheme() == "https" || allow_http {
        Ok(parsed)
    } else {
        Err(format!("Refusing to download over plain HTTP: {url}"))
    }
}

/// The settings every request shares: the `User-Agent`, `https` only unless
/// `allow_http`, the OS's trust store (reqwest's platform verifier), and the
/// proxies `HTTP_PROXY`, `HTTPS_PROXY` and `NO_PROXY` name.
fn builder(limits: &DownloadLimits) -> ClientBuilder {
    Client::builder()
        .user_agent(USER_AGENT)
        .https_only(!limits.allow_http)
}

/// The download client: redirects through
/// [`redirect_check`], a connect timeout of `limits.stall`, and no total
/// limit. It has no read timeout: [`fetch_to_file`] counts the stall.
pub fn client(limits: &DownloadLimits) -> Result<Client, String> {
    install_crypto_provider();
    let allow_http = limits.allow_http;
    builder(limits)
        .redirect(Policy::custom(move |attempt| {
            let checked =
                redirect_check(attempt.url().as_str(), attempt.previous().len(), allow_http);
            match checked {
                Ok(()) => attempt.follow(),
                Err(text) => attempt.error(text),
            }
        }))
        .connect_timeout(limits.stall)
        .build()
        .map_err(|err| error_chain(&err))
}

/// What the online check found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Online {
    /// The host answered.
    Yes,
    /// No answer: the machine reads as offline.
    No,
    /// A failure that does not mean offline, and its text for the setup
    /// error: the host was reached but TLS failed, for example its
    /// certificate was refused (the error chain); or the check was never
    /// sent, because `url` was refused or could not be read (that text) or
    /// the client could not be built (its error chain).
    Failed(String),
}

/// Asks the host of `url` for `/`, following no redirect, within
/// `limits.online`. Any HTTP answer is [`Online::Yes`]. A failure whose chain
/// holds a rustls error is [`Online::Failed`]; any other failure of the
/// request is [`Online::No`]. A `url` that is refused or cannot be read, and a
/// client that cannot be built, are [`Online::Failed`] too, without a
/// connection: none of them means the machine is offline, and telling the user
/// to check the network is the mistake this check exists to prevent.
pub async fn check_online(url: &str, limits: &DownloadLimits) -> Online {
    install_crypto_provider();
    let root = match download_url(url, limits.allow_http) {
        Ok(parsed) => site_root(parsed),
        Err(text) => return Online::Failed(text),
    };
    let client = match builder(limits)
        .redirect(Policy::none())
        .timeout(limits.online)
        .build()
    {
        Ok(client) => client,
        Err(err) => return Online::Failed(error_chain(&err)),
    };
    match client.get(root).send().await {
        Ok(_) => Online::Yes,
        Err(err) if is_tls_failure(&err) => Online::Failed(error_chain(&err)),
        Err(_) => Online::No,
    }
}

/// `<scheme>://<host>[:<port>]/` of `url`.
fn site_root(mut root: Url) -> Url {
    root.set_path("/");
    root.set_query(None);
    root.set_fragment(None);
    // Fails only for URLs without a host, which hold no user name either.
    let _ = root.set_username("");
    let _ = root.set_password(None);
    root
}

/// Whether `err`'s chain holds a rustls error. tokio-rustls wraps it
/// in an `io::Error`, whose `source()` skips the error it wraps, so each
/// `io::Error` is opened with `get_ref()`.
pub fn is_tls_failure(err: &(dyn Error + 'static)) -> bool {
    causes(err).any(|part| {
        part.is::<rustls::Error>()
            || part
                .downcast_ref::<io::Error>()
                .and_then(io::Error::get_ref)
                .is_some_and(|inner| is_tls_failure(inner))
    })
}

/// `err`'s text, then each `source()`'s, joined by `: `, leaving out a part
/// equal to the one before it. reqwest's own text names only the
/// step, such as "error sending request for url (...)"; the cause follows.
pub fn error_chain(err: &(dyn Error + 'static)) -> String {
    let mut parts: Vec<String> = Vec::new();
    for part in causes(err) {
        let text = part.to_string();
        if parts.last() != Some(&text) {
            parts.push(text);
        }
    }
    parts.join(": ")
}

/// `err` and then each `source()` in turn.
fn causes<'a>(err: &'a (dyn Error + 'static)) -> impl Iterator<Item = &'a (dyn Error + 'static)> {
    std::iter::successors(Some(err), |&part| part.source())
}

/// Why a transfer did not give a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The cancel came first.
    Cancelled,
    /// One of the texts, the refusal, a URL that cannot be read, a file error,
    /// or one of the install texts, and the text for the details box: the
    /// reason itself, or the error chain for an early end.
    Failed { reason: String, stderr: String },
}

impl Failure {
    /// A failure whose details are its reason.
    fn failed(reason: String) -> Failure {
        Failure::Failed {
            stderr: reason.clone(),
            reason,
        }
    }
}

/// A file the transfer wrote in full.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fetched {
    /// The SHA-256 of what was written, in lower-case hex.
    pub sha256: String,
    /// How many bytes were written.
    pub bytes: u64,
}

/// The text for a download that got no data for `stall`:
/// `Download stalled: no data for <stall>`, the limit as
/// [`format_seconds`] writes it, `60 seconds` for the real one.
pub fn stall_text(stall: Duration) -> String {
    let ms = u64::try_from(stall.as_millis()).unwrap_or(u64::MAX);
    format!("Download stalled: no data for {}", format_seconds(ms))
}

/// Downloads `url` into `dest`, a new file, hashing it as it is written, and calls `progress` with the bytes received so far and the
/// `Content-Length`, if any, after each part of the body. A `url` that is
/// refused or cannot be parsed fails, as [`redirect_check`] says, before
/// `dest` is created. No data for `limits.stall` fails with
/// [`stall_text`]: the time counts from the request's start, through
/// the connection, the redirects and the head, and again from each part of
/// the body; the head does not restart it. `dest` is left as it is on a
/// later failure or a cancel: the caller deletes it. It is tried once; the
/// install tries again.
pub async fn fetch_to_file(
    client: &Client,
    url: &str,
    limits: &DownloadLimits,
    dest: &Path,
    progress: &mut (dyn FnMut(u64, Option<u64>) + Send),
    cancel: &Cancel,
) -> Result<Fetched, Failure> {
    fetch_attempt(client, url, limits, dest, progress, cancel)
        .await
        .map_err(FetchError::into_failure)
}

/// Why one try of a transfer failed, and whether the transfer tries again.
enum FetchError {
    /// Another try may do better: a stall; a request that got no response,
    /// except for a refused redirect or a request that could not be built;
    /// a status of 500 or more; a body that broke off.
    Retry(Failure),
    /// Another try would end the same way, or the cancel came: any other
    /// status, a file error, a URL that is refused or cannot be read.
    Last(Failure),
}

impl FetchError {
    /// The failure, whether or not it is tried again.
    fn into_failure(self) -> Failure {
        match self {
            FetchError::Retry(failure) | FetchError::Last(failure) => failure,
        }
    }

    /// A failure not tried again, whose details are its reason.
    fn last(reason: String) -> FetchError {
        FetchError::Last(Failure::failed(reason))
    }
}

/// One try of [`fetch_to_file`], which says whether it may be tried again.
async fn fetch_attempt(
    client: &Client,
    url: &str,
    limits: &DownloadLimits,
    dest: &Path,
    progress: &mut (dyn FnMut(u64, Option<u64>) + Send),
    cancel: &Cancel,
) -> Result<Fetched, FetchError> {
    let url = download_url(url, limits.allow_http).map_err(FetchError::last)?;
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dest)
        .await
        .map_err(|err| FetchError::last(format!("Could not create {}: {err}", dest.display())))?;
    let mut deadline = Instant::now() + limits.stall;
    let mut response = until_stalled(cancel, deadline, limits.stall, client.get(url).send())
        .await?
        .map_err(|err| request_failure(&err, limits.stall))?;
    let status = response.status();
    if status != StatusCode::OK {
        let failure = Failure::failed(format!("Download failed with status {}", status.as_u16()));
        return Err(if status.as_u16() >= 500 {
            FetchError::Retry(failure)
        } else {
            FetchError::Last(failure)
        });
    }
    let total = response.content_length();
    let mut hasher = Sha256::new();
    let mut received: u64 = 0;
    while let Some(chunk) = until_stalled(cancel, deadline, limits.stall, response.chunk())
        .await?
        .map_err(|err| FetchError::Retry(body_failure(&err, received, total, limits.stall)))?
    {
        deadline = Instant::now() + limits.stall;
        file.write_all(&chunk)
            .await
            .map_err(|err| write_failure(dest, &err))?;
        hasher.update(&chunk);
        received += chunk.len() as u64;
        progress(received, total);
    }
    file.flush()
        .await
        .map_err(|err| write_failure(dest, &err))?;
    Ok(Fetched {
        sha256: hex(&hasher.finalize()),
        bytes: received,
    })
}

/// `work`'s output, or [`Failure::Cancelled`] once `cancel` comes first.
async fn until_cancelled<T>(cancel: &Cancel, work: impl Future<Output = T>) -> Result<T, Failure> {
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(Failure::Cancelled),
        out = work => Ok(out),
    }
}

/// `work`'s output, or [`Failure::Cancelled`] once `cancel` comes first, or
/// the stall failure for `stall` once `deadline` passes first, which
/// is tried again.
async fn until_stalled<T>(
    cancel: &Cancel,
    deadline: Instant,
    stall: Duration,
    work: impl Future<Output = T>,
) -> Result<T, FetchError> {
    until_cancelled(cancel, timeout_at(deadline, work))
        .await
        .map_err(FetchError::Last)?
        .map_err(|_| FetchError::Retry(Failure::failed(stall_text(stall))))
}

/// The failure for a request that got no response: a timeout (the client's
/// connect timeout, or the system's own while connecting) is a stall of
/// `stall`, a refused redirect gives [`redirect_check`]'s text, anything else
/// its error chain. A refused redirect and a request that could not be built
/// are not tried again; the rest are, DNS, refused connections and TLS
/// failures included.
fn request_failure(err: &reqwest::Error, stall: Duration) -> FetchError {
    if err.is_timeout() {
        FetchError::Retry(Failure::failed(stall_text(stall)))
    } else if err.is_redirect() {
        FetchError::last(
            err.source()
                .map_or_else(|| error_chain(err), ToString::to_string),
        )
    } else if err.is_builder() {
        FetchError::last(error_chain(err))
    } else {
        FetchError::Retry(Failure::failed(error_chain(err)))
    }
}

/// The failure for a body that broke off after `received` bytes; a timeout in
/// its causes is a stall of `stall`.
fn body_failure(
    err: &reqwest::Error,
    received: u64,
    total: Option<u64>,
    stall: Duration,
) -> Failure {
    if err.is_timeout() {
        return Failure::failed(stall_text(stall));
    }
    match total {
        Some(total) if received < total => Failure::Failed {
            reason: format!("Download ended early: received {received} of {total} bytes"),
            stderr: error_chain(err),
        },
        _ => Failure::failed(error_chain(err)),
    }
}

/// The `<action> <path>: <error>` text for a write to `dest` that failed:
/// `Could not write <dest>: <error>`, not tried again.
fn write_failure(dest: &Path, err: &io::Error) -> FetchError {
    FetchError::last(format!("Could not write {}: {err}", dest.display()))
}

/// `bytes` in lower-case hex. sha2 0.11's digest has no `{:x}`.
pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
}

/// The percent of `total` that `received` is, rounded:
/// `round(received * 100 / total)`. Callers pass a known, non-zero
/// `total`.
pub fn percent(received: u64, total: u64) -> i64 {
    (received as f64 * 100.0 / total as f64).round() as i64
}

/// A new name beside `install_path` for one download's files,
/// `<install_path>.part-<pid>-<16 hex>`: the staging folder, and with
/// `.download` added, the archive. The hex digits come from
/// [`random_hex16`]. Nothing reserves the name: the archive is opened with
/// `create_new` and the folder made with `create_dir`, so a clash fails
/// rather than shares.
pub fn part_name(install_path: &Path) -> PathBuf {
    let mut name = part_prefix(install_path);
    name.push(format!("{}-{}", std::process::id(), random_hex16()));
    PathBuf::from(name)
}

/// 16 lowercase hex digits, new at each call: the time and a counter hashed
/// with a [`RandomState`], whose keys are random per process. They name a download's files, and a container and an app copy in
/// progress.
pub(crate) fn random_hex16() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut hasher = RandomState::new().build_hasher();
    SystemTime::now().hash(&mut hasher);
    COUNTER.fetch_add(1, Ordering::Relaxed).hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// `<install_path>.part-`, rebuilt from the parent and the file name so that
/// a trailing separator does not put it inside `install_path`.
fn part_prefix(install_path: &Path) -> OsString {
    let mut prefix = match (install_path.parent(), install_path.file_name()) {
        (Some(parent), Some(name)) => parent.join(name).into_os_string(),
        _ => install_path.as_os_str().to_owned(),
    };
    prefix.push(".part-");
    prefix
}

/// The archive's name for the staging folder `staging`:
/// `<staging>.download`.
fn archive_name(staging: &Path) -> PathBuf {
    let mut name = staging.as_os_str().to_owned();
    name.push(".download");
    PathBuf::from(name)
}

/// Deletes what earlier downloads left beside `install_path`: each file or
/// folder whose name starts with `<install_path's name>.part-` and that was
/// last changed before `now - max_age`. A newer one may belong to a
/// download that is still running, here or in another app. Gives what it
/// deleted; an entry it cannot read or delete is left.
pub fn sweep_parts(install_path: &Path, max_age: Duration, now: SystemTime) -> Vec<PathBuf> {
    let (Some(parent), Some(name)) = (install_path.parent(), install_path.file_name()) else {
        return Vec::new();
    };
    let Some(cutoff) = now.checked_sub(max_age) else {
        return Vec::new();
    };
    let mut prefix = name.to_owned();
    prefix.push(".part-");
    let Ok(entries) = std::fs::read_dir(parent) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .as_encoded_bytes()
                .starts_with(prefix.as_encoded_bytes())
        })
        .filter_map(|entry| {
            let path = entry.path();
            // The entry itself, not what a link names.
            let meta = std::fs::symlink_metadata(&path).ok()?;
            if meta.modified().ok()? >= cutoff {
                return None;
            }
            let deleted = if meta.is_dir() {
                std::fs::remove_dir_all(&path)
            } else {
                std::fs::remove_file(&path)
            };
            deleted.ok().map(|()| path)
        })
        .collect()
}

/// The system tool that unpacks `archive` into `staging`, with the
/// inherited environment and working folder:
/// - Windows: `<SystemRoot>\System32\tar.exe -xzf <archive> -C <staging>`,
///   or `-xf` for a zip, with `C:\Windows` for an unset `SystemRoot`. A
///   `tar` on the PATH there can be GNU tar, which reads `C:` as a remote
///   host (afb9f1e:inst/electron/backends/runtime-downloader.js:206-212).
/// - macOS and Linux: `tar -xzf <archive> -C <staging>`, or
///   `unzip -q <archive> -d <staging>`.
/// - A `.pkg`: `/usr/sbin/pkgutil --expand-full <archive> <staging>`, which
///   makes `staging` itself. [`archive_kind`] gives that kind on macOS only.
pub fn extract_command(kind: ArchiveKind, archive: &Path, staging: &Path, os: Os) -> ChildSpec {
    match (kind, os) {
        (ArchiveKind::Pkg, _) => ChildSpec::new("/usr/sbin/pkgutil")
            .arg("--expand-full")
            .arg(archive)
            .arg(staging),
        (ArchiveKind::TarGz | ArchiveKind::Zip, Os::Windows) => {
            let flags = if kind == ArchiveKind::Zip {
                "-xf"
            } else {
                "-xzf"
            };
            ChildSpec::new(windows_tar(std::env::var_os("SystemRoot")))
                .arg(flags)
                .arg(archive)
                .arg("-C")
                .arg(staging)
        }
        (ArchiveKind::TarGz, Os::Mac | Os::Linux) => ChildSpec::new("tar")
            .arg("-xzf")
            .arg(archive)
            .arg("-C")
            .arg(staging),
        (ArchiveKind::Zip, Os::Mac | Os::Linux) => ChildSpec::new("unzip")
            .arg("-q")
            .arg(archive)
            .arg("-d")
            .arg(staging),
    }
}

/// `<system_root>\System32\tar.exe`, Windows' own bsdtar, with
/// `C:\Windows` when `SystemRoot` is unset.
fn windows_tar(system_root: Option<OsString>) -> OsString {
    let mut tar = system_root.unwrap_or_else(|| OsString::from(r"C:\Windows"));
    tar.push(r"\System32\tar.exe");
    tar
}

/// The waits between tries of a rename or delete that Windows refused: 10, 10, 20, 30, 50, 80 ms and so on, each the sum of the
/// two before it and none longer than 2 s, until together they reach
/// `limit`.
pub fn rename_waits(limit: Duration) -> Vec<Duration> {
    let mut waits = Vec::new();
    let mut total = Duration::ZERO;
    let (mut next, mut after) = (RENAME_FIRST_WAIT, RENAME_FIRST_WAIT);
    while total < limit {
        let wait = next.min(RENAME_LONGEST_WAIT);
        waits.push(wait);
        total = total.saturating_add(wait);
        (next, after) = (after, next.saturating_add(after));
    }
    waits
}

/// Whether a refused rename or delete is tried again: only on Windows,
/// where a virus scanner holding a new file gives `PermissionDenied`.
fn retryable(os: Os, err: &io::Error) -> bool {
    os == Os::Windows && err.kind() == io::ErrorKind::PermissionDenied
}

/// The executable's name in a `lang` runtime folder.
fn exe_name(lang: Lang, os: Os) -> &'static str {
    match lang {
        Lang::R => rscript_command(os),
        Lang::Python => python_exe(os),
    }
}

/// The text for a runtime unpacked without its executable.
fn not_extracted(lang: Lang, install_path: &Path) -> String {
    format!(
        "{} was extracted to {} but the executable was not found",
        lang.name(),
        install_path.display()
    )
}

/// Moves the runtime unpacked in `staging` to `install_path` and gives its
/// executable there. When the rename fails:
/// - (a) an `install_path` that now holds the executable, because another
///   start finished first, is used, and `staging` is deleted;
/// - (b) an `install_path` without it fails with `<Lang> runtime folder
///   <install_path> exists but holds no <exe>. Delete it and try again.`;
/// - (c) on Windows a refusal (`PermissionDenied`) is tried again after
///   each of [`rename_waits`]`(limits.rename_retry)`, with (a) and (b)
///   first each time, logging each retry at DEBUG; a cancel between tries
///   gives [`Failure::Cancelled`];
/// - (d) anything else fails with `Could not move <staging> to
///   <install_path>: <error>`.
///
/// It never deletes an `install_path` that holds anything. An empty one is
/// replaced by the rename itself on macOS and Linux, and, as std 1.100.1's
/// `fs::rename` docs say, on Windows 10 1607 or newer where the file system
/// supports `FileRenameInfoEx`; the order (rename first) accepts that. On
/// a failure `staging` is left for the caller to delete.
pub async fn move_into_place(
    staging: &Path,
    install_path: &Path,
    lang: Lang,
    os: Os,
    limits: &DownloadLimits,
    cancel: &Cancel,
) -> Result<PathBuf, Failure> {
    let mut waits = rename_waits(limits.rename_retry).into_iter();
    loop {
        let err = match tokio::fs::rename(staging, install_path).await {
            Ok(()) => {
                return cached_executable(lang, install_path, os)
                    .ok_or_else(|| Failure::failed(not_extracted(lang, install_path)));
            }
            Err(err) => err,
        };
        if let Some(exe) = cached_executable(lang, install_path, os) {
            // One left behind is logged, and swept by a later download.
            let _ = remove_entry(staging, os, limits).await;
            return Ok(exe);
        }
        if tokio::fs::symlink_metadata(install_path).await.is_ok() {
            return Err(Failure::failed(format!(
                "{} runtime folder {} exists but holds no {}. Delete it and try again.",
                lang.name(),
                install_path.display(),
                exe_name(lang, os)
            )));
        }
        let text = format!(
            "Could not move {} to {}: {err}",
            staging.display(),
            install_path.display()
        );
        match waits.next() {
            Some(wait) if retryable(os, &err) => {
                debug::log(
                    Level::Debug,
                    &format!("{text}; trying again in {} ms", wait.as_millis()),
                );
                until_cancelled(cancel, tokio::time::sleep(wait)).await?;
            }
            _ => return Err(Failure::failed(text)),
        }
    }
}

/// Deletes `path`, a file or a folder, if it is there. On Windows a refusal
/// is tried again after each of [`rename_waits`]`(limits.rename_retry)`,
/// since a scanner may hold a new file. A cancel does not stop it:
/// the delete is part of what a cancel asks for. A path that still
/// cannot be deleted is logged at WARN and left for [`sweep_parts`], and
/// the last error is given: the retries need it, other callers
/// ignore it.
async fn remove_entry(path: &Path, os: Os, limits: &DownloadLimits) -> io::Result<()> {
    let mut waits = rename_waits(limits.rename_retry).into_iter();
    loop {
        let err = match remove_once(path).await {
            Ok(()) => return Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(err) => err,
        };
        let text = format!("Could not delete {}: {err}", path.display());
        match waits.next() {
            Some(wait) if retryable(os, &err) => {
                debug::log(
                    Level::Debug,
                    &format!("{text}; trying again in {} ms", wait.as_millis()),
                );
                tokio::time::sleep(wait).await;
            }
            _ => {
                debug::log(Level::Warn, &text);
                return Err(err);
            }
        }
    }
}

/// Deletes `path` once: a folder with all it holds, or a file or link.
async fn remove_once(path: &Path) -> io::Result<()> {
    if tokio::fs::symlink_metadata(path).await?.is_dir() {
        tokio::fs::remove_dir_all(path).await
    } else {
        tokio::fs::remove_file(path).await
    }
}

/// Downloads `manifest`'s runtime, unpacks it and moves it into its
/// `install_path`, and gives the executable there. The online
/// check is the caller's.
///
/// An archive kind that [`archive_kind`] refuses fails before anything else.
/// Then, in order: leftover `.part` entries older than [`PART_MAX_AGE`] are
/// swept and `install_path`'s parent is made; the archive is downloaded to
/// `<part_name>.download`, tried up to `limits.attempts` times; it is
/// checked against the manifest's `sha256`, case ignored, or a WARN says
/// there is none; it is unpacked into the staging folder `<part_name>` by
/// [`extract_command`], with no time limit; the executable is looked for
/// there; and [`move_into_place`] moves it.
///
/// `report` gets each status text and its percent, -1 for none:
/// `Downloading <Lang> runtime...`; `Downloading <Lang> runtime... <N>%`
/// whenever the whole percent changes, only with a `Content-Length`;
/// `<reason>. Trying again (attempt <n> of <attempts>)...` before another
/// try; `Verifying download integrity...`, only with a `sha256`;
/// `Extracting <Lang> runtime...`; and `<Lang> runtime ready` with 100.
///
/// The archive is deleted on every outcome, and the staging folder on a
/// failure or a cancel. A cancel stops the transfer or ends the extractor's
/// process group.
pub async fn install_runtime(
    manifest: &RuntimeManifest,
    os: Os,
    client: &Client,
    limits: &DownloadLimits,
    report: &mut (dyn FnMut(String, i64) + Send),
    cancel: &Cancel,
) -> Result<PathBuf, Failure> {
    let lang = manifest.language;
    let install_path = manifest.install_path.as_path();
    let kind = archive_kind(&manifest.download_url, os).map_err(Failure::failed)?;
    prepare_folder(install_path).await?;
    let staging = part_name(install_path);
    let archive = archive_name(&staging);
    let installed = async {
        download(manifest, os, client, limits, &archive, report, cancel).await?;
        report(format!("Extracting {} runtime...", lang.name()), -1);
        unpack(kind, &archive, &staging, os, cancel).await?;
        if cached_executable(lang, &staging, os).is_none() {
            return Err(Failure::failed(not_extracted(lang, install_path)));
        }
        move_into_place(&staging, install_path, lang, os, limits, cancel).await
    }
    .await;
    // What cannot be deleted is logged, and swept by a later download.
    let _ = remove_entry(&archive, os, limits).await;
    match installed {
        Ok(exe) => {
            report(format!("{} runtime ready", lang.name()), 100);
            Ok(exe)
        }
        Err(failure) => {
            let _ = remove_entry(&staging, os, limits).await;
            Err(failure)
        }
    }
}

/// Sweeps the leftovers beside `install_path`, off the async threads, and
/// logs each one deleted; then makes `install_path`'s parent.
async fn prepare_folder(install_path: &Path) -> Result<(), Failure> {
    let target = install_path.to_path_buf();
    let swept =
        tokio::task::spawn_blocking(move || sweep_parts(&target, PART_MAX_AGE, SystemTime::now()))
            .await
            .unwrap_or_default();
    for path in swept {
        debug::log(Level::Info, &format!("Deleted leftover {}", path.display()));
    }
    if let Some(parent) = install_path.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(|err| {
            Failure::failed(format!("Could not create {}: {err}", parent.display()))
        })?;
    }
    Ok(())
}

/// The transfer into `archive` with the reports, tried up to `limits.attempts`
/// times, then the checksum.
///
/// Before another try, `n` being the try that failed: a DEBUG line
/// `Runtime download attempt <n> failed: <reason>`; the partial archive is
/// deleted, and one that is still there ends the tries with that try's
/// failure and `Could not delete <archive>: <error>` added to its details,
/// as the next try could not make it again; then `report` gets `<reason>.
/// Trying again (attempt <n + 1> of <attempts>)...` with -1, and
/// `limits.retry_delay` passes unless the cancel comes. The last try's
/// failure reads `<reason> (tried <attempts> times)`.
async fn download(
    manifest: &RuntimeManifest,
    os: Os,
    client: &Client,
    limits: &DownloadLimits,
    archive: &Path,
    report: &mut (dyn FnMut(String, i64) + Send),
    cancel: &Cancel,
) -> Result<(), Failure> {
    let lang = manifest.language.name();
    report(format!("Downloading {lang} runtime..."), -1);
    let mut attempt: u32 = 1;
    let fetched = loop {
        // Each try reports its percent from the start.
        let mut shown = None;
        let mut progress = |received: u64, total: Option<u64>| {
            let Some(total) = total.filter(|&total| total > 0) else {
                return;
            };
            let now = percent(received, total);
            if shown != Some(now) {
                shown = Some(now);
                report(format!("Downloading {lang} runtime... {now}%"), now);
            }
        };
        let tried = fetch_attempt(
            client,
            &manifest.download_url,
            limits,
            archive,
            &mut progress,
            cancel,
        )
        .await;
        let (reason, stderr) = match tried {
            Ok(fetched) => break fetched,
            Err(FetchError::Retry(Failure::Failed { reason, stderr })) => (reason, stderr),
            Err(FetchError::Retry(failure) | FetchError::Last(failure)) => return Err(failure),
        };
        if attempt >= limits.attempts {
            return Err(Failure::Failed {
                reason: format!("{reason} (tried {} times)", limits.attempts),
                stderr,
            });
        }
        debug::log(
            Level::Debug,
            &format!("Runtime download attempt {attempt} failed: {reason}"),
        );
        if let Err(err) = remove_entry(archive, os, limits).await {
            return Err(Failure::Failed {
                reason,
                stderr: format!("{stderr}\nCould not delete {}: {err}", archive.display()),
            });
        }
        attempt += 1;
        report(
            format!(
                "{reason}. Trying again (attempt {attempt} of {})...",
                limits.attempts
            ),
            -1,
        );
        until_cancelled(cancel, tokio::time::sleep(limits.retry_delay)).await?;
    };
    let Some(expected) = &manifest.sha256 else {
        debug::log(Level::Warn, NO_CHECKSUM);
        return Ok(());
    };
    report("Verifying download integrity...".to_owned(), -1);
    if fetched.sha256.eq_ignore_ascii_case(expected) {
        Ok(())
    } else {
        Err(Failure::failed(format!(
            "Download integrity check failed.\n\nExpected SHA-256: {expected}\nActual SHA-256:   {}\n\n\
             The download may be corrupted or tampered with.",
            fetched.sha256
        )))
    }
}

/// Unpacks `archive` into `staging`: makes the folder, except for a
/// `.pkg`, as pkgutil refuses one that exists, then runs
/// [`extract_command`] in a process group with no time limit, as
/// afb9f1e:inst/electron/backends/runtime-downloader.js:216 sets none. Only
/// the cancel stops it.
async fn unpack(
    kind: ArchiveKind,
    archive: &Path,
    staging: &Path,
    os: Os,
    cancel: &Cancel,
) -> Result<(), Failure> {
    if kind != ArchiveKind::Pkg {
        tokio::fs::create_dir(staging).await.map_err(|err| {
            Failure::failed(format!("Could not create {}: {err}", staging.display()))
        })?;
    }
    let spec = extract_command(kind, archive, staging, os);
    let run = run_tool(&spec, None, cancel).await;
    tool_result(&spec, run)
}

/// How an extractor run ended. Exit code 0 is `Ok`. A tool that could not
/// start gives `Could not start <program>: <error>`, with
/// `. Install <program> and try again.` for one looked for on the PATH. Any
/// other end gives `<cmd> <args>\nExit code: <status>\n`, then
/// `Output:\n<its last lines, trimmed>` or `(no output captured)`.
fn tool_result(spec: &ChildSpec, run: ToolRun) -> Result<(), Failure> {
    let status = match run.end {
        ToolEnd::Exited(ExitInfo { code: Some(0), .. }) => return Ok(()),
        ToolEnd::Cancelled => return Err(Failure::Cancelled),
        ToolEnd::NotStarted(err) => return Err(Failure::failed(not_started(&spec.program, &err))),
        ToolEnd::Exited(exit) => exit_status(&exit),
        // Not reached: extractors run with no time limit.
        ToolEnd::TimedOut => "unknown".to_owned(),
    };
    let command = std::iter::once(&spec.program)
        .chain(&spec.args)
        .map(|part| part.to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ");
    let output = run.ring.join("\n");
    let output = output.trim();
    let output = if output.is_empty() {
        "(no output captured)".to_owned()
    } else {
        format!("Output:\n{output}")
    };
    Err(Failure::failed(format!(
        "{command}\nExit code: {status}\n{output}"
    )))
}

/// The exit code, or the signal's name when a signal ended the tool.
fn exit_status(exit: &ExitInfo) -> String {
    match (exit.code, &exit.signal) {
        (Some(code), _) => code.to_string(),
        (None, Some(signal)) => signal.clone(),
        (None, None) => "unknown".to_owned(),
    }
}

/// The text for a tool that could not start. A bare name is looked for on
/// the PATH, so installing it is the fix.
fn not_started(program: &OsStr, err: &str) -> String {
    let path = Path::new(program);
    let text = format!("Could not start {}: {err}", path.display());
    if path.parent() == Some(Path::new("")) {
        format!("{text}. Install {} and try again.", path.display())
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use std::fmt;

    use super::*;

    /// An error with a fixed text and an optional cause.
    #[derive(Debug)]
    struct Layer {
        text: &'static str,
        source: Option<Box<dyn Error + Send + Sync>>,
    }

    impl Layer {
        fn new(text: &'static str, source: Option<Box<dyn Error + Send + Sync>>) -> Layer {
            Layer { text, source }
        }
    }

    impl fmt::Display for Layer {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(self.text)
        }
    }

    impl Error for Layer {
        fn source(&self) -> Option<&(dyn Error + 'static)> {
            self.source
                .as_deref()
                .map(|err| err as &(dyn Error + 'static))
        }
    }

    #[test]
    fn pinned_values() {
        assert_eq!(STALL_LIMIT, Duration::from_secs(60));
        assert_eq!(DOWNLOAD_ATTEMPTS, 3);
        assert_eq!(RETRY_DELAY, Duration::from_secs(2));
        assert_eq!(ONLINE_LIMIT, Duration::from_secs(5));
        assert_eq!(MAX_REDIRECTS, 5);
        assert_eq!(RENAME_RETRY_LIMIT, Duration::from_secs(30));
        assert_eq!(PART_MAX_AGE, Duration::from_secs(86_400));
        assert_eq!(RENAME_FIRST_WAIT, Duration::from_millis(10));
        assert_eq!(RENAME_LONGEST_WAIT, Duration::from_secs(2));
        assert_eq!(USER_AGENT, "shinytauri");
        assert_eq!(
            DownloadLimits::default(),
            DownloadLimits {
                stall: Duration::from_secs(60),
                attempts: 3,
                retry_delay: Duration::from_secs(2),
                online: Duration::from_secs(5),
                rename_retry: Duration::from_secs(30),
                allow_http: false,
            }
        );
    }

    /// `spec`'s program and arguments, as text.
    fn command_line(spec: &ChildSpec) -> Vec<String> {
        std::iter::once(&spec.program)
            .chain(&spec.args)
            .map(|part| part.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn extract_commands_are_exact() {
        let archive = Path::new("/h/R-4.6.2.part-1-0a.download");
        let staging = Path::new("/h/R-4.6.2.part-1-0a");
        let (a, s) = ("/h/R-4.6.2.part-1-0a.download", "/h/R-4.6.2.part-1-0a");
        for os in [Os::Mac, Os::Linux] {
            let tar = extract_command(ArchiveKind::TarGz, archive, staging, os);
            assert_eq!(command_line(&tar), ["tar", "-xzf", a, "-C", s]);
            let zip = extract_command(ArchiveKind::Zip, archive, staging, os);
            assert_eq!(command_line(&zip), ["unzip", "-q", a, "-d", s]);
        }
        let pkg = extract_command(ArchiveKind::Pkg, archive, staging, Os::Mac);
        assert_eq!(
            command_line(&pkg),
            ["/usr/sbin/pkgutil", "--expand-full", a, s]
        );

        // Windows names its own bsdtar, read from `SystemRoot` as the
        // wrapper reads it.
        let mut tar_exe = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        tar_exe.push("\\System32\\tar.exe");
        let tar_exe = tar_exe.to_string_lossy().into_owned();
        let tar = extract_command(ArchiveKind::TarGz, archive, staging, Os::Windows);
        assert_eq!(command_line(&tar), [tar_exe.as_str(), "-xzf", a, "-C", s]);
        let zip = extract_command(ArchiveKind::Zip, archive, staging, Os::Windows);
        assert_eq!(command_line(&zip), [tar_exe.as_str(), "-xf", a, "-C", s]);
        assert_eq!(
            windows_tar(None),
            OsString::from("C:\\Windows\\System32\\tar.exe")
        );
        assert_eq!(
            windows_tar(Some(OsString::from("D:\\Win"))),
            OsString::from("D:\\Win\\System32\\tar.exe")
        );

        // The inherited environment and working folder.
        for spec in [tar, zip, pkg] {
            assert!(spec.env.is_empty());
            assert_eq!(spec.cwd, None);
        }
    }

    #[test]
    fn rename_waits_follow_fibonacci_and_stop() {
        let waits = rename_waits(Duration::from_secs(30));
        let ms: Vec<u128> = waits.iter().map(Duration::as_millis).collect();
        assert_eq!(ms[..6], [10, 10, 20, 30, 50, 80]);
        assert!(waits.iter().all(|wait| *wait <= Duration::from_secs(2)));
        let sum: Duration = waits.iter().sum();
        assert!(sum >= Duration::from_secs(30), "{sum:?}");
        assert!(sum < Duration::from_secs(32), "{sum:?}");
        assert!(rename_waits(Duration::ZERO).is_empty());
    }

    /// A tool run that ended as `end`, with `ring` as its last lines.
    fn tool_run(end: ToolEnd, ring: &[&str]) -> ToolRun {
        ToolRun {
            end,
            stdout: String::new(),
            ring: ring.iter().map(|line| (*line).to_owned()).collect(),
        }
    }

    /// The reason of a failed `tool_result`.
    fn tool_reason(spec: &ChildSpec, run: ToolRun) -> String {
        match tool_result(spec, run) {
            Err(Failure::Failed { reason, stderr }) => {
                assert_eq!(stderr, reason);
                reason
            }
            other => panic!("not a failure: {other:?}"),
        }
    }

    #[test]
    fn tool_failures_name_the_command() {
        let tar = extract_command(
            ArchiveKind::TarGz,
            Path::new("/a"),
            Path::new("/s"),
            Os::Linux,
        );
        let exited = |code, signal: Option<&str>| {
            ToolEnd::Exited(ExitInfo {
                code,
                signal: signal.map(str::to_owned),
            })
        };
        assert_eq!(
            tool_result(&tar, tool_run(exited(Some(0), None), &["x"])),
            Ok(())
        );
        assert_eq!(
            tool_reason(
                &tar,
                tool_run(
                    exited(Some(2), None),
                    &["", "  gzip: not in gzip format", "tar: exiting  "]
                )
            ),
            "tar -xzf /a -C /s\nExit code: 2\nOutput:\ngzip: not in gzip format\ntar: exiting"
        );
        assert_eq!(
            tool_reason(&tar, tool_run(exited(None, Some("SIGKILL")), &[" "])),
            "tar -xzf /a -C /s\nExit code: SIGKILL\n(no output captured)"
        );
        assert_eq!(
            tool_result(&tar, tool_run(ToolEnd::Cancelled, &[])),
            Err(Failure::Cancelled)
        );

        // A tool looked for on the PATH gets the hint; a full path does not.
        let unzip = extract_command(
            ArchiveKind::Zip,
            Path::new("/a"),
            Path::new("/s"),
            Os::Linux,
        );
        let missing = || ToolEnd::NotStarted("No such file or directory (os error 2)".to_owned());
        assert_eq!(
            tool_reason(&unzip, tool_run(missing(), &[])),
            "Could not start unzip: No such file or directory (os error 2). \
             Install unzip and try again."
        );
        let pkg = extract_command(ArchiveKind::Pkg, Path::new("/a"), Path::new("/s"), Os::Mac);
        assert_eq!(
            tool_reason(&pkg, tool_run(missing(), &[])),
            "Could not start /usr/sbin/pkgutil: No such file or directory (os error 2)"
        );
    }

    #[test]
    fn part_names_are_new_siblings_with_the_pid() {
        let install_path = Path::new("/h/.shinytauri/runtimes/R-4.6.2");
        let first = part_name(install_path);
        let second = part_name(install_path);
        assert_ne!(first, second);
        let prefix = format!("R-4.6.2.part-{}-", std::process::id());
        for part in [&first, &second] {
            assert_eq!(part.parent(), install_path.parent());
            let name = part.file_name().unwrap().to_str().unwrap();
            let hex = name
                .strip_prefix(&prefix)
                .unwrap_or_else(|| panic!("{name}"));
            assert_eq!(hex.len(), 16, "{name}");
            assert!(
                hex.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
                "{name}"
            );
        }
        // A trailing separator does not put the name inside the folder.
        let trailing = part_name(Path::new("/h/R-4.6.2/"));
        assert_eq!(trailing.parent(), Some(Path::new("/h")));
    }

    #[test]
    fn random_hex16_gives_fresh_lowercase_hex() {
        let (first, second) = (random_hex16(), random_hex16());
        for hex in [&first, &second] {
            assert_eq!(hex.len(), 16, "{hex}");
            assert!(
                hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
                "{hex}"
            );
        }
        assert_ne!(first, second);
    }

    #[test]
    fn the_stall_text() {
        assert_eq!(
            stall_text(Duration::from_secs(60)),
            "Download stalled: no data for 60 seconds"
        );
        assert_eq!(
            stall_text(Duration::from_millis(100)),
            "Download stalled: no data for 0.1 seconds"
        );
    }

    #[test]
    fn percent_rounds() {
        assert_eq!(percent(1, 3), 33);
        assert_eq!(percent(2, 3), 67);
        assert_eq!(percent(1000, 1000), 100);
    }

    #[test]
    fn is_tls_failure_finds_a_wrapped_rustls_error() {
        let wrapped = io::Error::other(rustls::Error::General("x".into()));
        assert!(is_tls_failure(&wrapped));
        assert!(!is_tls_failure(&io::Error::other("plain")));
        // Deeper in the chain, as reqwest holds it.
        let outer = Layer::new(
            "error sending request",
            Some(Box::new(Layer::new(
                "client error (Connect)",
                Some(Box::new(wrapped)),
            ))),
        );
        assert!(is_tls_failure(&outer));
        let plain = Layer::new(
            "error sending request",
            Some(Box::new(io::Error::other("plain"))),
        );
        assert!(!is_tls_failure(&plain));
    }

    #[test]
    fn error_chain_drops_repeats() {
        let repeated = Layer::new(
            "same",
            Some(Box::new(Layer::new(
                "same",
                Some(Box::new(Layer::new("root", None))),
            ))),
        );
        assert_eq!(error_chain(&repeated), "same: root");
        // Only a repeat of the part just before is left out.
        let apart = Layer::new(
            "a",
            Some(Box::new(Layer::new(
                "b",
                Some(Box::new(Layer::new("a", None))),
            ))),
        );
        assert_eq!(error_chain(&apart), "a: b: a");
    }

    #[test]
    fn redirect_checks() {
        assert_eq!(
            redirect_check("http://x/", 1, false),
            Err("Refusing to download over plain HTTP: http://x/".to_owned())
        );
        assert_eq!(redirect_check("http://x/", 1, true), Ok(()));
        assert_eq!(redirect_check("https://x/", 1, false), Ok(()));
        assert_eq!(redirect_check("https://x/", 5, false), Ok(()));
        assert_eq!(
            redirect_check("https://x/", 6, false),
            Err("Too many redirects while downloading runtime".to_owned())
        );
    }

    #[test]
    fn a_url_that_cannot_be_read_is_not_called_plain_http() {
        // A typo in a `https` URL gets its own text, whether or not plain
        // HTTP is allowed.
        for allow_http in [false, true] {
            assert_eq!(
                redirect_check("https://host:70000/R.tar.gz", 1, allow_http),
                Err(
                    "Invalid download URL https://host:70000/R.tar.gz: invalid port number"
                        .to_owned()
                )
            );
        }
        // Every scheme that is not `https` is refused; the scheme is read
        // without regard to case.
        assert_eq!(
            redirect_check("ftp://x/", 1, false),
            Err("Refusing to download over plain HTTP: ftp://x/".to_owned())
        );
        assert_eq!(redirect_check("HTTPS://x/", 1, false), Ok(()));
    }
}
