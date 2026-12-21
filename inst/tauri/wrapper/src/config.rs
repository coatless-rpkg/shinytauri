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
#[path = "unit_tests/config.rs"]
mod tests;
