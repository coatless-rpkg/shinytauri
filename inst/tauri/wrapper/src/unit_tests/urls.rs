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
