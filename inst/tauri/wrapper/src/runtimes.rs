//! Finding bundled, cached and system runtimes, R and Python, on disk.
//!
//! Folders are listed in name order, and a folder that cannot be read
//! is skipped, as `r_candidates` does.

use std::env;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use crate::r_launch::{Os, folder_names, rscript_command, starts_with_version};

/// The language of a runtime.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    R,
    Python,
}

impl Lang {
    /// The name in messages: `R` or `Python`.
    pub fn name(self) -> &'static str {
        match self {
            Lang::R => "R",
            Lang::Python => "Python",
        }
    }

    /// The name in `runtime-manifest.json`'s `language`: `r` or `python`.
    pub fn id(self) -> &'static str {
        match self {
            Lang::R => "r",
            Lang::Python => "python",
        }
    }

    /// The folder under `runtime/` that a bundled runtime sits in.
    pub fn folder(self) -> &'static str {
        match self {
            Lang::R => "R",
            Lang::Python => "Python",
        }
    }
}

/// Where the runtime a start uses came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeSource {
    /// Inside the app, under `<resources>/runtime`.
    Bundled,
    /// Downloaded into the runtime manifest's `install_path`, now or before.
    Downloaded,
    /// Installed on the system: on the PATH, in a common location, saved or
    /// picked.
    System,
}

/// A runtime found in a common location: its executable, `Rscript` or
/// `python3`, and the version it gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub version: String,
    pub path: PathBuf,
}

/// The Python executable's name in a runtime folder.
pub fn python_exe(os: Os) -> &'static str {
    match os {
        Os::Windows => "python.exe",
        Os::Mac | Os::Linux => "python3",
    }
}

/// The bundled `Rscript` in `runtime_dir` (`<resources>/runtime/R`), with the
/// `runtime_found` message for it (runtimes:30). For each folder E in it:
/// each `E/portable-r-*/bin/<Rscript>`, giving `Found bundled R:
/// <portable-r-* name>`; then `E/bin/<Rscript>`, giving `Found bundled R`.
/// The R side's `runtime/R/portable-r-<v>-<os>-<arch>/bin/Rscript` is found
/// by the second form (runtimes:91).
pub fn bundled_r(runtime_dir: &Path, os: Os) -> Option<(PathBuf, String)> {
    let rscript = rscript_command(os);
    for entry in subfolders(runtime_dir) {
        for name in portable_r_names(&entry) {
            let path = under(&entry, &[&name, "bin", rscript]);
            if path.exists() {
                return Some((path, format!("Found bundled R: {name}")));
            }
        }
        let path = under(&entry, &["bin", rscript]);
        if path.exists() {
            return Some((path, "Found bundled R".to_string()));
        }
    }
    None
}

/// The bundled Python in `runtime_dir` (`<resources>/runtime/Python`)
/// (runtimes:55). For each folder E in it: `E/python/bin/<exe>`,
/// `E/python/bin/python`, `E/python/<exe>`, `E/bin/<exe>`, `E/bin/python`,
/// `E/<exe>`, `E/install/bin/<exe>`; then `runtime_dir/bin/<exe>`.
pub fn bundled_python(runtime_dir: &Path, os: Os) -> Option<PathBuf> {
    let exe = python_exe(os);
    let forms: [&[&str]; 7] = [
        &["python", "bin", exe],
        &["python", "bin", "python"],
        &["python", exe],
        &["bin", exe],
        &["bin", "python"],
        &[exe],
        &["install", "bin", exe],
    ];
    subfolders(runtime_dir)
        .iter()
        .flat_map(|entry| forms.iter().map(|form| under(entry, form)))
        .chain([under(runtime_dir, &["bin", exe])])
        .find(|path| path.exists())
}

