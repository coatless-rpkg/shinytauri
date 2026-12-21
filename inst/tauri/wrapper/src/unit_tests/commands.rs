use super::*;
use crate::apps_manifest::parse_apps_manifest;
use crate::backend::Discoveries;
use crate::backend::native_r::{NativeR, RDiscovery};
use crate::backend::shinylive::Shinylive;
use crate::prompt::{Presets, PromptKind, Prompts};
use crate::shell::LAUNCHER_PAGE;
use crate::status::{Batch, Phase, Status, StatusLog};
use crate::suite::{Suite, SuiteParts};
use crate::urls::{NavPolicy, shell_page_url};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// A native R backend whose prompt is `prompts`. Nothing starts R.
fn native_r(prompts: &Prompts) -> Backend {
    Backend::NativeR(
        NativeR::new(
            PathBuf::from("app"),
            3838,
            Duration::from_secs(180),
            RDiscovery::system(),
        )
        .with_prompts(prompts.clone()),
    )
}

/// The three actions that answer a prompt.
fn prompt_actions() -> [LifecycleAction; 3] {
    [
        LifecycleAction::Install {
            lib_path: Some("app-local".into()),
        },
        LifecycleAction::SkipInstall,
        LifecycleAction::SelectRuntime {
            runtime_path: Some("/r".into()),
        },
    ]
}

fn select_app(id: &str) -> LifecycleAction {
    LifecycleAction::SelectApp {
        app_id: Some(id.to_string()),
    }
}

/// A suite of one shinylive app, `a`, in `resources`, with no pick.
/// Nothing starts.
fn suite_in(resources: &Path) -> Arc<Suite> {
    let manifest = parse_apps_manifest(
        &json!({
            "schema_version": "2",
            "apps": [{
                "id": "a",
                "name": "A",
                "runtime_strategy": "shinylive",
                "serve": {"kind": "shinylive", "subdir": "a"}
            }]
        })
        .to_string(),
        resources,
        "apps-manifest.json",
    )
    .expect("a valid manifest");
    let config = serde_json::from_value(json!({
        "app_name": "Suite",
        "app_slug": "suite",
        "backend": "shinylive"
    }))
    .expect("the suite's settings");
    Suite::new(SuiteParts {
        manifest,
        config,
        resources: resources.to_path_buf(),
        home: resources.join("home"),
        log: StatusLog::new(),
        nav: Arc::new(Mutex::new(NavPolicy::new(
            app::shell_urls(true, false),
            true,
        ))),
        presets: Presets::new(Vec::new()),
        discoveries: Discoveries::system(),
        runtime: tokio::runtime::Handle::current(),
        lines: None,
        instance: None,
    })
}

#[test]
fn route_sends_prompt_actions_to_the_backend() {
    let p = Prompts::new(vec![]);
    let b = native_r(&p);
    let _answer = p.ask(PromptKind::Install, 1, Phase::AwaitingInstallConfirmation);
    assert_eq!(
        route(Runner::Single(&b), &LifecycleAction::SkipInstall),
        Routed::Answer(Delivery::Delivered)
    );
    assert_eq!(b.pending(), None);

    // The runtime picker does not take a button of the install prompt.
    let _picker = p.ask(PromptKind::Runtime, 2, Phase::RuntimeVersionsFound);
    assert_eq!(
        route(Runner::Single(&b), &LifecycleAction::SkipInstall),
        Routed::Answer(Delivery::OtherKind)
    );
    assert_eq!(b.pending(), Some((PromptKind::Runtime, 2)));
}

#[test]
fn route_without_a_prompt() {
    let site = tempfile::tempdir().expect("a temporary folder");
    let native = native_r(&Prompts::new(vec![]));
    let shinylive = Backend::Shinylive(Shinylive::new(site.path().to_path_buf()));
    for runner in [
        Runner::Single(&native),
        Runner::Single(&shinylive),
        Runner::Refused,
    ] {
        for action in prompt_actions() {
            assert_eq!(
                route(runner, &action),
                Routed::Answer(Delivery::NoPrompt),
                "{action:?}"
            );
        }
    }
}

/// A single app logs `select_app` and `back_to_launcher` and
/// drops them.
#[test]
fn suite_actions_are_ignored_in_a_single_app() {
    let b = native_r(&Prompts::new(vec![]));
    for action in [select_app("a"), LifecycleAction::BackToLauncher] {
        assert_eq!(
            route(Runner::Single(&b), &action),
            Routed::SuitesOnly,
            "{action:?}"
        );
    }
    assert_eq!(
        routed_line("back_to_launcher", Routed::SuitesOnly).as_deref(),
        Some("lifecycle action back_to_launcher applies to suites only; ignored")
    );
    assert_eq!(
        route(Runner::Single(&b), &LifecycleAction::Retry),
        Routed::Retry
    );
    assert_eq!(
        route(Runner::Single(&b), &LifecycleAction::Quit),
        Routed::Quit
    );
}

