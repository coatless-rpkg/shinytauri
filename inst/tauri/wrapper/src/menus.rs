//! The application menu: what each run's menu holds, as
//! data, the Tauri menu built from it, and what each item does.

use std::fmt::Display;

use tauri::menu::{AboutMetadata, Menu, MenuItem, MenuItemKind, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Runtime};
use url::Url;

use crate::config::{MenuSettings, Template};
use crate::debug::{self, Level};
use crate::prompt::LifecycleAction;
use crate::r_launch::Os;
use crate::session::Session;
use crate::urls::NavPolicy;

/// The ids of the items the wrapper acts on. Every menu event reaches every
/// listener, so the tray's ids differ from the menu's.
pub mod ids {
    /// The name of the action the item takes.
    pub const BACK_TO_LAUNCHER: &str = "back_to_launcher";
    pub const DOCUMENTATION: &str = "documentation";
    pub const VIEW_LOGS: &str = "view_logs";
    pub const RESOURCE_USAGE: &str = "resource-usage";
    pub const CHECK_FOR_UPDATES: &str = "check_for_updates";
    pub const ABOUT: &str = "about";
    pub const RELOAD: &str = "reload";
    pub const FORCE_RELOAD: &str = "force_reload";
    pub const TOGGLE_DEVTOOLS: &str = "toggle_devtools";
    pub const RESET_ZOOM: &str = "reset_zoom";
    pub const ZOOM_IN: &str = "zoom_in";
    pub const ZOOM_OUT: &str = "zoom_out";
    pub const TOGGLE_FULLSCREEN: &str = "toggle_fullscreen";
    pub const MINIMIZE: &str = "minimize";
    pub const ZOOM: &str = "zoom";
    pub const CLOSE: &str = "close";
    pub const QUIT: &str = "quit";
    pub const TRAY_STATUS: &str = "tray_status";
    pub const TRAY_SHOW: &str = "tray_show";
    pub const TRAY_QUIT: &str = "tray_quit";
}

/// The title of a suite's Apps menu.
pub const APPS_MENU_TEXT: &str = "Apps";
/// The text of the Apps menu's one item.
pub const BACK_ITEM_TEXT: &str = "Back to Launcher";
/// The key of the Apps menu's one item: `Cmd+L` on macOS, `Ctrl+L`
/// elsewhere (muda-0.22.2 `src/accelerator/mod.rs:256-258`).
pub const BACK_ACCELERATOR: &str = "CmdOrCtrl+L";

/// What a run's menu depends on.
#[derive(Clone, Debug)]
pub struct MenuInput {
    pub os: Os,
    /// The app's name.
    pub name: String,
    pub menu: MenuSettings,
    /// Whether the run is a suite, which gets the Apps menu.
    pub suite: bool,
    /// Whether the build has the `devtools` feature.
    pub devtools_built: bool,
    /// Whether the app looks for updates, which adds Check for Updates...
    pub updates: bool,
    /// Whether the run's settings were refused.
    pub refused: bool,
}

/// A menu, or a line of one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    Submenu {
        text: String,
        items: Vec<Entry>,
    },
    /// An item the wrapper acts on.
    Item {
        id: &'static str,
        text: String,
        accel: Option<&'static str>,
    },
    /// An item the system acts on, with a key of its own.
    Predefined(Predef),
    Separator,
}

/// The items the system acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Predef {
    About,
    Services,
    Hide,
    HideOthers,
    ShowAll,
    Quit,
    CloseWindow,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Fullscreen,
    Minimize,
    Maximize,
    BringAllToFront,
}

impl Predef {
    /// The item's text in the app `name`, which About, Hide and Quit give.
    pub fn label(self, name: &str) -> String {
        match self {
            Predef::About => return format!("About {name}"),
            Predef::Hide => return format!("Hide {name}"),
            Predef::Quit => return format!("Quit {name}"),
            Predef::Services => "Services",
            Predef::HideOthers => "Hide Others",
            Predef::ShowAll => "Show All",
            Predef::CloseWindow => "Close Window",
            Predef::Undo => "Undo",
            Predef::Redo => "Redo",
            Predef::Cut => "Cut",
            Predef::Copy => "Copy",
            Predef::Paste => "Paste",
            Predef::SelectAll => "Select All",
            Predef::Fullscreen => "Toggle Full Screen",
            Predef::Minimize => "Minimize",
            Predef::Maximize => "Zoom",
            Predef::BringAllToFront => "Bring All to Front",
        }
        .to_owned()
    }
}

fn submenu(text: &str, items: Vec<Entry>) -> Entry {
    Entry::Submenu {
        text: text.to_owned(),
        items,
    }
}

fn item(id: &'static str, text: &str, accel: Option<&'static str>) -> Entry {
    Entry::Item {
        id,
        text: text.to_owned(),
        accel,
    }
}

