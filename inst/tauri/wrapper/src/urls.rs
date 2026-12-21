//! Where a URL belongs, which page may call the lifecycle commands, and what
//! the main window does with a navigation or a new window.

use std::time::{Duration, Instant};

use url::{Host, Url};

use crate::logfile;

/// How many characters of an address a log line keeps.
const LOG_URL_LIMIT: usize = 200;

/// How long a shell-page permit stays usable after it is granted.
pub const PERMIT_LIFE: Duration = Duration::from_secs(10);

/// Where a URL belongs, as shinyelectron's `classifyUrl` decides it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UrlClass {
    /// The app itself: its origin, `about:blank`, `about:srcdoc`, and a
    /// `blob:` URL whose inner origin is the app's.
    Internal,
    /// Any other `http(s)` URL, and `mailto:`, for the browser or mail client.
    External,
    /// Everything else, never opened.
    Blocked,
}

/// The origin of an `http(s)` URL, such as `http://127.0.0.1:3838`, with
/// `localhost` written as `127.0.0.1` and a default port left out. `None` for
/// any other URL, or text that is not one.
pub fn app_origin(url: &str) -> Option<String> {
    Url::parse(url).ok().as_ref().and_then(http_origin)
}

fn http_origin(u: &Url) -> Option<String> {
    if !is_http(u) {
        return None;
    }
    let host = match u.host_str()? {
        "localhost" => "127.0.0.1",
        host => host,
    };
    Some(match u.port() {
        Some(port) => format!("{}://{host}:{port}", u.scheme()),
        None => format!("{}://{host}", u.scheme()),
    })
}

fn is_http(u: &Url) -> bool {
    matches!(u.scheme(), "http" | "https")
}

/// Whether `url` is an `http` URL, on any port, for this machine:
/// its host is in `127.0.0.0/8` or is `0.0.0.0`, is `[::1]` or `[::]` or the
/// IPv4-mapped form of one of those IPv4 hosts, or is `localhost` or a name
/// ending in `.localhost`, ignoring ASCII case and one trailing dot. The `url`
/// crate has already turned other IPv4 spellings, such as `0x7f.1`, into
/// their address.
pub fn is_loopback_http(url: &Url) -> bool {
    if url.scheme() != "http" {
        return false;
    }
    match url.host() {
        Some(Host::Ipv4(a)) => a.is_loopback() || a.is_unspecified(),
        Some(Host::Ipv6(a)) => {
            a.is_loopback()
                || a.is_unspecified()
                || a.to_ipv4_mapped()
                    .is_some_and(|v| v.is_loopback() || v.is_unspecified())
        }
        Some(Host::Domain(d)) => {
            let name = d.strip_suffix('.').unwrap_or(d).to_ascii_lowercase();
            name == "localhost" || name.ends_with(".localhost")
        }
        None => false,
    }
}

fn is_app_origin(origin: Option<String>, app_origins: &[String]) -> bool {
    origin.is_some_and(|origin| {
        app_origins
            .iter()
            .any(|o| app_origin(o).as_ref() == Some(&origin))
    })
}

/// Where `url` belongs, given the app's own origins (a port of shinyelectron's
/// `classifyUrl`, `afb9f1e:inst/electron/backends/shell-guard.js:55-75`).
pub fn classify_url(url: &str, app_origins: &[String]) -> UrlClass {
    let Ok(u) = Url::parse(url) else {
        return UrlClass::Blocked;
    };
    match u.scheme() {
        "http" | "https" if is_app_origin(http_origin(&u), app_origins) => UrlClass::Internal,
        "http" | "https" | "mailto" => UrlClass::External,
        "about" if url == "about:blank" || url == "about:srcdoc" => UrlClass::Internal,
        // A blob: URL is judged by the origin of the URL inside it.
        "blob" if is_app_origin(app_origin(u.path()), app_origins) => UrlClass::Internal,
        _ => UrlClass::Blocked,
    }
}

/// Where a navigation inside a frame belongs, as shinyelectron's
/// `classifyFrameNavigation` decides it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameClass {
    /// The frame does not show one of the app's own addresses, so the
    /// guard leaves it alone.
    Ignore,
    /// The frame shows the app, so the navigation is held to
    /// [`classify_url`]'s rule.
    Url(UrlClass),
}

/// Where a navigation to `target`, started in a frame that shows
/// `frame_url`, belongs: [`FrameClass::Ignore`] unless the frame shows one
/// of `app_origins`, else [`classify_url`]'s class for `target` (a port of `f22d49e:inst/electron/backends/shell-guard.js:85-88`).
pub fn classify_frame_navigation(
    target: &str,
    frame_url: &str,
    app_origins: &[String],
) -> FrameClass {
    if is_app_origin(app_origin(frame_url), app_origins) {
        FrameClass::Url(classify_url(target, app_origins))
    } else {
        FrameClass::Ignore
    }
}

