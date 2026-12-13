//! macOS: the main window's frames, held to the frame rule through a proxy
//! navigation delegate, and the page's failed loads.
//!
//! The proxy stands in front of wry's own delegate. It decides a frame's
//! navigation itself, by [`NavPolicy::frame_step`] on the address the frame shows, and
//! hands every other action to wry's delegate, whose method calls Tauri's
//! navigation hook (`shell::allow_navigation`) and makes wry's download
//! decision (`wry-0.58.2/src/wkwebview/navigation.rs:64-101`). WebKit asks
//! the delegate which methods it has once, when it is set, and calls only
//! those (WebKit `Source/WebKit/UIProcess/Cocoa/NavigationState.mm`), so
//! the proxy answers yes for each method wry's delegate has, and passes
//! those calls on to it: wry's page loads, downloads and its hook for an
//! ended page process go on as before.

use std::ffi::c_void;
use std::sync::{Arc, Mutex};

use block2::DynBlock;
use objc2::ffi::{OBJC_ASSOCIATION_RETAIN_NONATOMIC, objc_setAssociatedObject};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_foundation::{NSError, NSObjectProtocol, NSString, ns_string};
use objc2_web_kit::{
    WKNavigation, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate, WKWebView,
};
use tauri::WebviewWindow;
use tauri::webview::PlatformWebview;
use url::Url;

use crate::debug::{self, Level};
use crate::process::lock;
use crate::relay::load_failure_line;
use crate::shell::{open_in_browser, warn_and_debug};
use crate::urls::{FrameStep, NavPolicy, shorten_for_log};

/// A cancelled load: NSURLErrorDomain's NSURLErrorCancelled, a load that
/// another replaced.
const URL_ERROR_DOMAIN: &str = "NSURLErrorDomain";
const URL_ERROR_CANCELLED: isize = -999;
/// A load the delegate refused: WebKitErrorDomain's
/// WebKitErrorFrameLoadInterruptedByPolicyChange.
const WEBKIT_ERROR_DOMAIN: &str = "WebKitErrorDomain";
const WEBKIT_INTERRUPTED_BY_POLICY: isize = 102;

/// The key the web view keeps the proxy under: its navigation delegate is
/// a weak reference.
static PROXY_KEY: u8 = 0;

/// What the proxy holds: wry's delegate, read before it is replaced, and
/// what a frame's navigation is judged by.
struct ProxyIvars {
    wry: Retained<ProtocolObject<dyn WKNavigationDelegate>>,
    nav: Arc<Mutex<NavPolicy>>,
    no_open: bool,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ProxyIvars]
    struct ShinytauriNavigationProxy;

    impl ShinytauriNavigationProxy {
        /// Yes for the proxy's own methods and for each that wry's delegate
        /// has.
        #[unsafe(method(respondsToSelector:))]
        fn responds_to_selector(&self, selector: Sel) -> bool {
            // SAFETY: NSObject's `respondsToSelector:` takes any selector.
            let own: bool = unsafe { msg_send![super(self), respondsToSelector: selector] };
            own || self.ivars().wry.respondsToSelector(selector)
        }

        /// Every method the proxy does not have goes to wry's delegate.
        #[unsafe(method(forwardingTargetForSelector:))]
        fn forwarding_target(&self, _selector: Sel) -> *mut AnyObject {
            // The proxy holds wry's delegate, so it outlives the call.
            Retained::as_ptr(&self.ivars().wry).cast::<AnyObject>().cast_mut()
        }
    }

    unsafe impl NSObjectProtocol for ShinytauriNavigationProxy {}

    unsafe impl WKNavigationDelegate for ShinytauriNavigationProxy {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide_policy(
            &self,
            webview: &WKWebView,
            action: &WKNavigationAction,
            handler: &DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            if let Some(allow) = self.decide_frame(action) {
                let policy = if allow {
                    WKNavigationActionPolicy::Allow
                } else {
                    WKNavigationActionPolicy::Cancel
                };
                handler.call((policy,));
                return;
            }
            let wry = &self.ivars().wry;
            if wry.respondsToSelector(sel!(webView:decidePolicyForNavigationAction:decisionHandler:))
            {
                // SAFETY: on the main thread, where WebKit calls this, with
                // WebKit's own arguments; wry's delegate has the method.
                unsafe {
                    wry.webView_decidePolicyForNavigationAction_decisionHandler(
                        webview, action, handler,
                    );
                }
            } else {
                // What WebKit does for a delegate without the method.
                handler.call((WKNavigationActionPolicy::Allow,));
            }
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn did_fail_provisional_navigation(
            &self,
            webview: &WKWebView,
            navigation: Option<&WKNavigation>,
            error: &NSError,
        ) {
            if !is_cancellation(&error.domain().to_string(), error.code()) {
                let url = failing_url(error)
                    .or_else(|| {
                        // SAFETY: on the main thread, with WebKit's live web
                        // view.
                        unsafe { webview.URL() }.and_then(|url| url.absoluteString())
                    })
                    .map(|url| url.to_string())
                    .unwrap_or_default();
                // NSInteger is 64 bits on every Mac Tauri builds for.
                let code = error.code() as i64;
                let description = error.localizedDescription().to_string();
                debug::log(Level::Error, &load_failure_line(&url, &description, code));
            }
            let wry = &self.ivars().wry;
            if wry.respondsToSelector(sel!(webView:didFailProvisionalNavigation:withError:)) {
                // SAFETY: as in `decide_policy`.
                unsafe {
                    wry.webView_didFailProvisionalNavigation_withError(webview, navigation, error);
                }
            }
        }
    }
);

