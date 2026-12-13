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
/// reads the id and takes that app's colours.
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
/// the webview is labelled `main` and shows one of `shell_urls`, query and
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
mod tests {
    use super::*;
    use crate::shell::LIFECYCLE_PAGE;

    fn app() -> Vec<String> {
        vec!["http://127.0.0.1:3838".to_string()]
    }

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    fn shell() -> Url {
        shell_page_url("lifecycle.html", false)
    }

    fn policy() -> NavPolicy {
        NavPolicy::new(vec![shell()], false)
    }

    #[test]
    fn app_origin_treats_localhost_as_127_0_0_1() {
        assert_eq!(
            app_origin("http://localhost:3838/x?y#z").as_deref(),
            Some("http://127.0.0.1:3838")
        );
        assert_eq!(
            app_origin("http://127.0.0.1:3838/").as_deref(),
            Some("http://127.0.0.1:3838")
        );
        assert_eq!(app_origin("tauri://localhost/lifecycle.html"), None);
        assert_eq!(app_origin("not a url"), None);
    }

    #[test]
    fn app_origin_leaves_out_the_default_port() {
        assert_eq!(
            app_origin("https://example.org:443/a").as_deref(),
            Some("https://example.org")
        );
        assert_eq!(
            app_origin("http://[::1]:3838/").as_deref(),
            Some("http://[::1]:3838")
        );
    }

