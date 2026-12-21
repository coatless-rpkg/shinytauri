use super::*;

fn exit(code: Option<i64>, signal: Option<&str>) -> ExitInfo {
    ExitInfo {
        code,
        signal: signal.map(str::to_owned),
    }
}

#[test]
fn r_texts_are_unchanged() {
    let texts = &R_TEXTS;
    assert_eq!(texts.lang, Lang::R);
    assert_eq!(texts.starting, "Starting R Shiny server...");
    assert_eq!(texts.ready, "R Shiny server ready");
    assert_eq!(texts.stopping, "Stopping R server...");
    assert_eq!(
        texts.exited_early,
        "R exited before the Shiny server was ready."
    );
    assert_eq!(texts.crash_prefix, "R process exited unexpectedly");
    assert_eq!(
        (texts.start_failed)("No such file or directory (os error 2)"),
        "Failed to start Rscript: No such file or directory (os error 2)\n\nIs R installed and Rscript on your PATH?"
    );
    assert_eq!(
        (texts.timeout)("1.5 seconds"),
        "R Shiny server failed to start within 1.5 seconds."
    );
    assert_eq!(
        (texts.stderr_rule)("Listening on http://127.0.0.1:3838"),
        Some("R server listening, loading app...".to_owned())
    );
    assert_eq!((texts.stderr_rule)("INFO: Uvicorn running on x"), None);
    assert!(!texts.ports_in_status);
    assert!(!texts.stopping_needs_process);
    assert_eq!(texts.download_prefix, "[Runtime] ");
    assert_eq!(
        (texts.prompt_message)(1, &[]),
        "1 package needs to be installed"
    );
    assert!(texts.sends_maybe);
    assert_eq!(texts.usage_label, "R server");
}

#[test]
fn py_texts() {
    let texts = &PY_TEXTS;
    assert_eq!(texts.lang, Lang::Python);
    assert_eq!(texts.starting, "Starting Python Shiny server...");
    assert_eq!(texts.ready, "Python Shiny server ready");
    assert_eq!(texts.stopping, "Stopping Python Shiny server...");
    assert_eq!(
        texts.exited_early,
        "Python exited before the Shiny server was ready."
    );
    assert_eq!(texts.crash_prefix, "Python process exited unexpectedly");
    assert_eq!(
        (texts.start_failed)("No such file or directory (os error 2)"),
        "Failed to start Python: No such file or directory (os error 2)\n\nIs Python installed and on your PATH?"
    );
    assert_eq!(
        (texts.timeout)("2 seconds"),
        "Python Shiny server failed to start within 2 seconds."
    );
    assert_eq!(
        (texts.stderr_rule)("INFO:     Uvicorn running on http://127.0.0.1:8000"),
        Some("Python server listening, loading app...".to_owned())
    );
    assert_eq!(
        (texts.stderr_rule)("Listening on http://127.0.0.1:3838"),
        None
    );
    assert!(texts.ports_in_status);
    assert!(texts.stopping_needs_process);
    assert_eq!(texts.download_prefix, "");
    assert_eq!(
        (texts.prompt_message)(1, &[]),
        "1 packages need to be installed"
    );
    assert!(!texts.sends_maybe);
    assert_eq!(texts.usage_label, "Python server");
    assert_eq!(
        crash_status(texts, &exit(None, Some("SIGTERM")), String::new()).message,
        Some("Python process exited unexpectedly (signal SIGTERM)".to_owned())
    );
    assert_eq!(
        crash_status(texts, &exit(Some(1), None), String::new()).message,
        Some("Python process exited unexpectedly (code 1)".to_owned())
    );
}

#[test]
fn only_python_statuses_carry_ports() {
    let conflict = PortConflict {
        attempted: 3838,
        next: 3839,
        message: "Port 3838 in use, trying 3839...".to_owned(),
    };
    let plain = Status::new(Phase::PortConflict, "Port 3838 in use, trying 3839...");
    assert_eq!(R_TEXTS.conflict_status(conflict.clone()), plain);
    assert_eq!(
        PY_TEXTS.conflict_status(conflict),
        plain.with_conflict(3838, 3839)
    );
    let ready = |texts: &Texts| Status::new(Phase::ServerReady, texts.ready);
    assert_eq!(R_TEXTS.with_port(ready(&R_TEXTS), 4000), ready(&R_TEXTS));
    assert_eq!(
        PY_TEXTS.with_port(ready(&PY_TEXTS), 4000),
        ready(&PY_TEXTS).with_port(4000)
    );
}

/// R counts one package in the singular and names a `maybe`
/// package without counting it; Python keeps its text.
#[test]
fn prompt_messages() {
    assert_eq!(r_prompt_message(1, &[]), "1 package needs to be installed");
    assert_eq!(r_prompt_message(2, &[]), "2 packages need to be installed");
    assert_eq!(
        r_prompt_message(1, &["BiocVersion".into()]),
        "1 package needs to be installed, plus BiocVersion if the library does not have it"
    );
    assert_eq!(py_prompt_message(1, &[]), "1 packages need to be installed");
}

