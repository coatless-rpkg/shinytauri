//! The app's settings, read from `shinytauri.json` in its resources folder.

use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde::de::{self, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::Value;
use url::Url;

use crate::debug::{self, Level};
use crate::preferences::{app_dir, slug_or_default};
use crate::runtime_manifest::expand_install_path;

/// The settings file in the resources folder.
pub const CONFIG_FILE: &str = "shinytauri.json";
/// A project's resources folder, used instead of the bundled one by a binary
/// that runs from a cargo output folder.
pub const RESOURCES_ENV: &str = "SHINYTAURI_RESOURCES";
/// Set to `1` or `true` to print outside links instead of opening the
/// browser, in a binary that runs from a cargo output folder.
pub const NO_OPEN_ENV: &str = "SHINYTAURI_NO_OPEN";
/// A folder used instead of the home folder for the wrapper's own files, in
/// a binary that runs from a cargo output folder.
pub const HOME_ENV: &str = "SHINYTAURI_HOME";
/// A JSON list of lifecycle actions that answer the prompts in turn, in a
/// binary that runs from a cargo output folder.
pub const ANSWERS_ENV: &str = "SHINYTAURI_ANSWERS";
/// `quit` or `cancel`: answers the quit question without showing it, in a
/// binary that runs from a cargo output folder.
pub const QUIT_ANSWER_ENV: &str = "SHINYTAURI_QUIT_ANSWER";
/// Set to `1` by `run_tauri_app()` to open DevTools when the window first
/// shows, in a binary that runs from a cargo output folder and was built
/// with the `devtools` feature.
pub const DEVTOOLS_ENV: &str = "SHINYTAURI_DEVTOOLS";
/// `light` or `dark`: the main window's theme, in a binary that runs from a
/// cargo output folder.
pub const THEME_ENV: &str = "SHINYTAURI_THEME";
/// The address of a local feed, which `run_tauri_app()` sets to rehearse an
/// update check, in a binary that runs from a cargo output folder.
pub const UPDATE_FEED_ENV: &str = "SHINYTAURI_UPDATE_FEED";
/// The file an update feed serves.
const FEED_FILE: &str = "latest.json";
/// Runs shinylive's R on the page's thread on any macOS; see [`r_on_page`].
pub const R_ON_PAGE_ENV: &str = "SHINYTAURI_R_ON_PAGE";

/// The start-up limit when `startup_timeout` gives none.
pub(crate) const DEFAULT_STARTUP_TIMEOUT_MS: u64 = 180_000;

/// The settings the R package writes for one app. Unknown members are
/// ignored.
#[derive(Deserialize, Clone, Debug)]
pub struct ShellConfig {
    pub app_name: String,
    pub app_slug: String,
    #[serde(default)]
    pub app_version: String,
    pub backend: BackendKind,
    #[serde(default)]
    pub backend_config: BackendConfig,
    #[serde(default = "default_server_port")]
    pub server_port: u16,
    #[serde(default)]
    pub window: WindowSize,
    #[serde(default = "default_shutdown_timeout")]
    pub shutdown_timeout: u64,
    /// `debug`, `info`, `warn` or `error`, as JSON so that a mistyped value
    /// never refuses the file; [`log_settings`] reads it.
    /// `null` reads as missing.
    #[serde(default)]
    pub log_level: Option<Value>,
    /// The log folder, or `""` for the default; read as `log_level` is.
    #[serde(default)]
    pub log_dir: Option<Value>,
    /// How many days of logs the app keeps, 0 for all of them. Missing, it
    /// is [`DEFAULT_KEEP_DAYS`] in the app's own log folder and 0 in another.
    #[serde(default)]
    pub log_keep_days: Option<Value>,
    /// The application menu's settings, as JSON so that a mistyped member
    /// never refuses the file; [`shell_settings`] reads them.
    #[serde(default)]
    pub menu: Option<Value>,
    /// The tray's settings; read as `menu` is.
    #[serde(default)]
    pub tray: Option<Value>,
    /// The About text; read as `menu` is.
    #[serde(default)]
    pub about: Option<Value>,
    /// The update settings, which the file has only when updates are on;
    /// read as `menu` is.
    #[serde(default)]
    pub updates: Option<Value>,
}

/// Which backend serves the app.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum BackendKind {
    NativeR,
    NativePy,
    Shinylive,
    /// The app runs in a Docker or Podman container.
    Container,
}

