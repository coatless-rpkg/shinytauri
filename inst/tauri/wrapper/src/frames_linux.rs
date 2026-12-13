//! Linux: outside pages stopped in the main frame when their answer comes,
//! and the page's failed loads.
//!
//! Tauri's navigation hook hears every frame's navigation on Linux and cannot
//! tell a frame from the main frame, so it lets an outside address load
//! (`NavPolicy`'s `reports_frames`). The link script, which runs in every
//! frame, sends outside links to the browser. This guard stops the rest in the
//! main frame: when the main frame's page answers from an outside address,
//! WebKitGTK's `decide-policy` for that response is ignored and the address
//! opens in the browser, unless it is a loopback address while no app is
//! shown, which opens nowhere. Its load then fails, and `load-failed` keeps
//! WebKit's error page out of the window for it. The one request the page made
//! still reaches the outside server. Other failed loads are logged, unless
//! they were cancelled.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use tauri::WebviewWindow;
use tauri::webview::PlatformWebview;
use url::Url;
use webkit2gtk::glib;
use webkit2gtk::glib::prelude::Cast;
use webkit2gtk::{
    NetworkError, PolicyDecision, PolicyDecisionExt, PolicyDecisionType, PolicyError,
    ResponsePolicyDecision, ResponsePolicyDecisionExt, URIRequestExt, URIResponseExt, WebViewExt,
};

use crate::debug::{self, Level};
use crate::process::lock;
use crate::relay::load_failure_line;
use crate::shell::{log_blocked, open_in_browser};
use crate::urls::{NavDecision, NavPolicy};

/// How many addresses the guard stopped may wait for their failed load at
/// once. Each waits only until its own `load-failed`; the cap drops one
/// whose failure never comes.
const STOPPED_CAP: usize = 8;

/// The addresses the guard stopped whose failed load has not come yet,
/// oldest first.
#[derive(Debug, Default)]
struct Stopped(VecDeque<String>);

impl Stopped {
    /// Waits for the failed load of `address`, dropping the oldest past
    /// [`STOPPED_CAP`].
    fn add(&mut self, address: String) {
        if self.0.len() == STOPPED_CAP {
            self.0.pop_front();
        }
        self.0.push_back(address);
    }

    /// Whether `address` is one the guard stopped, which is then no longer
    /// waited for.
    fn take(&mut self, address: &str) -> bool {
        match self.0.iter().position(|stopped| stopped == address) {
            Some(at) => {
                self.0.remove(at);
                true
            }
            None => false,
        }
    }
}

/// Stops outside pages in the main window's main frame and logs its failed
/// loads: connects WebKitGTK's `decide-policy` and
/// `load-failed`, on the main thread, where `with_webview` runs it. A
/// failure is a WARN, and leaves the window with Tauri's hook alone.
pub fn install(window: &WebviewWindow, nav: Arc<Mutex<NavPolicy>>, no_open: bool) {
    if let Err(e) = window.with_webview(move |webview| connect(&webview, nav, no_open)) {
        debug::log(
            Level::Warn,
            &format!("Could not hold the page's frames to the frame rule: {e}"),
        );
    }
}

/// Connects both signals, which GTK raises on the main thread. wry's own
/// `decide-policy` handler, connected first, passes on every response
/// (`wry-0.58.2/src/webkitgtk/mod.rs:568-572`), so this one sees them.
fn connect(webview: &PlatformWebview, nav: Arc<Mutex<NavPolicy>>, no_open: bool) {
    let view = webview.inner();
    let stopped = Rc::new(RefCell::new(Stopped::default()));
    let failed = Rc::clone(&stopped);
    view.connect_decide_policy(move |_, decision, kind| {
        matches!(kind, PolicyDecisionType::Response)
            && stop_outside_page(decision, &nav, no_open, &stopped)
    });
    view.connect_load_failed(move |_, _, failing_uri, error| {
        load_failed(failing_uri, error, &failed)
    });
}