fn config(strategy: &str) -> ShellConfig {
    serde_json::from_value(json!({
        "app_name": "My App",
        "app_slug": "my-app",
        "backend": "native-r",
        "backend_config": {
            "runtime_strategy": strategy,
            "app_slug": "my/app",
            "lib_path": "app-local",
            "prompt_before_install": true,
            "prompt_runtime_version": true
        },
        "shutdown_timeout": 4000
    }))
    .expect("a settings file")
}

#[test]
fn settings_from_config() {
    assert_eq!(
        Settings::from_config(&config("auto-download")),
        Settings {
            auto_download: true,
            system_strategy: false,
            slug: "default".to_owned(),
            prompt_before_install: true,
            prompt_runtime_version: true,
            lib_path: Some("app-local".to_owned()),
            shutdown_timeout: Duration::from_secs(4),
            suite: false,
        }
    );
    let system = Settings::from_config(&config("system"));
    assert!(system.system_strategy && !system.auto_download);
    let bundled = Settings::from_config(&config("bundled"));
    assert!(!bundled.system_strategy && !bundled.auto_download);
}

#[test]
fn default_settings_are_a_system_app() {
    assert_eq!(
        Settings::default(),
        Settings {
            auto_download: false,
            system_strategy: true,
            slug: "default".to_owned(),
            prompt_before_install: false,
            prompt_runtime_version: false,
            lib_path: None,
            shutdown_timeout: Duration::from_secs(10),
            suite: false,
        }
    );
}

#[test]
fn limits_default() {
    let limits = Limits::default();
    assert_eq!(limits.command, Duration::from_secs(30));
    assert_eq!(limits.command, R_COMMAND_LIMIT);
    assert_eq!(limits.sysdep_check, Duration::from_secs(30));
    assert_eq!(limits.sysdep_check, SYSDEP_CHECK_LIMIT);
    assert_eq!(limits.venv, Duration::from_secs(60));
    assert_eq!(limits.venv, VENV_LIMIT);
    assert_eq!(limits.py_check, Duration::from_secs(60));
    assert_eq!(limits.py_check, PY_CHECK_LIMIT);
    assert_eq!(limits.pip, Duration::from_secs(600));
    assert_eq!(limits.pip, PIP_LIMIT);
    assert_eq!(limits.r_install, Duration::from_secs(1800));
    assert_eq!(limits.r_install, R_INSTALL_LIMIT);
    assert_eq!(limits.bioc_fetch, Duration::from_secs(10));
    assert_eq!(limits.bioc_fetch, BIOC_FETCH_LIMIT);
    assert_eq!(limits.bioc_url, BIOC_CONFIG_URL);
    assert_eq!(limits.download, DownloadLimits::default());
    assert_eq!(limits.install_lock, LockLimits::default());
}

#[tokio::test]
async fn stopping_server_needs_a_process_only_for_python() {
    for (texts, expected) in [
        (&R_TEXTS, vec![Phase::StoppingServer, Phase::AppExit]),
        (&PY_TEXTS, vec![Phase::AppExit]),
    ] {
        let core = Core::new(texts, Path::new("/res/app"), 3838, Duration::from_secs(1));
        let log = StatusLog::new();
        core.stop(&log).await;
        let batch = log.next(Some(0), Duration::ZERO).await;
        let phases: Vec<Phase> = batch.items.iter().map(|s| s.phase).collect();
        assert_eq!(phases, expected, "{}", texts.lang.name());
    }
}

/// A tail of 100 bytes, and a reader that adds `late` after `delay`, or
/// never ends when there is none.
fn late_reader(delay: Option<Duration>) -> (Arc<Mutex<StderrTail>>, JoinHandle<()>) {
    let tail = Arc::new(Mutex::new(StderrTail::new(100)));
    lock(&tail).push_line("early");
    let reader = tokio::spawn({
        let tail = Arc::clone(&tail);
        async move {
            let Some(delay) = delay else {
                return std::future::pending().await;
            };
            tokio::time::sleep(delay).await;
            lock(&tail).push_line("late");
        }
    });
    (tail, reader)
}

#[tokio::test(start_paused = true)]
async fn the_report_waits_for_the_rest_of_stderr() {
    let (tail, mut reader) = late_reader(Some(Duration::from_millis(300)));
    let began = tokio::time::Instant::now();
    assert_eq!(rest_of_stderr(&mut reader, &tail).await, "early\nlate\n");
    assert_eq!(began.elapsed(), Duration::from_millis(300));
}

