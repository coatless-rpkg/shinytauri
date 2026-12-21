use super::*;
use crate::apps_manifest::parse_apps_manifest;
use crate::backend::Discoveries;
use crate::prompt::{LifecycleAction, Presets};
use crate::status::StatusLog;
use crate::suite::SuiteParts;
use serde_json::json;
use std::sync::mpsc;

/// Workers of macOS 15 (kernel 24) and 26 (kernel 25) have the room.
#[cfg(target_os = "macos")]
#[test]
fn r_runs_on_the_page_from_macos_27_on() {
    for release in ["24.6.0", "25.0.0", "25.6.1", "", "x"] {
        assert!(!needs_r_on_page(release), "{release}");
    }
    for release in ["27.0.0", "27.2.0", "28.0.0", "100.1"] {
        assert!(needs_r_on_page(release), "{release}");
    }
    let major = kernel_release().split('.').next().map(str::parse::<u32>);
    assert!(matches!(major, Some(Ok(20..))), "{}", kernel_release());
}

/// How long a test waits for the launcher's thread.
const WAIT: Duration = Duration::from_secs(10);

/// A log function that sends each line it gets to `tx`.
fn log_to(tx: mpsc::Sender<(Level, String)>) -> impl FnOnce(Level, &str) + Send + 'static {
    move |level, line: &str| tx.send((level, line.to_string())).unwrap()
}

#[test]
fn a_failed_browser_launch_is_logged_as_a_warning() {
    let (tx, rx) = mpsc::channel();
    open_off_thread(
        "https://example.org/".to_string(),
        |target| Err(io::Error::other(format!("no handler for {target}"))),
        log_to(tx),
    );
    assert_eq!(
        rx.recv_timeout(WAIT).unwrap(),
        (
            Level::Warn,
            "Could not open https://example.org/: no handler for https://example.org/".to_string()
        )
    );
}

/// The line cuts a long address; the opener gets it whole.
#[test]
fn a_failed_launch_cuts_a_long_address() {
    let long = format!("https://example.org/{}", "a".repeat(300));
    let (tx, rx) = mpsc::channel();
    open_off_thread(
        long.clone(),
        |target| Err(io::Error::other(format!("{} characters", target.len()))),
        log_to(tx),
    );
    assert_eq!(
        rx.recv_timeout(WAIT).unwrap(),
        (
            Level::Warn,
            format!("Could not open {}: 320 characters", shorten_for_log(&long))
        )
    );
}

/// `SHINYTAURI_NO_OPEN` prints the folder instead of opening it.
#[test]
fn open_path_prints_under_no_open() {
    debug::set_quiet_stderr(true);
    let watch = debug::watch_log();
    let folder = Path::new("open-path-test").join("logs");
    open_path(&folder, true);
    let line = format!("DEBUG Would open the folder: {}", folder.display());
    let lines = watch.lines();
    assert!(lines.contains(&line), "{lines:#?}");
}

/// A folder that does not open leaves the opener's WARN.
#[test]
fn open_path_warns_of_a_folder_that_does_not_open() {
    let folder = Path::new("open-path-test").join("gone");
    let (tx, rx) = mpsc::channel();
    open_off_thread(
        folder.clone(),
        |target| Err(io::Error::other(format!("no folder {}", target.display()))),
        log_to(tx),
    );
    let shown = folder.display();
    assert_eq!(
        rx.recv_timeout(WAIT).unwrap(),
        (
            Level::Warn,
            format!("Could not open {shown}: no folder {shown}")
        )
    );
}

/// A new window is never opened. One for the app's own
/// address, or one that is neither the app's nor outside, is refused
/// with upstream's WARN, its address cut.
#[test]
fn new_window_refusals_are_warned() {
    debug::set_quiet_stderr(true);
    let watch = debug::watch_log();
    let nav = Mutex::new(NavPolicy::new(
        vec![shell_page_url(LIFECYCLE_PAGE, false)],
        true,
    ));
    lock(&nav).set_app_origin(Some("http://127.0.0.1:3838".to_string()));
    let long = format!("tel:{}", "1".repeat(300));
    for target in ["http://127.0.0.1:3838/x", "tel:1", &long] {
        let response = handle_new_window::<tauri::Wry>(&nav, true, &Url::parse(target).unwrap());
        assert!(matches!(response, NewWindowResponse::Deny), "{target}");
    }
    let lines = watch.lines();
    for target in ["http://127.0.0.1:3838/x", "tel:1", &shorten_for_log(&long)] {
        let line = format!("WARN Blocked a new window for {target}");
        assert!(lines.contains(&line), "{line} in {lines:#?}");
    }
}

