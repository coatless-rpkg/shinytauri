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
mod tests {
    use super::*;

    /// The context of an app `app` with the home `/h`.
    fn ctx(lang: Lang, os: Os) -> LibContext {
        LibContext {
            home: PathBuf::from("/h"),
            slug: "app".to_string(),
            lang,
            os,
            suite: false,
        }
    }

    /// The keys of every single app.
    fn single_app_keys() -> PrefKeys {
        pref_keys(Lang::R, false)
    }

    /// A new folder holding `preferences.json` with `text`, and the file's
    /// path.
    fn prefs_file(text: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preferences.json");
        fs::write(&path, text).unwrap();
        (dir, path)
    }

    #[test]
    fn paths_under_the_home() {
        let home = Path::new("/h");
        assert_eq!(app_dir(home, "app"), Path::new("/h/.shinytauri/apps/app"));
        assert_eq!(
            preferences_path(home, "app"),
            Path::new("/h/.shinytauri/apps/app/preferences.json")
        );
        assert_eq!(venv_dir(home, "app"), Path::new("/h/.shinytauri/venvs/app"));
        assert_eq!(
            app_local_library(home, "app"),
            Path::new("/h/.shinytauri/libraries/app")
        );
    }

    /// Only a Python app in a suite has keys and a library of its own.
    #[test]
    fn pref_keys_and_library_names() {
        let keys = |runtime_path, lib_path| PrefKeys {
            runtime_path,
            lib_path,
        };
        assert_eq!(pref_keys(Lang::R, true), keys("runtime_path", "lib_path"));
        assert_eq!(
            pref_keys(Lang::Python, true),
            keys("python_runtime_path", "python_lib_path")
        );
        assert_eq!(
            pref_keys(Lang::Python, false),
            keys("runtime_path", "lib_path")
        );
        assert_eq!(library_name("s", Lang::Python, true), "s.python");
        assert_eq!(library_name("s", Lang::Python, false), "s");
        assert_eq!(library_name("s", Lang::R, true), "s");
    }

    #[test]
    fn unsafe_slugs_read_as_default() {
        assert_eq!(DEFAULT_SLUG, "default");
        for slug in [
            None,
            Some(""),
            Some("."),
            Some(".."),
            Some("a/b"),
            Some("my app"),
        ] {
            assert_eq!(slug_or_default(slug), "default", "{slug:?}");
        }
        assert_eq!(slug_or_default(Some("sales-2.0_x")), "sales-2.0_x");
    }

    #[test]
    fn wrong_types_read_as_unset() {
        let (_dir, path) = prefs_file(r#"{"lib_path": 3, "runtime_path": "/r", "theme": "dark"}"#);
        let prefs = read_preferences(&path, single_app_keys());
        assert_eq!(prefs.lib_path, None);
        assert_eq!(prefs.runtime_path.as_deref(), Some("/r"));
        // A suite's Python app reads keys of its own.
        assert_eq!(
            read_preferences(&path, pref_keys(Lang::Python, true)),
            Preferences::default()
        );
    }

    #[test]
    fn non_objects_and_broken_files_read_as_none() {
        for text in ["[]", "null", r#"{"lib_path": "x""#] {
            let (_dir, path) = prefs_file(text);
            assert_eq!(
                read_preferences(&path, single_app_keys()),
                Preferences::default(),
                "{text}"
            );
        }
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(
            read_preferences(&empty.path().join("preferences.json"), single_app_keys()),
            Preferences::default()
        );
    }

    #[test]
    fn a_save_keeps_unknown_keys() {
        let (_dir, path) = prefs_file(r#"{"theme": "dark", "runtime_path": "/r"}"#);
        assert!(!save_preference(&path, "lib_path", "app-local").unwrap());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "{\n  \"lib_path\": \"app-local\",\n  \"runtime_path\": \"/r\",\n  \"theme\": \"dark\"\n}"
        );
    }

    #[test]
    fn a_save_replaces_an_unreadable_file() {
        let (_dir, path) = prefs_file("[]");
        assert!(save_preference(&path, "runtime_path", "/r").unwrap());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "{\n  \"runtime_path\": \"/r\"\n}"
        );
    }

