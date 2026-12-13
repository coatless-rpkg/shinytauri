//! The window's permission requests: the engine's own prompt
//! while the window shows the app page, and Deny everywhere else.

use tauri::webview::PermissionResponse;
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

/// The answer to a permission request: `Default`, the engine's own
/// prompt, while the window shows the app page, else `Deny`. Never
/// `Allow`.
pub fn permission_answer(top_page: Option<&Url>, app_origin: Option<&str>) -> PermissionResponse {
    if page_allows(top_page, app_origin) {
        PermissionResponse::Default
    } else {
        PermissionResponse::Deny
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::{LAUNCHER_PAGE, LIFECYCLE_PAGE};
    use crate::urls::shell_page_url;

    const APP: &str = "http://127.0.0.1:3838";

    fn url(text: &str) -> Url {
        Url::parse(text).expect("a URL")
    }

    /// `Default` while the recorded top page is on the app
    /// origin; `Deny` on an outside page, before any page, on the shell
    /// pages and with no app origin. Tauri names no requesting address, so
    /// the recorded page is all there is.
    #[test]
    fn permissions_follow_the_page_the_window_shows() {
        let app_page = url("http://127.0.0.1:3838/");
        let outside = url("https://evil.example/");
        let lifecycle = shell_page_url(LIFECYCLE_PAGE, false);
        let launcher = shell_page_url(LAUNCHER_PAGE, false);
        let cases = [
            (Some(&app_page), Some(APP), PermissionResponse::Default),
            (Some(&outside), Some(APP), PermissionResponse::Deny),
            (None, Some(APP), PermissionResponse::Deny),
            (Some(&lifecycle), Some(APP), PermissionResponse::Deny),
            (Some(&launcher), Some(APP), PermissionResponse::Deny),
            (Some(&app_page), None, PermissionResponse::Deny),
        ];
        for (page, origin, expected) in cases {
            assert_eq!(
                permission_answer(page, origin),
                expected,
                "{page:?} {origin:?}"
            );
            assert_eq!(
                page_allows(page, origin),
                expected == PermissionResponse::Default,
                "{page:?} {origin:?}"
            );
            assert_ne!(
                permission_answer(page, origin),
                PermissionResponse::Allow,
                "{page:?} {origin:?}"
            );
        }
    }
}
