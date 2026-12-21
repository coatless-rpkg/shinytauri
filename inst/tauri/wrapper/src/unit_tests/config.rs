use super::*;

const FULL_CONFIG: &str = r#"{
  "app_name": "Demo App",
  "app_slug": "demo-app",
  "app_version": "1.0.0",
  "backend": "native-r",
  "backend_config": {
    "runtime_strategy": "system",
    "app_type": "r-shiny",
    "app_slug": "demo-app",
    "prompt_before_install": false,
    "prompt_runtime_version": false,
    "startup_timeout": 180000,
    "container_engine": "docker"
  },
  "server_port": 3838,
  "window": { "width": 1200, "height": 800 },
  "shutdown_timeout": 10000,
  "menu": {}
}"#;

fn write_config(dir: &Path, json: &str) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join(CONFIG_FILE), json).unwrap();
}

fn config_dir(json: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    write_config(dir.path(), json);
    dir
}

fn timeout_ms(startup_timeout: &str) -> u64 {
    let json = format!(
        r#"{{"app_name":"A","app_slug":"a","backend":"shinylive","backend_config":{{{startup_timeout}}}}}"#
    );
    let dir = config_dir(&json);
    load_config(dir.path())
        .unwrap()
        .backend_config
        .startup_timeout_ms()
}

/// A cargo output folder, `<root>/target/aarch64-apple-darwin/release`,
/// holding an empty `.cargo-lock`.
fn cargo_output_dir(root: &Path) -> PathBuf {
    let exe = root
        .join("target")
        .join("aarch64-apple-darwin")
        .join("release");
    fs::create_dir_all(&exe).unwrap();
    fs::write(exe.join(".cargo-lock"), "").unwrap();
    exe
}

/// `env/` and `bundled/resources/`, both holding `shinytauri.json`.
fn env_and_bundled(root: &Path) -> (PathBuf, PathBuf) {
    let env = root.join("env");
    let bundled = root.join("bundled");
    write_config(&env, FULL_CONFIG);
    write_config(&bundled.join("resources"), FULL_CONFIG);
    (env, bundled)
}

#[test]
fn names_the_config_file_and_the_variables() {
    assert_eq!(CONFIG_FILE, "shinytauri.json");
    assert_eq!(RESOURCES_ENV, "SHINYTAURI_RESOURCES");
    assert_eq!(NO_OPEN_ENV, "SHINYTAURI_NO_OPEN");
}

#[test]
fn reads_a_full_config() {
    let dir = config_dir(FULL_CONFIG);
    let cfg = load_config(dir.path()).unwrap();
    assert_eq!(cfg.app_name, "Demo App");
    assert_eq!(cfg.app_slug, "demo-app");
    assert_eq!(cfg.app_version, "1.0.0");
    assert_eq!(cfg.backend, BackendKind::NativeR);
    assert_eq!(cfg.backend_config.runtime_strategy, "system");
    assert_eq!(cfg.backend_config.app_type, "r-shiny");
    assert_eq!(cfg.backend_config.app_slug.as_deref(), Some("demo-app"));
    assert!(!cfg.backend_config.prompt_before_install);
    assert!(!cfg.backend_config.prompt_runtime_version);
    assert_eq!(cfg.server_port, 3838);
    assert_eq!((cfg.window.width, cfg.window.height), (1200.0, 800.0));
    assert_eq!(cfg.shutdown_timeout, 10000);
    assert_eq!(cfg.backend_config.startup_timeout_ms(), 180000);
}

