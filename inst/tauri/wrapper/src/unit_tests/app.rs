use super::*;
use crate::apps_manifest::APPS_MANIFEST_FILE;
use crate::backend::shinylive::Shinylive;

#[test]
fn a_start_that_panicked_failed() {
    assert_eq!(
        START_PANICKED,
        "The app's server stopped unexpectedly while starting."
    );
    assert_eq!(
        start_outcome(Err("the task panicked")),
        Err(StartError::Failed(START_PANICKED.to_string()))
    );
    assert_eq!(start_outcome::<()>(Ok(Ok(3838))), Ok(3838));
    assert_eq!(
        start_outcome::<()>(Ok(Err(StartError::Reported))),
        Err(StartError::Reported)
    );
}

#[test]
fn clear_lines() {
    assert_eq!(
        clear_line(&Ok(Duration::from_millis(41))),
        "service workers cleared in 41ms"
    );
    assert_eq!(
        clear_line(&Err("not implemented yet".to_string())),
        "service worker clear failed: not implemented yet"
    );
    assert_eq!(
        clear_line(&Err(no_answer())),
        "service worker clear failed: no answer within 20 s"
    );
}

/// The exit runs on the event-loop thread, outside the runtime.
#[test]
fn the_exit_stops_the_backend_from_outside_the_runtime() {
    let site = tempfile::tempdir().unwrap();
    let backend = Backend::Shinylive(Shinylive::new(site.path().to_path_buf()));
    let log = StatusLog::new();
    async_runtime::block_on(quit::stop_servers(
        Some(&backend),
        None,
        &log,
        Duration::from_secs(5),
    ));
    let batch = async_runtime::block_on(log.next(None, Duration::ZERO));
    let phases: Vec<_> = batch.items.iter().map(|s| s.phase).collect();
    assert_eq!(phases, [Phase::StoppingServer, Phase::AppExit]);
}

/// The exit stops a suite's shared shinylive server too, with
/// the shared log, from outside the runtime.
#[test]
fn the_exit_stops_a_suite_from_outside_the_runtime() {
    let manifest = r#"{
            "schema_version": "2",
            "apps": [{
                "id": "a",
                "name": "A",
                "runtime_strategy": "shinylive",
                "serve": {"kind": "shinylive", "subdir": "a"}
            }]
        }"#;
    let dir = resources_with(Some(manifest));
    let app = dir.path().join("shinylive-site").join("a");
    std::fs::create_dir_all(&app).expect("the app's folder");
    std::fs::write(app.join("index.html"), "<!doctype html>\n").expect("write index.html");
    let Startup::Suite {
        cfg,
        resources,
        manifest,
        answers,
    } = startup(read(dir.path()))
    else {
        panic!("not a suite");
    };
    let log = StatusLog::new();
    let suite = Suite::new(SuiteParts {
        manifest,
        config: cfg,
        home: resources.join("home"),
        resources,
        log: Arc::clone(&log),
        nav: Arc::new(Mutex::new(NavPolicy::new(shell_urls(true, false), true))),
        presets: Presets::new(answers),
        discoveries: Discoveries::system(),
        runtime: async_runtime::handle().inner().clone(),
        lines: None,
        instance: None,
    });
    suite.act(
        LifecycleAction::SelectApp {
            app_id: Some("a".to_string()),
        },
        crate::suite::Sender::Launcher,
    );
    // `timeout` needs the runtime's timer, so it is made inside
    // `block_on`.
    let ready = async_runtime::block_on(async {
        timeout(Duration::from_secs(10), async {
            let mut after = None;
            loop {
                let batch = log.next(after, Duration::from_secs(1)).await;
                if batch.items.iter().any(|s| s.phase == Phase::ServerReady) {
                    return batch.seq;
                }
                after = Some(batch.seq);
            }
        })
        .await
    })
    .expect("the shared server starts");

    async_runtime::block_on(quit::stop_servers(
        None,
        Some(&suite),
        &log,
        Duration::from_secs(5),
    ));
    let batch = async_runtime::block_on(log.next(Some(ready), Duration::ZERO));
    let phases: Vec<_> = batch.items.iter().map(|s| s.phase).collect();
    assert_eq!(phases, [Phase::StoppingServer, Phase::AppExit]);
}

/// No other unit test starts a process, so the kill reaches only this
/// one.
#[cfg(unix)]
#[test]
fn the_exit_kills_a_group_that_no_stop_ended() {
    use crate::process::{ChildSpec, start_group};

    let (child, _pipes) =
        async_runtime::block_on(async { start_group(&ChildSpec::new("sleep").arg("30")) })
            .expect("sleep starts");
    let log = StatusLog::new();
    async_runtime::block_on(quit::stop_servers(None, None, &log, Duration::ZERO));
    let exit =
        async_runtime::block_on(async { timeout(Duration::from_secs(5), child.exited()).await })
            .expect("the group is killed");
    assert_eq!(exit.signal.as_deref(), Some("SIGKILL"));
}