impl BackendKind {
    /// The name `shinytauri.json` gives the backend, which the start-up
    /// line `Backend: <backend>` carries.
    pub fn as_str(self) -> &'static str {
        match self {
            BackendKind::NativeR => "native-r",
            BackendKind::NativePy => "native-py",
            BackendKind::Shinylive => "shinylive",
            BackendKind::Container => "container",
        }
    }
}

/// How many days of logs the app keeps in its own folder by default.
pub const DEFAULT_KEEP_DAYS: u64 = 30;

/// The level and folder of the run's log, and how many days of it are kept,
/// 0 for all of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogSettings {
    pub level: Level,
    pub dir: PathBuf,
    pub keep_days: u64,
}

/// The app's default log folder, `<home>/.shinytauri/apps/<slug>/logs`.
pub fn default_log_dir(home: &Path, slug: &str) -> PathBuf {
    app_dir(home, &slug_or_default(Some(slug))).join("logs")
}

/// The log settings of `cfg`, and the WARN texts for those that take their
/// default. A missing or mistyped member takes the
/// default: `info`, or [`default_log_dir`]. A level other than upstream's
/// four names is `info`, and an empty `log_dir` the default folder, with no
/// text. A leading `~` and a separator of the running system become `home`;
/// a folder that is still not a full path, or holds `..`, takes the default.
/// Without `log_keep_days` old files go only from the default folder: another
/// one can hold other programs' files. A mistyped one deletes nothing.
/// The texts are returned, not logged, so the caller can log them once the
/// threshold is set.
pub fn log_settings(cfg: &ShellConfig, home: &Path) -> (LogSettings, Vec<String>) {
    let mut warnings = Vec::new();
    let level = match setting_text("log_level", cfg.log_level.as_ref(), &mut warnings) {
        Some("debug") => Level::Debug,
        Some("warn") => Level::Warn,
        Some("error") => Level::Error,
        _ => Level::Info,
    };
    let dir = match setting_text("log_dir", cfg.log_dir.as_ref(), &mut warnings) {
        None | Some("") => default_log_dir(home, &cfg.app_slug),
        Some(raw) => expand_install_path(raw, home).unwrap_or_else(|_| {
            let fallback = default_log_dir(home, &cfg.app_slug);
            warnings.push(format!(
                "The log folder {raw} is not a full path; using {}",
                fallback.display()
            ));
            fallback
        }),
    };
    let keep_days = match &cfg.log_keep_days {
        None if dir == default_log_dir(home, &cfg.app_slug) => DEFAULT_KEEP_DAYS,
        None => 0,
        Some(value) => value.as_u64().unwrap_or_else(|| {
            warnings
                .push("Ignored the log setting log_keep_days: it is not a whole number".to_owned());
            0
        }),
    };
    let settings = LogSettings {
        level,
        dir,
        keep_days,
    };
    (settings, warnings)
}

/// The text of the log setting `name`, or `None` with the WARN text when
/// it is missing or not text.
fn setting_text<'a>(
    name: &str,
    value: Option<&'a Value>,
    warnings: &mut Vec<String>,
) -> Option<&'a str> {
    let reason = match value {
        Some(Value::String(text)) => return Some(text),
        Some(_) => "it is not text",
        None => "it is missing",
    };
    warnings.push(format!("Ignored the log setting {name}: {reason}"));
    None
}

/// Which application menu the app gets.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Template {
    Minimal,
    /// Upstream's full menu, which any name but `minimal` gives.
    #[default]
    #[serde(other)]
    Default,
}

/// The application menu's settings. A missing member takes upstream's
/// default (`R/constants.R`).
#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct MenuSettings {
    pub enabled: bool,
    pub template: Template,
    pub show_dev_tools: bool,
    /// The address Help > Documentation opens; `None` leaves the item out.
    pub help_url: Option<String>,
}

