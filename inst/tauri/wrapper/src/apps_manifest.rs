//! A suite's `apps-manifest.json`: its apps, how each one runs and where its
//! files are. The R package writes the file. A file that breaks a
//! rule is refused whole, with a reason that names the app and the member;
//! R's sitrep gives the same reasons (`R/suite.R`). No tauri types here.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::config::BackendKind;
use crate::debug::{self, Level};

/// The suite's manifest in the resources folder. A resources folder that
/// holds it runs as a suite.
pub const APPS_MANIFEST_FILE: &str = "apps-manifest.json";
/// The `schema_version` the R package writes.
pub const SCHEMA_VERSION: &str = "2";
/// A shinylive app's site when its `serve.site` gives none.
pub const DEFAULT_SITE: &str = "src/shinylive-site";

/// An app's type when neither it nor the manifest gives one.
const DEFAULT_TYPE: &str = "r-shiny";
/// The longest id the rules allow. Ids are ASCII, so bytes are characters.
const MAX_ID_LEN: usize = 64;
/// The names Windows refuses for a file or folder, in any case.
const WINDOWS_DEVICE_NAMES: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];
/// The reasons for each part of the rule, after `id` or `serve.subdir "<s>"`.
const ID_PATTERN_PROBLEM: &str = "cannot name a folder and a web address";
const ID_SHINYLIVE_PROBLEM: &str = "is reserved for the files every shinylive app shares";
const ID_WINDOWS_PROBLEM: &str = "is a reserved file name on Windows";
/// The refusal for an `apps` that is missing, not an array, or empty.
const NO_APPS: &str = "apps must be a list of one or more apps";

/// A JSON object's members.
type Object = Map<String, Value>;

/// How an app runs, and where from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Serve {
    /// By R or Python outside a container (a system, bundled or downloaded
    /// runtime), from `folder`.
    Native { folder: PathBuf },
    /// In the suite's container, from a copy of `folder`.
    Container { folder: PathBuf },
    /// From the folder `subdir` of the suite's one shinylive site.
    Shinylive { subdir: String },
}

/// One app of the suite, with the fallbacks applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SuiteApp {
    pub id: String,
    pub name: String,
    /// `type`, else the manifest's `default_type`, else `r-shiny`.
    pub app_type: String,
    /// `serve.runtime_strategy`, else the app's, else the manifest's.
    pub strategy: String,
    pub serve: Serve,
}

impl SuiteApp {
    /// The backend that runs the app: native R for a native app whose type
    /// starts with `r-`, native Python for any other native app.
    pub fn backend_kind(&self) -> BackendKind {
        match self.serve {
            Serve::Shinylive { .. } => BackendKind::Shinylive,
            Serve::Container { .. } => BackendKind::Container,
            Serve::Native { .. } if self.app_type.starts_with("r-") => BackendKind::NativeR,
            Serve::Native { .. } => BackendKind::NativePy,
        }
    }
}

/// A suite's apps, as `apps-manifest.json` lists them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppsManifest {
    pub apps: Vec<SuiteApp>,
    /// The one shinylive site, or `None` when no app is a shinylive app.
    pub site: Option<PathBuf>,
    /// The WARN lines about the file's `schema_version`.
    pub warnings: Vec<String>,
}

impl AppsManifest {
    /// The app whose id is exactly `id`.
    pub fn get(&self, id: &str) -> Option<&SuiteApp> {
        self.apps.iter().find(|app| app.id == id)
    }
}

/// Read `apps-manifest.json` in `resources`, logging each warning at WARN.
/// `Ok(None)` when there is no such file; `Err` with the reason when it
/// cannot be read or breaks a rule.
pub fn read_apps_manifest(resources: &Path) -> Result<Option<AppsManifest>, String> {
    let path = resources.join(APPS_MANIFEST_FILE);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot be read: {e}")),
    };
    let manifest = parse_apps_manifest(&text, resources, &path.display().to_string())?;
    for warning in &manifest.warnings {
        debug::log(Level::Warn, warning);
        debug::debug(warning);
    }
    Ok(Some(manifest))
}

