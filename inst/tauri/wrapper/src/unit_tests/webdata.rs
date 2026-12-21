use super::*;
use std::pin::pin;
use tokio::time::timeout;

#[test]
fn clear_limit_is_5_seconds() {
    assert_eq!(CLEAR_LIMIT, Duration::from_secs(20));
}

#[tokio::test]
async fn the_wait_ends_when_the_callback_answers() {
    let (answer, answered) = Answer::new();
    let mut waiting = pin!(wait_for(answered));
    assert!(
        timeout(Duration::from_millis(50), &mut waiting)
            .await
            .is_err(),
        "the wait ended before the callback answered"
    );
    answer.send(Ok(()));
    assert_eq!(waiting.await, Ok(()));
}

#[tokio::test]
async fn only_the_first_answer_counts() {
    let (answer, answered) = Answer::new();
    answer.clone().send(Err("no profile".to_string()));
    answer.send(Ok(()));
    assert_eq!(wait_for(answered).await, Err("no profile".to_string()));
}

#[tokio::test]
async fn an_answer_dropped_unsent_is_a_failure() {
    let (answer, answered) = Answer::new();
    drop(answer);
    assert_eq!(
        wait_for(answered).await,
        Err("the web view dropped the clear without answering".to_string())
    );
}

#[cfg(target_os = "macos")]
#[test]
fn macos_clears_only_service_workers_and_the_fetch_cache() {
    use objc2_web_kit::{
        WKWebsiteDataTypeCookies, WKWebsiteDataTypeFetchCache, WKWebsiteDataTypeLocalStorage,
        WKWebsiteDataTypeServiceWorkerRegistrations,
    };
    let types = platform::cleared_types();
    // SAFETY: WebKit's data type names are immutable statics.
    let (workers, fetch_cache, cookies, local_storage) = unsafe {
        (
            WKWebsiteDataTypeServiceWorkerRegistrations,
            WKWebsiteDataTypeFetchCache,
            WKWebsiteDataTypeCookies,
            WKWebsiteDataTypeLocalStorage,
        )
    };
    assert_eq!(types.count(), 2);
    assert!(types.containsObject(workers));
    assert!(types.containsObject(fetch_cache));
    assert!(!types.containsObject(cookies));
    assert!(!types.containsObject(local_storage));
}

#[cfg(windows)]
#[test]
fn windows_clears_only_service_workers_and_cache_storage() {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_BROWSING_DATA_KINDS_CACHE_STORAGE, COREWEBVIEW2_BROWSING_DATA_KINDS_COOKIES,
        COREWEBVIEW2_BROWSING_DATA_KINDS_LOCAL_STORAGE,
        COREWEBVIEW2_BROWSING_DATA_KINDS_SERVICE_WORKERS,
    };
    let kinds = platform::cleared_kinds();
    assert_eq!(
        kinds,
        COREWEBVIEW2_BROWSING_DATA_KINDS_SERVICE_WORKERS
            | COREWEBVIEW2_BROWSING_DATA_KINDS_CACHE_STORAGE
    );
    assert_eq!(kinds.0 & COREWEBVIEW2_BROWSING_DATA_KINDS_COOKIES.0, 0);
    assert_eq!(
        kinds.0 & COREWEBVIEW2_BROWSING_DATA_KINDS_LOCAL_STORAGE.0,
        0
    );
}

#[cfg(target_os = "linux")]
#[test]
fn linux_clears_only_service_workers_and_the_dom_cache() {
    use webkit2gtk::WebsiteDataTypes;
    let types = platform::cleared_types();
    assert_eq!(
        types,
        WebsiteDataTypes::SERVICE_WORKER_REGISTRATIONS | WebsiteDataTypes::DOM_CACHE
    );
    assert!(!types.intersects(WebsiteDataTypes::COOKIES));
    assert!(!types.intersects(WebsiteDataTypes::LOCAL_STORAGE));
}