/// The runtime already downloaded into `install_path`, if any
/// (runtimes:105-111).
/// - R on Windows and macOS: each `portable-r-*/bin/<Rscript>`, then
///   `bin/<Rscript>`. R on Linux: `bin/Rscript` only.
/// - Python: for each folder d, `d/bin/<exe>`, `d/<exe>`,
///   `d/install/bin/<exe>`; then `bin/<exe>` and `<exe>`.
pub fn cached_executable(lang: Lang, install_path: &Path, os: Os) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    match lang {
        Lang::R => {
            let rscript = rscript_command(os);
            if os != Os::Linux {
                for name in portable_r_names(install_path) {
                    candidates.push(under(install_path, &[&name, "bin", rscript]));
                }
            }
            candidates.push(under(install_path, &["bin", rscript]));
        }
        Lang::Python => {
            let exe = python_exe(os);
            for dir in subfolders(install_path) {
                candidates.push(under(&dir, &["bin", exe]));
                candidates.push(dir.join(exe));
                candidates.push(under(&dir, &["install", "bin", exe]));
            }
            candidates.push(under(install_path, &["bin", exe]));
            candidates.push(install_path.join(exe));
        }
    }
    candidates.into_iter().find(|path| path.exists())
}

/// The commands tried on the PATH, in order (runtimes:57).
pub fn python_path_commands(os: Os) -> &'static [&'static str] {
    match os {
        Os::Windows => &["python.exe"],
        Os::Mac | Os::Linux => &["python3", "python"],
    }
}

/// Where [`python_locations`] looks on each system (runtimes:58).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PythonRoots {
    /// The Windows Store's `python.exe` alias.
    pub windows_store: Option<PathBuf>,
    /// Folders holding one folder per Python install.
    pub windows_dirs: Vec<PathBuf>,
    /// Python paths on macOS, in the order they are tried.
    pub mac_fixed: Vec<PathBuf>,
    /// Python paths on Linux, in the order they are tried.
    pub linux_fixed: Vec<PathBuf>,
}

impl PythonRoots {
    /// The places shinyelectron searches.
    pub fn system() -> PythonRoots {
        let (windows_store, windows_dirs) = windows_python_roots(
            env::var_os("LOCALAPPDATA").as_deref(),
            env::var_os("ProgramFiles").as_deref(),
            env::var_os("ProgramFiles(x86)").as_deref(),
        );
        PythonRoots {
            windows_store,
            windows_dirs,
            mac_fixed: vec![
                PathBuf::from("/opt/homebrew/bin/python3"),
                PathBuf::from("/usr/local/bin/python3"),
                PathBuf::from("/Library/Frameworks/Python.framework/Versions/Current/bin/python3"),
            ],
            linux_fixed: vec![
                PathBuf::from("/usr/bin/python3"),
                PathBuf::from("/usr/local/bin/python3"),
            ],
        }
    }
}

/// The Windows Store alias `<LOCALAPPDATA>\Microsoft\WindowsApps\python.exe`,
/// and the folders `<LOCALAPPDATA>\Programs\Python`, `<ProgramFiles>\Python`
/// and `<ProgramFiles(x86)>\Python`. A `ProgramFiles` variable that is unset
/// or empty gives its usual value; an unset or empty `LOCALAPPDATA` leaves
/// out the two paths under it, where shinyelectron would search a relative
/// path (afb9f1e:inst/electron/backends/native-py.js:66-73).
fn windows_python_roots(
    local_app_data: Option<&OsStr>,
    program_files: Option<&OsStr>,
    program_files_x86: Option<&OsStr>,
) -> (Option<PathBuf>, Vec<PathBuf>) {
    let local = local_app_data.filter(|v| !v.is_empty()).map(Path::new);
    let store = local.map(|local| under(local, &["Microsoft", "WindowsApps", "python.exe"]));
    let mut dirs: Vec<PathBuf> = local
        .map(|local| under(local, &["Programs", "Python"]))
        .into_iter()
        .collect();
    for (value, usual) in [
        (program_files, r"C:\Program Files"),
        (program_files_x86, r"C:\Program Files (x86)"),
    ] {
        let base = value.filter(|v| !v.is_empty()).unwrap_or(OsStr::new(usual));
        dirs.push(Path::new(base).join("Python"));
    }
    (store, dirs)
}

