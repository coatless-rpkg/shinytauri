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
fn canceled_loads_are_not_failures() {
    assert!(is_cancellation("NSURLErrorDomain", -999));
    assert!(is_cancellation("WebKitErrorDomain", 102));
    assert!(!is_cancellation("NSURLErrorDomain", -1003));
    assert!(!is_cancellation("NSURLErrorDomain", 102));
    assert!(!is_cancellation("WebKitErrorDomain", -999));
    assert!(!is_cancellation("WKErrorDomain", 102));
}