/// After a refusal there is no suite to pick from or go back to,
/// and Retry keeps its plain path.
#[test]
fn after_a_refusal_no_suite_action_runs() {
    assert_eq!(route(Runner::Refused, &select_app("a")), Routed::NoSuite);
    assert_eq!(
        route(Runner::Refused, &LifecycleAction::BackToLauncher),
        Routed::NoSuite
    );
    assert_eq!(
        route(Runner::Refused, &LifecycleAction::Retry),
        Routed::Retry
    );
    assert_eq!(route(Runner::Refused, &LifecycleAction::Quit), Routed::Quit);
    assert_eq!(
        routed_line("select_app", Routed::NoSuite).as_deref(),
        Some("lifecycle action select_app: no suite is running; ignored")
    );
}

/// Retry after a refusal takes the plain path, which with no backend
/// shows the lifecycle page and pushes the settings error again, never
/// the launcher. `retry` itself takes a `Webview`, which a unit test
/// cannot make, so the screen is checked by hand.
#[test]
fn retry_after_a_refusal_shows_the_error_again() {
    assert_eq!(
        route(Runner::Refused, &LifecycleAction::Retry),
        Routed::Retry
    );
    assert_eq!(app::first_page(false), LIFECYCLE_PAGE);
}

/// A suite's controller takes the picks, Back and
/// Retry; its current pick's backend takes the prompt answers.
#[tokio::test]
async fn suite_actions_go_to_the_suite() {
    let resources = tempfile::tempdir().expect("a temporary folder");
    let suite = suite_in(resources.path());
    for action in [
        select_app("a"),
        LifecycleAction::BackToLauncher,
        LifecycleAction::Retry,
    ] {
        assert_eq!(
            route(Runner::Suite(&suite), &action),
            Routed::Suite,
            "{action:?}"
        );
    }
    for action in prompt_actions() {
        assert_eq!(
            route(Runner::Suite(&suite), &action),
            Routed::Answer(Delivery::NoPrompt),
            "{action:?}"
        );
    }
    assert_eq!(
        routed_line("install", Routed::Answer(Delivery::NoPrompt)).as_deref(),
        Some("lifecycle_action install: no prompt is waiting; ignored")
    );
    assert_eq!(
        route(Runner::Suite(&suite), &LifecycleAction::Quit),
        Routed::Quit
    );
    assert_eq!(suite.current(), None);
}

#[test]
fn the_launcher_is_its_own_sender() {
    for windows in [false, true] {
        let launcher = shell_page_url(LAUNCHER_PAGE, windows);
        assert_eq!(sender_of(&launcher, windows), Sender::Launcher);
        let mut marked = launcher.clone();
        marked.set_query(Some("x=1"));
        marked.set_fragment(Some("y"));
        assert_eq!(sender_of(&marked, windows), Sender::Launcher);
        assert_eq!(
            sender_of(&shell_page_url(LIFECYCLE_PAGE, windows), windows),
            Sender::OtherPage
        );
    }
}

/// The INFO line for each action that changes nothing: an answer no
/// prompt took, a suite action in a single app or after
/// a refusal.
#[test]
fn routed_lines_name_the_action() {
    assert_eq!(
        routed_line("skip_install", Routed::Answer(Delivery::NoPrompt)).as_deref(),
        Some("lifecycle_action skip_install: no prompt is waiting; ignored")
    );
    assert_eq!(
        routed_line("install", Routed::Answer(Delivery::OtherKind)).as_deref(),
        Some("lifecycle_action install: the prompt waiting is for another step; ignored")
    );
    assert_eq!(
        routed_line("select_app", Routed::SuitesOnly).as_deref(),
        Some("lifecycle action select_app applies to suites only; ignored")
    );
    assert_eq!(
        routed_line("back_to_launcher", Routed::NoSuite).as_deref(),
        Some("lifecycle action back_to_launcher: no suite is running; ignored")
    );
    for routed in [
        Routed::Answer(Delivery::Delivered),
        Routed::Retry,
        Routed::Quit,
        Routed::Suite,
    ] {
        assert_eq!(routed_line("x", routed), None, "{routed:?}");
    }
}

#[test]
fn ipc_line_names_the_reply() {
    let b = Batch {
        seq: 3,
        items: vec![
            Status::new(Phase::FindingRuntime, "Looking for R..."),
            Status::bare(Phase::Error),
        ],
    };
    assert_eq!(
        ipc_line(
            None,
            &b,
            Duration::from_millis(1234),
            "tauri://localhost/lifecycle.html"
        ),
        "ipc lifecycle_next after=null seq=3 items=2 waited=1234ms phases=finding_runtime,error from tauri://localhost/lifecycle.html"
    );
    let empty = Batch {
        seq: 3,
        items: vec![],
    };
    assert_eq!(
        ipc_line(
            Some(3),
            &empty,
            Duration::from_millis(25000),
            "tauri://localhost/lifecycle.html"
        ),
        "ipc lifecycle_next after=3 seq=3 items=0 waited=25000ms phases= from tauri://localhost/lifecycle.html"
    );
}

