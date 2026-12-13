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
mod tests {
    use super::*;
    use crate::shell::LIFECYCLE_PAGE;
    use crate::urls::shell_page_url;

    fn url(text: &str) -> Url {
        Url::parse(text).expect("a URL")
    }

    /// A Downloads folder that need not exist: the rules only compare
    /// paths.
    fn downloads() -> PathBuf {
        PathBuf::from("/Users/someone/Downloads")
    }

    /// A destination must sit directly in the
    /// Downloads folder, with a plain name that holds no control character
    /// and no line or paragraph separator.
    #[test]
    fn a_download_outside_the_downloads_folder_is_refused() {
        let dl = downloads();
        assert!(destination_ok(&dl.join("report.csv"), &dl));
        for bad in [
            dl.join("../.zshrc"),
            dl.join("a/b.csv"),
            dl.join(".."),
            PathBuf::from("/tmp/report.csv"),
            dl.join("a\n[2026-12-10T00:00:00.000Z] [ERROR] x.csv"),
            dl.join("a\u{1b}.csv"),
            dl.join("a\u{2028}.csv"),
            dl.clone(),
        ] {
            assert!(!destination_ok(&bad, &dl), "{bad:?}");
        }
    }

    /// No Downloads folder, or a page other than the
    /// app's, refuses; otherwise the destination is kept.
    #[test]
    fn no_downloads_folder_refuses() {
        let dl = downloads();
        let any = dl.join("r.csv");
        assert_eq!(download_step(true, None, &any), DownloadStep::Refuse);
        assert_eq!(
            download_step(false, Some(&dl), &dl.join("r.csv")),
            DownloadStep::Refuse
        );
        assert_eq!(
            download_step(true, Some(&dl), &dl.join("r.csv")),
            DownloadStep::Save(dl.join("r.csv"))
        );
        assert_eq!(
            download_step(true, Some(&dl), &dl.join("../r.csv")),
            DownloadStep::Refuse
        );
    }

    /// The finished line names the path the request
    /// recorded, else the address; addresses are cut and paths escaped.
    #[test]
    fn finished_lines_name_the_recorded_path() {
        let dl = downloads();
        let address = url("http://127.0.0.1:3838/session/abc/download/r?w=");
        let mut paths = DownloadPaths::new();
        paths.record(&address, dl.join("r.csv"));
        assert_eq!(
            finished_line(&address, paths.take(&address).as_deref()),
            format!("Download finished: {}", dl.join("r.csv").display())
        );
        assert_eq!(
            finished_line(&address, paths.take(&address).as_deref()),
            format!("Download finished: {address}")
        );

        let long = url(&format!("http://127.0.0.1:3838/{}", "a".repeat(278)));
        assert_eq!(long.as_str().chars().count(), 300);
        let cut = shorten_for_log(long.as_str());
        assert!(cut.ends_with("... (cut from 300 characters)"), "{cut}");
        assert_eq!(
            finished_line(&long, None),
            format!("Download finished: {cut}")
        );
        assert_eq!(failed_line(&long), format!("Download failed: {cut}"));
        assert_eq!(failed_line(&address), format!("Download failed: {address}"));

        let odd = dl.join("a\rb.csv");
        let escaped = dl.join(r"a\u{d}b.csv");
        assert_eq!(
            finished_line(&address, Some(&odd)),
            format!("Download finished: {}", escaped.display())
        );
        assert_eq!(
            saved_line(&odd),
            format!("Saved a download to {}", escaped.display())
        );
    }

    /// Two downloads of one address keep their own paths, oldest first.
    #[test]
    fn each_download_of_an_address_keeps_its_path() {
        let dl = downloads();
        let address = url("http://127.0.0.1:3838/session/abc/download/r?w=");
        let other = url("http://127.0.0.1:3838/session/abc/download/s?w=");
        let mut paths = DownloadPaths::new();
        paths.record(&address, dl.join("r.csv"));
        paths.record(&other, dl.join("s.csv"));
        paths.record(&address, dl.join("r (1).csv"));
        assert_eq!(paths.take(&address), Some(dl.join("r.csv")));
        assert_eq!(paths.take(&address), Some(dl.join("r (1).csv")));
        assert_eq!(paths.take(&address), None);
        assert_eq!(paths.take(&other), Some(dl.join("s.csv")));
    }

    /// The app origin's rules, the window's shell pages addressed as on
    /// macOS and Linux.
    fn nav_on_3838() -> Mutex<NavPolicy> {
        let mut nav = NavPolicy::new(vec![shell_page_url(LIFECYCLE_PAGE, false)], true);
        nav.set_app_origin(Some("http://127.0.0.1:3838".to_owned()));
        Mutex::new(nav)
    }