/// The run's menu, or `None` for no menu: upstream's default or minimal
/// template, with a suite's Apps menu before Help, or what
/// [`menus_off`] gives when the menus are off or the settings were refused.
pub fn spec(input: &MenuInput) -> Option<Vec<Entry>> {
    if input.refused || !input.menu.enabled {
        return menus_off(input);
    }
    let os = input.os;
    let full = input.menu.template == Template::Default;
    let mut menus = Vec::new();
    if os == Os::Mac {
        menus.push(submenu(&input.name, app_items(full)));
    }
    menus.push(submenu("File", vec![file_item(os)]));
    menus.push(submenu("Edit", edit_items(full)));
    if full {
        let devtools = input.menu.show_dev_tools && input.devtools_built;
        menus.push(submenu("View", view_items(os, devtools)));
        menus.push(submenu("Window", window_items(os)));
    }
    if input.suite {
        menus.push(apps_menu());
    }
    let documentation = input.menu.help_url.is_some();
    menus.push(submenu("Help", help_items(documentation, input.updates)));
    Some(menus)
}

/// The menu with `menu.enabled: false`, which is also what a menu that
/// does not build falls back to: on macOS an app menu and Edit, and
/// `None` elsewhere. A suite keeps its Apps menu on every system.
pub fn menus_off(input: &MenuInput) -> Option<Vec<Entry>> {
    let mut menus = Vec::new();
    if input.os == Os::Mac {
        menus.push(submenu(
            &input.name,
            vec![
                Entry::Predefined(Predef::About),
                Entry::Separator,
                Entry::Predefined(Predef::Hide),
                Entry::Separator,
                Entry::Predefined(Predef::Quit),
            ],
        ));
        menus.push(submenu("Edit", edit_items(false)));
    }
    if input.suite {
        menus.push(apps_menu());
    }
    (!menus.is_empty()).then_some(menus)
}

/// The macOS app menu. Its Quit stays the system's.
fn app_items(full: bool) -> Vec<Entry> {
    use Entry::{Predefined, Separator};

    let mut items = vec![Predefined(Predef::About), Separator];
    if full {
        items.extend([
            Predefined(Predef::Services),
            Separator,
            Predefined(Predef::Hide),
            Predefined(Predef::HideOthers),
            Predefined(Predef::ShowAll),
            Separator,
        ]);
    }
    items.push(Predefined(Predef::Quit));
    items
}

/// File's one item.
fn file_item(os: Os) -> Entry {
    match os {
        Os::Mac => Entry::Predefined(Predef::CloseWindow),
        Os::Windows => item(ids::QUIT, "Exit", None),
        Os::Linux => item(ids::QUIT, "Quit", Some("Ctrl+Q")),
    }
}

fn edit_items(full: bool) -> Vec<Entry> {
    use Entry::{Predefined, Separator};

    let mut items = Vec::new();
    if full {
        items.extend([
            Predefined(Predef::Undo),
            Predefined(Predef::Redo),
            Separator,
        ]);
    }
    items.extend([
        Predefined(Predef::Cut),
        Predefined(Predef::Copy),
        Predefined(Predef::Paste),
        Predefined(Predef::SelectAll),
    ]);
    items
}

fn view_items(os: Os, devtools: bool) -> Vec<Entry> {
    let mut items = vec![
        item(ids::RELOAD, "Reload", Some("CmdOrCtrl+R")),
        item(ids::FORCE_RELOAD, "Force Reload", Some("Shift+CmdOrCtrl+R")),
    ];
    if devtools {
        let key = match os {
            Os::Mac => "Alt+Cmd+I",
            Os::Windows | Os::Linux => "Ctrl+Shift+I",
        };
        items.push(item(
            ids::TOGGLE_DEVTOOLS,
            "Toggle Developer Tools",
            Some(key),
        ));
    }
    items.extend([
        Entry::Separator,
        item(ids::RESET_ZOOM, "Actual Size", Some("CmdOrCtrl+0")),
        // Not upstream's `CmdOrCtrl+Plus`, which muda cannot parse and Tauri
        // drops without an error.
        item(ids::ZOOM_IN, "Zoom In", Some("CmdOrCtrl+=")),
        item(ids::ZOOM_OUT, "Zoom Out", Some("CmdOrCtrl+-")),
        Entry::Separator,
        match os {
            Os::Mac => Entry::Predefined(Predef::Fullscreen),
            Os::Windows | Os::Linux => {
                item(ids::TOGGLE_FULLSCREEN, "Toggle Full Screen", Some("F11"))
            }
        },
    ]);
    items
}