#[test]
fn refusals_say_not_allowed() {
    assert_eq!(NOT_ALLOWED, "not allowed");
}

/// A refused sender is named, its address cut.
#[test]
fn refused_senders_are_named() {
    let app = Url::parse("http://127.0.0.1:3838/").unwrap();
    assert_eq!(
        ignored_line(Some(&app)),
        "Ignored a control action from http://127.0.0.1:3838/"
    );
    assert_eq!(
        ignored_line(None),
        "Ignored a control action from an unknown page"
    );
    let long = format!("http://127.0.0.1:3838/{}", "p".repeat(278));
    let long = Url::parse(&long).unwrap();
    assert_eq!(long.as_str().chars().count(), 300);
    assert_eq!(
        ignored_line(Some(&long)),
        format!(
            "Ignored a control action from {}... (cut from 300 characters)",
            &long.as_str()[..200]
        )
    );
}

/// The readings go to the usage window's own page, and to no
/// other page or window.
#[test]
fn only_the_usage_page_may_ask_for_readings() {
    for windows in [false, true] {
        let usage = shell_page_url("usage.html", windows);
        assert!(may_read_usage("usage", &usage, windows));
        assert!(!may_read_usage("main", &usage, windows));
        let lifecycle = shell_page_url(LIFECYCLE_PAGE, windows);
        let elsewhere = Url::parse("http://127.0.0.1:3838/usage.html").unwrap();
        for other in [
            &lifecycle,
            &elsewhere,
            &shell_page_url("usage.html", !windows),
        ] {
            assert!(!may_read_usage("usage", other, windows), "{other}");
        }
    }
    // Nor may the usage page act as a shell page.
    let usage = shell_page_url("usage.html", false);
    for suite in [false, true] {
        let shells = app::shell_urls(suite, false);
        assert!(!is_trusted_sender("usage", &usage, &shells));
        assert!(!is_trusted_sender("main", &usage, &shells));
    }
}

/// The shell page's last call, made while the window moves on
/// to the app page, is refused with the debug line only; every other
/// refusal is a WARN.
#[test]
fn the_shell_page_being_left_is_refused_quietly() {
    let shells = app::shell_urls(true, false);
    let lifecycle = shell_page_url(LIFECYCLE_PAGE, false);
    let with_query = Url::parse(&format!("{lifecycle}?app=native")).unwrap();
    let launcher = shell_page_url(LAUNCHER_PAGE, false);
    let app_page = Url::parse("http://127.0.0.1:3838/").unwrap();
    for page in [&lifecycle, &with_query, &launcher] {
        assert_eq!(
            refusal_level("main", Some(&app_page), Some(page), &shells),
            Level::Debug,
            "{page}"
        );
    }
    // The app page has committed, so the old page is gone.
    assert_eq!(
        refusal_level("main", Some(&app_page), Some(&app_page), &shells),
        Level::Warn
    );
    // The wrapper has left the committed page, or none has committed.
    assert_eq!(
        refusal_level("main", Some(&app_page), None, &shells),
        Level::Warn
    );
    // The window's address cannot be read.
    assert_eq!(
        refusal_level("main", None, Some(&lifecycle), &shells),
        Level::Warn
    );
    // Another window.
    assert_eq!(
        refusal_level("usage", Some(&app_page), Some(&lifecycle), &shells),
        Level::Warn
    );
    // Windows addresses the shell pages over http://tauri.localhost.
    let windows = app::shell_urls(false, true);
    let windows_page = shell_page_url(LIFECYCLE_PAGE, true);
    assert_eq!(
        refusal_level("main", Some(&app_page), Some(&windows_page), &windows),
        Level::Debug
    );
    assert_eq!(
        refusal_level("main", Some(&app_page), Some(&lifecycle), &windows),
        Level::Warn
    );
}

/// The lines for a failed action.
#[test]
fn action_failure_lines() {
    assert_eq!(action_failed_line("x"), "IPC action failed: x");
}

/// A pick or Back leaves the crashed app behind, so its address goes;
/// Retry and Quit keep it.
#[test]
fn picks_and_back_forget_the_crashed_address() {
    assert!(forgets_crashed_address(&select_app("a")));
    assert!(forgets_crashed_address(&LifecycleAction::BackToLauncher));
    assert!(!forgets_crashed_address(&LifecycleAction::Retry));
    assert!(!forgets_crashed_address(&LifecycleAction::Quit));
}