#[test]
fn answers_errors_name_the_reason() {
    let err = preset_answers(Some(r#"{"type":"skip_install"}"#), true)
        .expect_err("an object is not a list");
    assert_eq!(
        answers_error_text(&err),
        format!("SHINYTAURI_ANSWERS is not a JSON list of actions: {err}")
    );
    assert_eq!(
        answers_error_text("EOF while parsing a list at line 1 column 1"),
        "SHINYTAURI_ANSWERS is not a JSON list of actions: EOF while parsing a list at line 1 column 1"
    );
}

#[test]
fn settings_errors_name_the_reason() {
    let err = ConfigError::Invalid(PathBuf::from("/r/shinytauri.json"), "eof".to_string());
    assert_eq!(
        settings_error_text(&err),
        "Could not read the app settings: /r/shinytauri.json is not valid: eof"
    );
}

/// A resources folder holding a `shinytauri.json`, and `manifest` as its
/// `apps-manifest.json` when one is given.
fn resources_with(manifest: Option<&str>) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let settings = r#"{"app_name": "Suite", "app_slug": "suite", "backend": "native-r"}"#;
    std::fs::write(dir.path().join(config::CONFIG_FILE), settings).expect("write shinytauri.json");
    if let Some(text) = manifest {
        std::fs::write(dir.path().join(APPS_MANIFEST_FILE), text)
            .expect("write apps-manifest.json");
    }
    dir
}

/// What `run()` reads from `resources`, with no preset answers.
fn read(resources: &Path) -> Result<(ShellConfig, PathBuf, Vec<LifecycleAction>), String> {
    let cfg = load_config(resources).map_err(|err| settings_error_text(&err))?;
    Ok((cfg, resources.to_path_buf(), Vec::new()))
}

#[test]
fn a_folder_with_a_manifest_starts_a_suite() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/apps-manifest-suite.json");
    let text = std::fs::read_to_string(fixture).expect("the R fixture manifest");
    let dir = resources_with(Some(&text));

    let started = startup(read(dir.path()));
    let Startup::Suite {
        cfg,
        resources,
        manifest,
        answers,
    } = &started
    else {
        panic!("not a suite: {started:?}");
    };
    assert_eq!(cfg.app_slug, "suite");
    assert_eq!(resources, dir.path());
    let ids: Vec<_> = manifest.apps.iter().map(|app| app.id.as_str()).collect();
    assert_eq!(ids, ["live", "dash", "box"]);
    assert!(answers.is_empty());
}

#[test]
fn a_refused_manifest_is_a_settings_error() {
    let dir = resources_with(Some(r#"{"apps": []}"#));
    let started = startup(read(dir.path()));
    assert!(
        matches!(
            &started,
            Startup::Refused(text)
                if text == "apps-manifest.json: apps must be a list of one or more apps"
        ),
        "{started:?}"
    );

    // Settings that cannot be read keep their error, and no manifest is
    // read.
    let started = startup(Err("Could not read the app settings: x".to_string()));
    assert!(
        matches!(&started, Startup::Refused(text) if text == "Could not read the app settings: x"),
        "{started:?}"
    );
}

#[test]
fn no_manifest_is_a_single_app() {
    let dir = resources_with(None);
    let started = startup(read(dir.path()));
    let Startup::Single { cfg, resources, .. } = &started else {
        panic!("not a single app: {started:?}");
    };
    assert_eq!(cfg.app_slug, "suite");
    assert_eq!(resources, dir.path());
}

/// A second launch names the app from its settings, or by Tauri's
/// product name when they were refused.
#[test]
fn a_second_launch_names_the_app() {
    let dir = resources_with(None);
    assert_eq!(startup(read(dir.path())).app_name("Product"), "Suite");
    let refused = startup(Err("Could not read the app settings: x".to_string()));
    assert_eq!(refused.app_name("Product"), "Product");
}

/// A suite takes its own sections, as a single app does, and a
/// refused run upstream's defaults, with no warning, and Tauri's version.
#[test]
fn a_run_takes_its_files_shell_settings() {
    let dir = resources_with(None);
    let settings = r#"{"app_name": "A", "app_slug": "a", "app_version": "2.1.0",
            "backend": "native-r", "menu": {"show_dev_tools": true}, "tray": 3}"#;
    std::fs::write(dir.path().join(config::CONFIG_FILE), settings).expect("write shinytauri.json");
    let manifest = r#"{"schema_version": "2", "apps": [{"id": "a", "name": "A",
            "runtime_strategy": "shinylive", "serve": {"kind": "shinylive", "subdir": "a"}}]}"#;
    for suite in [false, true] {
        if suite {
            std::fs::write(dir.path().join(APPS_MANIFEST_FILE), manifest)
                .expect("write apps-manifest.json");
        }
        let started = startup(read(dir.path()));
        assert_eq!(matches!(started, Startup::Suite { .. }), suite);
        let (settings, warnings) = started.shell_settings();
        assert!(settings.menu.show_dev_tools);
        assert!(!settings.tray.enabled);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert_eq!(started.app_version("9.9.9"), "2.1.0");
    }
    let refused = startup(Err("Could not read the app settings: x".to_string()));
    assert_eq!(
        refused.shell_settings(),
        (ShellSettings::default(), Vec::new())
    );
    assert_eq!(refused.app_version("9.9.9"), "9.9.9");
}