/// What macOS's proxy navigation delegate does with a frame's navigation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameStep {
    /// Let the frame load it.
    Allow,
    /// Open it in the browser or mail client, and load nothing.
    OpenAndCancel,
    /// Load nothing.
    Block,
}

/// What to do with a navigation to `target` in a frame that shows
/// `frame_url`: [`classify_frame_navigation`]'s class as a step.
pub fn frame_step(target: &str, frame_url: &str, app_origins: &[String]) -> FrameStep {
    match classify_frame_navigation(target, frame_url, app_origins) {
        FrameClass::Ignore | FrameClass::Url(UrlClass::Internal) => FrameStep::Allow,
        FrameClass::Url(UrlClass::External) => FrameStep::OpenAndCancel,
        FrameClass::Url(UrlClass::Blocked) => FrameStep::Block,
    }
}

/// `url` as a log line carries it: whole up to 200 characters, else its
/// first 200 followed by `... (cut from <n> characters)`, as upstream's
/// `shortenForLog`.
pub fn shorten_for_log(url: &str) -> String {
    logfile::cut(url, LOG_URL_LIMIT)
}

/// The URL Tauri serves a shell page at: `tauri://localhost/<page>` on macOS
/// and Linux, `http://tauri.localhost/<page>` on Windows.
pub fn shell_page_url(page: &str, windows: bool) -> Url {
    let base = if windows {
        "http://tauri.localhost/"
    } else {
        "tauri://localhost/"
    };
    Url::parse(base)
        .and_then(|base| base.join(page))
        .expect("a shell page name is a relative URL")
}

/// `url` with `app=<id>` added to its query, the id form-encoded: a suite's
/// startup page for a pick, `lifecycle.html?app=<id>`, whose head script
/// reads the id and takes that app's colors.
pub fn with_app(url: &Url, app_id: &str) -> Url {
    let mut url = url.clone();
    url.query_pairs_mut().append_pair("app", app_id);
    url
}

/// `url` without its query and fragment.
fn bare(url: &Url) -> Url {
    let mut u = url.clone();
    u.set_query(None);
    u.set_fragment(None);
    u
}

/// Whether a lifecycle command came from a shell page in the main window:
/// the webview is labeled `main` and shows one of `shell_urls`, query and
/// fragment aside.
pub fn is_trusted_sender(label: &str, url: &Url, shell_urls: &[Url]) -> bool {
    let url = bare(url);
    label == "main" && shell_urls.iter().any(|s| bare(s) == url)
}

/// What the main window does with a navigation or a new window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavDecision {
    /// Load it.
    Allow,
    /// Open it in the browser or mail client, and load nothing.
    OpenExternal,
    /// Load nothing.
    Block,
    /// Load nothing: a loopback address while no app is shown.
    NoAppOpen,
}

/// The main window's navigation rules. Tauri calls them for its own
/// navigations too, so a shell page loads only with a permit the wrapper
/// grants right before it navigates there: the app's page can never load
/// one, and with it the lifecycle commands. Each permit lets one navigation
/// to its page load, within [`PERMIT_LIFE`] of its grant.
#[derive(Clone, Debug)]
pub struct NavPolicy {
    /// The shell pages, without query and fragment.
    shell_urls: Vec<Url>,
    /// Whether Tauri's navigation hook also fires for frames, as it does on
    /// Linux, so an outside URL may be a frame. On macOS the proxy
    /// navigation delegate decides frames itself.
    reports_frames: bool,
    /// The permits not yet used, oldest first: each a shell page, without
    /// query and fragment, and when it was granted.
    permits: Vec<(Url, Instant)>,
    app_origin: Option<String>,
}

impl NavPolicy {
    /// Rules for these shell pages, with no permit and no app origin yet. The
    /// app passes `reports_frames = cfg!(target_os = "linux")`.
    pub fn new(shell_urls: Vec<Url>, reports_frames: bool) -> NavPolicy {
        NavPolicy {
            shell_urls: shell_urls.iter().map(bare).collect(),
            reports_frames,
            permits: Vec::new(),
            app_origin: None,
        }
    }

    /// Let one more navigation to this shell page, whatever its query, load
    /// within [`PERMIT_LIFE`] from now.
    pub fn permit_shell(&mut self, url: Url) {
        self.permit_shell_at(url, Instant::now());
    }

    /// [`NavPolicy::permit_shell`], granted at `at`.
    pub fn permit_shell_at(&mut self, url: Url, at: Instant) {
        self.permits.push((bare(&url), at));
    }

    /// Takes back the newest permit for this shell page, whatever its query,
    /// as a navigation that failed to start leaves it unused.
    pub fn withdraw_permit(&mut self, url: &Url) {
        let page = bare(url);
        if let Some(at) = self.permits.iter().rposition(|(p, _)| *p == page) {
            self.permits.remove(at);
        }
    }

