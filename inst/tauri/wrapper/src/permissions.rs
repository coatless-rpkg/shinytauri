//! The window's permission requests: the engine's own prompt while the
//! window shows the app page, which may also save several files without one,
//! and Deny everywhere else.

use tauri::webview::{PermissionKind, PermissionResponse};
use url::Url;

use crate::urls;

/// Whether `top_page`, the main frame's last committed page, is on
/// `app_origin`, the current app's: never before a page, while no app is
/// shown, or on a shell page or `about:blank`, which have no `http` origin. Tauri's permission and download hooks name no requesting
/// address, so the recorded page is what they judge by.
pub fn page_allows(top_page: Option<&Url>, app_origin: Option<&str>) -> bool {
    let (Some(page), Some(app)) = (top_page, app_origin.and_then(urls::app_origin)) else {
        return false;
    };
    urls::app_origin(page.as_str()).is_some_and(|origin| origin == app)
}

/// The answer to a permission request of `kind`: `Deny` unless the window
/// shows the app page, and there `Default`, the engine's own prompt. Only
/// several downloads in a row get `Allow`, as macOS and Linux save them
/// without asking; WebView2 alone asks, and a refusal would lose the files.
pub fn permission_answer(
    kind: &PermissionKind,
    top_page: Option<&Url>,
    app_origin: Option<&str>,
) -> PermissionResponse {
    if !page_allows(top_page, app_origin) {
        return PermissionResponse::Deny;
    }
    match kind {
        PermissionKind::AutomaticDownloads => PermissionResponse::Allow,
        _ => PermissionResponse::Default,
    }
}

#[cfg(test)]
#[path = "unit_tests/permissions.rs"]
mod tests;
