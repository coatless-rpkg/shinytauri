//! The app's folders under `~/.shinytauri`, its `preferences.json`, and
//! the library choices of the install prompt.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::debug::{self, Level};
use crate::r_launch::Os;
use crate::runtimes::Lang;

/// The slug of an app whose `app_slug` is missing or cannot name a folder.
pub const DEFAULT_SLUG: &str = "default";

/// The folder under the home that holds the wrapper's own files.
const WRAPPER_DIR: &str = ".shinytauri";

/// The preferences file's name in the app's folder.
const PREFERENCES_FILE: &str = "preferences.json";

/// `slug`, when it can name a folder: not empty, `.` or `..`, and only
/// `[A-Za-z0-9._-]`. Otherwise `default`, with a WARN line for a slug that
/// was given.
pub fn slug_or_default(slug: Option<&str>) -> String {
    let Some(slug) = slug else {
        return DEFAULT_SLUG.to_string();
    };
    let safe = !matches!(slug, "" | "." | "..")
        && slug
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if safe {
        slug.to_string()
    } else {
        debug::log(
            Level::Warn,
            &format!("App slug {slug} cannot name a folder; using {DEFAULT_SLUG}"),
        );
        DEFAULT_SLUG.to_string()
    }
}

/// The app's own folder, `<home>/.shinytauri/apps/<slug>`: its preferences,
/// and the working folder of most children.
pub fn app_dir(home: &Path, slug: &str) -> PathBuf {
    home.join(WRAPPER_DIR).join("apps").join(slug)
}

/// `<home>/.shinytauri/apps/<slug>/preferences.json`.
pub fn preferences_path(home: &Path, slug: &str) -> PathBuf {
    app_dir(home, slug).join(PREFERENCES_FILE)
}

/// The app's Python venv, `<home>/.shinytauri/venvs/<slug>`.
pub fn venv_dir(home: &Path, slug: &str) -> PathBuf {
    home.join(WRAPPER_DIR).join("venvs").join(slug)
}

/// The `app-local` library `<name>`, `<home>/.shinytauri/libraries/<name>`: see [`library_name`].
pub fn app_local_library(home: &Path, name: &str) -> PathBuf {
    home.join(WRAPPER_DIR).join("libraries").join(name)
}

/// The name of the `app-local` library of the app whose slug is `slug`: in
/// a suite, `<slug>.python` for a Python app; otherwise `<slug>`.
/// R's slug rule allows no `.`, so the name is never another app's.
pub fn library_name(slug: &str, lang: Lang, suite: bool) -> String {
    if suite && lang == Lang::Python {
        format!("{slug}.python")
    } else {
        slug.to_string()
    }
}

/// The keys of `preferences.json` that hold an app's saved runtime and
/// library choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrefKeys {
    pub runtime_path: &'static str,
    pub lib_path: &'static str,
}

/// The keys an app reads and saves: in a suite, `python_runtime_path` and
/// `python_lib_path` for a Python app, so that it never takes the runtime
/// or library its R apps saved; otherwise `runtime_path` and `lib_path`.
pub fn pref_keys(lang: Lang, suite: bool) -> PrefKeys {
    if suite && lang == Lang::Python {
        PrefKeys {
            runtime_path: "python_runtime_path",
            lib_path: "python_lib_path",
        }
    } else {
        PrefKeys {
            runtime_path: "runtime_path",
            lib_path: "lib_path",
        }
    }
}

/// The two values the wrapper reads from `preferences.json`, under the
/// [`PrefKeys`] it reads them by.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preferences {
    pub lib_path: Option<String>,
    pub runtime_path: Option<String>,
}

/// The preferences in `path` under `keys`. A missing file, one that
/// cannot be read or parsed, or one that is not a JSON object reads as
/// none; a key that is not a string reads as unset.
pub fn read_preferences(path: &Path, keys: PrefKeys) -> Preferences {
    let Some(object) = read_object(path) else {
        return Preferences::default();
    };
    let string = |key: &str| object.get(key).and_then(Value::as_str).map(str::to_string);
    Preferences {
        lib_path: string(keys.lib_path),
        runtime_path: string(keys.runtime_path),
    }
}

/// The JSON object in `path`, if it holds one.
fn read_object(path: &Path) -> Option<Map<String, Value>> {
    let bytes = fs::read(path).ok()?;
    match serde_json::from_slice(&bytes).ok()? {
        Value::Object(object) => Some(object),
        _ => None,
    }
}

/// Set one key of the preferences in `path`, keeping every other key, the
/// unknown ones included. The JSON is two spaces deep with no newline
/// at the end, and is written by [`write_replacing`].
///
/// Returns `true` when it replaced a file that existed but did not hold a
/// readable JSON object; the caller logs `Replacing unreadable preferences
/// <path>` at WARN.
pub fn save_preference(path: &Path, key: &str, value: &str) -> io::Result<bool> {
    let (mut object, replaced) = match read_object(path) {
        Some(object) => (object, false),
        None => (Map::new(), path.exists()),
    };
    object.insert(key.to_string(), Value::String(value.to_string()));
    let text = serde_json::to_string_pretty(&Value::Object(object)).map_err(io::Error::other)?;
    write_replacing(path, text.as_bytes())?;
    Ok(replaced)
}