#[test]
fn the_caller_does_not_wait_for_the_launcher() {
    let (release, released) = mpsc::channel::<()>();
    let (tx, rx) = mpsc::channel();
    open_off_thread(
        "https://example.org/".to_string(),
        move |_| {
            released
                .recv_timeout(WAIT)
                .map_err(|_| io::Error::other("the caller waited for the launcher"))
        },
        log_to(tx),
    );
    // A caller that waited would get here only after the launcher gave
    // up, and this send would then fail.
    release.send(()).unwrap();
    // A launch that works logs nothing: the thread ends and drops the log
    // function unused.
    assert_eq!(
        rx.recv_timeout(WAIT),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
}

/// The wrapper's environment in an AppImage mounted at
/// `/tmp/.mount_abc`, whose `AppRun` put its folders in front of `PATH`
/// and `LD_LIBRARY_PATH` and set `PYTHONHOME`.
fn appimage_env(name: &str) -> Option<OsString> {
    match name {
        "APPDIR" => Some("/tmp/.mount_abc"),
        "PATH" => Some("/tmp/.mount_abc/usr/bin/:/usr/local/bin:/usr/bin"),
        "LD_LIBRARY_PATH" => Some("/tmp/.mount_abc/usr/lib/:/opt/mine:"),
        "PYTHONHOME" => Some("/tmp/.mount_abc/usr/"),
        "HOME" => Some("/home/u"),
        _ => None,
    }
    .map(OsString::from)
}

/// The changes `command` makes to the inherited environment, by name.
fn env_changes(command: &Command) -> Vec<(String, Option<String>)> {
    let text = |s: &std::ffi::OsStr| s.to_string_lossy().into_owned();
    let mut changes: Vec<_> = command
        .get_envs()
        .map(|(name, value)| (text(name), value.map(text)))
        .collect();
    changes.sort();
    changes
}

/// On Linux, each launcher that opens a link in the browser, and so the
/// browser it starts, gets the user's own search paths and no `PYTHONHOME`
/// under APPDIR. On macOS and Windows, and on Linux outside an AppImage,
/// the launchers start as `open` builds them. They are `open`'s, in its
/// order, with its arguments.
#[test]
fn the_browser_launchers_get_the_users_environment_on_linux_only() {
    let target = "https://example.org/";
    let opens = open::commands(target);
    assert!(!opens.is_empty());
    let scrub = [
        ("LD_LIBRARY_PATH".to_string(), Some("/opt/mine".to_string())),
        (
            "PATH".to_string(),
            Some("/usr/local/bin:/usr/bin".to_string()),
        ),
        ("PYTHONHOME".to_string(), None),
    ];
    let outside_an_image = |name: &str| appimage_env(name).filter(|_| name != "APPDIR");
    for os in [Os::Windows, Os::Mac, Os::Linux] {
        let launchers = launchers_on(os, target, appimage_env);
        assert_eq!(launchers.len(), opens.len(), "{os:?}");
        for (launcher, opener) in launchers.iter().zip(&opens) {
            assert_eq!(launcher.get_program(), opener.get_program(), "{os:?}");
            assert!(launcher.get_args().eq(opener.get_args()), "{os:?}");
            let mut expected = env_changes(opener);
            if os == Os::Linux {
                expected.extend(scrub.clone());
                expected.sort();
            }
            assert_eq!(env_changes(launcher), expected, "{os:?}: {launcher:?}");
        }
        for (launcher, opener) in launchers_on(os, target, outside_an_image)
            .iter()
            .zip(&opens)
        {
            assert_eq!(env_changes(launcher), env_changes(opener), "{os:?}");
        }
    }
}

/// An exit with `code`. A Unix wait status holds the code in its
/// second byte.
fn exit(code: i32) -> ExitStatus {
    #[cfg(unix)]
    use std::os::unix::process::ExitStatusExt;
    #[cfg(windows)]
    use std::os::windows::process::ExitStatusExt;
    #[cfg(unix)]
    let raw = code << 8;
    #[cfg(windows)]
    let raw = code as u32;
    ExitStatus::from_raw(raw)
}

/// Runs launchers named as in `outcomes`, each with its outcome: an exit
/// code, or `None` for a launcher that is not installed. Gives the
/// result and the launchers that ran, in order.
fn run_launchers(outcomes: &[(&str, Option<i32>)]) -> (io::Result<()>, Vec<String>) {
    let launchers = outcomes.iter().map(|(name, _)| Command::new(name));
    let mut ran = Vec::new();
    let result = first_launcher_that_works(launchers.collect(), |launcher| {
        let name = launcher.get_program().to_string_lossy().into_owned();
        let outcome = outcomes.iter().find(|(n, _)| *n == name).unwrap().1;
        ran.push(name.clone());
        match outcome {
            Some(code) => Ok(exit(code)),
            None => Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("no {name}"),
            )),
        }
    });
    (result, ran)
}