fn window_items(os: Os) -> Vec<Entry> {
    if os == Os::Mac {
        return vec![
            Entry::Predefined(Predef::Minimize),
            Entry::Predefined(Predef::Maximize),
            Entry::Separator,
            Entry::Predefined(Predef::BringAllToFront),
        ];
    }
    vec![
        // muda's own does nothing on GTK, and has no id that a key typed in
        // a Windows page could be handed to.
        item(ids::MINIMIZE, "Minimize", Some("CmdOrCtrl+M")),
        item(ids::ZOOM, "Zoom", None),
        item(ids::CLOSE, "Close", Some("Ctrl+W")),
    ]
}

/// A suite's Apps menu.
fn apps_menu() -> Entry {
    submenu(
        APPS_MENU_TEXT,
        vec![item(
            ids::BACK_TO_LAUNCHER,
            BACK_ITEM_TEXT,
            Some(BACK_ACCELERATOR),
        )],
    )
}

/// The Help menu, with Documentation only when there is an address to
/// open, and Check for Updates... only when `updates` are on.
fn help_items(documentation: bool, updates: bool) -> Vec<Entry> {
    let mut items = Vec::new();
    if documentation {
        items.push(item(ids::DOCUMENTATION, "Documentation", None));
    }
    items.extend([
        item(ids::VIEW_LOGS, "View Logs", None),
        item(ids::RESOURCE_USAGE, "Resource Usage", None),
        Entry::Separator,
    ]);
    if updates {
        items.push(item(ids::CHECK_FOR_UPDATES, "Check for Updates...", None));
    }
    items.push(item(ids::ABOUT, "About", None));
    items
}

/// What an item of the wrapper's own does, in
/// [`on_menu_id`](crate::app::on_menu_id).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAction {
    /// Back to a suite's launcher.
    Back,
    /// Opens the help address.
    Documentation,
    /// Opens the log folder.
    ViewLogs,
    ResourceUsage,
    CheckForUpdates,
    About,
    /// Loads the app page again.
    Reload,
    ToggleDevtools,
    ResetZoom,
    ZoomIn,
    ZoomOut,
    ToggleFullscreen,
    Minimize,
    /// Window > Zoom, which maximizes the window or undoes that.
    Zoom,
    Close,
    Quit,
}

impl MenuAction {
    /// The action a shell page's button sends for the same thing, so that
    /// the two meet in `Suite::act`; `None` for an item no page
    /// has a button for.
    pub fn lifecycle(self) -> Option<LifecycleAction> {
        (self == MenuAction::Back).then_some(LifecycleAction::BackToLauncher)
    }
}

/// What the item `id` does, or `None` for an id that is not the menu's, as
/// the tray's are not.
pub fn action(id: &str) -> Option<MenuAction> {
    Some(match id {
        ids::BACK_TO_LAUNCHER => MenuAction::Back,
        ids::DOCUMENTATION => MenuAction::Documentation,
        ids::VIEW_LOGS => MenuAction::ViewLogs,
        ids::RESOURCE_USAGE => MenuAction::ResourceUsage,
        ids::CHECK_FOR_UPDATES => MenuAction::CheckForUpdates,
        ids::ABOUT => MenuAction::About,
        // Tauri has one reload, with no way past the cache.
        ids::RELOAD | ids::FORCE_RELOAD => MenuAction::Reload,
        ids::TOGGLE_DEVTOOLS => MenuAction::ToggleDevtools,
        ids::RESET_ZOOM => MenuAction::ResetZoom,
        ids::ZOOM_IN => MenuAction::ZoomIn,
        ids::ZOOM_OUT => MenuAction::ZoomOut,
        ids::TOGGLE_FULLSCREEN => MenuAction::ToggleFullscreen,
        ids::MINIMIZE => MenuAction::Minimize,
        ids::ZOOM => MenuAction::Zoom,
        ids::CLOSE => MenuAction::Close,
        ids::QUIT => MenuAction::Quit,
        _ => return None,
    })
}

/// The id of the item in `entries` that shows the key `accel`, spelled as
/// [`spec`] spells it.
pub fn id_for_accel(entries: &[Entry], accel: &str) -> Option<&'static str> {
    entries.iter().find_map(|entry| match entry {
        Entry::Submenu { items, .. } => id_for_accel(items, accel),
        Entry::Item { id, accel: key, .. } => (*key == Some(accel)).then_some(*id),
        Entry::Predefined(_) | Entry::Separator => None,
    })
}

/// How far Zoom In and Zoom Out move the zoom level, as Electron's do.
pub const ZOOM_STEP: f64 = 0.5;

/// The page's scale at a zoom `level`, as Electron works it out; 1 at level
/// 0.
pub fn zoom_scale(level: f64) -> f64 {
    1.2_f64.powf(level)
}

