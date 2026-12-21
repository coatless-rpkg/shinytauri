use super::*;
use crate::config::BackendKind;

fn select_app(id: &str) -> LifecycleAction {
    LifecycleAction::SelectApp {
        app_id: Some(id.to_string()),
    }
}

#[test]
fn suite_lines_are_exact() {
    assert_eq!(
        not_from_launcher_line(),
        "select_app is taken from the launcher only; ignored"
    );
    assert_eq!(
        unknown_app_line(Some("nope")),
        "select_app: no app nope in apps-manifest.json"
    );
    assert_eq!(
        unknown_app_line(None),
        "select_app: no app (none) in apps-manifest.json"
    );
    assert_eq!(
        superseded_line("dash"),
        "Dropped the result of a superseded start of dash"
    );
    assert_eq!(
        not_stopped_line(300, "native2"),
        "The previous app has not stopped after 0.3 seconds; starting native2 anyway"
    );
    assert_eq!(
        not_stopped_line(10_000, "dash"),
        "The previous app has not stopped after 10 seconds; starting dash anyway"
    );
    assert_eq!(
        answer_line(&select_app("dash"), "launcher"),
        r#"answer {"type":"select_app","appId":"dash"} for launcher"#
    );
    assert_eq!(
        answer_line(&LifecycleAction::BackToLauncher, "app"),
        r#"answer {"type":"back_to_launcher"} for app"#
    );
    assert_eq!(
        shinylive_failed_line("x"),
        "Shinylive server start failed: x"
    );
}

/// A suite of one shinylive app in `resources`, whose lines go to
/// `lines`. Nothing starts.
fn shinylive_suite(resources: &Path, lines: &Arc<Mutex<Vec<String>>>) -> Arc<Suite> {
    let manifest = crate::apps_manifest::parse_apps_manifest(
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
        nav: Arc::new(Mutex::new(NavPolicy::new(Vec::new(), true))),
        presets: Presets::new(Vec::new()),
        discoveries: Discoveries::system(),
        runtime: Handle::current(),
        lines: Some(Arc::clone(lines)),
        instance: None,
    })
}

/// The shared server's failed start is written
/// with the text of the `error` its start pushed, or with a failure's
/// own text, which is pushed too; a superseded start writes nothing,
/// and the server is forgotten each time. Only a panic or a refused
/// bind on port 0 makes the real start fail, so the result is handed
/// in here.
#[tokio::test]
async fn a_failed_shared_server_start_is_written() {
    debug::set_quiet_stderr(true);
    let resources = tempfile::tempdir().expect("a temporary folder");
    let lines = Arc::default();
    let suite = shinylive_suite(resources.path(), &lines);
    let said = || lock(&lines).clone();

    let server = suite.shared_server();
    let refused = "Address already in use (os error 48)";
    suite
        .log
        .with_prefix("shinylive")
        .push(Status::new(Phase::Error, refused));
    suite.shared_server_failed(&server, &StartError::Reported);
    assert_eq!(
        said(),
        [format!("ERROR Shinylive server start failed: {refused}")]
    );
    assert!(suite.state().shinylive.is_none());

    let server = suite.shared_server();
    suite.shared_server_failed(&server, &StartError::Failed(START_PANICKED.to_owned()));
    assert_eq!(
        said().last().map(String::as_str),
        Some(
            "ERROR Shinylive server start failed: The app's server stopped unexpectedly \
                 while starting."
        )
    );
    assert_eq!(
        suite.log.last_terminal_message().as_deref(),
        Some(START_PANICKED)
    );
    assert!(suite.state().shinylive.is_none());

    let server = suite.shared_server();
    suite.shared_server_failed(&server, &StartError::Superseded);
    assert_eq!(said().len(), 2, "{:?}", said());
    assert!(suite.state().shinylive.is_none());
}

/// A stop task that ends by a panic still sends
/// `true` and leaves the stops list, so no wait for the stops lasts
/// until its limit. The unwind is raised without the panic hook, which
/// would print it.
#[tokio::test]
async fn a_stop_task_that_panics_leaves_no_entry() {
    let resources = tempfile::tempdir().expect("a temporary folder");
    let suite = shinylive_suite(resources.path(), &Arc::default());
    let done = watch::Sender::new(false);
    suite.state().stops.push(done.clone());
    let mut ended = done.subscribe();
    let entry = StopEntry {
        suite: Arc::clone(&suite),
        done,
    };

    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _entry = entry;
        std::panic::resume_unwind(Box::new("the stop panicked"));
    }));
    assert!(unwound.is_err());
    assert!(suite.state().stops.is_empty());
    assert!(*ended.borrow_and_update());
}

/// On a quit signal, the exit runs in a task of its own.
#[test]
fn the_exit_can_move_between_tasks() {
    fn send<T: Send>(_: &T) {}
    fn exit_is_send(suite: &Suite) {
        send(&suite.stop_all(Duration::ZERO));
    }
    let _ = exit_is_send;
}

#[test]
fn each_app_gets_its_own_settings() {
    let suite: ShellConfig = serde_json::from_value(json!({
        "app_name": "Suite",
        "app_slug": "suite",
        "backend": "shinylive",
        "backend_config": {
            "runtime_strategy": "shinylive",
            "app_type": "r-shiny",
            "app_slug": "suite"
        },
        "server_port": 4321,
        "shutdown_timeout": 2500
    }))
    .expect("a settings file");
    let app = SuiteApp {
        id: "py".to_string(),
        name: "Py".to_string(),
        app_type: "py-shiny".to_string(),
        strategy: "system".to_string(),
        serve: Serve::Native {
            folder: PathBuf::from("apps").join("py"),
        },
    };

    let cfg = app_config(&suite, &app);
    assert_eq!(cfg.backend, BackendKind::NativePy);
    assert_eq!(cfg.backend_config.runtime_strategy, "system");
    assert_eq!(cfg.backend_config.app_type, "py-shiny");
    assert_eq!(cfg.app_slug, "suite");
    assert_eq!(cfg.backend_config.app_slug.as_deref(), Some("suite"));
    assert_eq!(cfg.server_port, 4321);
    assert_eq!(cfg.shutdown_timeout, 2500);
    assert_eq!(cfg.app_name, "Suite");
}