    #[test]
    fn classify_url_matches_shinyelectron() {
        for u in [
            "http://localhost:3838/",
            "http://127.0.0.1:3838/session/1/download/x",
            "about:blank",
            "about:srcdoc",
            "blob:http://localhost:3838/3f1c",
        ] {
            assert_eq!(classify_url(u, &app()), UrlClass::Internal, "{u}");
        }
        for u in [
            "https://cran.r-project.org/",
            "http://localhost:9999/",
            "mailto:a@b.example",
            "http://localhost:3838@evil.example/",
            "http://127.0.0.1.evil.example:3838/",
        ] {
            assert_eq!(classify_url(u, &app()), UrlClass::External, "{u}");
        }
        for u in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,x",
            "tel:+15550100",
            "zotero://select/items/1",
            "not a url",
            "",
            "blob:https://evil.example/3f1c",
            "blob:http://localhost:3838@evil.example/x",
        ] {
            assert_eq!(classify_url(u, &app()), UrlClass::Blocked, "{u}");
        }
    }

    #[test]
    fn classify_url_without_an_app_origin() {
        assert_eq!(
            classify_url("http://127.0.0.1:3838/", &[]),
            UrlClass::External
        );
        assert_eq!(classify_url("about:blank", &[]), UrlClass::Internal);
        assert_eq!(
            classify_url("blob:http://127.0.0.1:3838/3f1c", &[]),
            UrlClass::Blocked
        );
    }

    #[test]
    fn shell_page_url_per_os() {
        assert_eq!(
            shell_page_url("lifecycle.html", false).as_str(),
            "tauri://localhost/lifecycle.html"
        );
        assert_eq!(
            shell_page_url("lifecycle.html", true).as_str(),
            "http://tauri.localhost/lifecycle.html"
        );
    }

    #[test]
    fn with_app_adds_the_app_id_to_both_shell_urls() {
        assert_eq!(
            with_app(&shell_page_url("lifecycle.html", false), "native").as_str(),
            "tauri://localhost/lifecycle.html?app=native"
        );
        assert_eq!(
            with_app(&shell_page_url("lifecycle.html", true), "native").as_str(),
            "http://tauri.localhost/lifecycle.html?app=native"
        );
    }

    #[test]
    fn with_app_form_encodes_the_id() {
        assert_eq!(with_app(&shell(), "a b&c").query(), Some("app=a+b%26c"));
    }

    /// Each permit lets one navigation to its page load, within
    /// `PERMIT_LIFE` of its grant, whatever the query; a withdrawn permit is
    /// the newest for its page.
    #[test]
    fn shell_pages_need_a_permit() {
        let t = Instant::now();
        let secs = Duration::from_secs;
        let launcher = shell_page_url("launcher.html", false);
        let mut p = NavPolicy::new(vec![shell(), launcher.clone()], false);
        assert_eq!(p.decide_at(&shell(), t), NavDecision::Block);

        // Two quick navigations to the same page: two permits, two loads.
        p.permit_shell_at(shell(), t);
        p.permit_shell_at(shell(), t);
        assert_eq!(p.decide_at(&shell(), t), NavDecision::Allow);
        assert_eq!(p.decide_at(&shell(), t), NavDecision::Allow);
        assert_eq!(p.decide_at(&shell(), t), NavDecision::Block);

        // A permit lasts PERMIT_LIFE.
        assert_eq!(PERMIT_LIFE, secs(10));
        p.permit_shell_at(shell(), t);
        assert_eq!(p.decide_at(&shell(), t + secs(9)), NavDecision::Allow);
        p.permit_shell_at(shell(), t);
        let expired = t + secs(10) + Duration::from_millis(1);
        assert_eq!(p.decide_at(&shell(), expired), NavDecision::Block);

        // A query needs a permit as well, and a permit for the bare page
        // serves it; other pages on the shell origin never load.
        let with_query = with_app(&shell(), "x");
        assert_eq!(p.decide_at(&with_query, t), NavDecision::Block);
        p.permit_shell_at(shell(), t);
        assert_eq!(
            p.decide_at(&url("tauri://localhost/other.html"), t),
            NavDecision::Block
        );
        assert_eq!(p.decide_at(&with_query, t), NavDecision::Allow);
        p.permit_shell(shell());
        assert_eq!(
            p.decide(&url("tauri://localhost/lifecycle.html?x=1#y")),
            NavDecision::Allow
        );

        // Withdrawing takes back the newest permit for the page, whatever
        // the query: with the one granted at t + 5 s gone, the one left,
        // granted at t, has expired by t + 11 s.
        p.permit_shell_at(shell(), t);
        p.permit_shell_at(with_query.clone(), t + secs(5));
        p.withdraw_permit(&with_query);
        assert_eq!(p.decide_at(&shell(), t + secs(11)), NavDecision::Block);
        // It takes back one permit, and none of another page's.
        p.permit_shell_at(launcher.clone(), t);
        p.permit_shell_at(shell(), t);
        p.permit_shell_at(shell(), t);
        p.withdraw_permit(&shell());
        assert_eq!(p.decide_at(&launcher, t), NavDecision::Allow);
        assert_eq!(p.decide_at(&shell(), t), NavDecision::Allow);
        assert_eq!(p.decide_at(&shell(), t), NavDecision::Block);
    }

    /// Upstream's cases: a frame showing the app is held to `classify_url`,
    /// `localhost` and `127.0.0.1` being one origin, and any other frame is
    /// left alone.
    #[test]
    fn frames_follow_upstreams_rule() {
        let in_app = "http://localhost:3838/app-frame.html";
        for (target, class) in [
            ("https://cran.r-project.org/", UrlClass::External),
            ("http://localhost:3838/other", UrlClass::Internal),
            ("tel:+15550100", UrlClass::Blocked),
        ] {
            assert_eq!(
                classify_frame_navigation(target, in_app, &app()),
                FrameClass::Url(class),
                "{target}"
            );
        }
        for (target, frame) in [
            ("https://b.example/", "https://a.example/"),
            ("https://a.example/", "about:blank"),
            ("https://a.example/", ""),
        ] {
            assert_eq!(
                classify_frame_navigation(target, frame, &app()),
                FrameClass::Ignore,
                "{target} in {frame:?}"
            );
        }
    }

    /// The macOS proxy's step for a frame's navigation. A frame
    /// that does not show the app, and an address of the app's own, load;
    /// an outside address from a frame showing the app opens in the
    /// browser; anything else is blocked.
    #[test]
    fn frame_steps() {
        let in_app = "http://localhost:3838/app-frame.html";
        for (target, frame, step) in [
            // Ignore
            ("https://b.example/", "https://a.example/", FrameStep::Allow),
            ("https://a.example/", "", FrameStep::Allow),
            ("tel:+15550100", "about:blank", FrameStep::Allow),
            // Url(Internal)
            ("http://localhost:3838/other", in_app, FrameStep::Allow),
            ("about:srcdoc", in_app, FrameStep::Allow),
            // Url(External)
            (
                "https://cran.r-project.org/",
                in_app,
                FrameStep::OpenAndCancel,
            ),
            ("mailto:a@b.example", in_app, FrameStep::OpenAndCancel),
            // Url(Blocked)
            ("tel:+15550100", in_app, FrameStep::Block),
            ("tauri://localhost/lifecycle.html", in_app, FrameStep::Block),
        ] {
            assert_eq!(
                frame_step(target, frame, &app()),
                step,
                "{target} in {frame:?}"
            );
        }
    }

    /// A frame that shows nothing yet may not load a shell page (the macOS
    /// guard); every other new-frame target behaves as the frame rule says.
    #[test]
    fn a_new_frame_may_not_load_a_shell_page() {
        let mut p = policy();
        p.set_app_origin(Some("http://127.0.0.1:3838".to_string()));
        for (target, shown, step) in [
            ("tauri://localhost/lifecycle.html", None, FrameStep::Block),
            (
                "tauri://localhost/launcher.html?x=1",
                None,
                FrameStep::Block,
            ),
            ("about:blank", None, FrameStep::Allow),
            ("about:srcdoc", None, FrameStep::Allow),
            ("data:text/html,hi", None, FrameStep::Allow),
            ("blob:http://127.0.0.1:3838/abc", None, FrameStep::Allow),
            ("http://localhost:3838/x", None, FrameStep::Allow),
            ("https://example.com/", None, FrameStep::Allow),
            // A frame that shows something follows the frame rule alone.
            (
                "tauri://localhost/lifecycle.html",
                Some("https://a.example/"),
                FrameStep::Allow,
            ),
            (
                "tauri://localhost/lifecycle.html",
                Some("http://localhost:3838/f.html"),
                FrameStep::Block,
            ),
        ] {
            assert_eq!(p.frame_step(target, shown), step, "{target} in {shown:?}");
        }
    }

    #[test]
    fn the_app_origin_is_followed() {
        let mut p = policy();
        p.set_app_origin(Some("http://127.0.0.1:5000".to_string()));
        let app_url = url("http://localhost:5000/x");
        assert_eq!(p.decide(&app_url), NavDecision::Allow);
        assert_eq!(
            p.decide(&url("http://127.0.0.1:5001/")),
            NavDecision::OpenExternal
        );
        assert_eq!(p.decide(&url("about:blank")), NavDecision::Allow);
        assert_eq!(
            p.decide(&url("blob:http://127.0.0.1:5000/3f1c")),
            NavDecision::Allow
        );
        assert_eq!(p.decide(&url("file:///etc/passwd")), NavDecision::Block);
        p.set_app_origin(None);
        assert_eq!(p.decide(&app_url), NavDecision::NoAppOpen);
    }

    #[test]
    fn loopback_is_blocked_while_no_app_is_open() {
        for reports_frames in [false, true] {
            let mut p = NavPolicy::new(vec![shell()], reports_frames);
            assert_eq!(p.app_origin(), None);
            for u in [
                "http://127.0.0.1:3838/",
                "http://127.1.2.3:3838/",
                "http://localhost:9/x",
                "http://LOCALHOST.:3838/",
                "http://app.localhost:3838/",
                "http://[::1]:80/",
                "http://[::]:3838/",
                "http://0.0.0.0:3838/",
                "http://[::ffff:127.0.0.1]:3838/",
                "http://[::ffff:0.0.0.0]:3838/",
                "http://0x7f.1:3838/",
            ] {
                let u = url(u);
                assert!(is_loopback_http(&u), "{u}");
                assert_eq!(p.decide(&u), NavDecision::NoAppOpen, "{u}");
                assert_eq!(p.decide_new_window(&u), NavDecision::NoAppOpen, "{u}");
            }
        }
    }

    #[test]
    fn the_apps_own_origin_loads_once_set() {
        let mut p = policy();
        p.set_app_origin(Some("http://127.0.0.1:3838".to_string()));
        assert_eq!(p.app_origin(), Some("http://127.0.0.1:3838"));
        assert_eq!(
            p.decide(&url("http://127.0.0.1:3838/a/")),
            NavDecision::Allow
        );
    }

    #[test]
    fn another_loopback_port_is_outside_once_an_app_is_open() {
        let other = url("http://127.0.0.1:4000/");
        for (reports_frames, decided) in [
            (false, NavDecision::OpenExternal),
            (true, NavDecision::Allow),
        ] {
            let mut p = NavPolicy::new(vec![shell()], reports_frames);
            p.set_app_origin(Some("http://127.0.0.1:3838".to_string()));
            assert_eq!(p.decide(&other), decided);
            assert_eq!(p.decide_new_window(&other), NavDecision::OpenExternal);
        }
    }

    #[test]
    fn outside_addresses_are_not_affected() {
        for (reports_frames, decided) in [
            (false, NavDecision::OpenExternal),
            (true, NavDecision::Allow),
        ] {
            let mut p = NavPolicy::new(vec![shell()], reports_frames);
            for u in [
                "https://example.org/",
                "https://127.0.0.1/",
                "http://localhostx.org/",
                "http://128.0.0.1/",
            ] {
                let u = url(u);
                assert!(!is_loopback_http(&u), "{u}");
                assert_eq!(p.decide(&u), decided, "{u}");
                assert_eq!(p.decide_new_window(&u), NavDecision::OpenExternal, "{u}");
            }
        }
    }

    #[test]
    fn shell_pages_still_load() {
        let windows = shell_page_url(LIFECYCLE_PAGE, true);
        assert_eq!(windows.as_str(), "http://tauri.localhost/lifecycle.html");
        let others = shell_page_url(LIFECYCLE_PAGE, false);
        // Each with the `reports_frames` the app passes on that system:
        // Windows and macOS false, Linux true.
        for (page, reports_frames) in [
            (windows.clone(), false),
            (others.clone(), false),
            (others, true),
        ] {
            let mut p = NavPolicy::new(vec![page.clone()], reports_frames);
            p.permit_shell(page.clone());
            assert_eq!(p.decide(&page), NavDecision::Allow, "{page}");
        }
        let mut p = NavPolicy::new(vec![windows], false);
        let other = url("http://tauri.localhost/other.html");
        assert_eq!(p.decide(&other), NavDecision::Block);
        assert_eq!(p.decide_new_window(&other), NavDecision::Block);
    }

    #[test]
    fn new_windows() {
        for reports_frames in [false, true] {
            let mut p = NavPolicy::new(vec![shell()], reports_frames);
            p.set_app_origin(Some("http://127.0.0.1:3838".to_string()));
            assert_eq!(
                p.decide_new_window(&url("http://127.0.0.1:3838/x")),
                NavDecision::Block
            );
            assert_eq!(
                p.decide_new_window(&url("https://example.org")),
                NavDecision::OpenExternal
            );
            assert_eq!(
                p.decide_new_window(&url("mailto:a@b.example")),
                NavDecision::OpenExternal
            );
            assert_eq!(p.decide_new_window(&url("file:///")), NavDecision::Block);
            assert_eq!(p.decide_new_window(&shell()), NavDecision::Block);
        }
        let windows = NavPolicy::new(vec![shell_page_url("lifecycle.html", true)], false);
        assert_eq!(
            windows.decide_new_window(&url("http://tauri.localhost/other.html")),
            NavDecision::Block
        );
    }

    #[test]
    fn app_urls_follow_the_app_origin() {
        let mut p = policy();
        p.set_app_origin(Some("http://127.0.0.1:3838".to_string()));
        for u in [
            "http://localhost:3838/x",
            "about:blank",
            "blob:http://127.0.0.1:3838/3f1c",
        ] {
            assert!(p.is_app_url(&url(u)), "{u}");
        }
        for u in [
            "http://127.0.0.1:5000/",
            "https://example.org/",
            "mailto:a@b.example",
            "file:///etc/passwd",
            "tauri://localhost/lifecycle.html",
        ] {
            assert!(!p.is_app_url(&url(u)), "{u}");
        }
        p.set_app_origin(None);
        assert!(!p.is_app_url(&url("http://127.0.0.1:3838/x")));
    }

    #[test]
    fn outside_urls_load_where_frames_are_reported() {
        let youtube = url("https://www.youtube.com/embed/x");
        let app_url = url("http://127.0.0.1:3838/");
        let mailto = url("mailto:a@b.c");

        let mut p = NavPolicy::new(vec![shell()], true);
        p.set_app_origin(Some("http://127.0.0.1:3838".to_string()));
        assert_eq!(p.decide(&youtube), NavDecision::Allow);
        assert_eq!(p.decide(&mailto), NavDecision::OpenExternal);
        assert_eq!(p.decide(&shell()), NavDecision::Block);
        assert_eq!(p.decide(&app_url), NavDecision::Allow);
        assert!(p.is_outside(&youtube));
        assert!(!p.is_outside(&app_url));
        assert!(!p.is_outside(&shell()));
        assert!(!p.is_outside(&mailto));

        let mut p = NavPolicy::new(vec![shell()], false);
        p.set_app_origin(Some("http://127.0.0.1:3838".to_string()));
        assert_eq!(p.decide(&youtube), NavDecision::OpenExternal);

        let windows = NavPolicy::new(vec![shell_page_url("lifecycle.html", true)], true);
        assert!(!windows.is_outside(&url("http://tauri.localhost/lifecycle.html")));
    }

    #[test]
    fn windows_shell_pages_need_a_permit_too() {
        let shell = shell_page_url("lifecycle.html", true);
        let mut p = NavPolicy::new(vec![shell.clone()], true);
        assert_eq!(p.decide(&shell), NavDecision::Block);
        assert_eq!(
            p.decide(&url("http://tauri.localhost/other.html")),
            NavDecision::Block
        );
        p.permit_shell(shell.clone());
        assert_eq!(p.decide(&shell), NavDecision::Allow);
    }

    #[test]
    fn trusted_sender() {
        let shells = [shell()];
        let with_query = url("tauri://localhost/lifecycle.html?x=1#y");
        assert!(is_trusted_sender("main", &with_query, &shells));
        assert!(is_trusted_sender(
            "main",
            &with_app(&shell(), "native"),
            &shells
        ));
        assert!(!is_trusted_sender("usage", &with_query, &shells));
        assert!(!is_trusted_sender(
            "main",
            &url("http://127.0.0.1:3838/"),
            &shells
        ));
        assert!(!is_trusted_sender(
            "main",
            &url("tauri://localhost/other.html"),
            &shells
        ));
    }

    /// Upstream's cases: 200 characters stay whole, and a longer address keeps
    /// its first 200 and says how long it was.
    #[test]
    fn shorten_for_log_cuts_at_200() {
        let short = format!("https://example.com/{}", "a".repeat(180));
        assert_eq!(short.chars().count(), 200);
        assert_eq!(shorten_for_log(&short), short);
        let long = format!("data:text/html,{}", "x".repeat(5000));
        assert_eq!(
            shorten_for_log(&long),
            format!(
                "{}... (cut from 5015 characters)",
                long.chars().take(200).collect::<String>()
            )
        );
    }
}