/// Read the text of an apps manifest whose folders are under `resources`.
/// `shown` names the file in the warnings.
///
/// The checks run in this order, and the first problem found is the reason:
/// the JSON, the top members, `apps`, then each app in turn (its id, name,
/// text members, `serve`, kind, strategy, folder and subdir), then ids equal
/// ignoring case, then the shinylive sites. A JSON `null` reads as a missing
/// member.
pub fn parse_apps_manifest(
    text: &str,
    resources: &Path,
    shown: &str,
) -> Result<AppsManifest, String> {
    let parsed: Value = serde_json::from_str(text).map_err(|e| format!("not valid JSON: {e}"))?;
    let no_members = Object::new();
    let top = parsed.as_object().unwrap_or(&no_members);

    let warnings = schema_warning(top.get("schema_version"), shown)
        .into_iter()
        .collect();
    let defaults = Defaults {
        app_type: text_member(top, "default_type", "")?,
        strategy: text_member(top, "runtime_strategy", "")?,
    };
    let entries = match top.get("apps") {
        Some(Value::Array(entries)) if !entries.is_empty() => entries,
        _ => return Err(NO_APPS.to_string()),
    };

    let resolved = entries
        .iter()
        .enumerate()
        .map(|(i, entry)| read_app(entry, i + 1, &defaults, resources))
        .collect::<Result<Vec<_>, _>>()?;

    for (later, (app, _)) in resolved.iter().enumerate() {
        if let Some((first, _)) = resolved[..later]
            .iter()
            .find(|(first, _)| first.id.eq_ignore_ascii_case(&app.id))
        {
            return Err(format!(
                r#"apps "{}" and "{}" have ids equal ignoring case"#,
                first.id, app.id
            ));
        }
    }

    let mut site: Option<(&str, &PathBuf)> = None;
    for (app, app_site) in &resolved {
        match (site, app_site) {
            (None, Some(app_site)) => site = Some((app.id.as_str(), app_site)),
            (Some((first, first_site)), Some(app_site)) if app_site != first_site => {
                return Err(format!(
                    r#"apps "{first}" and "{}" name different shinylive sites"#,
                    app.id
                ));
            }
            _ => {}
        }
    }
    let site = site.map(|(_, site)| site.clone());

    let apps = resolved.into_iter().map(|(app, _)| app).collect();
    Ok(AppsManifest {
        apps,
        site,
        warnings,
    })
}

/// The error the app shows for a refused manifest.
pub fn refusal_text(reason: &str) -> String {
    format!("{APPS_MANIFEST_FILE}: {reason}")
}

/// The folder a `serve.path`, `serve.site` or `path` value names under
/// `resources`, or `None` when the value is refused.
///
/// The value is split on `/`. It is refused when a segment is empty (so an
/// empty value, a leading `/` or a doubled one), `.` or `..`, or holds `\`,
/// `:` or NUL. A first segment that is exactly `src` is dropped, since the
/// values keep shinyelectron's `src/` folder, and a value with no segment
/// left is refused: it would name the resources folder itself.
pub fn resource_folder(value: &str, resources: &Path) -> Option<PathBuf> {
    let mut segments: Vec<&str> = value.split('/').collect();
    let refused = |segment: &&str| {
        segment.is_empty()
            || *segment == "."
            || *segment == ".."
            || segment.contains(['\\', ':', '\0'])
    };
    if segments.iter().any(refused) {
        return None;
    }
    if segments.first() == Some(&"src") {
        segments.remove(0);
    }
    if segments.is_empty() {
        return None;
    }
    Some(
        segments
            .iter()
            .fold(resources.to_path_buf(), |path, segment| path.join(segment)),
    )
}

/// The part of the id rule that `id` breaks, as the manifest's reasons word
/// it, or `None` when it fits: 1 to 64 ASCII letters, digits, `_` or `-`,
/// starting with a letter or digit; not `shinylive` and not a Windows device
/// name, in any case.
pub fn app_id_problem(id: &str) -> Option<&'static str> {
    let fits = id.len() <= MAX_ID_LEN
        && id.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !fits {
        Some(ID_PATTERN_PROBLEM)
    } else if id.eq_ignore_ascii_case("shinylive") {
        Some(ID_SHINYLIVE_PROBLEM)
    } else if WINDOWS_DEVICE_NAMES
        .iter()
        .any(|name| id.eq_ignore_ascii_case(name))
    {
        Some(ID_WINDOWS_PROBLEM)
    } else {
        None
    }
}

/// The manifest's own `default_type` and `runtime_strategy`, which an app
/// falls back on.
struct Defaults<'a> {
    app_type: Option<&'a str>,
    strategy: Option<&'a str>,
}

/// How an app is served, as `serve.kind` names it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Shinylive,
    Container,
    Native,
}

impl Kind {
    fn from_text(text: &str) -> Option<Kind> {
        match text {
            "shinylive" => Some(Kind::Shinylive),
            "container" => Some(Kind::Container),
            "native" => Some(Kind::Native),
            _ => None,
        }
    }

    /// The kind of an app with no `serve.kind`, from its own
    /// `runtime_strategy`.
    fn from_strategy(strategy: Option<&str>) -> Kind {
        match strategy {
            Some("shinylive") => Kind::Shinylive,
            Some("container") => Kind::Container,
            _ => Kind::Native,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Kind::Shinylive => "shinylive",
            Kind::Container => "container",
            Kind::Native => "native",
        }
    }

    /// Whether an app of this kind can run with `strategy`.
    fn fits(self, strategy: &str) -> bool {
        match self {
            Kind::Shinylive => strategy == "shinylive",
            Kind::Container => strategy == "container",
            Kind::Native => matches!(strategy, "system" | "bundled" | "auto-download"),
        }
    }
}