/// The launchers run in turn until one exits with success, as
/// `open::that` runs them on Linux (open 5.4.5 `try_launchers`). When
/// none works, the error is the first failed exit, else the last
/// launcher that could not start.
#[test]
fn launchers_run_in_turn_until_one_works() {
    let (result, ran) = run_launchers(&[
        ("xdg-open", Some(4)),
        ("gio", None),
        ("gnome-open", Some(0)),
        ("kde-open6", Some(0)),
    ]);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(ran, ["xdg-open", "gio", "gnome-open"]);

    let (result, ran) = run_launchers(&[
        ("xdg-open", None),
        ("gio", Some(2)),
        ("gnome-open", Some(1)),
        ("kde-open", None),
    ]);
    assert_eq!(
        result.unwrap_err().to_string(),
        format!("gio failed with {}", exit(2))
    );
    assert_eq!(ran, ["xdg-open", "gio", "gnome-open", "kde-open"]);

    let (result, ran) = run_launchers(&[("xdg-open", None), ("gio", None)]);
    let err = result.unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::NotFound);
    assert_eq!(err.to_string(), "no gio");
    assert_eq!(ran, ["xdg-open", "gio"]);

    let (result, ran) = run_launchers(&[]);
    assert_eq!(
        result.unwrap_err().to_string(),
        "no launcher to open it with"
    );
    assert!(ran.is_empty());
}

