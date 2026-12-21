use super::*;
use crate::shell::{LAUNCHER_PAGE, LIFECYCLE_PAGE};
use crate::urls::shell_page_url;

const APP: &str = "http://127.0.0.1:3838";

fn url(text: &str) -> Url {
    Url::parse(text).expect("a URL")
}

/// `Default` while the recorded top page is on the app
/// origin; `Deny` on an outside page, before any page, on the shell
/// pages and with no app origin. Several downloads in a row are allowed
/// where the others get `Default`. Tauri names no requesting address, so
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
        let allows = expected == PermissionResponse::Default;
        assert_eq!(page_allows(page, origin), allows, "{page:?} {origin:?}");
        for kind in [
            PermissionKind::Microphone,
            PermissionKind::Camera,
            PermissionKind::Geolocation,
            PermissionKind::Notifications,
            PermissionKind::ClipboardRead,
            PermissionKind::Other,
        ] {
            assert_eq!(
                permission_answer(&kind, page, origin),
                expected,
                "{kind:?} {page:?} {origin:?}"
            );
        }
        let downloads = if allows {
            PermissionResponse::Allow
        } else {
            PermissionResponse::Deny
        };
        assert_eq!(
            permission_answer(&PermissionKind::AutomaticDownloads, page, origin),
            downloads,
            "{page:?} {origin:?}"
        );
    }
}