impl Default for MenuSettings {
    fn default() -> Self {
        MenuSettings {
            enabled: true,
            template: Template::Default,
            show_dev_tools: false,
            help_url: None,
        }
    }
}

/// The tray's settings. A missing member takes upstream's default
/// (`R/constants.R`).
#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct TraySettings {
    pub enabled: bool,
    pub minimize_to_tray: bool,
    pub close_to_tray: bool,
    /// The tray's first tooltip; `None` is the app's name.
    pub tooltip: Option<String>,
    /// A file name under `resources/assets/`; `None` is the default icon.
    pub icon: Option<String>,
}

impl Default for TraySettings {
    fn default() -> Self {
        TraySettings {
            enabled: false,
            minimize_to_tray: true,
            close_to_tray: false,
            tooltip: None,
            icon: None,
        }
    }
}

/// The text About shows, besides the app's name and version.
#[derive(Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct AboutSettings {
    pub description: Option<String>,
    pub author: Option<String>,
    pub email: Option<String>,
    pub homepage: Option<String>,
    pub copyright: Option<String>,
}

/// How an app with updates turned on looks for them. A missing member takes
/// upstream's default (`R/constants.R`).
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct UpdateSettings {
    /// Look for an update shortly after the app has started.
    pub check_on_startup: bool,
    /// Download an update as soon as it is found.
    pub auto_download: bool,
    /// Install a downloaded update when the app quits.
    pub auto_install: bool,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        UpdateSettings {
            check_on_startup: true,
            auto_download: false,
            auto_install: false,
        }
    }
}

/// The menu, tray, About and update settings of a run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShellSettings {
    pub menu: MenuSettings,
    pub tray: TraySettings,
    pub about: AboutSettings,
    /// `None` when updates are off.
    pub updates: Option<UpdateSettings>,
}

/// The menu, tray, About and update settings of `cfg`, and the WARN texts for
/// the sections that do not parse. Such a section takes its defaults, which
/// for `updates` means off, as a missing one does with no text. The texts are
/// returned, not logged, as [`log_settings`] returns its own.
pub fn shell_settings(cfg: &ShellConfig) -> (ShellSettings, Vec<String>) {
    let mut warnings = Vec::new();
    let settings = ShellSettings {
        menu: section("menu", cfg.menu.as_ref(), &mut warnings),
        tray: section("tray", cfg.tray.as_ref(), &mut warnings),
        about: section("about", cfg.about.as_ref(), &mut warnings),
        updates: section("updates", cfg.updates.as_ref(), &mut warnings),
    };
    (settings, warnings)
}

/// The settings section `name`, or its defaults when it is missing, or when
/// it does not parse, with the WARN text.
fn section<'a, T: Deserialize<'a> + Default>(
    name: &str,
    value: Option<&'a Value>,
    warnings: &mut Vec<String>,
) -> T {
    let Some(value) = value else {
        return T::default();
    };
    T::deserialize(value).unwrap_or_else(|err| {
        warnings.push(format!("Ignored the {name} settings: {err}"));
        T::default()
    })
}

/// The backend's own settings. Every member has a default.
#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct BackendConfig {
    pub runtime_strategy: String,
    pub app_type: String,
    pub app_slug: Option<String>,
    pub prompt_before_install: bool,
    pub prompt_runtime_version: bool,
    pub startup_timeout: Option<f64>,
    /// The library to check and install into when no prompt chooses one. The
    /// R package does not write it; the wrapper reads it if present.
    pub lib_path: Option<String>,
    /// `docker` or `podman`; `None` tries both.
    #[serde(deserialize_with = "optional_text")]
    pub container_engine: Option<String>,
    /// The image to run; `None` runs the app's own image.
    #[serde(deserialize_with = "optional_text")]
    pub container_image: Option<String>,
    /// The image's tag. A number in the file is read as the text serde_json
    /// prints for it.
    #[serde(deserialize_with = "optional_tag")]
    pub container_tag: Option<String>,
    /// Whether a configured image is pulled at each start.
    pub pull_on_start: bool,
    /// Each host side and its container side, in file order.
    pub container_volumes: Pairs,
    /// Each environment variable and its value, in file order.
    pub container_env: Pairs,
}