/// Stops the main frame's page when its answer comes from an outside
/// address: notes the address for `load-failed`, ignores the
/// response, and opens the address in the browser, as a new window for it
/// would (`NavPolicy::decide_new_window`): a loopback address while no app
/// is shown, a late answer from a closed app, opens nowhere.
/// Whether it stopped the page, which ends the signal; any other response
/// goes on to WebKit.
fn stop_outside_page(
    decision: &PolicyDecision,
    nav: &Mutex<NavPolicy>,
    no_open: bool,
    stopped: &RefCell<Stopped>,
) -> bool {
    let Some(policy) = decision.dynamic_cast_ref::<ResponsePolicyDecision>() else {
        return false;
    };
    if !policy.is_main_frame_main_resource() {
        return false;
    }
    // The address the answer came from, after any redirect; the request's
    // is the one `load-failed` names, and they are normally the same.
    let requested = policy
        .request()
        .and_then(|request| request.uri())
        .map(|uri| uri.to_string());
    let Some(address) = policy
        .response()
        .and_then(|answer| answer.uri())
        .map(|uri| uri.to_string())
        .or_else(|| requested.clone())
    else {
        return false;
    };
    let Ok(url) = Url::parse(&address) else {
        return false;
    };
    let opens = {
        let nav = lock(nav);
        if !nav.is_outside(&url) {
            return false;
        }
        nav.decide_new_window(&url) == NavDecision::OpenExternal
    };
    {
        let mut stopped = stopped.borrow_mut();
        if let Some(requested) = requested.filter(|requested| *requested != address) {
            stopped.add(requested);
        }
        stopped.add(address);
    }
    decision.ignore();
    if opens {
        open_in_browser(&url, no_open);
    } else {
        log_blocked(&url);
    }
    true
}

/// WebKitGTK's `load-failed`, for the main frame's page: the
/// failure line, unless the load was cancelled; and `true`, no error page,
/// for an address the guard stopped.
fn load_failed(failing_uri: &str, error: &glib::Error, stopped: &RefCell<Stopped>) -> bool {
    if !is_cancellation(error) {
        debug::log(
            Level::Error,
            &load_failure_line(failing_uri, error.message(), i64::from(error.code())),
        );
    }
    stopped.borrow_mut().take(failing_uri)
}

/// Whether a failed load is a cancelled one, which is no failure line: replaced by another load, or refused by the wrapper's
/// own rules, this guard's included.
fn is_cancellation(error: &glib::Error) -> bool {
    error.matches(NetworkError::Cancelled)
        || error.matches(PolicyError::FrameLoadInterruptedByPolicyChange)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_loads_are_not_failures() {
        assert!(is_cancellation(&glib::Error::new(
            NetworkError::Cancelled,
            "Load request cancelled"
        )));
        assert!(is_cancellation(&glib::Error::new(
            PolicyError::FrameLoadInterruptedByPolicyChange,
            "Frame load was interrupted"
        )));
        assert!(!is_cancellation(&glib::Error::new(
            NetworkError::Transport,
            "Could not resolve host"
        )));
        assert!(!is_cancellation(&glib::Error::new(
            PolicyError::CannotShowUri,
            "Cannot show URI"
        )));
    }

    #[test]
    fn stopped_addresses_wait_for_their_own_failed_load() {
        let mut stopped = Stopped::default();
        stopped.add("https://a.invalid/".to_string());
        assert!(!stopped.take("https://b.invalid/"));
        assert!(stopped.take("https://a.invalid/"));
        assert!(!stopped.take("https://a.invalid/"));
        for n in 0..=STOPPED_CAP {
            stopped.add(format!("https://{n}.invalid/"));
        }
        assert!(!stopped.take("https://0.invalid/"));
        assert!(stopped.take(&format!("https://{STOPPED_CAP}.invalid/")));
    }

    #[test]
    fn only_a_stopped_address_hides_the_error_page() {
        let stopped = RefCell::new(Stopped::default());
        stopped.borrow_mut().add("https://a.invalid/".to_string());
        let interrupted = glib::Error::new(
            PolicyError::FrameLoadInterruptedByPolicyChange,
            "Frame load was interrupted",
        );
        assert!(!load_failed("https://b.invalid/", &interrupted, &stopped));
        assert!(load_failed("https://a.invalid/", &interrupted, &stopped));
        assert!(!load_failed("https://a.invalid/", &interrupted, &stopped));
    }
}