#[test]
fn fills_defaults_for_missing_members() {
    let dir = config_dir(r#"{"app_name":"A","app_slug":"a","backend":"shinylive"}"#);
    let cfg = load_config(dir.path()).unwrap();
    assert_eq!(cfg.backend, BackendKind::Shinylive);
    assert_eq!(cfg.app_version, "");
    assert_eq!(cfg.server_port, 3838);
    assert_eq!((cfg.window.width, cfg.window.height), (1200.0, 800.0));
    assert_eq!(cfg.shutdown_timeout, 10000);
    assert_eq!(cfg.backend_config.runtime_strategy, "");
    assert_eq!(cfg.backend_config.app_slug, None);
    assert_eq!(cfg.backend_config.startup_timeout, None);
    assert_eq!(cfg.backend_config.startup_timeout_ms(), 180000);
}

/// The R side writes `native-py` (`R/backend-resolve.R`).
#[test]
fn reads_the_native_python_backend() {
    let dir = config_dir(r#"{"app_name":"A","app_slug":"a","backend":"native-py"}"#);
    assert_eq!(
        load_config(dir.path()).unwrap().backend,
        BackendKind::NativePy
    );
}

#[test]
fn startup_timeout_falls_back_when_not_positive() {
    assert_eq!(timeout_ms(r#""startup_timeout":0"#), 180000);
    assert_eq!(timeout_ms(r#""startup_timeout":-5"#), 180000);
    assert_eq!(timeout_ms(""), 180000);
    assert_eq!(timeout_ms(r#""startup_timeout":2500.0"#), 2500);
}

#[test]
fn backend_config_reads_lib_path() {
    let lib_path = |backend_config: &str| {
        let json = format!(
            r#"{{"app_name":"A","app_slug":"a","backend":"native-r","backend_config":{backend_config}}}"#
        );
        let dir = config_dir(&json);
        load_config(dir.path()).unwrap().backend_config.lib_path
    };
    assert_eq!(
        lib_path(r#"{"lib_path": "app-local"}"#).as_deref(),
        Some("app-local")
    );
    assert_eq!(lib_path("{}"), None);
}

#[test]
fn the_home_variable_counts_only_from_cargo_output() {
    let home = std::env::home_dir().expect("this test needs a home folder");
    let env = OsStr::new("/tmp/h");
    assert_eq!(wrapper_home(Some(env), true), PathBuf::from("/tmp/h"));
    assert_eq!(wrapper_home(Some(env), false), home);
    assert_eq!(wrapper_home(Some(OsStr::new("")), true), home);
    assert_eq!(wrapper_home(None, true), home);
}

#[test]
fn pinned_variable_names() {
    assert_eq!(HOME_ENV, "SHINYTAURI_HOME");
    assert_eq!(ANSWERS_ENV, "SHINYTAURI_ANSWERS");
}

#[test]
fn rejects_an_unknown_backend() {
    let dir = config_dir(r#"{"app_name":"A","app_slug":"a","backend":"kubernetes"}"#);
    assert!(matches!(
        load_config(dir.path()),
        Err(ConfigError::Invalid(p, _)) if p.ends_with("shinytauri.json")
    ));
}

/// A container app's settings with this `backend_config`, or `None` for
/// none.
fn container_config(backend_config: Option<&str>) -> serde_json::Result<ShellConfig> {
    let backend_config = backend_config
        .map(|members| format!(r#","backend_config":{members}"#))
        .unwrap_or_default();
    serde_json::from_str(&format!(
        r#"{{"app_name":"A","app_slug":"a","backend":"container"{backend_config}}}"#
    ))
}

/// R writes an empty list as `[]`, and the wrapper also takes `{}`,
/// `null` or no member as no pairs. Any other type fails the file.
#[test]
fn pairs_read_empty_forms_and_refuse_others() {
    for member in ["container_volumes", "container_env"] {
        for value in ["[]", "{}", "null"] {
            let members = format!(r#"{{"{member}": {value}}}"#);
            let cfg =
                container_config(Some(&members)).unwrap_or_else(|err| panic!("{members}: {err}"));
            let pairs = match member {
                "container_volumes" => cfg.backend_config.container_volumes,
                _ => cfg.backend_config.container_env,
            };
            assert_eq!(pairs, Pairs::default(), "{members}");
        }
        for value in ["[1]", r#""x""#, "3"] {
            let members = format!(r#"{{"{member}": {value}}}"#);
            assert!(container_config(Some(&members)).is_err(), "{members}");
        }
    }
    let absent = container_config(Some("{}")).unwrap().backend_config;
    assert_eq!(absent.container_volumes, Pairs::default());
    assert_eq!(absent.container_env, Pairs::default());
}

/// A hand-written number is read as the text serde_json
/// prints for it.
#[test]
fn the_tag_may_be_a_number() {
    let tag = |value: &str| {
        container_config(Some(&format!(r#"{{"container_tag": {value}}}"#)))
            .unwrap_or_else(|err| panic!("{value}: {err}"))
            .backend_config
            .container_tag
    };
    assert_eq!(tag("4.1").as_deref(), Some("4.1"));
    assert_eq!(tag("4").as_deref(), Some("4"));
    assert_eq!(tag(r#""""#), None);
    assert_eq!(tag("null"), None);
    assert!(container_config(Some(r#"{"container_tag": true}"#)).is_err());
}

#[test]
fn empty_engine_and_image_are_unset() {
    for value in [r#""""#, "null"] {
        let members = format!(r#"{{"container_engine": {value}, "container_image": {value}}}"#);
        let cfg = container_config(Some(&members)).unwrap().backend_config;
        assert_eq!(cfg.container_engine, None, "{members}");
        assert_eq!(cfg.container_image, None, "{members}");
    }
}

#[test]
fn pull_on_start_defaults_to_true() {
    let pull = |backend_config| {
        container_config(backend_config)
            .unwrap()
            .backend_config
            .pull_on_start
    };
    assert!(pull(Some("{}")));
    assert!(pull(None));
    assert!(!pull(Some(r#"{"pull_on_start": false}"#)));
}

#[test]
fn prefers_the_env_folder_when_it_holds_the_config() {
    let tmp = tempfile::tempdir().unwrap();
    let (env, bundled) = env_and_bundled(tmp.path());
    let exe = cargo_output_dir(tmp.path());
    assert_eq!(
        resolve_resources_dir(Some(env.as_os_str()), Some(&bundled), Some(&exe)).unwrap(),
        env
    );
}

#[test]
fn ignores_the_env_folder_outside_a_cargo_target_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let (env, bundled) = env_and_bundled(tmp.path());
    let app_bundle = tmp
        .path()
        .join("Demo App.app")
        .join("Contents")
        .join("MacOS");
    fs::create_dir_all(&app_bundle).unwrap();
    let no_target = tmp.path().join("build").join("release");
    fs::create_dir_all(&no_target).unwrap();
    fs::write(no_target.join(".cargo-lock"), "").unwrap();
    let expected = bundled.join("resources");
    for exe in [Some(app_bundle.as_path()), Some(no_target.as_path()), None] {
        assert_eq!(
            resolve_resources_dir(Some(env.as_os_str()), Some(&bundled), exe).unwrap(),
            expected
        );
    }
}

#[test]
fn ignores_an_env_folder_without_the_config() {
    let tmp = tempfile::tempdir().unwrap();
    let env = tmp.path().join("env");
    fs::create_dir_all(&env).unwrap();
    let bundled = tmp.path().join("bundled");
    write_config(&bundled.join("resources"), FULL_CONFIG);
    let exe = cargo_output_dir(tmp.path());
    assert_eq!(
        resolve_resources_dir(Some(env.as_os_str()), Some(&bundled), Some(&exe)).unwrap(),
        bundled.join("resources")
    );
}

#[test]
fn gives_the_bundled_folder_without_windows_verbatim_prefix() {
    // A canonical path on Windows starts with `\\?\`, as the resource
    // folder tauri-utils gives an installed app does.
    let tmp = tempfile::tempdir().unwrap();
    let bundled = fs::canonicalize(tmp.path()).unwrap().join("bundled");
    write_config(&bundled.join("resources"), FULL_CONFIG);
    let found = resolve_resources_dir(None, Some(&bundled), None).unwrap();
    assert!(
        !found.to_string_lossy().starts_with(r"\\?\"),
        "{}",
        found.display()
    );
    assert!(found.join(CONFIG_FILE).is_file());
}

#[test]
fn reports_both_places_when_neither_has_the_config() {
    let tmp = tempfile::tempdir().unwrap();
    let env = tmp.path().join("env");
    let bundled = tmp.path().join("bundled");
    let exe = cargo_output_dir(tmp.path());
    let err = resolve_resources_dir(Some(env.as_os_str()), Some(&bundled), Some(&exe)).unwrap_err();
    let ConfigError::NotFound(paths) = &err else {
        panic!("expected NotFound, got {err:?}");
    };
    assert_eq!(paths.len(), 2);
    let text = err.to_string();
    assert!(text.contains(&env.display().to_string()), "{text}");
    assert!(
        text.contains(&bundled.join("resources").display().to_string()),
        "{text}"
    );
}

/// The check for cargo's output folders needs both halves: a `target`
/// folder one or two levels up, and cargo's `.cargo-lock`.
#[test]
fn cargo_output_folders_need_target_and_the_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let folder = |parts: &[&str], lock: bool| {
        let dir = parts
            .iter()
            .fold(tmp.path().to_path_buf(), |dir, part| dir.join(part));
        fs::create_dir_all(&dir).unwrap();
        if lock {
            fs::write(dir.join(".cargo-lock"), "").unwrap();
        }
        dir
    };
    assert!(is_cargo_output_dir(&folder(
        &["a", "target", "debug"],
        true
    )));
    assert!(is_cargo_output_dir(&folder(
        &["b", "target", "aarch64-apple-darwin", "release"],
        true
    )));
    assert!(!is_cargo_output_dir(&folder(
        &["c", "target", "release"],
        false
    )));
    assert!(!is_cargo_output_dir(&folder(
        &["d", "build", "release"],
        true
    )));
}

/// The answer is honoured only by a binary in a cargo output
/// folder, and only as `quit` or `cancel`.
#[test]
fn the_quit_answer_counts_only_from_cargo_output() {
    assert_eq!(QUIT_ANSWER_ENV, "SHINYTAURI_QUIT_ANSWER");
    assert_eq!(quit_answer(Some("quit"), true), Some(QuitAnswer::Quit));
    assert_eq!(quit_answer(Some("cancel"), true), Some(QuitAnswer::Cancel));
    assert_eq!(quit_answer(Some("quit"), false), None);
    assert_eq!(quit_answer(Some("cancel"), false), None);
    for v in [Some("yes"), Some("Quit"), Some(""), None] {
        assert_eq!(quit_answer(v, true), None, "{v:?}");
    }
    assert_eq!(QuitAnswer::Quit.as_str(), "quit");
    assert_eq!(QuitAnswer::Cancel.as_str(), "cancel");
}

#[test]
fn no_open_needs_1_or_true_and_a_cargo_output_folder() {
    assert!(opener_disabled(Some("1"), true) && opener_disabled(Some("true"), true));
    for v in [Some("TRUE"), Some("0"), Some(""), None] {
        assert!(!opener_disabled(v, true));
    }
    assert!(!opener_disabled(Some("1"), false));
}

/// Only a `run_tauri_app()` build, which runs from a cargo
/// output folder and sets the variable to `1`, opens DevTools.
#[test]
fn devtools_open_only_from_cargo_output() {
    assert_eq!(DEVTOOLS_ENV, "SHINYTAURI_DEVTOOLS");
    assert!(devtools_requested(Some("1"), true));
    assert!(!devtools_requested(Some("1"), false));
    assert!(!devtools_requested(Some("true"), true));
    assert!(!devtools_requested(None, true));
}

/// An installed app never takes a feed from its environment.
#[test]
fn the_feed_variable_counts_only_from_cargo_output() {
    assert_eq!(UPDATE_FEED_ENV, "SHINYTAURI_UPDATE_FEED");
    let feed = |env, from_cargo| update_feed(env, from_cargo).map(String::from);
    let file = "http://127.0.0.1:4321/latest.json";
    assert_eq!(feed(Some(file), true).as_deref(), Some(file));
    assert_eq!(feed(Some(file), false), None);
    assert_eq!(feed(None, true), None);
    for folder in ["http://127.0.0.1:4321/", "http://127.0.0.1:4321"] {
        assert_eq!(feed(Some(folder), true).as_deref(), Some(file), "{folder}");
    }
    for refused in ["", "latest.json", "file:///tmp/latest.json", "/tmp/x"] {
        assert_eq!(feed(Some(refused), true), None, "{refused}");
    }
}

/// A bundle ignores the variable, as it does every other test
/// variable.
#[test]
fn the_theme_variable_counts_only_from_cargo_output() {
    assert_eq!(THEME_ENV, "SHINYTAURI_THEME");
    assert_eq!(window_theme(Some("dark"), true), Some(WindowTheme::Dark));
    assert_eq!(window_theme(Some("light"), true), Some(WindowTheme::Light));
    for v in [Some("Dark"), Some(""), None] {
        assert_eq!(window_theme(v, true), None, "{v:?}");
    }
    assert_eq!(window_theme(Some("dark"), false), None);
    assert_eq!(window_theme(Some("light"), false), None);
}

#[test]
fn only_a_cargo_build_can_be_told_to_run_r_on_the_page() {
    assert_eq!(R_ON_PAGE_ENV, "SHINYTAURI_R_ON_PAGE");
    assert!(r_on_page(Some("1"), true));
    for env in [None, Some(""), Some("0"), Some("true")] {
        assert!(!r_on_page(env, true), "{env:?}");
    }
    assert!(!r_on_page(Some("1"), false));
}

/// A home that is a full path on the system the tests run on.
fn home() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(r"C:\h")
    } else {
        PathBuf::from("/h")
    }
}

/// `demo-app`'s settings with these members after the required ones.
fn log_config(members: &str) -> ShellConfig {
    let json =
        format!(r#"{{"app_name":"Demo App","app_slug":"demo-app","backend":"native-r"{members}}}"#);
    let dir = config_dir(&json);
    load_config(dir.path()).unwrap_or_else(|err| panic!("{json}: {err}"))
}

/// The default log folder of `demo-app` under [`home`].
fn demo_logs() -> PathBuf {
    home()
        .join(".shinytauri")
        .join("apps")
        .join("demo-app")
        .join("logs")
}

#[test]
fn missing_log_settings_take_the_defaults() {
    assert_eq!(default_log_dir(&home(), "demo-app"), demo_logs());
    let (settings, warnings) = log_settings(&log_config(""), &home());
    assert_eq!(
        settings,
        LogSettings {
            level: Level::Info,
            dir: demo_logs(),
            keep_days: 30,
        }
    );
    assert_eq!(
        warnings,
        [
            "Ignored the log setting log_level: it is missing",
            "Ignored the log setting log_dir: it is missing",
        ]
    );
}

/// A mistyped member takes its default, and the rest of the file
/// still reads.
#[test]
fn mistyped_log_settings_take_the_defaults() {
    let cfg = log_config(r#","server_port":4000,"log_level":3,"log_dir":{}"#);
    assert_eq!(cfg.server_port, 4000);
    let (settings, warnings) = log_settings(&cfg, &home());
    assert_eq!(settings.level, Level::Info);
    assert_eq!(settings.dir, demo_logs());
    assert_eq!(
        warnings,
        [
            "Ignored the log setting log_level: it is not text",
            "Ignored the log setting log_dir: it is not text",
        ]
    );
}

/// Upstream's names, matched exactly; any other text is `info` with no
/// line.
#[test]
fn levels_read_as_upstream() {
    let level = |name: &str| {
        let members = format!(r#","log_level":"{name}","log_dir":"""#);
        let (settings, warnings) = log_settings(&log_config(&members), &home());
        assert!(warnings.is_empty(), "{name}: {warnings:?}");
        assert_eq!(settings.dir, demo_logs(), "{name}");
        settings.level
    };
    assert_eq!(level("debug"), Level::Debug);
    assert_eq!(level("info"), Level::Info);
    assert_eq!(level("warn"), Level::Warn);
    assert_eq!(level("error"), Level::Error);
    assert_eq!(level("verbose"), Level::Info);
    assert_eq!(level("INFO"), Level::Info);
}

/// The log folder `log_dir` gives, and the warnings.
fn log_dir(raw: &str) -> (PathBuf, Vec<String>) {
    let members = format!(r#","log_level":"info","log_dir":{}"#, Value::from(raw));
    let (settings, warnings) = log_settings(&log_config(&members), &home());
    (settings.dir, warnings)
}

#[test]
fn a_leading_tilde_is_the_home() {
    assert_eq!(log_dir("~/logs"), (home().join("logs"), Vec::new()));
    #[cfg(windows)]
    assert_eq!(log_dir(r"~\logs"), (home().join("logs"), Vec::new()));
    let full = home().join("var").join("log");
    let full_text = full.display().to_string();
    assert_eq!(log_dir(&full_text), (full, Vec::new()));
}

#[test]
fn a_relative_log_folder_takes_the_default() {
    for raw in ["logs", "/a/../b"] {
        assert_eq!(
            log_dir(raw),
            (
                demo_logs(),
                vec![format!(
                    "The log folder {raw} is not a full path; using {}",
                    demo_logs().display()
                )]
            ),
            "{raw}"
        );
    }
}

/// How many days of logs `log_dir` and `log_keep_days` give, and the
/// warnings.
fn keep_days(log_dir: &str, keep: &str) -> (u64, Vec<String>) {
    let members = format!(r#","log_level":"info","log_dir":"{log_dir}"{keep}"#);
    let (settings, warnings) = log_settings(&log_config(&members), &home());
    (settings.keep_days, warnings)
}

/// Unset, only the app's own folder is cleared. Set, the named folder too.
#[test]
fn logs_are_kept_as_long_as_the_setting_says() {
    for unset in ["", r#","log_keep_days":null"#] {
        assert_eq!(keep_days("", unset), (30, Vec::new()), "{unset}");
        assert_eq!(keep_days("~/logs", unset), (0, Vec::new()), "{unset}");
    }
    for dir in ["", "~/logs"] {
        assert_eq!(keep_days(dir, r#","log_keep_days":7"#), (7, Vec::new()));
        assert_eq!(keep_days(dir, r#","log_keep_days":0"#), (0, Vec::new()));
    }
    for bad in ["-1", "1.5", r#""7""#, "true"] {
        let (days, warnings) = keep_days("", &format!(r#","log_keep_days":{bad}"#));
        assert_eq!(days, 0, "{bad}");
        assert_eq!(
            warnings,
            ["Ignored the log setting log_keep_days: it is not a whole number"],
            "{bad}"
        );
    }
}

/// The shell settings of a file with these members, and the warnings.
fn shell(members: &str) -> (ShellSettings, Vec<String>) {
    shell_settings(&log_config(members))
}

/// An app built by an earlier version has none of the sections.
/// Upstream's defaults stand, with no line in its log.
#[test]
fn missing_sections_take_upstreams_defaults() {
    for members in [
        "",
        r#","menu":null,"tray":null,"about":null,"updates":null"#,
    ] {
        let (settings, warnings) = shell(members);
        assert_eq!(
            settings.menu,
            MenuSettings {
                enabled: true,
                template: Template::Default,
                show_dev_tools: false,
                help_url: None,
            },
            "{members}"
        );
        assert_eq!(
            settings.tray,
            TraySettings {
                enabled: false,
                minimize_to_tray: true,
                close_to_tray: false,
                tooltip: None,
                icon: None,
            },
            "{members}"
        );
        assert_eq!(
            settings.about,
            AboutSettings {
                description: None,
                author: None,
                email: None,
                homepage: None,
                copyright: None,
            },
            "{members}"
        );
        assert_eq!(settings.updates, None, "{members}");
        assert_eq!(settings, ShellSettings::default(), "{members}");
        assert!(warnings.is_empty(), "{members}: {warnings:?}");
    }
    // A section without members, as R writes an empty list, or with some.
    assert_eq!(shell(r#","menu":{},"tray":[]"#), shell(""));
    let (settings, warnings) = shell(r#","tray":{"enabled":true}"#);
    assert!(settings.tray.enabled && settings.tray.minimize_to_tray);
    assert!(warnings.is_empty(), "{warnings:?}");
}

/// A section that does not parse takes its defaults, and the
/// other sections and the rest of the file still read.
#[test]
fn a_mistyped_section_takes_defaults_with_a_warning() {
    let cfg = log_config(r#","server_port":4000,"tray":3,"menu":{"enabled":false}"#);
    assert_eq!(cfg.server_port, 4000);
    let (settings, warnings) = shell_settings(&cfg);
    assert_eq!(settings.tray, TraySettings::default());
    assert!(!settings.menu.enabled);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].starts_with("Ignored the tray settings: "),
        "{warnings:?}"
    );

    // One mistyped member gives up its whole section.
    let (settings, warnings) = shell(
        r#","menu":{"enabled":false,"template":4},"tray":{"enabled":"yes\nno"},"about":{"author":[]},"updates":{"auto_install":1}"#,
    );
    assert_eq!(settings, ShellSettings::default());
    assert_eq!(warnings.len(), 4, "{warnings:?}");
    for (warning, section) in warnings.iter().zip(["menu", "tray", "about", "updates"]) {
        let start = format!("Ignored the {section} settings: ");
        assert!(
            warning.starts_with(&start) && warning.len() > start.len(),
            "{warning}"
        );
        assert!(!warning.contains('\n'), "{warning}");
    }
}

/// As upstream, which tests for `minimal` only; the section's other
/// members still count.
#[test]
fn an_unknown_template_is_default() {
    for name in ["fancy", "Minimal", ""] {
        let members = format!(r#","menu":{{"template":"{name}","show_dev_tools":true}}"#);
        let (settings, warnings) = shell(&members);
        assert_eq!(settings.menu.template, Template::Default, "{name}");
        assert!(settings.menu.show_dev_tools, "{name}");
        assert!(warnings.is_empty(), "{name}: {warnings:?}");
    }
}

/// Every member away from its default, and text with quotes, a
/// backslash and letters outside ASCII as it was written.
#[test]
fn a_full_file_reads_every_member() {
    let (settings, warnings) = shell(
        r#",
  "menu": {
    "enabled": false,
    "template": "minimal",
    "show_dev_tools": true,
    "help_url": "https://example.org/help?a=1&b=2"
  },
  "tray": {
    "enabled": true,
    "minimize_to_tray": false,
    "close_to_tray": true,
    "tooltip": "Zo\u00eb's \"app\" C:\\x",
    "icon": "tray.png"
  },
  "about": {
    "description": "Shows \"x\" \\ y",
    "author": "Zo\u00eb O'Neil",
    "email": "zoe@example.org",
    "homepage": "https://example.org/",
    "copyright": "\u00a9 2026 Zo\u00eb"
  },
  "updates": {
    "check_on_startup": false,
    "auto_download": true,
    "auto_install": true
  }"#,
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    let text = |text: &str| Some(text.to_owned());
    assert_eq!(
        settings,
        ShellSettings {
            menu: MenuSettings {
                enabled: false,
                template: Template::Minimal,
                show_dev_tools: true,
                help_url: text("https://example.org/help?a=1&b=2"),
            },
            tray: TraySettings {
                enabled: true,
                minimize_to_tray: false,
                close_to_tray: true,
                tooltip: text("Zo\u{eb}'s \"app\" C:\\x"),
                icon: text("tray.png"),
            },
            about: AboutSettings {
                description: text("Shows \"x\" \\ y"),
                author: text("Zo\u{eb} O'Neil"),
                email: text("zoe@example.org"),
                homepage: text("https://example.org/"),
                copyright: text("\u{a9} 2026 Zo\u{eb}"),
            },
            updates: Some(UpdateSettings {
                check_on_startup: false,
                auto_download: true,
                auto_install: true,
            }),
        }
    );
}

/// The section itself turns updates on, whatever it leaves out.
#[test]
fn an_updates_section_turns_updates_on() {
    for members in [r#","updates":{}"#, r#","updates":[]"#] {
        let (settings, warnings) = shell(members);
        assert_eq!(
            settings.updates,
            Some(UpdateSettings {
                check_on_startup: true,
                auto_download: false,
                auto_install: false,
            }),
            "{members}"
        );
        assert!(warnings.is_empty(), "{members}: {warnings:?}");
    }
    let (settings, _) = shell(r#","updates":{"auto_download":true}"#);
    let updates = settings.updates.expect("updates are on");
    assert!(updates.check_on_startup && updates.auto_download && !updates.auto_install);
}

/// The start-up line names the backend as the file does.
#[test]
fn backends_are_named_as_the_file_names_them() {
    for kind in [
        BackendKind::NativeR,
        BackendKind::NativePy,
        BackendKind::Shinylive,
        BackendKind::Container,
    ] {
        let read: BackendKind = serde_json::from_value(Value::from(kind.as_str())).unwrap();
        assert_eq!(read, kind);
    }
    assert_eq!(BackendKind::NativeR.as_str(), "native-r");
}