impl ShinytauriNavigationProxy {
    /// Decides `action` when it is a frame's: it targets a frame that is
    /// not the main frame, has an address and is not a download. Then
    /// whether the frame may load it; else `None`, for wry's delegate.
    fn decide_frame(&self, action: &WKNavigationAction) -> Option<bool> {
        // SAFETY: on the main thread, where WebKit calls the delegate, with
        // its live action.
        let frame = unsafe { action.targetFrame() }?;
        // SAFETY: as above.
        if unsafe { frame.isMainFrame() } {
            return None;
        }
        // SAFETY: as above.
        let target = unsafe { action.request() }
            .URL()
            .and_then(|url| url.absoluteString())?
            .to_string();
        // `shouldPerformDownload` came with macOS 11.3, as wry checks.
        // SAFETY: as above.
        if action.respondsToSelector(sel!(shouldPerformDownload))
            && unsafe { action.shouldPerformDownload() }
        {
            return None;
        }
        // A new frame shows nothing yet: its request's address is empty,
        // which the log names `none` (seen in a probe on 2026-12-11).
        // SAFETY: as above.
        let shown = unsafe { frame.request() }
            .URL()
            .and_then(|url| url.absoluteString())
            .map(|url| url.to_string())
            .filter(|url| !url.is_empty());
        let ivars = self.ivars();
        Some(frame_navigation(
            &ivars.nav,
            ivars.no_open,
            &target,
            shown.as_deref(),
        ))
    }
}

/// Holds the main window's frames to the frame rule: sets the
/// proxy in front of wry's navigation delegate, on the main thread, where
/// `with_webview` runs it. A failure is a WARN, and leaves wry's delegate.
pub fn install(window: &WebviewWindow, nav: Arc<Mutex<NavPolicy>>, no_open: bool) {
    if let Err(e) = window.with_webview(move |webview| {
        if let Err(why) = set_proxy(&webview, nav, no_open) {
            warn_not_guarded(why);
        }
    }) {
        warn_not_guarded(&e.to_string());
    }
}

fn warn_not_guarded(why: &str) {
    debug::log(
        Level::Warn,
        &format!("Could not hold the page's frames to the frame rule: {why}"),
    );
}

/// Builds the proxy whole, with wry's delegate, then sets it as the web
/// view's navigation delegate. The web view keeps the proxy as long as it
/// lives.
fn set_proxy(
    webview: &PlatformWebview,
    nav: Arc<Mutex<NavPolicy>>,
    no_open: bool,
) -> Result<(), &'static str> {
    let mtm = MainThreadMarker::new().ok_or("not on the main thread")?;
    // SAFETY: `inner` is the window's WKWebView, alive while `with_webview`
    // runs this on the main thread.
    let view = unsafe { Retained::retain(webview.inner().cast::<WKWebView>()) }
        .ok_or("the window has no web view")?;
    // SAFETY: on the main thread, as above.
    let wry =
        unsafe { view.navigationDelegate() }.ok_or("the web view has no navigation delegate")?;
    let proxy = mtm
        .alloc::<ShinytauriNavigationProxy>()
        .set_ivars(ProxyIvars { wry, nav, no_open });
    // SAFETY: NSObject's `init` on a fresh allocation.
    let proxy: Retained<ShinytauriNavigationProxy> = unsafe { msg_send![super(proxy), init] };
    // SAFETY: both objects are live; the web view retains the proxy under
    // the address of a static of this module, a key no one else uses.
    unsafe {
        objc_setAssociatedObject(
            Retained::as_ptr(&view).cast::<AnyObject>().cast_mut(),
            (&raw const PROXY_KEY).cast::<c_void>(),
            Retained::as_ptr(&proxy).cast::<AnyObject>().cast_mut(),
            OBJC_ASSOCIATION_RETAIN_NONATOMIC,
        );
        view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*proxy)));
    }
    Ok(())
}