/// Upstream's six lines, with Node's platform names.
#[test]
fn startup_lines_are_upstreams() {
    let cfg: ShellConfig = serde_json::from_str(
        r#"{
                "app_name": "Demo App",
                "app_slug": "demo-app",
                "app_version": "1.0.0",
                "backend": "native-r",
                "backend_config": {"app_type": "r-shiny"},
                "server_port": 3838
            }"#,
    )
    .expect("the settings read");
    assert_eq!(
        startup_lines(&cfg, "macos", "aarch64"),
        [
            "App starting",
            "Version: 1.0.0",
            "App type: r-shiny",
            "Backend: native-r",
            "Platform: darwin arm64",
            "Preferred port: 3838",
        ]
    );
    assert_eq!(node_platform("macos"), "darwin");
    assert_eq!(node_platform("windows"), "win32");
    assert_eq!(node_platform("linux"), "linux");
    assert_eq!(node_arch("x86_64"), "x64");
    assert_eq!(node_arch("aarch64"), "arm64");
    assert_eq!(node_arch("riscv64"), "riscv64");
}

/// Upstream's lines for a single app's start, none
/// for a superseded start or a reported one with no message, and none
/// for a Retry that starts, as upstream's.
#[test]
fn start_lines() {
    use Level::{Error, Info};
    let line = |level: Level, text: &str| Some((level, text.to_owned()));
    assert_eq!(
        start_line(&Ok(4321), false, None),
        line(Info, "Server ready on port 4321")
    );
    assert_eq!(start_line(&Ok(4321), true, None), None);
    let failed = Err(StartError::Failed("boom".to_owned()));
    assert_eq!(
        start_line(&failed, false, None),
        line(Error, "Backend start failed: boom")
    );
    assert_eq!(
        start_line(&failed, true, Some("other")),
        line(Error, "Backend retry failed: boom")
    );
    let exited = "R exited before the Shiny server was ready.";
    assert_eq!(
        start_line(&Err(StartError::Reported), false, Some(exited)),
        line(
            Error,
            "Backend start failed: R exited before the Shiny server was ready."
        )
    );
    assert_eq!(start_line(&Err(StartError::Reported), false, None), None);
    assert_eq!(start_line(&Err(StartError::Reported), true, None), None);
    assert_eq!(
        start_line(&Err(StartError::Superseded), false, Some(exited)),
        None
    );
    // A failure's own text is one line, as its status's file line is.
    let two_lines = Err(StartError::Failed("Could not create /a\nb".to_owned()));
    assert_eq!(
        start_line(&two_lines, false, None),
        line(Error, "Backend start failed: Could not create /a\\u{a}b")
    );
}

/// A panic line names the place of the panic.
#[test]
fn panic_lines_name_the_place() {
    assert_eq!(
        panic_text("boom", Some(("src/app.rs", 12))),
        "panic: boom at src/app.rs:12"
    );
    assert_eq!(panic_text("boom", None), "panic: boom");
}

/// A main window hidden in the tray comes back although Resource Usage
/// shows; one that shows, or is minimized while another shows, is left.
#[test]
fn a_dock_click_shows_a_hidden_main_window() {
    assert!(dock_click_shows_main(false, false));
    assert!(dock_click_shows_main(false, true));
    assert!(dock_click_shows_main(true, false));
    assert!(!dock_click_shows_main(true, true));
}

#[test]
fn a_suite_starts_on_the_launcher() {
    assert_eq!(first_page(true), "launcher.html");
    assert_eq!(first_page(false), LIFECYCLE_PAGE);
    for windows in [false, true] {
        assert_eq!(
            shell_urls(true, windows),
            [
                shell_page_url(LIFECYCLE_PAGE, windows),
                shell_page_url(LAUNCHER_PAGE, windows)
            ]
        );
        assert_eq!(
            shell_urls(false, windows),
            [shell_page_url(LIFECYCLE_PAGE, windows)]
        );
    }
}