    /// The origin of the app's server, such as `http://127.0.0.1:3838`, or
    /// `None` while there is no server.
    pub fn set_app_origin(&mut self, origin: Option<String>) {
        self.app_origin = origin;
    }

    /// The origin of the app's server, or `None` while no app is shown.
    pub fn app_origin(&self) -> Option<&str> {
        self.app_origin.as_deref()
    }

    /// What to do with a navigation of the main window to `url` now.
    pub fn decide(&mut self, url: &Url) -> NavDecision {
        self.decide_at(url, Instant::now())
    }

    /// What to do with a navigation of the main window to `url` at `now`. A
    /// shell page loads only by using up the oldest permit for it still
    /// within [`PERMIT_LIFE`]; permits past it are dropped.
    pub fn decide_at(&mut self, url: &Url, now: Instant) -> NavDecision {
        let page = bare(url);
        if self.shell_urls.contains(&page) {
            return if self.use_permit(&page, now) {
                NavDecision::Allow
            } else {
                NavDecision::Block
            };
        }
        if self.on_shell_origin(url) {
            return NavDecision::Block;
        }
        if self.is_loopback_with_no_app(url) {
            return NavDecision::NoAppOpen;
        }
        match self.classify(url) {
            UrlClass::Internal => NavDecision::Allow,
            UrlClass::External if self.reports_frames && self.is_outside(url) => NavDecision::Allow,
            UrlClass::External => NavDecision::OpenExternal,
            UrlClass::Blocked => NavDecision::Block,
        }
    }

    /// Drops the permits past [`PERMIT_LIFE`] at `now`, then uses up the
    /// oldest one left for `page`, if there is one.
    fn use_permit(&mut self, page: &Url, now: Instant) -> bool {
        self.permits
            .retain(|(_, at)| now.saturating_duration_since(*at) <= PERMIT_LIFE);
        match self.permits.iter().position(|(p, _)| p == page) {
            Some(at) => {
                self.permits.remove(at);
                true
            }
            None => false,
        }
    }

    /// Whether `url` is an `http(s)` URL on neither the shell origin nor the
    /// app origin: the URLs `reports_frames` lets load.
    pub fn is_outside(&self, url: &Url) -> bool {
        is_http(url) && !self.on_shell_origin(url) && self.classify(url) == UrlClass::External
    }

    /// Whether `url` is one of the app's own: its origin, `about:blank`,
    /// `about:srcdoc`, or a `blob:` URL of its origin.
    pub fn is_app_url(&self, url: &Url) -> bool {
        self.classify(url) == UrlClass::Internal
    }

    /// What to do with a request for a new window: outside URLs and `mailto:`
    /// open in the browser or mail client, and nothing opens a window, the
    /// app's own URLs included. A loopback address
    /// opens nowhere while no app is shown.
    pub fn decide_new_window(&self, url: &Url) -> NavDecision {
        if self.on_shell_origin(url) {
            NavDecision::Block
        } else if self.is_loopback_with_no_app(url) {
            NavDecision::NoAppOpen
        } else if self.classify(url) == UrlClass::External {
            NavDecision::OpenExternal
        } else {
            NavDecision::Block
        }
    }

    /// Whether `url` is a loopback address while no app is shown, so neither
    /// a late load of a closed app nor a link to one loads or opens. The shell-page checks come first: Windows serves the shell pages
    /// at `http://tauri.localhost/`.
    fn is_loopback_with_no_app(&self, url: &Url) -> bool {
        self.app_origin().is_none() && is_loopback_http(url)
    }

    fn classify(&self, url: &Url) -> UrlClass {
        classify_url(url.as_str(), self.app_origin.as_slice())
    }

    /// What to do with a navigation to `target` in a frame that shows
    /// `shown`, or nothing yet (`None`): [`frame_step`], except that a frame
    /// showing nothing may not load a shell-origin address, as the macOS
    /// guard refused.
    pub fn frame_step(&self, target: &str, shown: Option<&str>) -> FrameStep {
        if shown.is_none()
            && Url::parse(target)
                .ok()
                .is_some_and(|url| self.on_shell_origin(&url))
        {
            return FrameStep::Block;
        }
        let origins: Vec<String> = self.app_origin.iter().cloned().collect();
        frame_step(target, shown.unwrap_or(""), &origins)
    }

    /// Whether `url` has a shell page's scheme, host and port. Compared by
    /// hand: `Url::origin()` is opaque, and so never equal, for `tauri:`.
    fn on_shell_origin(&self, url: &Url) -> bool {
        self.shell_urls.iter().any(|s| {
            s.scheme() == url.scheme()
                && s.host_str() == url.host_str()
                && s.port_or_known_default() == url.port_or_known_default()
        })
    }
}

#[cfg(test)]
#[path = "unit_tests/urls.rs"]
mod tests;