/// Write `bytes` to `path`, whose folder is created first. They go to
/// `.<file name>.<pid>.tmp` in the same folder, which is then renamed over
/// the file, so a crash never leaves half a file.
pub(crate) fn write_replacing(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let mut tmp_name = OsString::from(".");
    tmp_name.push(path.file_name().unwrap_or_default());
    tmp_name.push(format!(".{}.tmp", std::process::id()));
    let tmp = dir.join(tmp_name);
    let written = write_synced(&tmp, bytes).and_then(|()| fs::rename(&tmp, path));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

/// Write `bytes` to a new or emptied `path` and flush it to the disk, so the
/// rename that follows never exposes an empty file after a power cut.
fn write_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Where packages are installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LibTarget {
    /// R's default library, or for Python the venv.
    System,
    /// A folder: `app-local` or a custom path.
    Folder(PathBuf),
}

/// What a library choice is resolved against.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibContext {
    /// The wrapper home: `~` of a custom path, and the `app-local` root.
    pub home: PathBuf,
    pub slug: String,
    pub lang: Lang,
    pub os: Os,
    /// The app is one of a suite's, which names a Python app's own library.
    pub suite: bool,
}

/// The library a choice names. After trimming, an empty choice or
/// `system` is [`LibTarget::System`] and `app-local` is the app's own
/// library, named by [`library_name`]. Anything else is a custom path, its
/// leading `~` or `~/` replaced by the home. The custom path must be a full
/// path for `ctx.os` and must hold no control character, no `\` on macOS or
/// Linux, and for a Python app no `PYTHONPATH` separator (`:`, or `;` on
/// Windows); otherwise the error is `The custom library folder must be a
/// full path: <choice as sent>`.
pub fn resolve_lib_choice(choice: &str, ctx: &LibContext) -> Result<LibTarget, String> {
    let trimmed = choice.trim();
    match trimmed {
        "" | "system" => return Ok(LibTarget::System),
        "app-local" => {
            let name = library_name(&ctx.slug, ctx.lang, ctx.suite);
            return Ok(LibTarget::Folder(app_local_library(&ctx.home, &name)));
        }
        _ => {}
    }
    let separator = match ctx.os {
        Os::Windows => ';',
        Os::Mac | Os::Linux => ':',
    };
    let refused = trimmed.chars().any(|c| {
        c.is_control()
            || (c == '\\' && ctx.os != Os::Windows)
            || (c == separator && ctx.lang == Lang::Python)
    });
    let path = expand_home(trimmed, &ctx.home);
    if refused || !is_full_path(&path, ctx.os) {
        return Err(format!(
            "The custom library folder must be a full path: {choice}"
        ));
    }
    Ok(LibTarget::Folder(path))
}

/// `path` with a leading `~` or `~/` replaced by `home`. The separators after
/// `~` are dropped before joining, as joining a rooted path would drop the
/// home.
fn expand_home(path: &str, home: &Path) -> PathBuf {
    if path == "~" {
        return home.to_path_buf();
    }
    match path.strip_prefix("~/") {
        Some(rest) => home.join(rest.trim_start_matches(['/', '\\'])),
        None => PathBuf::from(path),
    }
}

/// Whether `path` is a full path on `os`. Judged from the text, so a choice
/// reads the same whichever system the tests run on: on macOS and Linux it
/// starts with `/`; on Windows it starts with a drive and a separator
/// (`C:\`, `C:/`) or with two separators (`\\server\share`).
fn is_full_path(path: &Path, os: Os) -> bool {
    let bytes = path.as_os_str().as_encoded_bytes();
    let separator = |b: &u8| matches!(b, b'/' | b'\\');
    match os {
        Os::Mac | Os::Linux => bytes.first() == Some(&b'/'),
        Os::Windows => match bytes {
            [drive, b':', next, ..] => drive.is_ascii_alphabetic() && separator(next),
            [first, second, ..] => separator(first) && separator(second),
            _ => false,
        },
    }
}

/// Create a library folder and its parents.
pub fn create_library(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir)
        .map_err(|e| format!("Could not create the library folder {}: {e}", dir.display()))
}

/// The library choice that holds without asking, with its text: the saved
/// `lib_path`, else `backend_config.lib_path`, as shinyelectron's
/// `resolveLibPath` takes them; an empty value is no choice. A value that
/// [`resolve_lib_choice`] refuses is ignored with the WARN line `Ignoring
/// saved library <path>: <reason>` and reads as none.
pub fn saved_lib_choice(
    prefs: &Preferences,
    config_lib_path: Option<&str>,
    ctx: &LibContext,
) -> Option<(String, LibTarget)> {
    [prefs.lib_path.as_deref(), config_lib_path]
        .into_iter()
        .flatten()
        .filter(|choice| !choice.is_empty())
        .find_map(|choice| match resolve_lib_choice(choice, ctx) {
            Ok(target) => Some((choice.to_string(), target)),
            Err(reason) => {
                debug::log(
                    Level::Warn,
                    &format!("Ignoring saved library {choice}: {reason}"),
                );
                None
            }
        })
}

#[cfg(test)]
#[path = "unit_tests/preferences.rs"]
mod tests;