/// The text of the DEBUG line sent beside a bundled `runtime_found`, naming
/// the full path.
pub fn bundled_debug_line(lang: Lang, exe: &Path) -> String {
    format!("Found bundled {}: {}", lang.name(), exe.display())
}

/// Whether a folder in a Windows Python root holds a Python install:
/// `/^Python\d/i` or `/^\d+\.\d+/`. The name is never read as a version.
pub fn windows_python_folder(name: &str) -> bool {
    let bytes = name.as_bytes();
    let python =
        bytes.len() > 6 && bytes[..6].eq_ignore_ascii_case(b"python") && bytes[6].is_ascii_digit();
    python || starts_with_version(name)
}

/// The Pythons in the common locations of `os` that exist, in
/// shinyelectron's order (runtimes:58):
/// - Windows: the Store alias, which counts when `Path::try_exists()` says
///   so, since `exists()` cannot see an app execution alias; then, in
///   each folder of `windows_dirs`, each folder [`windows_python_folder`]
///   accepts that holds `python.exe`, in name order.
/// - macOS and Linux: each fixed path that exists.
pub fn python_locations(os: Os, roots: &PythonRoots) -> Vec<PathBuf> {
    match os {
        Os::Windows => {
            let store = roots
                .windows_store
                .iter()
                .filter(|store| matches!(store.try_exists(), Ok(true)))
                .cloned();
            let installs = roots.windows_dirs.iter().flat_map(|dir| {
                folder_names(dir)
                    .into_iter()
                    .filter(|name| windows_python_folder(name))
                    .map(move |name| under(dir, &[&name, "python.exe"]))
                    .filter(|path| path.exists())
            });
            store.chain(installs).collect()
        }
        Os::Mac => existing(&roots.mac_fixed),
        Os::Linux => existing(&roots.linux_fixed),
    }
}

/// The variables a child process of a runtime from `source` gets, a `None`
/// value removing the variable. A bundled or downloaded R runs without
/// `R_ENVIRON` and `R_PROFILE`, so its own `Rprofile.site` runs; a bundled
/// or downloaded Python runs without `PYTHONHOME`, so it loads its own
/// standard library. A system runtime keeps the inherited environment.
/// Started from an AppImage, every runtime but a bundled one also loses
/// what the image's `AppRun` changed ([`appimage_scrub`]).
pub fn child_env(lang: Lang, source: RuntimeSource) -> Vec<(OsString, Option<OsString>)> {
    let removed: &[&str] = match (lang, source) {
        (_, RuntimeSource::System) => &[],
        (Lang::R, _) => &["R_ENVIRON", "R_PROFILE"],
        (Lang::Python, _) => &["PYTHONHOME"],
    };
    removed
        .iter()
        .map(|name| (OsString::from(name), None))
        .collect()
}

/// The search paths an AppImage's `AppRun` puts folders of the image in
/// front of. tauri-bundler 2.11.0 puts the old AppImageKit `AppRun` in every
/// AppImage (`apprun-old`, `src/bundle/linux/appimage/linuxdeploy.rs`
/// :234-238), which prepends folders under `$APPDIR` to each, leaving a
/// trailing `:` when the old value was unset or empty (AppImageKit
/// `src/AppRun.c`:169-194 at tag 13).
pub const APPRUN_SEARCH_PATHS: [&str; 7] = [
    "PATH",
    "LD_LIBRARY_PATH",
    "PYTHONPATH",
    "XDG_DATA_DIRS",
    "PERLLIB",
    "GSETTINGS_SCHEMA_DIR",
    "QT_PLUGIN_PATH",
];