/// The WARN line for a `schema_version` other than [`SCHEMA_VERSION`]. A
/// missing, `null` or empty one gets the "has no schema version" line, and
/// any other value is shown as JSON.
fn schema_warning(version: Option<&Value>, shown: &str) -> Option<String> {
    match version {
        None | Some(Value::Null) => Some(no_schema_line(shown)),
        Some(Value::String(text)) if text.is_empty() => Some(no_schema_line(shown)),
        Some(Value::String(text)) if text == SCHEMA_VERSION => None,
        Some(other) => Some(format!(
            r#"{shown} has schema version {other}, expected "{SCHEMA_VERSION}"; reading it anyway"#
        )),
    }
}

fn no_schema_line(shown: &str) -> String {
    format!(r#"{shown} has no schema version (expected "{SCHEMA_VERSION}"); reading it anyway"#)
}

/// The member `name` of `object` as text: `None` when it is missing or
/// `null`, and the refusal `<prefix><name> is not text` for any other type.
fn text_member<'a>(
    object: &'a Object,
    name: &str,
    prefix: &str,
) -> Result<Option<&'a str>, String> {
    match object.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(_) => Err(format!("{prefix}{name} is not text")),
    }
}

/// Read the `n`th app (from 1), with its shinylive site when it has one.
fn read_app(
    entry: &Value,
    n: usize,
    defaults: &Defaults<'_>,
    resources: &Path,
) -> Result<(SuiteApp, Option<PathBuf>), String> {
    let no_members = Object::new();
    let entry = entry.as_object().unwrap_or(&no_members);

    let Some(Value::String(id)) = entry.get("id") else {
        return Err(format!("app {n} has no text id"));
    };
    let who = format!(r#"app "{id}""#);
    if let Some(problem) = app_id_problem(id) {
        return Err(format!("{who}: id {problem}"));
    }
    let Some(Value::String(name)) = entry.get("name") else {
        return Err(format!("{who} has no text name"));
    };

    // `description` and `icon` are only checked: the launcher draws its cards
    // from R's own copy of the list.
    let prefix = format!("{who}: ");
    text_member(entry, "description", &prefix)?;
    let app_type = text_member(entry, "type", &prefix)?;
    let own_strategy = text_member(entry, "runtime_strategy", &prefix)?;
    text_member(entry, "icon", &prefix)?;
    let path = text_member(entry, "path", &prefix)?;

    let serve = match entry.get("serve") {
        None | Some(Value::Null) => &no_members,
        Some(Value::Object(serve)) => serve,
        Some(_) => return Err(format!("{who}: serve is not an object")),
    };
    let prefix = format!("{who}: serve.");
    let kind = text_member(serve, "kind", &prefix)?;
    let serve_path = text_member(serve, "path", &prefix)?;
    let serve_site = text_member(serve, "site", &prefix)?;
    let subdir = text_member(serve, "subdir", &prefix)?;
    let serve_strategy = text_member(serve, "runtime_strategy", &prefix)?;

    let kind = match kind {
        None => Kind::from_strategy(own_strategy),
        Some(text) => Kind::from_text(text).ok_or_else(|| {
            format!(r#"{who}: serve.kind "{text}" is not shinylive, container or native"#)
        })?,
    };
    let strategy = serve_strategy.or(own_strategy).or(defaults.strategy);
    let strategy = match strategy {
        Some(strategy) if kind.fits(strategy) => strategy,
        _ => {
            let shown = strategy.map_or_else(|| "none".to_string(), |s| format!(r#""{s}""#));
            return Err(format!(
                r#"{who}: kind "{}" does not fit runtime_strategy {shown}"#,
                kind.name()
            ));
        }
    };

    // A shinylive app runs from the shared site, the others from a folder.
    let places = match kind {
        Kind::Shinylive => vec![("serve.site", Some(serve_site.unwrap_or(DEFAULT_SITE)))],
        Kind::Container | Kind::Native => {
            vec![
                ("serve.path", serve_path),
                ("serve.site", serve_site),
                ("path", path),
            ]
        }
    };
    let Some((member, value)) = places
        .into_iter()
        .find_map(|(member, value)| value.map(|value| (member, value)))
    else {
        return Err(format!("{who}: no serve.path, serve.site or path"));
    };
    let Some(folder) = resource_folder(value, resources) else {
        return Err(format!(
            r#"{who}: {member} "{value}" does not name a folder under resources"#
        ));
    };

    if let Some(subdir) = subdir
        && let Some(problem) = app_id_problem(subdir)
    {
        return Err(format!(r#"{who}: serve.subdir "{subdir}" {problem}"#));
    }

    let (serve, site) = match kind {
        Kind::Shinylive => {
            let subdir = subdir.unwrap_or(id).to_string();
            (Serve::Shinylive { subdir }, Some(folder))
        }
        Kind::Container => (Serve::Container { folder }, None),
        Kind::Native => (Serve::Native { folder }, None),
    };
    let app = SuiteApp {
        id: id.clone(),
        name: name.clone(),
        app_type: app_type
            .or(defaults.app_type)
            .unwrap_or(DEFAULT_TYPE)
            .to_string(),
        strategy: strategy.to_string(),
        serve,
    };
    Ok((app, site))
}

#[cfg(test)]
#[path = "unit_tests/apps_manifest.rs"]
mod tests;
