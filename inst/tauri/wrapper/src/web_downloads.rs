//! Downloads the app page starts.
//! The runtime downloader is `download.rs`'s.
//!
//! A download is refused unless the window shows the app page, and saved
//! only directly in the Downloads folder under a plain name. On macOS and
//! Linux Tauri's `on_download` hook runs [`on_download`]; Windows leaves
//! the download to WebView2's own screen and applies the same rules from
//! its `DownloadStarting` event (`shell.rs`).

use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

use tauri::webview::DownloadEvent;
use url::Url;

use crate::debug::{self, Level};
use crate::logfile::escape_controls;
use crate::permissions::page_allows;
use crate::process::lock;
use crate::session::Session;
use crate::urls::{NavPolicy, shorten_for_log};

/// What a download request gets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadStep {
    /// Save the file at this path.
    Save(PathBuf),
    /// Refuse the download.
    Refuse,
}

/// Whether `destination` sits directly in `downloads`, under a plain file
/// name with no control character, U+2028 or U+2029 in it. The page names the file through `Content-Disposition`,
/// and wry adds that name to the folder unchanged, so a name could climb
/// out of it or forge a log line.
pub fn destination_ok(destination: &Path, downloads: &Path) -> bool {
    let Ok(rest) = destination.strip_prefix(downloads) else {
        return false;
    };
    let mut parts = rest.components();
    let (Some(Component::Normal(name)), None) = (parts.next(), parts.next()) else {
        return false;
    };
    name.to_str()
        .is_some_and(|name| !name.chars().any(breaks_a_line))
}

/// Whether `c` is a control character, or a line or paragraph separator.
fn breaks_a_line(c: char) -> bool {
    c.is_control() || c == '\u{2028}' || c == '\u{2029}'
}

/// What to do with a download to `destination`: save it
/// there only while the window shows the app page (`page_ok`), the system
/// has a Downloads folder, and the destination passes [`destination_ok`].
pub fn download_step(page_ok: bool, downloads: Option<&Path>, destination: &Path) -> DownloadStep {
    match downloads {
        Some(downloads) if page_ok && destination_ok(destination, downloads) => {
            DownloadStep::Save(destination.to_path_buf())
        }
        _ => DownloadStep::Refuse,
    }
}

/// Where each download the wrapper let through is saved, by its address,
/// for the finished line, since macOS's `Finished` carries no path; and the addresses whose requests were refused, whose failure
/// is already logged.
#[derive(Debug, Default)]
pub struct DownloadPaths {
    saved: Vec<(Url, PathBuf)>,
    refused: Vec<Url>,
}

impl DownloadPaths {
    /// No download yet.
    pub fn new() -> DownloadPaths {
        DownloadPaths::default()
    }

    /// Records that the download of `url` is saved at `path`.
    pub fn record(&mut self, url: &Url, path: PathBuf) {
        self.saved.push((url.clone(), path));
    }

    /// The path the oldest download of `url` still recorded is saved at,
    /// which is forgotten.
    pub fn take(&mut self, url: &Url) -> Option<PathBuf> {
        let at = self.saved.iter().position(|(saved, _)| saved == url)?;
        Some(self.saved.remove(at).1)
    }

    /// Records that a request for `url` was refused, with its WARN logged.
    pub fn refuse(&mut self, url: &Url) {
        self.refused.push(url.clone());
    }

    /// Whether a refusal of `url` is recorded; one is forgotten.
    pub fn take_refusal(&mut self, url: &Url) -> bool {
        let at = self.refused.iter().position(|refused| refused == url);
        at.map(|at| self.refused.remove(at)).is_some()
    }
}

/// INFO `Saved a download to <path>`, the path escaped.
pub fn saved_line(path: &Path) -> String {
    format!("Saved a download to {}", path_text(path))
}

/// WARN `Download failed: <url>`, the address cut and escaped.
pub fn failed_line(url: &Url) -> String {
    failed_text(url.as_str())
}

/// [`failed_line`] for an address that may not parse, as WebView2 gives
/// it.
pub(crate) fn failed_text(address: &str) -> String {
    format!("Download failed: {}", address_text(address))
}

/// INFO `Download finished: <path>`, or `Download finished: <url>` when no
/// path was recorded.
pub fn finished_line(url: &Url, path: Option<&Path>) -> String {
    match path {
        Some(path) => format!("Download finished: {}", path_text(path)),
        None => format!("Download finished: {}", address_text(url.as_str())),
    }
}

fn path_text(path: &Path) -> String {
    escape_controls(&path.to_string_lossy())
}

fn address_text(address: &str) -> String {
    escape_controls(&shorten_for_log(address))
}

/// Tauri's `on_download` on macOS and Linux. A
/// `Requested` download is saved, with no question, only as
/// [`download_step`] allows, judged by the page the window last committed,
/// never by asking the web view; a refused one is a WARN. `Finished` logs
/// the recorded path, or a WARN for a failure not already logged at its
/// refusal.
///
/// macOS asks no question either: a check found that a Save dialog run inside
/// this hook aborts the app when a second download asks for its destination
/// while the dialog is open, as wry holds its handler's `RefCell` borrowed
/// through the call (`wry-0.58.2/src/wkwebview/download.rs:76`). On Linux the
/// dialog would hang.
pub fn on_download(
    session: &Session,
    nav: &Mutex<NavPolicy>,
    downloads: Option<&Path>,
    paths: &Mutex<DownloadPaths>,
    event: DownloadEvent<'_>,
) -> bool {
    match event {
        DownloadEvent::Requested { url, destination } => {
            let page_ok = page_allows(session.top_page().as_ref(), lock(nav).app_origin());
            match download_step(page_ok, downloads, destination) {
                DownloadStep::Save(path) => {
                    debug::log(Level::Info, &saved_line(&path));
                    destination.clone_from(&path);
                    lock(paths).record(&url, path);
                    true
                }
                DownloadStep::Refuse => {
                    lock(paths).refuse(&url);
                    debug::log(Level::Warn, &failed_line(&url));
                    false
                }
            }
        }
        DownloadEvent::Finished { url, success, .. } => {
            let (saved, refused) = {
                let mut paths = lock(paths);
                let saved = paths.take(&url);
                let refused = saved.is_none() && !success && paths.take_refusal(&url);
                (saved, refused)
            };
            if success {
                debug::log(Level::Info, &finished_line(&url, saved.as_deref()));
            } else if !refused {
                debug::log(Level::Warn, &failed_line(&url));
            }
            true
        }
        _ => true,
    }
}

#[cfg(test)]
#[path = "unit_tests/web_downloads.rs"]
mod tests;