#[tokio::test(start_paused = true)]
async fn the_report_waits_for_stderr_one_second_at_most() {
    let (tail, mut reader) = late_reader(None);
    let began = tokio::time::Instant::now();
    assert_eq!(rest_of_stderr(&mut reader, &tail).await, "early\n");
    assert_eq!(began.elapsed(), OUTPUT_WAIT);
}

#[test]
fn crash_messages_name_the_signal_or_the_code() {
    let message = |exit: &ExitInfo| crash_status(&R_TEXTS, exit, String::new()).message;
    assert_eq!(
        message(&exit(None, Some("SIGSEGV"))).as_deref(),
        Some("R process exited unexpectedly (signal SIGSEGV)")
    );
    assert_eq!(
        message(&exit(Some(3221225477), None)).as_deref(),
        Some("R process exited unexpectedly (code 3221225477)")
    );
    assert_eq!(
        message(&exit(None, None)).as_deref(),
        Some("R process exited unexpectedly (code null)")
    );
    assert_eq!(
        crash_status(&R_TEXTS, &exit(Some(2), None), "oops".into()).detail,
        Some(json!({"stderr": "oops", "code": 2, "signal": null}))
    );
}

#[test]
fn a_failed_server_s_output_is_one_block() {
    assert_eq!(
        output_dump(
            &R_TEXTS,
            "\nError in loadNamespace(x) : there is no package called 'shiny'\nExecution halted\n\n"
        )
        .as_deref(),
        Some(
            "R output:\n  Error in loadNamespace(x) : there is no package called 'shiny'\n  Execution halted"
        )
    );
    assert_eq!(
        output_dump(&PY_TEXTS, "Traceback\n").as_deref(),
        Some("Python output:\n  Traceback")
    );
    assert_eq!(output_dump(&R_TEXTS, " \n\t\n"), None);
}

#[test]
fn only_status_0_succeeds() {
    let exited = |code, signal: Option<&str>| ToolEnd::Exited(exit(code, signal));
    assert!(succeeded(&exited(Some(0), None)));
    assert!(!succeeded(&exited(Some(1), None)));
    assert!(!succeeded(&exited(None, Some("SIGKILL"))));
    assert!(!succeeded(&exited(None, None)));
    assert!(!succeeded(&ToolEnd::TimedOut));
    assert!(!succeeded(&ToolEnd::Canceled));
    assert!(!succeeded(&ToolEnd::NotStarted("gone".to_owned())));
}

#[test]
fn library_choices_as_folders() {
    let dir = PathBuf::from("/h/R libs");
    assert_eq!(folder(LibTarget::Folder(dir.clone())), Some(dir));
    assert_eq!(folder(LibTarget::System), None);
    assert_eq!(make_library(&LibTarget::System), Ok(()));
}

#[test]
fn the_library_context_is_the_cores() {
    let mut core = Core::new(&PY_TEXTS, Path::new("/res/app"), 3838, Duration::ZERO);
    core.home = PathBuf::from("/home/u");
    core.settings.slug = "my-app".to_owned();
    core.settings.suite = true;
    assert_eq!(
        core.lib_context(Os::Linux),
        LibContext {
            home: PathBuf::from("/home/u"),
            slug: "my-app".to_owned(),
            lang: Lang::Python,
            os: Os::Linux,
            suite: true,
        }
    );
}

/// The saved choice wins and alone counts as saved; the
/// configured one fills in, and a refused saved one reads as none.
#[test]
fn libraries_read_the_preferences_then_the_config() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let mut core = Core::new(&PY_TEXTS, Path::new("/res/app"), 3838, Duration::ZERO);
    core.home = tmp.path().to_owned();
    let app_local = tmp
        .path()
        .join(".shinytauri")
        .join("libraries")
        .join("default");
    let custom = LibTarget::Folder(PathBuf::from("/opt/py libs"));
    let read = |core: &Core| {
        let libraries = core.libraries(Os::Mac);
        assert_eq!(libraries.ctx, core.lib_context(Os::Mac));
        (libraries.saved, libraries.lib)
    };
    assert_eq!(read(&core), (None, None));

    core.settings.lib_path = Some("app-local".to_owned());
    let configured = Some(LibTarget::Folder(app_local.clone()));
    assert_eq!(read(&core), (None, configured.clone()));

    core.save_pref("lib_path", "/opt/py libs");
    assert_eq!(read(&core), (Some(custom.clone()), Some(custom)));

    // A `:` would split `PYTHONPATH`, so the saved choice is refused.
    core.save_pref("lib_path", "/a:b");
    assert_eq!(read(&core), (None, configured));
}

#[test]
fn only_a_signal_or_a_code_other_than_0_is_a_crash() {
    assert!(crashed(&exit(Some(1), None)));
    assert!(crashed(&exit(None, Some("SIGKILL"))));
    assert!(!crashed(&exit(Some(0), None)));
    assert!(!crashed(&exit(None, None)));
}
