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
#[path = "unit_tests/menus.rs"]
mod tests;
