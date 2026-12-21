use super::*;

use std::collections::HashSet;

use crate::shell::{LIFECYCLE_PAGE, page_accel};
use crate::urls::shell_page_url;

/// The default menus of an app named `Demo`, with no help address.
fn demo(os: Os) -> MenuInput {
    MenuInput {
        os,
        name: "Demo".to_owned(),
        menu: MenuSettings::default(),
        suite: false,
        devtools_built: false,
        updates: false,
        refused: false,
    }
}

/// [`demo`] with the minimal template.
fn minimal(os: Os) -> MenuInput {
    let mut input = demo(os);
    input.menu.template = Template::Minimal;
    input
}

/// [`demo`] with `menu.enabled: false`.
fn disabled(os: Os) -> MenuInput {
    let mut input = demo(os);
    input.menu.enabled = false;
    input
}

/// `input` in a suite.
fn in_suite(mut input: MenuInput) -> MenuInput {
    input.suite = true;
    input
}

/// The menu `input` gets.
fn menu(input: &MenuInput) -> Vec<Entry> {
    spec(input).expect("a menu")
}

/// The menu titles, in order.
fn titles(entries: &[Entry]) -> Vec<&str> {
    entries
        .iter()
        .map(|entry| match entry {
            Entry::Submenu { text, .. } => text.as_str(),
            other => panic!("{other:?} is no menu"),
        })
        .collect()
}