    #[test]
    fn a_save_leaves_no_temp_file() {
        let home = tempfile::tempdir().unwrap();
        // The app's folder does not exist yet: the first save makes it.
        let path = preferences_path(home.path(), "app");
        assert!(!save_preference(&path, "lib_path", "system").unwrap());
        assert!(!save_preference(&path, "runtime_path", "/r").unwrap());
        let names: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["preferences.json"]);
        assert_eq!(
            read_preferences(&path, single_app_keys()),
            Preferences {
                lib_path: Some("system".to_string()),
                runtime_path: Some("/r".to_string()),
            }
        );
    }

    #[test]
    fn library_choices() {
        let mac_r = ctx(Lang::R, Os::Mac);
        let choose = |choice: &str| resolve_lib_choice(choice, &mac_r);
        for choice in ["system", "", "  "] {
            assert_eq!(choose(choice), Ok(LibTarget::System), "{choice:?}");
        }
        let folder = |path: &str| Ok(LibTarget::Folder(PathBuf::from(path)));
        assert_eq!(choose("app-local"), folder("/h/.shinytauri/libraries/app"));
        assert_eq!(choose("~/lib"), folder("/h/lib"));
        assert_eq!(choose("~"), folder("/h"));
        assert_eq!(choose("/opt/lib"), folder("/opt/lib"));
    }

    #[test]
    fn custom_paths_that_are_refused() {
        let cases = [
            ("lib", ctx(Lang::R, Os::Mac)),
            ("./lib", ctx(Lang::R, Os::Mac)),
            ("/a\u{7}b", ctx(Lang::R, Os::Mac)),
            ("/a\\b", ctx(Lang::R, Os::Mac)),
            ("/a:b", ctx(Lang::Python, Os::Mac)),
            ("C:\\a;b", ctx(Lang::Python, Os::Windows)),
        ];
        for (given, ctx) in cases {
            assert_eq!(
                resolve_lib_choice(given, &ctx),
                Err(format!(
                    "The custom library folder must be a full path: {given}"
                )),
                "{given:?}"
            );
        }
    }

    #[test]
    fn a_colon_is_fine_for_r() {
        assert_eq!(
            resolve_lib_choice("/a:b", &ctx(Lang::R, Os::Mac)),
            Ok(LibTarget::Folder(PathBuf::from("/a:b")))
        );
    }

    #[test]
    fn windows_paths_are_judged_as_windows_paths() {
        let windows_r = ctx(Lang::R, Os::Windows);
        for given in [
            "C:\\R libs",
            "C:/R libs",
            "\\\\server\\share\\lib",
            "C:\\a;b",
        ] {
            assert_eq!(
                resolve_lib_choice(given, &windows_r),
                Ok(LibTarget::Folder(PathBuf::from(given))),
                "{given:?}"
            );
        }
        for given in ["C:lib", "\\lib", "/lib"] {
            assert!(resolve_lib_choice(given, &windows_r).is_err(), "{given:?}");
        }
    }

    #[test]
    fn a_bad_saved_path_is_ignored() {
        let prefs = Preferences {
            lib_path: Some("relative/lib".to_string()),
            runtime_path: None,
        };
        let ctx = ctx(Lang::R, Os::Mac);
        assert_eq!(saved_lib_choice(&prefs, None, &ctx), None);
        // Ignored, it leaves the configured choice to act.
        assert_eq!(
            saved_lib_choice(&prefs, Some("app-local"), &ctx),
            Some((
                "app-local".to_string(),
                LibTarget::Folder(app_local_library(Path::new("/h"), "app"))
            ))
        );
    }

    #[test]
    fn the_config_lib_path_is_the_second_choice() {
        let ctx = ctx(Lang::R, Os::Mac);
        let none = Preferences::default();
        assert_eq!(
            saved_lib_choice(&none, Some("app-local"), &ctx),
            Some((
                "app-local".to_string(),
                LibTarget::Folder(app_local_library(Path::new("/h"), "app"))
            ))
        );
        let saved = Preferences {
            lib_path: Some("system".to_string()),
            runtime_path: None,
        };
        assert_eq!(
            saved_lib_choice(&saved, Some("app-local"), &ctx),
            Some(("system".to_string(), LibTarget::System))
        );
        // An empty value is no choice, as `resolveLibPath`'s `if` reads it.
        let empty = Preferences {
            lib_path: Some(String::new()),
            runtime_path: None,
        };
        assert_eq!(saved_lib_choice(&empty, Some(""), &ctx), None);
        assert_eq!(saved_lib_choice(&none, None, &ctx), None);
    }

    #[test]
    fn create_library_reports_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        fs::write(&file, "").unwrap();
        let under_a_file = file.join("lib");
        let err = create_library(&under_a_file).unwrap_err();
        let start = format!(
            "Could not create the library folder {}: ",
            under_a_file.display()
        );
        assert!(err.starts_with(&start), "{err}");

        let nested = dir.path().join("a").join("b");
        assert_eq!(create_library(&nested), Ok(()));
        assert!(nested.is_dir());
    }
}