impl Default for BackendConfig {
    fn default() -> Self {
        BackendConfig {
            runtime_strategy: String::new(),
            app_type: String::new(),
            app_slug: None,
            prompt_before_install: false,
            prompt_runtime_version: false,
            startup_timeout: None,
            lib_path: None,
            container_engine: None,
            container_image: None,
            container_tag: None,
            pull_on_start: true,
            container_volumes: Pairs::default(),
            container_env: Pairs::default(),
        }
    }
}

/// A text setting in which `null` and `""` both mean unset.
fn optional_text<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    let text = Option::<String>::deserialize(deserializer)?;
    Ok(text.filter(|text| !text.is_empty()))
}

/// `container_tag`: text as [`optional_text`] reads it, or a number as the
/// text serde_json prints for it (`4.1` gives `"4.1"`).
fn optional_tag<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    deserializer.deserialize_any(TagVisitor)
}

struct TagVisitor;

impl<'de> Visitor<'de> for TagVisitor {
    type Value = Option<String>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a text, a number or null")
    }

    fn visit_unit<E: de::Error>(self) -> Result<Option<String>, E> {
        Ok(None)
    }

    fn visit_none<E: de::Error>(self) -> Result<Option<String>, E> {
        Ok(None)
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<Option<String>, E> {
        Ok((!text.is_empty()).then(|| text.to_owned()))
    }

    fn visit_u64<E: de::Error>(self, number: u64) -> Result<Option<String>, E> {
        Ok(Some(number.to_string()))
    }

    fn visit_i64<E: de::Error>(self, number: i64) -> Result<Option<String>, E> {
        Ok(Some(number.to_string()))
    }

    fn visit_f64<E: de::Error>(self, number: f64) -> Result<Option<String>, E> {
        // JSON holds no infinity or NaN, so `from_f64` always gives a number.
        Ok(serde_json::Number::from_f64(number).map(|number| number.to_string()))
    }
}

/// Names and values in the order the file gives them: `container_volumes`
/// (host side, container side) and `container_env` (name, value). R writes a
/// named list as an object and an empty one as `[]`; `null` or a missing
/// member is no pairs. The values are kept as JSON, and the container backend
/// checks them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pairs(pub Vec<(String, Value)>);

impl<'de> Deserialize<'de> for Pairs {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(PairsVisitor)
    }
}

/// Reads [`Pairs`] without going through an object of `serde_json::Value`,
/// whose keys are sorted unless serde_json's `preserve_order` feature is on
/// (as `manifest::Repos` is read).
struct PairsVisitor;

impl<'de> Visitor<'de> for PairsVisitor {
    type Value = Pairs;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an object of names and values, an empty array, or null")
    }

    fn visit_unit<E: de::Error>(self) -> Result<Pairs, E> {
        Ok(Pairs::default())
    }

    fn visit_none<E: de::Error>(self) -> Result<Pairs, E> {
        Ok(Pairs::default())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Pairs, A::Error> {
        match seq.next_element::<IgnoredAny>()? {
            None => Ok(Pairs::default()),
            Some(_) => Err(de::Error::invalid_value(de::Unexpected::Seq, &self)),
        }
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Pairs, A::Error> {
        let mut pairs = Vec::new();
        while let Some(pair) = map.next_entry::<String, Value>()? {
            pairs.push(pair);
        }
        Ok(Pairs(pairs))
    }
}

impl BackendConfig {
    /// The start-up limit in milliseconds: `startup_timeout` when it is
    /// finite and above 0, rounded up, else 180000.
    pub fn startup_timeout_ms(&self) -> u64 {
        match self.startup_timeout {
            Some(ms) if ms.is_finite() && ms > 0.0 => ms.ceil() as u64,
            _ => DEFAULT_STARTUP_TIMEOUT_MS,
        }
    }
}

/// The main window's size in logical pixels.
#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct WindowSize {
    pub width: f64,
    pub height: f64,
}

impl Default for WindowSize {
    fn default() -> Self {
        WindowSize {
            width: 1200.0,
            height: 800.0,
        }
    }
}