/// The zoom level `by` away from `level`, or `level` itself where the page's
/// scale would leave 0.5 to 3.
pub fn step_zoom(level: f64, by: f64) -> f64 {
    let next = level + by;
    if (0.5..=3.0).contains(&zoom_scale(next)) {
        next
    } else {
        level
    }
}

/// The address Help > Documentation opens for the settings' `url`: a web or
/// mail address, or `None` for any other text. The export checks it
/// too, but the settings file can be edited.
pub fn help_target(url: &str) -> Option<Url> {
    Url::parse(url)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https" | "mailto"))
}

/// Whether Reload and Force Reload act: only while the window shows the app
/// page, since a shell page that loads again loses its screen.
pub fn may_reload(session: &Session, nav: &NavPolicy) -> bool {
    session.on_app_page(nav)
}

/// The first of `full`, `off` and `empty` that builds, with an ERROR for
/// each of the first two that does not. Tauri ends the app on a menu
/// closure's error, so only `empty`'s is given back.
pub fn with_fallback<T, E: Display>(
    full: impl FnOnce() -> Result<T, E>,
    off: impl FnOnce() -> Result<T, E>,
    empty: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    let log = |error: E| debug::log(Level::Error, &format!("Could not build the menu: {error}"));
    full()
        .or_else(|error| {
            log(error);
            off()
        })
        .or_else(|error| {
            log(error);
            empty()
        })
}

/// The Tauri menu of `entries`. `about` is what the macOS app menu's About
/// shows, and its name is the app's, for [`Predef::label`].
pub fn build<R: Runtime>(
    handle: &AppHandle<R>,
    entries: &[Entry],
    about: AboutMetadata,
) -> tauri::Result<Menu<R>> {
    let menu = Menu::new(handle)?;
    for entry in entries {
        menu.append(&build_entry(handle, entry, &about)?)?;
    }
    Ok(menu)
}

fn build_entry<R: Runtime>(
    handle: &AppHandle<R>,
    entry: &Entry,
    about: &AboutMetadata,
) -> tauri::Result<MenuItemKind<R>> {
    Ok(match entry {
        Entry::Submenu { text, items } => {
            let submenu = Submenu::new(handle, as_written(text), true)?;
            for entry in items {
                submenu.append(&build_entry(handle, entry, about)?)?;
            }
            MenuItemKind::Submenu(submenu)
        }
        Entry::Item { id, text, accel } => {
            let item = MenuItem::with_id(handle, *id, as_written(text), true, *accel)?;
            MenuItemKind::MenuItem(item)
        }
        Entry::Predefined(predef) => {
            MenuItemKind::Predefined(build_predefined(handle, *predef, about)?)
        }
        Entry::Separator => MenuItemKind::Predefined(PredefinedMenuItem::separator(handle)?),
    })
}

fn build_predefined<R: Runtime>(
    handle: &AppHandle<R>,
    predef: Predef,
    about: &AboutMetadata,
) -> tauri::Result<PredefinedMenuItem<R>> {
    let label = as_written(&predef.label(about.name.as_deref().unwrap_or_default()));
    let text = Some(label.as_str());
    match predef {
        Predef::About => PredefinedMenuItem::about(handle, text, Some(about.clone())),
        Predef::Services => PredefinedMenuItem::services(handle, text),
        Predef::Hide => PredefinedMenuItem::hide(handle, text),
        Predef::HideOthers => PredefinedMenuItem::hide_others(handle, text),
        Predef::ShowAll => PredefinedMenuItem::show_all(handle, text),
        Predef::Quit => PredefinedMenuItem::quit(handle, text),
        Predef::CloseWindow => PredefinedMenuItem::close_window(handle, text),
        Predef::Undo => PredefinedMenuItem::undo(handle, text),
        Predef::Redo => PredefinedMenuItem::redo(handle, text),
        Predef::Cut => PredefinedMenuItem::cut(handle, text),
        Predef::Copy => PredefinedMenuItem::copy(handle, text),
        Predef::Paste => PredefinedMenuItem::paste(handle, text),
        Predef::SelectAll => PredefinedMenuItem::select_all(handle, text),
        Predef::Fullscreen => PredefinedMenuItem::fullscreen(handle, text),
        Predef::Minimize => PredefinedMenuItem::minimize(handle, text),
        Predef::Maximize => PredefinedMenuItem::maximize(handle, text),
        Predef::BringAllToFront => PredefinedMenuItem::bring_all_to_front(handle, text),
    }
}

/// `text` for a label that shows it as it is: muda drops a lone `&`, which
/// marks a menu key, and shows `&&` as one.
fn as_written(text: &str) -> String {
    text.replace('&', "&&")
}

#[cfg(test)]
mod tests {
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
        let from_page =
            serde_json::from_str::<LifecycleAction>(r#"{"type":"back_to_launcher"}"#).ok();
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
}