/// The changes that give a child back the environment the user had before an
/// AppImage's `AppRun` changed it, with `appdir` the `APPDIR` the AppImage
/// runtime sets and `var` reading the environment the child would otherwise
/// get. A system runtime or tool that inherited `AppRun`'s changes could load
/// the image's libraries, built on an older distribution, in place of the
/// user's own; a system Python would look for its standard library in the
/// image.
///
/// With no `appdir`, or an empty one, there are none. Otherwise each of
/// [`APPRUN_SEARCH_PATHS`] that is set loses every entry that is empty,
/// which the dynamic loader reads as the current folder, or lies under
/// `appdir` by path components, and keeps the rest in order; one left with
/// no entry is removed. `PYTHONHOME` is removed when it lies under
/// `appdir`: `AppRun` sets it to `$APPDIR/usr/`. Only the variables that
/// change are given, in that order.
pub fn appimage_scrub(
    appdir: Option<&OsStr>,
    var: impl Fn(&str) -> Option<OsString>,
) -> Vec<(OsString, Option<OsString>)> {
    let Some(appdir) = appdir.filter(|dir| !dir.is_empty()).map(Path::new) else {
        return Vec::new();
    };
    let in_image = |entry: &OsStr| Path::new(entry).starts_with(appdir);
    let mut changes = Vec::new();
    for name in APPRUN_SEARCH_PATHS {
        let Some(value) = var(name) else {
            continue;
        };
        let kept: Vec<&OsStr> = search_path_entries(&value)
            .filter(|entry| !entry.is_empty() && !in_image(entry))
            .collect();
        let scrubbed = join_search_path(&kept);
        if scrubbed.as_deref() != Some(value.as_os_str()) {
            changes.push((OsString::from(name), scrubbed));
        }
    }
    if var("PYTHONHOME").is_some_and(|home| in_image(&home)) {
        changes.push((OsString::from("PYTHONHOME"), None));
    }
    changes
}

/// The entries of a search path, split on `:` as Linux splits them, on
/// every host so that the tests run everywhere.
fn search_path_entries(value: &OsStr) -> impl Iterator<Item = &OsStr> {
    value
        .as_encoded_bytes()
        .split(|&byte| byte == b':')
        .map(|entry| {
            // SAFETY: each `entry` comes from `as_encoded_bytes` and is cut
            // only next to the ASCII `:`, a non-empty UTF-8 substring, where
            // std allows the encoding to be split.
            unsafe { OsStr::from_encoded_bytes_unchecked(entry) }
        })
}

/// `entries` joined by `:`, or `None` when there are none.
fn join_search_path(entries: &[&OsStr]) -> Option<OsString> {
    let (first, rest) = entries.split_first()?;
    let mut value = first.to_os_string();
    for entry in rest {
        value.push(":");
        value.push(entry);
    }
    Some(value)
}

/// `base` joined with each part in turn.
fn under(base: &Path, parts: &[&str]) -> PathBuf {
    parts
        .iter()
        .fold(base.to_path_buf(), |path, part| path.join(part))
}

/// The folders in `dir`, in name order. A link to a folder counts, as
/// Node's `statSync` follows it.
fn subfolders(dir: &Path) -> Vec<PathBuf> {
    folder_names(dir)
        .into_iter()
        .map(|name| dir.join(name))
        .filter(|path| path.is_dir())
        .collect()
}

/// The names in `dir` that start with `portable-r-`, in name order.
fn portable_r_names(dir: &Path) -> Vec<String> {
    folder_names(dir)
        .into_iter()
        .filter(|name| name.starts_with("portable-r-"))
        .collect()
}

/// The paths in `paths` that exist, in order.
fn existing(paths: &[PathBuf]) -> Vec<PathBuf> {
    paths.iter().filter(|path| path.exists()).cloned().collect()
}

#[cfg(test)]
#[path = "unit_tests/runtimes.rs"]
mod tests;
