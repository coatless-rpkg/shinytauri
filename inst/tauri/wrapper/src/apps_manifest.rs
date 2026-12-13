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
mod tests {
    use super::*;

    /// The file the tests name in the warnings.
    const SHOWN: &str = "res/apps-manifest.json";
    /// A shinylive app with id `a`.
    const LIVE: &str = r#"{"id":"a","name":"A","runtime_strategy":"shinylive"}"#;

    /// The resources folder the tests read against.
    fn res() -> PathBuf {
        PathBuf::from("res")
    }

    /// `res` with these segments joined.
    fn under_res(segments: &[&str]) -> PathBuf {
        segments
            .iter()
            .fold(res(), |path, segment| path.join(segment))
    }

    fn parse(json: &str) -> Result<AppsManifest, String> {
        parse_apps_manifest(json, &res(), SHOWN)
    }

    fn reads(json: &str) -> AppsManifest {
        parse(json).unwrap_or_else(|reason| panic!("{json} was refused: {reason}"))
    }

    /// A manifest with schema version "2" and the apps whose JSON texts are
    /// given.
    fn manifest_of(apps: &[&str]) -> String {
        format!(r#"{{"schema_version":"2","apps":[{}]}}"#, apps.join(","))
    }

    /// The parser's own message for `json`.
    fn parser_message(json: &str) -> String {
        serde_json::from_str::<Value>(json).unwrap_err().to_string()
    }

    #[test]
    fn each_rule_refuses_with_its_reason() {
        let cases: Vec<(String, String)> = [
            // Does not parse
            ("{".to_string(), format!("not valid JSON: {}", parser_message("{"))),
            // apps missing, not an array, or empty
            (
                r#"{"schema_version":"2"}"#.to_string(),
                "apps must be a list of one or more apps".to_string(),
            ),
            (
                r#"{"apps":null}"#.to_string(),
                "apps must be a list of one or more apps".to_string(),
            ),
            (
                r#"{"apps":{"a":{}}}"#.to_string(),
                "apps must be a list of one or more apps".to_string(),
            ),
            (
                r#"{"apps":"a"}"#.to_string(),
                "apps must be a list of one or more apps".to_string(),
            ),
            (
                r#"{"apps":[]}"#.to_string(),
                "apps must be a list of one or more apps".to_string(),
            ),
            (
                "[1]".to_string(),
                "apps must be a list of one or more apps".to_string(),
            ),
            // No text id
            (
                manifest_of(&[r#"{"name":"A","runtime_strategy":"shinylive"}"#]),
                "app 1 has no text id".to_string(),
            ),
            (
                manifest_of(&[LIVE, r#"{"id":7,"name":"B","runtime_strategy":"shinylive"}"#]),
                "app 2 has no text id".to_string(),
            ),
            (
                manifest_of(&[r#"{"id":null,"name":"A","runtime_strategy":"shinylive"}"#]),
                "app 1 has no text id".to_string(),
            ),
            (manifest_of(&["1"]), "app 1 has no text id".to_string()),
            // No text name
            (
                manifest_of(&[r#"{"id":"a","runtime_strategy":"shinylive"}"#]),
                r#"app "a" has no text name"#.to_string(),
            ),
            (
                manifest_of(&[r#"{"id":"a","name":null,"runtime_strategy":"shinylive"}"#]),
                r#"app "a" has no text name"#.to_string(),
            ),
            // A member that must be text is not
            (
                manifest_of(&[r#"{"id":"a","name":"A","type":3,"runtime_strategy":"shinylive"}"#]),
                r#"app "a": type is not text"#.to_string(),
            ),
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"shinylive","serve":{"kind":3}}"#,
                ]),
                r#"app "a": serve.kind is not text"#.to_string(),
            ),
            (
                format!(r#"{{"schema_version":"2","default_type":3,"apps":[{LIVE}]}}"#),
                "default_type is not text".to_string(),
            ),
            (
                format!(r#"{{"schema_version":"2","runtime_strategy":{{}},"apps":[{LIVE}]}}"#),
                "runtime_strategy is not text".to_string(),
            ),
            // serve present and not an object
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"shinylive","serve":"x"}"#,
                ]),
                r#"app "a": serve is not an object"#.to_string(),
            ),
            (
                manifest_of(&[r#"{"id":"a","name":"A","runtime_strategy":"shinylive","serve":[]}"#]),
                r#"app "a": serve is not an object"#.to_string(),
            ),
            // id breaks the id rule
            (
                manifest_of(&[r#"{"id":"a b","name":"A","runtime_strategy":"shinylive"}"#]),
                r#"app "a b": id cannot name a folder and a web address"#.to_string(),
            ),
            (
                manifest_of(&[r#"{"id":"ShinyLive","name":"A","runtime_strategy":"shinylive"}"#]),
                r#"app "ShinyLive": id is reserved for the files every shinylive app shares"#
                    .to_string(),
            ),
            (
                manifest_of(&[r#"{"id":"con","name":"A","runtime_strategy":"shinylive"}"#]),
                r#"app "con": id is a reserved file name on Windows"#.to_string(),
            ),
            // serve.subdir breaks the id rule
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"shinylive","serve":{"subdir":"x/y"}}"#,
                ]),
                r#"app "a": serve.subdir "x/y" cannot name a folder and a web address"#.to_string(),
            ),
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"shinylive","serve":{"subdir":"shinylive"}}"#,
                ]),
                r#"app "a": serve.subdir "shinylive" is reserved for the files every shinylive app shares"#
                    .to_string(),
            ),
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"shinylive","serve":{"subdir":"LPT1"}}"#,
                ]),
                r#"app "a": serve.subdir "LPT1" is a reserved file name on Windows"#.to_string(),
            ),
            // Two ids equal ignoring case
            (
                manifest_of(&[LIVE, r#"{"id":"A","name":"B","runtime_strategy":"shinylive"}"#]),
                r#"apps "a" and "A" have ids equal ignoring case"#.to_string(),
            ),
            (
                manifest_of(&[LIVE, LIVE]),
                r#"apps "a" and "a" have ids equal ignoring case"#.to_string(),
            ),
            // Unknown kind
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"shinylive","serve":{"kind":"wasm"}}"#,
                ]),
                r#"app "a": serve.kind "wasm" is not shinylive, container or native"#.to_string(),
            ),
            // Kind and strategy disagree
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"system","serve":{"kind":"shinylive"}}"#,
                ]),
                r#"app "a": kind "shinylive" does not fit runtime_strategy "system""#.to_string(),
            ),
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"bundled","serve":{"kind":"container","path":"src/apps/a"}}"#,
                ]),
                r#"app "a": kind "container" does not fit runtime_strategy "bundled""#.to_string(),
            ),
            (
                manifest_of(&[r#"{"id":"a","name":"A","serve":{"kind":"native","path":"src/apps/a"}}"#]),
                r#"app "a": kind "native" does not fit runtime_strategy none"#.to_string(),
            ),
            // A folder value is refused
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"system","serve":{"path":"src"}}"#,
                ]),
                r#"app "a": serve.path "src" does not name a folder under resources"#.to_string(),
            ),
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"shinylive","serve":{"site":"../site"}}"#,
                ]),
                r#"app "a": serve.site "../site" does not name a folder under resources"#
                    .to_string(),
            ),
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"container","path":"/apps/a"}"#,
                ]),
                r#"app "a": path "/apps/a" does not name a folder under resources"#.to_string(),
            ),
            // A native or container app with no folder
            (
                manifest_of(&[r#"{"id":"a","name":"A","runtime_strategy":"system"}"#]),
                r#"app "a": no serve.path, serve.site or path"#.to_string(),
            ),
            // Two shinylive sites
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"shinylive","serve":{"site":"src/one"}}"#,
                    r#"{"id":"b","name":"B","runtime_strategy":"shinylive","serve":{"site":"src/two"}}"#,
                ]),
                r#"apps "a" and "b" name different shinylive sites"#.to_string(),
            ),
        ]
        .into();
        for (json, reason) in &cases {
            assert_eq!(parse(json).as_ref(), Err(reason), "{json}");
        }
    }

    /// R's sitrep refuses a hand edit that its JSON reader would accept:
    /// comments and a byte-order mark (`R/suite.R`). The wrapper's parser
    /// refuses them too, with its own message.
    #[test]
    fn comments_and_a_byte_order_mark_are_not_json() {
        let one_app = manifest_of(&[LIVE]);
        for json in [
            format!("// added by hand\n{one_app}"),
            one_app.replace(r#""apps":"#, r#"/* one app */ "apps":"#),
            format!("\u{feff}{one_app}"),
        ] {
            let reason = parse(&json).unwrap_err();
            assert_eq!(reason, format!("not valid JSON: {}", parser_message(&json)));
        }
    }

    /// Of two problems, the one found first in this order is given: the top
    /// members, `apps`, then each app (id, name, its text members, `serve`,
    /// kind, strategy, folder, subdir), then the case pairs and the sites.
    #[test]
    fn the_first_problem_in_order_is_given() {
        let cases = [
            (
                r#"{"default_type":3}"#.to_string(),
                "default_type is not text",
            ),
            (
                manifest_of(&[r#"{"id":"a b"}"#]),
                r#"app "a b": id cannot name a folder and a web address"#,
            ),
            (
                manifest_of(&[r#"{"id":"a","name":"A","type":3,"serve":"x"}"#]),
                r#"app "a": type is not text"#,
            ),
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"system","serve":{"kind":"wasm","subdir":"x/y"}}"#,
                ]),
                r#"app "a": serve.kind "wasm" is not shinylive, container or native"#,
            ),
            (
                manifest_of(&[r#"{"id":"a","name":"A","path":"/abs"}"#]),
                r#"app "a": kind "native" does not fit runtime_strategy none"#,
            ),
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"system","path":"/abs","serve":{"subdir":"x/y"}}"#,
                ]),
                r#"app "a": path "/abs" does not name a folder under resources"#,
            ),
            (
                manifest_of(&[LIVE, r#"{"id":"A","runtime_strategy":"shinylive"}"#]),
                r#"app "A" has no text name"#,
            ),
            (
                manifest_of(&[
                    LIVE,
                    r#"{"id":"A","name":"B","runtime_strategy":"shinylive","serve":{"site":"src/two"}}"#,
                ]),
                r#"apps "a" and "A" have ids equal ignoring case"#,
            ),
        ];
        for (json, reason) in &cases {
            assert_eq!(parse(json).unwrap_err(), *reason, "{json}");
        }
    }

    #[test]
    fn a_refusal_names_the_file() {
        assert_eq!(
            refusal_text("app 1 has no text id"),
            "apps-manifest.json: app 1 has no text id"
        );
    }

    #[test]
    fn ids_follow_the_id_rule() {
        let long = "x".repeat(64);
        for id in [
            "a",
            "dashboard",
            "data-explorer",
            "A_1",
            "9lives",
            long.as_str(),
            "com0",
            "COM10",
            "lpt10",
            "console",
        ] {
            assert_eq!(app_id_problem(id), None, "{id}");
        }

        let too_long = "x".repeat(65);
        for id in [
            "dash board",
            "dash.board",
            "-dash",
            "_dash",
            "data/explorer",
            too_long.as_str(),
            "\u{e9}",
            "\u{212a}",
            "",
        ] {
            assert_eq!(
                app_id_problem(id),
                Some("cannot name a folder and a web address"),
                "{id:?}"
            );
        }
        for id in ["shinylive", "ShinyLive"] {
            assert_eq!(
                app_id_problem(id),
                Some("is reserved for the files every shinylive app shares"),
                "{id}"
            );
        }
        for id in ["con", "Nul", "AUX", "PRN", "COM1", "lpt9"] {
            assert_eq!(
                app_id_problem(id),
                Some("is a reserved file name on Windows"),
                "{id}"
            );
        }
    }

    #[test]
    fn kind_strategy_and_type_fall_back_in_order() {
        let manifest = reads(
            r#"{"schema_version":"2","default_type":"py-shiny","runtime_strategy":"bundled","apps":[
                {"id":"live","name":"L","runtime_strategy":"shinylive"},
                {"id":"box","name":"B","runtime_strategy":"container","path":"src/apps/box"},
                {"id":"py","name":"P","path":"src/apps/py"},
                {"id":"own","name":"O","type":"r-shiny","runtime_strategy":"system",
                 "serve":{"path":"src/apps/own","runtime_strategy":"auto-download"}}
            ]}"#,
        );
        let [live, boxed, py, own] = &manifest.apps[..] else {
            panic!("four apps: {:?}", manifest.apps);
        };
        assert_eq!(
            live.serve,
            Serve::Shinylive {
                subdir: "live".to_string()
            }
        );
        assert_eq!(live.backend_kind(), BackendKind::Shinylive);
        assert_eq!(
            boxed.serve,
            Serve::Container {
                folder: under_res(&["apps", "box"])
            }
        );
        assert_eq!(boxed.backend_kind(), BackendKind::Container);
        assert_eq!(
            py.serve,
            Serve::Native {
                folder: under_res(&["apps", "py"])
            }
        );
        assert_eq!(py.strategy, "bundled");
        assert_eq!(py.app_type, "py-shiny");
        assert_eq!(py.backend_kind(), BackendKind::NativePy);
        assert_eq!(own.strategy, "auto-download");
        assert_eq!(own.app_type, "r-shiny");
        assert_eq!(own.backend_kind(), BackendKind::NativeR);

        let manifest = reads(&manifest_of(&[
            r#"{"id":"r","name":"R","runtime_strategy":"system","path":"src/apps/r"}"#,
        ]));
        assert_eq!(manifest.apps[0].app_type, "r-shiny");
        assert_eq!(manifest.apps[0].backend_kind(), BackendKind::NativeR);
    }

    #[test]
    fn a_shinylive_app_reads_site_and_subdir_only() {
        let manifest = reads(&manifest_of(&[
            r#"{"id":"a","name":"A","runtime_strategy":"shinylive","path":"/abs","serve":{"kind":"shinylive","path":"../x"}}"#,
        ]));
        assert_eq!(
            manifest.apps[0].serve,
            Serve::Shinylive {
                subdir: "a".to_string()
            }
        );
        assert_eq!(manifest.site, Some(under_res(&["shinylive-site"])));
    }

    #[test]
    fn unknown_members_are_ignored() {
        let manifest = reads(
            r#"{"schema_version":"2","written_by":{"tool":"x"},"apps":[
                {"id":"a","name":"A","runtime_strategy":"shinylive","serve":{"kind":"shinylive","extra":[1]}}
            ]}"#,
        );
        assert_eq!(manifest.apps.len(), 1);
        assert!(manifest.warnings.is_empty(), "{:?}", manifest.warnings);
    }

    #[test]
    fn a_missing_schema_version_warns_and_reads() {
        for top in ["", r#""schema_version":"","#, r#""schema_version":null,"#] {
            let manifest = reads(&format!(r#"{{{top}"apps":[{LIVE}]}}"#));
            assert_eq!(
                manifest.warnings,
                [
                    r#"res/apps-manifest.json has no schema version (expected "2"); reading it anyway"#
                ],
                "{top}"
            );
            assert_eq!(manifest.apps.len(), 1);
        }
    }

    #[test]
    fn a_one_app_manifest_reads() {
        let manifest = reads(
            r#"{"schema_version":"2","apps":[{"id":"a","name":"A","runtime_strategy":"shinylive"}]}"#,
        );
        assert_eq!(manifest.apps.len(), 1);
        assert_eq!(manifest.site, Some(under_res(&["shinylive-site"])));
        assert!(manifest.warnings.is_empty(), "{:?}", manifest.warnings);
        assert_eq!(manifest.get("a").map(|app| app.name.as_str()), Some("A"));
        assert_eq!(manifest.get("A"), None);
    }

    #[test]
    fn optional_members_may_be_null_or_missing() {
        let manifest = reads(
            r#"{"schema_version":"2","default_type":null,"runtime_strategy":"system","apps":[
                {"id":"a","name":"A","description":null,"icon":null,"serve":null,"type":null,
                 "runtime_strategy":null,"path":"src/apps/a"},
                {"id":"b","name":"B","serve":null,"type":null,"runtime_strategy":"shinylive"}
            ]}"#,
        );
        assert_eq!(
            manifest.apps[0].serve,
            Serve::Native {
                folder: under_res(&["apps", "a"])
            }
        );
        assert_eq!(manifest.apps[0].strategy, "system");
        assert_eq!(manifest.apps[0].app_type, "r-shiny");
        assert_eq!(
            manifest.apps[1].serve,
            Serve::Shinylive {
                subdir: "b".to_string()
            }
        );
        assert_eq!(manifest.apps[1].app_type, "r-shiny");
        assert_eq!(manifest.site, Some(under_res(&["shinylive-site"])));
    }

    #[test]
    fn a_numeric_schema_version_warns_and_reads() {
        let manifest = reads(&format!(r#"{{"schema_version":2,"apps":[{LIVE}]}}"#));
        assert_eq!(
            manifest.warnings,
            [r#"res/apps-manifest.json has schema version 2, expected "2"; reading it anyway"#]
        );
        let manifest = reads(&format!(r#"{{"schema_version":"1","apps":[{LIVE}]}}"#));
        assert_eq!(
            manifest.warnings,
            [r#"res/apps-manifest.json has schema version "1", expected "2"; reading it anyway"#]
        );
    }

    #[test]
    fn members_of_the_wrong_type_are_refused() {
        let cases = [
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"shinylive","serve":{"kind":3}}"#,
                ]),
                r#"app "a": serve.kind is not text"#,
            ),
            (
                manifest_of(&[r#"{"id":"a","name":["a"],"runtime_strategy":"shinylive"}"#]),
                r#"app "a" has no text name"#,
            ),
            (
                manifest_of(&[
                    r#"{"id":"a","name":"A","runtime_strategy":"shinylive","serve":"x"}"#,
                ]),
                r#"app "a": serve is not an object"#,
            ),
            (
                manifest_of(&[r#"{"id":7,"name":"A","runtime_strategy":"shinylive"}"#]),
                "app 1 has no text id",
            ),
            (
                format!(r#"{{"schema_version":"2","default_type":true,"apps":[{LIVE}]}}"#),
                "default_type is not text",
            ),
        ];
        for (json, reason) in &cases {
            assert_eq!(parse(json).unwrap_err(), *reason, "{json}");
        }
    }

    #[test]
    fn no_file_is_no_suite() {
        let resources = tempfile::tempdir().unwrap();
        assert_eq!(read_apps_manifest(resources.path()), Ok(None));
    }

    #[test]
    fn a_file_that_cannot_be_read_is_refused() {
        let resources = tempfile::tempdir().unwrap();
        fs::create_dir(resources.path().join(APPS_MANIFEST_FILE)).unwrap();
        let reason = read_apps_manifest(resources.path()).unwrap_err();
        assert!(reason.starts_with("cannot be read: "), "{reason}");
    }
}
