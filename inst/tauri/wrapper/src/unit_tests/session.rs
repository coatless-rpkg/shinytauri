use super::*;
use crate::shell::LIFECYCLE_PAGE;
use crate::urls::shell_page_url;

fn url(text: &str) -> Url {
    Url::parse(text).expect("a URL")
}

/// A suite's navigation rules, whose app origin is
/// `http://127.0.0.1:3838`.
fn nav_on_3838() -> NavPolicy {
    let shell_urls = vec![
        shell_page_url(LIFECYCLE_PAGE, false),
        shell_page_url(LAUNCHER_PAGE, false),
    ];
    let mut nav = NavPolicy::new(shell_urls, true);
    nav.set_app_origin(Some("http://127.0.0.1:3838".to_owned()));
    nav
}

/// `server_running` follows the statuses as upstream's
/// listener does, and the page commits.
#[test]
fn the_server_runs_from_ready_until_a_stop_error_or_crash() {
    for phase in [Phase::StoppingServer, Phase::Error, Phase::ServerCrashed] {
        let session = Session::new();
        assert!(!session.server_running());
        session.status_pushed(&Status::bare(Phase::ServerReady));
        assert!(session.server_running(), "{phase:?}");
        session.status_pushed(&Status::bare(Phase::StartingServer));
        assert!(session.server_running(), "{phase:?}");
        session.status_pushed(&Status::bare(phase));
        assert!(!session.server_running(), "{phase:?}");
    }

    let nav = nav_on_3838();
    let session = Session::new();
    session.page_committed(&url("http://127.0.0.1:3838/"), &nav, false);
    assert!(session.server_running());
    session.page_committed(&shell_page_url(LIFECYCLE_PAGE, false), &nav, false);
    assert!(session.server_running());
    session.page_committed(&shell_page_url(LAUNCHER_PAGE, false), &nav, false);
    assert!(!session.server_running());
}

/// The window shows the app page while its last main-frame commit
/// is on the current app origin.
#[test]
fn the_app_page_is_the_last_commit_on_the_app_origin() {
    let nav = nav_on_3838();
    let app = url("http://127.0.0.1:3838/");
    let session = Session::new();
    assert!(!session.on_app_page(&nav));

    session.page_committed(&app, &nav, false);
    assert!(session.on_app_page(&nav));
    assert_eq!(session.top_page(), Some(app.clone()));

    for other in [
        url("about:blank"),
        shell_page_url(LIFECYCLE_PAGE, false),
        url("http://127.0.0.1:4000/"),
    ] {
        session.page_committed(&app, &nav, false);
        session.page_committed(&other, &nav, false);
        assert!(!session.on_app_page(&nav), "{other}");
    }

    session.page_committed(&app, &nav, false);
    session.leave_page();
    assert!(!session.on_app_page(&nav));
    assert_eq!(session.top_page(), None);

    // Back clears the app origin.
    session.page_committed(&app, &nav, false);
    let mut back = nav.clone();
    back.set_app_origin(None);
    assert!(!session.on_app_page(&back));
}

#[test]
fn the_quit_and_question_flags_hold_once() {
    let session = Session::new();
    assert!(!session.quitting());
    assert!(session.begin_quitting());
    assert!(!session.begin_quitting());
    assert!(session.quitting());
    session.end_quitting();
    assert!(!session.quitting());
    assert!(session.begin_quitting(), "a later quit begins again");

    assert!(session.open_question());
    assert!(!session.open_question());
    session.close_question();
    assert!(session.open_question());
}

/// The question reads open from its opening until it is closed.
#[test]
fn the_question_is_open_until_closed() {
    let session = Session::new();
    assert!(!session.question_open());
    session.open_question();
    assert!(session.question_open());
    session.close_question();
    assert!(!session.question_open());
}

/// The crashed address stays until it is cleared, and the address
/// the app was last loaded from is not the page the window shows.
#[test]
fn the_crashed_address_stays_until_cleared() {
    let session = Session::new();
    let app = url("http://127.0.0.1:3838/");
    session.set_crashed_app_url(app.clone());
    assert_eq!(session.crashed_app_url(), Some(app.clone()));
    assert_eq!(session.crashed_app_url(), Some(app.clone()));
    session.clear_crashed_app_url();
    assert_eq!(session.crashed_app_url(), None);

    session.app_loaded(&app);
    session.page_committed(&url("http://127.0.0.1:3838/x"), &nav_on_3838(), false);
    assert_eq!(session.last_app_url(), Some(app));
}