    /// A download is refused unless the window shows the app
    /// page and the system has a Downloads folder, and a refused
    /// destination is a WARN.
    #[test]
    fn downloads_need_the_app_page() {
        debug::set_quiet_stderr(true);
        let watch = debug::watch_log();
        let dl = downloads();
        let nav = nav_on_3838();
        let session = Session::new();
        let paths = Mutex::new(DownloadPaths::new());
        let request = |address: &Url, destination: &mut PathBuf| {
            on_download(
                &session,
                &nav,
                Some(&dl),
                &paths,
                DownloadEvent::Requested {
                    url: address.clone(),
                    destination,
                },
            )
        };

        let shell = url("http://127.0.0.1:3838/session/dnap-shell/download/r?w=");
        let outside = url("http://127.0.0.1:3838/session/dnap-outside/download/r?w=");
        let escape = url("http://127.0.0.1:3838/session/dnap-escape/download/r?w=");
        let saved = url("http://127.0.0.1:3838/session/dnap-saved/download/r?w=");

        // No page yet.
        assert!(!request(&shell, &mut dl.join("r.csv")));
        // The lifecycle page, then an outside page.
        session.page_committed(&shell_page_url(LIFECYCLE_PAGE, false), &lock(&nav), false);
        assert!(!request(&shell, &mut dl.join("r.csv")));
        session.page_committed(&url("https://evil.example/"), &lock(&nav), false);
        assert!(!request(&outside, &mut dl.join("r.csv")));

        // The app page, with a name that leaves the folder, then a plain one.
        session.page_committed(&url("http://127.0.0.1:3838/"), &lock(&nav), false);
        let mut out_of_folder = dl.join("../.zshrc");
        assert!(!request(&escape, &mut out_of_folder));
        assert_eq!(out_of_folder, dl.join("../.zshrc"));
        let mut plain = dl.join("dnap-r.csv");
        assert!(request(&saved, &mut plain));
        assert_eq!(plain, dl.join("dnap-r.csv"));

        // No Downloads folder: refused on the app page too.
        let nowhere = url("http://127.0.0.1:3838/session/dnap-nowhere/download/r?w=");
        let allowed = on_download(
            &session,
            &nav,
            None,
            &paths,
            DownloadEvent::Requested {
                url: nowhere.clone(),
                destination: &mut dl.join("r.csv"),
            },
        );
        assert!(!allowed);

        let lines = watch.lines();
        for refused in [&shell, &outside, &escape, &nowhere] {
            let line = format!("WARN {}", failed_line(refused));
            assert!(lines.contains(&line), "{line} in {lines:#?}");
        }
        let line = format!("INFO {}", saved_line(&dl.join("dnap-r.csv")));
        assert!(lines.contains(&line), "{line} in {lines:#?}");
        assert!(
            !lines.contains(&format!("WARN {}", failed_line(&saved))),
            "{lines:#?}"
        );
    }

    /// The finished line names the recorded path; a failed
    /// download is a WARN once, the refused one's already logged.
    #[test]
    fn finished_downloads_are_logged_once() {
        debug::set_quiet_stderr(true);
        let watch = debug::watch_log();
        let dl = downloads();
        let nav = nav_on_3838();
        let session = Session::new();
        session.page_committed(&url("http://127.0.0.1:3838/"), &lock(&nav), false);
        let paths = Mutex::new(DownloadPaths::new());
        let event = |address: &Url, destination: &mut PathBuf| {
            on_download(
                &session,
                &nav,
                Some(&dl),
                &paths,
                DownloadEvent::Requested {
                    url: address.clone(),
                    destination,
                },
            )
        };
        let finish = |address: &Url, success: bool| {
            on_download(
                &session,
                &nav,
                Some(&dl),
                &paths,
                DownloadEvent::Finished {
                    url: address.clone(),
                    path: None,
                    success,
                },
            )
        };

        let done = url("http://127.0.0.1:3838/session/fdlo-done/download/r?w=");
        let broken = url("http://127.0.0.1:3838/session/fdlo-broken/download/r?w=");
        let refused = url("http://127.0.0.1:3838/session/fdlo-refused/download/r?w=");
        let unseen = url("http://127.0.0.1:3838/session/fdlo-unseen/download/r?w=");
        assert!(event(&done, &mut dl.join("fdlo-done.csv")));
        assert!(event(&broken, &mut dl.join("fdlo-broken.csv")));
        assert!(!event(&refused, &mut dl.join("a/fdlo-refused.csv")));
        finish(&done, true);
        finish(&broken, false);
        finish(&refused, false);
        finish(&unseen, true);

        let lines = watch.lines();
        let count = |line: String| lines.iter().filter(|l| **l == line).count();
        assert_eq!(
            count(format!(
                "INFO {}",
                finished_line(&done, Some(&dl.join("fdlo-done.csv")))
            )),
            1,
            "{lines:#?}"
        );
        assert_eq!(
            count(format!("WARN {}", failed_line(&broken))),
            1,
            "{lines:#?}"
        );
        assert_eq!(
            count(format!("WARN {}", failed_line(&refused))),
            1,
            "{lines:#?}"
        );
        assert_eq!(
            count(format!("INFO {}", finished_line(&unseen, None))),
            1,
            "{lines:#?}"
        );
    }
}