fn default_server_port() -> u16 {
    3838
}

fn default_shutdown_timeout() -> u64 {
    10_000
}

/// Why the settings could not be read.
#[derive(Debug)]
pub enum ConfigError {
    /// No `shinytauri.json` at any of these paths.
    NotFound(Vec<PathBuf>),
    /// The file exists but could not be read.
    Unreadable(PathBuf, String),
    /// The file is not valid JSON or does not match [`ShellConfig`].
    Invalid(PathBuf, String),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::NotFound(paths) => {
                let paths: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
                write!(
                    f,
                    "{CONFIG_FILE} not found; looked for {}",
                    paths.join(", ")
                )
            }
            ConfigError::Unreadable(path, err) => {
                write!(f, "could not read {}: {err}", path.display())
            }
            ConfigError::Invalid(path, err) => write!(f, "{} is not valid: {err}", path.display()),
        }
    }
}

impl std::error::Error for ConfigError {}

/// Read `shinytauri.json` from the resources folder.
pub fn load_config(resources: &Path) -> Result<ShellConfig, ConfigError> {
    let path = resources.join(CONFIG_FILE);
    let text = fs::read_to_string(&path)
        .map_err(|e| ConfigError::Unreadable(path.clone(), e.to_string()))?;
    serde_json::from_str(&text).map_err(|e| ConfigError::Invalid(path, e.to_string()))
}

/// Find the resources folder that holds `shinytauri.json`.
///
/// `env_value` (the value of `SHINYTAURI_RESOURCES`) wins when it is not
/// empty, holds the file, and `exe_dir` is a cargo output folder: an
/// installed app ignores the variable. Otherwise `<resource_dir>/resources`
/// is used when it holds the file, without the `\\?\` that Windows puts in
/// front of a canonical path when the path is valid without it.
pub fn resolve_resources_dir(
    env_value: Option<&OsStr>,
    resource_dir: Option<&Path>,
    exe_dir: Option<&Path>,
) -> Result<PathBuf, ConfigError> {
    let mut tried = Vec::new();
    if let Some(env) = env_value.filter(|v| !v.is_empty())
        && exe_dir.is_some_and(is_cargo_output_dir)
    {
        let env = PathBuf::from(env);
        if holds_config(&env, &mut tried) {
            return Ok(env);
        }
    }
    if let Some(resource_dir) = resource_dir {
        // tauri-utils canonicalizes the app's own path. R cannot read a
        // `\\?\` path, and Python's static files refuse one that holds `/`.
        let bundled = dunce::simplified(resource_dir).join("resources");
        if holds_config(&bundled, &mut tried) {
            return Ok(bundled);
        }
    }
    Err(ConfigError::NotFound(tried))
}

/// Whether `dir` holds `shinytauri.json`; the path looked at goes to `tried`.
fn holds_config(dir: &Path, tried: &mut Vec<PathBuf>) -> bool {
    let file = dir.join(CONFIG_FILE);
    let found = file.is_file();
    tried.push(file);
    found
}

/// Whether `dir` is a cargo output folder: it holds `.cargo-lock`, and one of
/// the two folders above it is named `target` (`target/<profile>` or
/// `target/<triple>/<profile>`). This is tauri-utils' own test for a
/// development binary.
pub fn is_cargo_output_dir(dir: &Path) -> bool {
    let mut parents = dir.components().rev().skip(1).take(2);
    parents.any(|c| c.as_os_str() == "target") && dir.join(".cargo-lock").exists()
}

/// The home folder for the wrapper's own files: preferences, libraries,
/// venvs and the `~` of a runtime manifest's `install_path`.
///
/// `env_value` (the value of `SHINYTAURI_HOME`) wins when it is not empty and
/// the binary runs from a cargo output folder; an installed app ignores it.
/// Otherwise the user's home folder. With none, the temporary folder, with a
/// WARN line. Child processes keep the real `HOME`.
pub fn wrapper_home(env_value: Option<&OsStr>, from_cargo_output: bool) -> PathBuf {
    if let Some(env) = env_value.filter(|v| !v.is_empty())
        && from_cargo_output
    {
        return PathBuf::from(env);
    }
    std::env::home_dir().unwrap_or_else(|| {
        let dir = std::env::temp_dir();
        debug::log(
            Level::Warn,
            &format!(
                "No home folder; using {} for the app's files",
                dir.display()
            ),
        );
        dir
    })
}