#[test]
fn the_link_script_is_an_iife_without_tauri_calls() {
    let code = OUTSIDE_LINKS_JS
        .lines()
        .skip_while(|l| l.trim().is_empty() || l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(code.starts_with("(function () {"));
    assert!(code.trim_end().ends_with("})();"));
    assert!(!OUTSIDE_LINKS_JS.contains("__TAURI"));
}

#[test]
fn pinned_values() {
    assert_eq!(MAIN_LABEL, "main");
    assert_eq!(LIFECYCLE_PAGE, "lifecycle.html");
    assert_eq!(LAUNCHER_PAGE, "launcher.html");
    assert_eq!(SHOW_AFTER, Duration::from_secs(5));
}

/// A key pressed in a focused page on Windows, by its virtual-key code,
/// gives the accelerator as the menu spells it.
#[test]
fn page_keys_name_the_menus_accelerators() {
    let ctrl = |key| page_accel(key, true, false, false, false);
    let ctrl_shift = |key| page_accel(key, true, true, false, false);
    assert_eq!(ctrl(0x52), Some("CmdOrCtrl+R"));
    assert_eq!(ctrl_shift(0x52), Some("Shift+CmdOrCtrl+R"));
    assert_eq!(ctrl(0x30), Some("CmdOrCtrl+0"));
    assert_eq!(ctrl(0xBB), Some("CmdOrCtrl+="));
    assert_eq!(ctrl(0xBD), Some("CmdOrCtrl+-"));
    assert_eq!(page_accel(0x7A, false, false, false, false), Some("F11"));
    assert_eq!(ctrl(0x4D), Some("CmdOrCtrl+M"));
    assert_eq!(ctrl(0x57), Some("Ctrl+W"));
    assert_eq!(ctrl_shift(0x49), Some("Ctrl+Shift+I"));
    assert_eq!(ctrl(0x4C), Some("CmdOrCtrl+L"));

    for key in [
        0x52, 0x30, 0xBB, 0xBD, 0x7A, 0x4D, 0x57, 0x49, 0x4C, 0x74, 0x50,
    ] {
        for shift in [false, true] {
            // A key held down, and Alt, which is also how AltGr comes.
            for with_ctrl in [false, true] {
                assert_eq!(page_accel(key, with_ctrl, shift, false, true), None);
                assert_eq!(page_accel(key, with_ctrl, shift, true, false), None);
            }
            if key != 0x7A {
                assert_eq!(
                    page_accel(key, false, shift, false, false),
                    None,
                    "{key:#x}"
                );
            }
        }
    }
    // Keys of WebView2's own that no menu has: F5, Ctrl+P.
    assert_eq!(page_accel(0x74, false, false, false, false), None);
    assert_eq!(ctrl(0x50), None);
    // A menu key with one modifier more or less is another key.
    assert_eq!(ctrl_shift(0x4C), None);
    assert_eq!(ctrl(0x49), None);
    assert_eq!(ctrl(0x7A), None);
}

/// The page a finished load shows, as the suite
/// controller takes it. `about:blank` and outside URLs are none of the
/// three.
#[test]
fn page_kind_names_the_three_pages() {
    let url = |s: &str| Url::parse(s).unwrap();
    for windows in [false, true] {
        let mut nav = NavPolicy::new(crate::app::shell_urls(true, windows), !windows);
        nav.set_app_origin(Some("http://127.0.0.1:3838".to_string()));
        let kind = |u: &Url| page_kind(&nav, u, windows);
        assert_eq!(
            kind(&shell_page_url(LAUNCHER_PAGE, windows)),
            Some(Page::Launcher)
        );
        assert_eq!(
            kind(&shell_page_url(LIFECYCLE_PAGE, windows)),
            Some(Page::Shell)
        );
        assert_eq!(
            kind(&with_app(
                &shell_page_url(LIFECYCLE_PAGE, windows),
                "native"
            )),
            Some(Page::Shell)
        );
        assert_eq!(kind(&url("http://127.0.0.1:3838/a/")), Some(Page::App));
        for other in [
            "about:blank",
            "https://example.org/",
            "http://127.0.0.1:4000/",
        ] {
            assert_eq!(kind(&url(other)), None, "{other} with windows {windows}");
        }

        nav.set_app_origin(None);
        assert_eq!(
            page_kind(&nav, &url("http://127.0.0.1:3838/"), windows),
            None
        );
    }
}

/// A finish counts only when a started load waits for it. The event
/// orders come from a green run 47683744363 on windows-latest, where
/// WebView2 reports a navigation that ended before it committed as a
/// finish with no start before it.
#[test]
fn each_started_load_finishes_once() {
    enum Event {
        Started,
        Finished,
    }
    use Event::{Finished, Started};
    let replay = |events: &[Event]| -> Vec<bool> {
        let loads = PageLoads::default();
        events
            .iter()
            .filter_map(|event| match event {
                Started => {
                    loads.started();
                    None
                }
                Finished => Some(loads.finished()),
            })
            .collect()
    };
    // win-ipc-probe-system-run.log: the canceled lifecycle page as
    // about:blank, the app, then the app again after an outside link
    // and after the blocked lifecycle page.
    assert_eq!(
        replay(&[Finished, Started, Finished, Finished, Finished]),
        [false, true, false, false]
    );
    // win-demo-single-shinylive-run-1.log: the app's navigation ends the
    // started lifecycle page, which never finishes.
    assert_eq!(replay(&[Started, Started, Finished]), [true]);
    // win-demo-single-shinylive-run-2.log: the lifecycle page, the app,
    // and the app once more.
    assert_eq!(
        replay(&[Started, Finished, Started, Finished, Started, Finished]),
        [true, true, true]
    );
}

/// On Windows, the first shinylive pick shows the lifecycle page and loads
/// the app at once. When the app's navigation cancels the lifecycle page
/// before it commits, WebView2 reports a finish that names the launcher,
/// the page still shown, with no start before it. That finish is not the
/// launcher's, so the second preset `select_app` keeps waiting for the
/// launcher.
#[tokio::test]
async fn a_finish_with_no_start_takes_no_preset() {
    for windows in [false, true] {
        let resources = tempfile::tempdir().expect("a temporary folder");
        let nav = Arc::new(Mutex::new(NavPolicy::new(
            crate::app::shell_urls(true, windows),
            !windows,
        )));
        let presets = Presets::new(vec![select_app("a"), select_app("a")]);
        let lines = Arc::new(Mutex::new(Vec::new()));
        let suite = suite_in(resources.path(), &nav, &presets, &lines);
        let loads = PageLoads::default();
        let finish = |url: &Url| finish_for_suite(&suite, &loads, &nav, url, windows);
        let launcher = shell_page_url(LAUNCHER_PAGE, windows);

        loads.started();
        finish(&launcher);
        assert_eq!(suite.current().as_deref(), Some("a"));
        assert_eq!(presets.len(), 1);

        // The lifecycle page the app's navigation canceled.
        finish(&launcher);
        assert_eq!(presets.len(), 1, "with windows {windows}");

        // The app's own load, once the controller has set its origin.
        lock(&nav).set_app_origin(Some("http://127.0.0.1:3838".to_string()));
        loads.started();
        finish(&Url::parse("http://127.0.0.1:3838/a/").unwrap());
        assert_eq!(presets.len(), 1);
        assert_eq!(
            lines.lock().unwrap().as_slice(),
            [r#"INFO answer {"type":"select_app","appId":"a"} for launcher"#]
        );
    }
}

fn select_app(id: &str) -> LifecycleAction {
    LifecycleAction::SelectApp {
        app_id: Some(id.to_string()),
    }
}

/// A suite of one shinylive app, `a`, in `resources`, that drives `nav`,
/// takes `presets` and writes its lines to `lines`. Its work runs only
/// when the test awaits, which these tests never do.
fn suite_in(
    resources: &std::path::Path,
    nav: &Arc<Mutex<NavPolicy>>,
    presets: &Presets,
    lines: &Arc<Mutex<Vec<String>>>,
) -> Arc<Suite> {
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
        nav: Arc::clone(nav),
        presets: presets.clone(),
        discoveries: Discoveries::system(),
        runtime: tokio::runtime::Handle::current(),
        lines: Some(Arc::clone(lines)),
        instance: None,
    })
}