/// The items of the menu `title`.
fn items<'a>(entries: &'a [Entry], title: &str) -> &'a [Entry] {
    entries
        .iter()
        .find_map(|entry| match entry {
            Entry::Submenu { text, items } if text == title => Some(items.as_slice()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no {title} menu in {entries:#?}"))
}

/// The labels of `entries` in an app named `Demo`, `-` for a separator.
fn labels(entries: &[Entry]) -> Vec<String> {
    entries
        .iter()
        .map(|entry| match entry {
            Entry::Submenu { text, .. } | Entry::Item { text, .. } => text.clone(),
            Entry::Predefined(predef) => predef.label("Demo"),
            Entry::Separator => "-".to_owned(),
        })
        .collect()
}

/// Every item of the wrapper's own in `entries`: its id, text and key.
fn own_items(entries: &[Entry]) -> Vec<(&'static str, &str, Option<&'static str>)> {
    entries
        .iter()
        .flat_map(|entry| match entry {
            Entry::Submenu { items, .. } => own_items(items),
            Entry::Item { id, text, accel } => vec![(*id, text.as_str(), *accel)],
            Entry::Predefined(_) | Entry::Separator => Vec::new(),
        })
        .collect()
}

const ALL_OS: [Os; 3] = [Os::Mac, Os::Windows, Os::Linux];

/// The app menu has the app's name in its labels.
#[test]
fn the_default_macos_menu_is_upstreams() {
    use Entry::{Predefined, Separator};

    let menu = menu(&demo(Os::Mac));
    assert_eq!(
        titles(&menu),
        ["Demo", "File", "Edit", "View", "Window", "Help"]
    );
    let app = items(&menu, "Demo");
    assert_eq!(
        app,
        [
            Predefined(Predef::About),
            Separator,
            Predefined(Predef::Services),
            Separator,
            Predefined(Predef::Hide),
            Predefined(Predef::HideOthers),
            Predefined(Predef::ShowAll),
            Separator,
            Predefined(Predef::Quit),
        ]
    );
    assert_eq!(
        labels(app),
        [
            "About Demo",
            "-",
            "Services",
            "-",
            "Hide Demo",
            "Hide Others",
            "Show All",
            "-",
            "Quit Demo",
        ]
    );
    assert_eq!(items(&menu, "File"), [Predefined(Predef::CloseWindow)]);
    assert_eq!(labels(items(&menu, "File")), ["Close Window"]);
    let edit = [
        Predefined(Predef::Undo),
        Predefined(Predef::Redo),
        Separator,
        Predefined(Predef::Cut),
        Predefined(Predef::Copy),
        Predefined(Predef::Paste),
        Predefined(Predef::SelectAll),
    ];
    assert_eq!(items(&menu, "Edit"), edit);
    assert_eq!(
        labels(&edit),
        ["Undo", "Redo", "-", "Cut", "Copy", "Paste", "Select All"]
    );
    let view = items(&menu, "View");
    assert_eq!(
        labels(view),
        [
            "Reload",
            "Force Reload",
            "-",
            "Actual Size",
            "Zoom In",
            "Zoom Out",
            "-",
            "Toggle Full Screen",
        ]
    );
    assert_eq!(view.last(), Some(&Predefined(Predef::Fullscreen)));
    assert_eq!(
        own_items(view),
        [
            (ids::RELOAD, "Reload", Some("CmdOrCtrl+R")),
            (ids::FORCE_RELOAD, "Force Reload", Some("Shift+CmdOrCtrl+R")),
            (ids::RESET_ZOOM, "Actual Size", Some("CmdOrCtrl+0")),
            (ids::ZOOM_IN, "Zoom In", Some("CmdOrCtrl+=")),
            (ids::ZOOM_OUT, "Zoom Out", Some("CmdOrCtrl+-")),
        ]
    );
    let window = items(&menu, "Window");
    assert_eq!(
        window,
        [
            Predefined(Predef::Minimize),
            Predefined(Predef::Maximize),
            Separator,
            Predefined(Predef::BringAllToFront),
        ]
    );
    assert_eq!(
        labels(window),
        ["Minimize", "Zoom", "-", "Bring All to Front"]
    );
}

#[test]
fn the_minimal_menu_has_no_view_or_window() {
    use Entry::{Predefined, Separator};

    let mac = menu(&minimal(Os::Mac));
    assert_eq!(titles(&mac), ["Demo", "File", "Edit", "Help"]);
    assert_eq!(
        items(&mac, "Demo"),
        [
            Predefined(Predef::About),
            Separator,
            Predefined(Predef::Quit)
        ]
    );
    for os in ALL_OS {
        let menu = menu(&minimal(os));
        assert_eq!(
            labels(items(&menu, "Edit")),
            ["Cut", "Copy", "Paste", "Select All"],
            "{os:?}"
        );
    }
    for os in [Os::Windows, Os::Linux] {
        assert_eq!(titles(&menu(&minimal(os))), ["File", "Edit", "Help"]);
    }
}

#[test]
fn apps_sits_before_help_in_a_suite() {
    let full = menu(&in_suite(demo(Os::Mac)));
    assert_eq!(
        titles(&full),
        ["Demo", "File", "Edit", "View", "Window", "Apps", "Help"]
    );
    let small = menu(&in_suite(minimal(Os::Mac)));
    assert_eq!(titles(&small), ["Demo", "File", "Edit", "Apps", "Help"]);
    for os in ALL_OS {
        for input in [in_suite(demo(os)), in_suite(minimal(os))] {
            let menu = menu(&input);
            assert_eq!(
                own_items(items(&menu, "Apps")),
                [("back_to_launcher", "Back to Launcher", Some("CmdOrCtrl+L"))],
                "{os:?}"
            );
        }
    }
}

/// The Apps menu and its one item. `MenuItem::with_id` drops an
/// accelerator it cannot parse without an error, and tauri re-exports
/// no `Accelerator` to parse it with here, so the key is pinned as text;
/// a run on Windows checks that it works.
#[test]
fn the_menu_item_names_back_to_launcher() {
    assert_eq!(APPS_MENU_TEXT, "Apps");
    assert_eq!(ids::BACK_TO_LAUNCHER, "back_to_launcher");
    assert_eq!(BACK_ITEM_TEXT, "Back to Launcher");
    assert_eq!(BACK_ACCELERATOR, "CmdOrCtrl+L");
}

/// What muda has no native item for, or none that does the same.
#[test]
fn linux_and_windows_get_their_own_items() {
    let windows = menu(&demo(Os::Windows));
    let linux = menu(&demo(Os::Linux));
    for menu in [&windows, &linux] {
        assert_eq!(titles(menu), ["File", "Edit", "View", "Window", "Help"]);
        assert_eq!(
            own_items(items(menu, "View")).last(),
            Some(&(ids::TOGGLE_FULLSCREEN, "Toggle Full Screen", Some("F11")))
        );
        assert_eq!(
            labels(items(menu, "Window")),
            ["Minimize", "Zoom", "Close"],
            "{menu:#?}"
        );
    }
    assert_eq!(
        own_items(items(&windows, "File")),
        [(ids::QUIT, "Exit", None)]
    );
    assert_eq!(
        own_items(items(&linux, "File")),
        [(ids::QUIT, "Quit", Some("Ctrl+Q"))]
    );
    for menu in [&windows, &linux] {
        assert_eq!(
            own_items(items(menu, "Window")),
            [
                (ids::MINIMIZE, "Minimize", Some("CmdOrCtrl+M")),
                (ids::ZOOM, "Zoom", None),
                (ids::CLOSE, "Close", Some("Ctrl+W"))
            ]
        );
    }
}

/// DevTools comes after Force Reload, as in shinyelectron.
#[test]
fn devtools_needs_the_setting_and_the_feature() {
    for os in ALL_OS {
        for (setting, built) in [(false, false), (true, false), (false, true), (true, true)] {
            let with = |mut input: MenuInput| {
                input.menu.show_dev_tools = setting;
                input.devtools_built = built;
                menu(&input)
            };
            let full = with(demo(os));
            let found = own_items(&full)
                .into_iter()
                .find(|(id, ..)| *id == ids::TOGGLE_DEVTOOLS);
            let key = match os {
                Os::Mac => "Alt+Cmd+I",
                Os::Windows | Os::Linux => "Ctrl+Shift+I",
            };
            let wanted = (setting && built).then_some((
                "toggle_devtools",
                "Toggle Developer Tools",
                Some(key),
            ));
            assert_eq!(found, wanted, "{os:?} {setting} {built}");
            if wanted.is_some() {
                assert_eq!(
                    labels(&items(&full, "View")[..4]),
                    ["Reload", "Force Reload", "Toggle Developer Tools", "-"]
                );
            }
            let small = with(minimal(os));
            assert!(
                own_items(&small)
                    .iter()
                    .all(|(id, ..)| *id != ids::TOGGLE_DEVTOOLS),
                "{os:?} {setting} {built}"
            );
        }
    }
}

#[test]
fn help_is_documentation_view_logs_resource_usage_then_about() {
    for os in ALL_OS {
        for mut input in [demo(os), minimal(os)] {
            input.menu.help_url = Some("https://example.org/help".to_owned());
            let with = menu(&input);
            assert_eq!(
                labels(items(&with, "Help")),
                ["Documentation", "View Logs", "Resource Usage", "-", "About"]
            );
            assert_eq!(
                own_items(items(&with, "Help")),
                [
                    ("documentation", "Documentation", None),
                    ("view_logs", "View Logs", None),
                    ("resource-usage", "Resource Usage", None),
                    ("about", "About", None),
                ]
            );
            input.menu.help_url = None;
            let without = menu(&input);
            assert_eq!(
                labels(items(&without, "Help")),
                ["View Logs", "Resource Usage", "-", "About"]
            );
        }
    }
}

/// The item sits right above About, in both templates, and only while
/// updates are on.
#[test]
fn check_for_updates_is_above_about_only_with_updates_on() {
    for os in ALL_OS {
        for mut input in [demo(os), minimal(os)] {
            input.updates = true;
            let with = menu(&input);
            assert_eq!(
                labels(items(&with, "Help")),
                [
                    "View Logs",
                    "Resource Usage",
                    "-",
                    "Check for Updates...",
                    "About"
                ],
                "{os:?}"
            );
            assert!(own_items(&with).contains(&(
                "check_for_updates",
                "Check for Updates...",
                None
            )));
            input.updates = false;
            assert!(
                own_items(&menu(&input))
                    .iter()
                    .all(|(id, ..)| *id != ids::CHECK_FOR_UPDATES),
                "{os:?}"
            );
        }
    }
}

#[test]
fn menus_off_on_windows_and_linux_is_no_menu() {
    for os in [Os::Windows, Os::Linux] {
        assert_eq!(spec(&disabled(os)), None, "{os:?}");
        assert_eq!(menus_off(&disabled(os)), None, "{os:?}");
    }
}

/// Hiding, quitting, copying and pasting stay.
#[test]
fn menus_off_on_macos_is_the_app_menu_and_edit() {
    use Entry::{Predefined, Separator};

    let menu = menu(&disabled(Os::Mac));
    assert_eq!(titles(&menu), ["Demo", "Edit"]);
    assert_eq!(
        items(&menu, "Demo"),
        [
            Predefined(Predef::About),
            Separator,
            Predefined(Predef::Hide),
            Separator,
            Predefined(Predef::Quit),
        ]
    );
    assert_eq!(
        labels(items(&menu, "Edit")),
        ["Cut", "Copy", "Paste", "Select All"]
    );
    // What a menu that does not build falls back to.
    assert_eq!(menus_off(&demo(Os::Mac)), Some(menu));
}

/// A suite never loses its way back.
#[test]
fn a_suite_with_menus_off_keeps_apps() {
    for os in [Os::Windows, Os::Linux] {
        assert_eq!(titles(&menu(&in_suite(disabled(os)))), ["Apps"], "{os:?}");
    }
    let mac = menu(&in_suite(disabled(Os::Mac)));
    assert_eq!(titles(&mac), ["Demo", "Edit", "Apps"]);
    assert_eq!(
        own_items(&mac),
        [("back_to_launcher", "Back to Launcher", Some("CmdOrCtrl+L"))]
    );
}

/// A refused run has upstream's defaults, menus on, but no app to
/// give them to.
#[test]
fn a_refused_run_gets_the_menus_off_menu() {
    for os in ALL_OS {
        let mut input = demo(os);
        input.refused = true;
        assert!(input.menu.enabled);
        assert_eq!(spec(&input), spec(&disabled(os)), "{os:?}");
    }
}

/// Every menu event reaches every listener (WN section 2), so no two
/// items may share an id, the tray's included. muda reads `Plus` in an
/// accelerator as no key at all and drops it.
#[test]
fn every_id_is_distinct_and_no_key_says_plus() {
    let yes_or_no = [false, true];
    for os in ALL_OS {
        for enabled in yes_or_no {
            for template in [Template::Default, Template::Minimal] {
                for suite in yes_or_no {
                    for devtools in yes_or_no {
                        let mut input = demo(os);
                        input.suite = suite;
                        input.devtools_built = devtools;
                        input.updates = true;
                        input.menu = MenuSettings {
                            enabled,
                            template,
                            show_dev_tools: devtools,
                            help_url: Some("https://example.org".to_owned()),
                        };
                        let Some(menu) = spec(&input) else {
                            assert!(!enabled && !suite && os != Os::Mac, "{input:?}");
                            continue;
                        };
                        let mut seen =
                            HashSet::from([ids::TRAY_STATUS, ids::TRAY_SHOW, ids::TRAY_QUIT]);
                        assert_eq!(seen.len(), 3);
                        for (id, _, accel) in own_items(&menu) {
                            assert!(seen.insert(id), "two items named {id} in {input:?}");
                            assert!(
                                accel.is_none_or(|key| !key.to_lowercase().contains("plus")),
                                "{accel:?}"
                            );
                        }
                    }
                }
            }
        }
    }
}

/// Each failure leaves its ERROR, and the next menu is tried.
#[test]
fn a_failed_menu_falls_back_to_the_menus_off_menu_then_an_empty_one() {
    debug::set_quiet_stderr(true);
    let watch = debug::watch_log();
    assert_eq!(
        with_fallback(|| Ok::<_, &str>(1), || Ok(2), || Ok(3)),
        Ok(1)
    );
    assert_eq!(with_fallback(|| Err("x"), || Ok(2), || Ok(3)), Ok(2));
    assert_eq!(with_fallback(|| Err("y"), || Err("z"), || Ok(3)), Ok(3));
    assert_eq!(
        with_fallback(|| Err::<i32, _>("y"), || Err("z"), || Err("w")),
        Err("w")
    );
    let lines = watch.lines();
    for error in ["x", "y", "z"] {
        let line = format!("ERROR Could not build the menu: {error}");
        assert!(lines.contains(&line), "{line} in {lines:#?}");
    }
}

/// Muda takes a lone `&` for the mark of a menu key and
/// drops it. Everything else reaches the label as it is.
#[test]
fn an_ampersand_in_a_label_is_shown() {
    assert_eq!(as_written("About R&D & Co"), "About R&&D && Co");
    let text = r#"About "Zoë's" \ app_1"#;
    assert_eq!(as_written(text), text);
    assert_eq!(
        Predef::Quit.label(r#""Zoë's" \ app"#),
        r#"Quit "Zoë's" \ app"#
    );
}

/// Each of the menu's ids does its own thing, but for
/// Force Reload, which reloads. The tray's ids are the tray's.
#[test]
fn every_menu_id_has_its_action() {
    let actions = [
        ("back_to_launcher", MenuAction::Back),
        ("documentation", MenuAction::Documentation),
        ("view_logs", MenuAction::ViewLogs),
        ("resource-usage", MenuAction::ResourceUsage),
        ("check_for_updates", MenuAction::CheckForUpdates),
        ("about", MenuAction::About),
        ("reload", MenuAction::Reload),
        ("force_reload", MenuAction::Reload),
        ("toggle_devtools", MenuAction::ToggleDevtools),
        ("reset_zoom", MenuAction::ResetZoom),
        ("zoom_in", MenuAction::ZoomIn),
        ("zoom_out", MenuAction::ZoomOut),
        ("toggle_fullscreen", MenuAction::ToggleFullscreen),
        ("minimize", MenuAction::Minimize),
        ("zoom", MenuAction::Zoom),
        ("close", MenuAction::Close),
        ("quit", MenuAction::Quit),
    ];
    for (id, wanted) in actions {
        assert_eq!(action(id), Some(wanted), "{id}");
    }
    for id in ["", "other", "tray_status", "tray_show", "tray_quit"] {
        assert_eq!(action(id), None, "{id}");
    }
}

/// The menu item gives the action a page's
/// `back_to_launcher` button sends, which `Suite::act` takes. No other
/// id gives one.
#[test]
fn the_menu_item_and_the_command_reach_one_function() {
    let from_menu = action("back_to_launcher").and_then(MenuAction::lifecycle);
    let from_page = serde_json::from_str::<LifecycleAction>(r#"{"type":"back_to_launcher"}"#).ok();
    assert_eq!(from_menu, Some(LifecycleAction::BackToLauncher));
    assert_eq!(from_page, Some(LifecycleAction::BackToLauncher));
    assert_eq!(action("other"), None);
    assert_eq!(action("retry"), None);
    assert_eq!(action("quit").and_then(MenuAction::lifecycle), None);
}

/// WebView2 takes the keys typed in a focused page, so each key the
/// Windows menus show must be one [`page_accel`] knows, under the
/// spelling that finds its item.
#[test]
fn every_windows_accelerator_has_a_page_key() {
    let yes_or_no = [false, true];
    let mut page_keys = HashSet::new();
    for key in 0..=0xFF {
        for ctrl in yes_or_no {
            for shift in yes_or_no {
                page_keys.extend(page_accel(key, ctrl, shift, false, false));
            }
        }
    }
    let mut full = demo(Os::Windows);
    full.menu.show_dev_tools = true;
    full.devtools_built = true;
    let mut seen = 0;
    for input in [full, minimal(Os::Windows), disabled(Os::Windows)] {
        for input in [input.clone(), in_suite(input)] {
            for entries in [spec(&input), menus_off(&input)].into_iter().flatten() {
                for (id, _, accel) in own_items(&entries) {
                    let Some(accel) = accel else { continue };
                    assert!(page_keys.contains(accel), "no page key gives {accel}");
                    assert_eq!(id_for_accel(&entries, accel), Some(id), "{accel}");
                    seen += 1;
                }
            }
        }
    }
    assert!(seen > 10, "{seen}");
    // A key no item has, and a menu with no items.
    assert_eq!(id_for_accel(&menu(&minimal(Os::Windows)), "F11"), None);
    assert_eq!(id_for_accel(&[], "CmdOrCtrl+R"), None);
}

/// Electron's scale, 1.2 to the level, which moves by half a level.
#[test]
fn zoom_steps_half_a_level_within_upstreams_range() {
    assert_eq!(zoom_scale(0.0), 1.0);
    assert!((zoom_scale(0.5) - 1.0954).abs() < 1e-4);
    assert_eq!(step_zoom(0.0, ZOOM_STEP), 0.5);
    assert_eq!(step_zoom(0.5, -ZOOM_STEP), 0.0);

    for (by, last) in [(ZOOM_STEP, 6.0), (-ZOOM_STEP, -3.5)] {
        let mut level = 0.0;
        for _ in 0..40 {
            level = step_zoom(level, by);
            let scale = zoom_scale(level);
            assert!((0.5..=3.0).contains(&scale), "{level} gives {scale}");
        }
        assert_eq!(level, last);
        // One step back still moves.
        assert_eq!(step_zoom(level, -by), last - by);
    }
}

/// A shell page that loaded again would lose its screen.
#[test]
fn reload_acts_only_on_the_app_page() {
    for windows in [false, true] {
        let lifecycle = shell_page_url(LIFECYCLE_PAGE, windows);
        let mut nav = NavPolicy::new(vec![lifecycle.clone()], true);
        nav.set_app_origin(Some("http://127.0.0.1:3838".to_owned()));
        let session = Session::new();
        assert!(!may_reload(&session, &nav));
        session.page_committed(&lifecycle, &nav, windows);
        assert!(!may_reload(&session, &nav));
        let app = Url::parse("http://127.0.0.1:3838/").expect("a URL");
        session.page_committed(&app, &nav, windows);
        assert!(may_reload(&session, &nav));
        session.page_committed(&lifecycle, &nav, windows);
        assert!(!may_reload(&session, &nav));
    }
}

/// The settings' help address is checked again
/// before the system opens it.
#[test]
fn help_target_refuses_other_schemes() {
    for kept in [
        "https://example.org/help?a=1&b=2",
        "http://example.org/",
        "mailto:help@example.org",
    ] {
        let target = help_target(kept);
        assert_eq!(target.as_ref().map(Url::as_str), Some(kept));
    }
    for refused in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "tauri://localhost/lifecycle.html",
        "not an address",
        "",
    ] {
        assert_eq!(help_target(refused), None, "{refused}");
    }
}