/// Whether to print outside links instead of opening the browser: only when
/// the binary runs from a cargo output folder and `SHINYTAURI_NO_OPEN` is `1`
/// or `true`.
pub fn opener_disabled(env: Option<&str>, from_cargo_output: bool) -> bool {
    from_cargo_output && matches!(env, Some("1" | "true"))
}

/// Whether to open DevTools when the window first shows: only when the
/// binary runs from a cargo output folder and `SHINYTAURI_DEVTOOLS` is `1`,
/// as `run_tauri_app()` sets it. An installed app never opens
/// them itself.
pub fn devtools_requested(env: Option<&str>, from_cargo_output: bool) -> bool {
    from_cargo_output && env == Some("1")
}

/// An answer to the quit question given by `SHINYTAURI_QUIT_ANSWER`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuitAnswer {
    Quit,
    Cancel,
}

impl QuitAnswer {
    /// The answer as the variable writes it.
    pub fn as_str(self) -> &'static str {
        match self {
            QuitAnswer::Quit => "quit",
            QuitAnswer::Cancel => "cancel",
        }
    }
}

/// The quit question's answer from `SHINYTAURI_QUIT_ANSWER`: only when
/// the binary runs from a cargo output folder, as `SHINYTAURI_ANSWERS` is,
/// and only for `quit` or `cancel`. An installed app always asks.
pub fn quit_answer(env: Option<&str>, from_cargo_output: bool) -> Option<QuitAnswer> {
    if !from_cargo_output {
        return None;
    }
    match env? {
        "quit" => Some(QuitAnswer::Quit),
        "cancel" => Some(QuitAnswer::Cancel),
        _ => None,
    }
}

/// A theme for the main window, given by `SHINYTAURI_THEME`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowTheme {
    Light,
    Dark,
}

/// The main window's theme from `SHINYTAURI_THEME`: only when the
/// binary runs from a cargo output folder, and only for `light` or `dark`.
/// Any other window takes the system's theme, as an installed app's always
/// does.
pub fn window_theme(env: Option<&str>, from_cargo_output: bool) -> Option<WindowTheme> {
    if !from_cargo_output {
        return None;
    }
    match env? {
        "light" => Some(WindowTheme::Light),
        "dark" => Some(WindowTheme::Dark),
        _ => None,
    }
}

/// The feed `SHINYTAURI_UPDATE_FEED` names, its `latest.json` added when the
/// address is a folder's: only when the binary runs from a cargo output
/// folder, and only a web address. An installed app always asks the address
/// it was built with.
pub fn update_feed(env: Option<&str>, from_cargo_output: bool) -> Option<Url> {
    let feed = env
        .filter(|_| from_cargo_output)
        .and_then(|text| Url::parse(text).ok())
        .filter(|url| matches!(url.scheme(), "http" | "https"))?;
    if feed.path().ends_with('/') {
        feed.join(FEED_FILE).ok()
    } else {
        Some(feed)
    }
}

/// Whether `SHINYTAURI_R_ON_PAGE=1` asks to run shinylive's R on the page's
/// thread on a macOS that does not need it: only when the binary runs from a
/// cargo output folder. It lets a test on an older macOS cover that.
pub fn r_on_page(env: Option<&str>, from_cargo_output: bool) -> bool {
    from_cargo_output && env == Some("1")
}

#[cfg(test)]
mod tests {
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
                let cfg = container_config(Some(&members))
                    .unwrap_or_else(|err| panic!("{members}: {err}"));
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
        let err =
            resolve_resources_dir(Some(env.as_os_str()), Some(&bundled), Some(&exe)).unwrap_err();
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
        let json = format!(
            r#"{{"app_name":"Demo App","app_slug":"demo-app","backend":"native-r"{members}}}"#
        );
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
}
