//! Clears the web view's service workers and cache storage before the app
//! loads. Each system's own call clears only those two kinds of data,
//! so cookies and local storage persist across launches. A clear that
//! started returns only when that call's completion callback answers.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::oneshot;

/// How long the controller waits for the clear before it loads the app
/// anyway. The clear runs while the server starts and mostly takes
/// milliseconds, but a slow Windows computer can need more than 5 s for its
/// first web view, and an updated app would then show old files.
pub const CLEAR_LIMIT: Duration = Duration::from_secs(20);

/// Clears the main window's service-worker registrations and cache storage,
/// returning when the platform's completion callback answers.
pub async fn clear_service_workers(window: &tauri::WebviewWindow) -> Result<(), String> {
    let (answer, answered) = Answer::new();
    window
        .with_webview(move |webview| platform::clear(webview, answer))
        .map_err(|e| e.to_string())?;
    wait_for(answered).await
}

/// The clear's result: done, or why it failed.
type Outcome = Result<(), String>;

/// The clear's result, sent once: by the platform's completion callback, or
/// by a call that failed before the clear could start.
#[derive(Clone)]
struct Answer(Arc<Mutex<Option<oneshot::Sender<Outcome>>>>);

impl Answer {
    /// A new answer, and the receiver that [`wait_for`] waits on.
    fn new() -> (Self, oneshot::Receiver<Outcome>) {
        let (sender, receiver) = oneshot::channel();
        (Self(Arc::new(Mutex::new(Some(sender)))), receiver)
    }

    /// Sends `result`. Only the first answer counts.
    fn send(&self, result: Outcome) {
        let sender = self.0.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(sender) = sender {
            // The receiver is gone only when the controller stopped waiting.
            let _ = sender.send(result);
        }
    }
}

/// Waits for the answer. An answer dropped unsent, by a web view that never
/// ran the call or a platform that dropped its callback, is a failure.
async fn wait_for(answered: oneshot::Receiver<Outcome>) -> Outcome {
    answered
        .await
        .unwrap_or_else(|_| Err("the web view dropped the clear without answering".to_string()))
}

/// macOS: `WKWebsiteDataStore removeDataOfTypes:modifiedSince:completionHandler:`.
#[cfg(target_os = "macos")]
mod platform {
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2_foundation::{NSDate, NSSet, NSString};
    use objc2_web_kit::{
        WKWebView, WKWebsiteDataTypeFetchCache, WKWebsiteDataTypeServiceWorkerRegistrations,
    };
    use tauri::webview::PlatformWebview;

    use super::Answer;

    /// Service-worker registrations and the fetch cache, which holds Cache
    /// Storage.
    pub(super) fn cleared_types() -> Retained<NSSet<NSString>> {
        // SAFETY: WebKit's data type names are immutable statics.
        let types = unsafe {
            [
                WKWebsiteDataTypeServiceWorkerRegistrations,
                WKWebsiteDataTypeFetchCache,
            ]
        };
        NSSet::from_slice(&types)
    }

    /// Asks the web view's data store to remove the data, whenever it was
    /// written. The store calls the block on the main thread when done.
    pub(super) fn clear(webview: PlatformWebview, answer: Answer) {
        // SAFETY: `inner` is the window's WKWebView, alive while
        // `with_webview` runs this on the main thread.
        let Some(view) = (unsafe { Retained::retain(webview.inner().cast::<WKWebView>()) }) else {
            answer.send(Err("the window has no web view".to_string()));
            return;
        };
        let done = RcBlock::new(move || answer.send(Ok(())));
        // SAFETY: on the main thread, as above. The store keeps its own
        // reference to the block until it calls it.
        unsafe {
            view.configuration()
                .websiteDataStore()
                .removeDataOfTypes_modifiedSince_completionHandler(
                    &cleared_types(),
                    &NSDate::distantPast(),
                    &done,
                );
        }
    }
}

/// Windows: `ICoreWebView2Profile2::ClearBrowsingData`.
#[cfg(windows)]
mod platform {
    use tauri::webview::PlatformWebview;
    use webview2_com::ClearBrowsingDataCompletedHandler;
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_BROWSING_DATA_KINDS, COREWEBVIEW2_BROWSING_DATA_KINDS_CACHE_STORAGE,
        COREWEBVIEW2_BROWSING_DATA_KINDS_SERVICE_WORKERS, ICoreWebView2_13, ICoreWebView2Profile2,
    };
    use windows::core::Interface;

    use super::Answer;

    /// Service workers and Cache Storage.
    pub(super) fn cleared_kinds() -> COREWEBVIEW2_BROWSING_DATA_KINDS {
        COREWEBVIEW2_BROWSING_DATA_KINDS_SERVICE_WORKERS
            | COREWEBVIEW2_BROWSING_DATA_KINDS_CACHE_STORAGE
    }

    /// Asks the web view's profile to clear the data. WebView2 calls the
    /// handler on the UI thread when done.
    pub(super) fn clear(webview: PlatformWebview, answer: Answer) {
        let reply = answer.clone();
        let handler = ClearBrowsingDataCompletedHandler::create(Box::new(
            move |result: windows::core::Result<()>| {
                reply.send(result.map_err(|e| e.to_string()));
                Ok(())
            },
        ));
        // SAFETY: COM calls on the UI thread, where `with_webview` runs this.
        let started = unsafe {
            webview
                .controller()
                .CoreWebView2()
                .and_then(|core| core.cast::<ICoreWebView2_13>())
                .and_then(|core| core.Profile())
                .and_then(|profile| profile.cast::<ICoreWebView2Profile2>())
                .and_then(|profile| profile.ClearBrowsingData(cleared_kinds(), &handler))
        };
        if let Err(e) = started {
            answer.send(Err(e.to_string()));
        }
    }
}

/// Linux: `webkit_website_data_manager_clear`. wry's own clear ignores its
/// callback; this one answers from it.
#[cfg(target_os = "linux")]
mod platform {
    use tauri::webview::PlatformWebview;
    use webkit2gtk::gio::Cancellable;
    use webkit2gtk::glib::TimeSpan;
    use webkit2gtk::{WebViewExt, WebsiteDataManagerExtManual, WebsiteDataTypes};

    use super::Answer;

    /// Service-worker registrations and the DOM cache, which holds Cache
    /// Storage.
    pub(super) fn cleared_types() -> WebsiteDataTypes {
        WebsiteDataTypes::SERVICE_WORKER_REGISTRATIONS | WebsiteDataTypes::DOM_CACHE
    }

    /// Asks the web view's data manager to clear the data; a time span of 0
    /// clears it whenever it was written. WebKitGTK calls back on the main
    /// loop when done.
    pub(super) fn clear(webview: PlatformWebview, answer: Answer) {
        let Some(manager) = webview.inner().website_data_manager() else {
            answer.send(Err("the web view has no website data manager".to_string()));
            return;
        };
        manager.clear(
            cleared_types(),
            TimeSpan(0),
            None::<&Cancellable>,
            move |result| answer.send(result.map_err(|e| e.to_string())),
        );
    }
}

#[cfg(test)]
#[path = "unit_tests/webdata.rs"]
mod tests;