#[test]
fn the_blocked_line_names_the_url() {
    assert_eq!(
        blocked_line("http://127.0.0.1:3838/", "no app is open"),
        "Blocked http://127.0.0.1:3838/: no app is open"
    );
    let long = format!("http://127.0.0.1:3838/{}", "y".repeat(300));
    assert_eq!(
        blocked_line(&long, "no app is open"),
        format!("Blocked {}: no app is open", shorten_for_log(&long))
    );
    assert_eq!(
        blocked_line("not an address", "not a web or mail address"),
        "Blocked not an address: not a web or mail address"
    );
}

/// A refused navigation is upstream's WARN, its address cut.
#[test]
fn a_refused_navigation_is_warned_with_its_address_cut() {
    debug::set_quiet_stderr(true);
    let watch = debug::watch_log();
    let nav = Mutex::new(NavPolicy::new(
        vec![shell_page_url(LIFECYCLE_PAGE, false)],
        true,
    ));
    let long = format!("data:text/html,{}", "x".repeat(5000));
    assert!(!allow_navigation(
        &nav,
        true,
        None,
        &Url::parse(&long).unwrap()
    ));
    let line = format!("WARN Blocked navigation to {}", shorten_for_log(&long));
    assert!(line.ends_with("... (cut from 5015 characters)"));
    let lines = watch.lines();
    assert!(lines.contains(&line), "{lines:#?}");
}

#[test]
fn the_app_loads_from_the_loopback_root() {
    assert_eq!(app_url(3838).as_str(), "http://127.0.0.1:3838/");
}

#[test]
fn navigations_load_only_what_the_policy_allows() {
    let url = |s: &str| Url::parse(s).unwrap();
    let shell = shell_page_url(LIFECYCLE_PAGE, false);
    for reports_frames in [false, true] {
        let nav = Mutex::new(NavPolicy::new(vec![shell.clone()], reports_frames));
        lock(&nav).set_app_origin(Some("http://127.0.0.1:3838".to_string()));
        let allow = |u: &Url| allow_navigation(&nav, true, None, u);
        assert!(allow(&url("http://127.0.0.1:3838/x")));
        assert!(!allow(&url("file:///etc/passwd")));
        assert!(!allow(&url("mailto:a@b.example")));
        assert!(!allow(&shell));
        lock(&nav).permit_shell(shell.clone());
        assert!(allow(&shell));
        assert_eq!(allow(&url("https://example.org/")), reports_frames);
        lock(&nav).set_app_origin(None);
        assert!(!allow(&url("http://127.0.0.1:3838/x")));
    }
}