/// What the proxy does with a navigation to `target` in a frame that shows
/// `shown`, or nothing it can name: logs the frame's request,
/// then follows [`NavPolicy::frame_step`], and returns whether the frame may load it.
/// An outside address it lets load is logged for the smoke harness; one it opens goes to the browser; one it blocks is a WARN.
fn frame_navigation(
    nav: &Mutex<NavPolicy>,
    no_open: bool,
    target: &str,
    shown: Option<&str>,
) -> bool {
    debug::debug(&format!(
        "Frame request for {}: {}",
        shorten_for_log(target),
        shown.map_or_else(|| "none".to_string(), shorten_for_log)
    ));
    let parsed = Url::parse(target).ok();
    let (step, outside) = {
        let nav = lock(nav);
        (
            nav.frame_step(target, shown),
            parsed.as_ref().is_some_and(|url| nav.is_outside(url)),
        )
    };
    match step {
        FrameStep::Allow => {
            if outside {
                debug::debug(&format!(
                    "Allowed a frame navigation: {}",
                    shorten_for_log(target)
                ));
            }
            true
        }
        FrameStep::OpenAndCancel => {
            // An outside address always parses.
            if let Some(url) = &parsed {
                open_in_browser(url, no_open);
            }
            false
        }
        FrameStep::Block => {
            warn_and_debug(&format!(
                "Blocked navigation to {}",
                shorten_for_log(target)
            ));
            false
        }
    }
}

/// Whether a failed load is a cancelled one, which is no failure line: replaced by another load, or refused by the
/// wrapper's own rules.
fn is_cancellation(domain: &str, code: isize) -> bool {
    (domain == URL_ERROR_DOMAIN && code == URL_ERROR_CANCELLED)
        || (domain == WEBKIT_ERROR_DOMAIN && code == WEBKIT_INTERRUPTED_BY_POLICY)
}

/// The address a load failed on, from the error's
/// `NSURLErrorFailingURLStringErrorKey`.
fn failing_url(error: &NSError) -> Option<Retained<NSString>> {
    error
        .userInfo()
        .objectForKey(ns_string!("NSErrorFailingURLStringKey"))
        .and_then(|value| value.downcast::<NSString>().ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::LIFECYCLE_PAGE;
    use crate::urls::shell_page_url;

    fn policy() -> Mutex<NavPolicy> {
        let nav = NavPolicy::new(vec![shell_page_url(LIFECYCLE_PAGE, false)], false);
        let nav = Mutex::new(nav);
        lock(&nav).set_app_origin(Some("http://127.0.0.1:3838".to_string()));
        nav
    }

    /// An outside address loads in a frame that does not show the
    /// app, logged for the smoke harness, and opens in the browser from a
    /// frame that does; a blocked one is a WARN. Each names the frame's
    /// request first.
    #[test]
    fn frames_follow_the_frame_rule() {
        debug::set_quiet_stderr(true);
        let watch = debug::watch_log();
        let nav = policy();
        let app = "http://127.0.0.1:3838/";
        let outside = "https://frame-rule.shinytauri.invalid/";
        assert!(frame_navigation(&nav, true, outside, None));
        assert!(frame_navigation(
            &nav,
            true,
            "http://127.0.0.1:3838/x",
            Some(app)
        ));
        assert!(!frame_navigation(
            &nav,
            true,
            "https://open-rule.shinytauri.invalid/",
            Some(app)
        ));
        assert!(!frame_navigation(&nav, true, "tel:+15550199", Some(app)));
        let lines = watch.lines();
        for line in [
            "DEBUG Frame request for https://frame-rule.shinytauri.invalid/: none",
            "DEBUG Allowed a frame navigation: https://frame-rule.shinytauri.invalid/",
            "DEBUG Frame request for http://127.0.0.1:3838/x: http://127.0.0.1:3838/",
            "DEBUG Would open in the browser: https://open-rule.shinytauri.invalid/",
            "WARN Blocked navigation to tel:+15550199",
            "DEBUG Blocked navigation to tel:+15550199",
        ] {
            assert!(lines.iter().any(|l| l == line), "{line}: {lines:#?}");
        }
        assert!(
            !lines
                .iter()
                .any(|l| l == "DEBUG Allowed a frame navigation: http://127.0.0.1:3838/x"),
            "{lines:#?}"
        );
    }

    /// The addresses in the frame lines are cut.
    #[test]
    fn frame_lines_cut_the_address() {
        let watch = debug::watch_log();
        let long = format!("https://cut-rule.shinytauri.invalid/{}", "x".repeat(300));
        assert!(frame_navigation(&policy(), true, &long, Some(&long)));
        let cut = shorten_for_log(&long);
        assert!(cut.ends_with("... (cut from 336 characters)"), "{cut}");
        let lines = watch.lines();
        assert!(
            lines.contains(&format!("DEBUG Frame request for {cut}: {cut}")),
            "{lines:#?}"
        );
        assert!(
            lines.contains(&format!("DEBUG Allowed a frame navigation: {cut}")),
            "{lines:#?}"
        );
    }

    /// A replaced load and the wrapper's own refusal are
    /// not failures.
    #[test]
    fn cancelled_loads_are_not_failures() {
        assert!(is_cancellation("NSURLErrorDomain", -999));
        assert!(is_cancellation("WebKitErrorDomain", 102));
        assert!(!is_cancellation("NSURLErrorDomain", -1003));
        assert!(!is_cancellation("NSURLErrorDomain", 102));
        assert!(!is_cancellation("WebKitErrorDomain", -999));
        assert!(!is_cancellation("WKErrorDomain", 102));
    }
}
