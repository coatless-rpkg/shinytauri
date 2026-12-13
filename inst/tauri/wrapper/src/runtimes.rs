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
mod tests {
    use super::*;
    use std::fs;

    const ALL_OS: [Os; 3] = [Os::Windows, Os::Mac, Os::Linux];

    /// Make an empty file at `path`, with its folders.
    fn touch(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }

    #[test]
    fn lang_names() {
        assert_eq!(Lang::R.name(), "R");
        assert_eq!(Lang::R.id(), "r");
        assert_eq!(Lang::R.folder(), "R");
        assert_eq!(Lang::Python.name(), "Python");
        assert_eq!(Lang::Python.id(), "python");
        assert_eq!(Lang::Python.folder(), "Python");
    }

    #[test]
    fn bundled_r_finds_the_layout_the_r_side_writes() {
        for os in ALL_OS {
            let tmp = tempfile::tempdir().unwrap();
            let runtime = under(tmp.path(), &["runtime", "R"]);
            fs::create_dir_all(runtime.join("library")).unwrap();
            let rscript = under(
                &runtime,
                &["portable-r-4.6.2-macos-arm64", "bin", rscript_command(os)],
            );
            touch(&rscript);
            assert_eq!(
                bundled_r(&runtime, os),
                Some((rscript, "Found bundled R".to_string())),
                "{os:?}"
            );
        }
    }

    #[test]
    fn bundled_r_prefers_a_portable_r_child() {
        let tmp = tempfile::tempdir().unwrap();
        let runtime = under(tmp.path(), &["runtime", "R"]);
        let portable = under(&runtime, &["x", "portable-r-4.6.2", "bin", "Rscript"]);
        touch(&portable);
        touch(&under(&runtime, &["x", "bin", "Rscript"]));
        assert_eq!(
            bundled_r(&runtime, Os::Mac),
            Some((portable, "Found bundled R: portable-r-4.6.2".to_string()))
        );
    }

    #[test]
    fn bundled_r_skips_files_and_empty_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let runtime = under(tmp.path(), &["runtime", "R"]);
        assert_eq!(bundled_r(&runtime, Os::Mac), None, "no runtime folder");
        touch(&runtime.join("readme"));
        fs::create_dir_all(runtime.join("a")).unwrap();
        assert_eq!(bundled_r(&runtime, Os::Mac), None);
        // An Rscript for another system does not count.
        touch(&under(&runtime, &["b", "bin", "Rscript"]));
        assert_eq!(bundled_r(&runtime, Os::Windows), None);
    }

    /// The seven places in each folder of `runtime/Python`, in order
    /// (runtimes:55).
    fn python_forms(exe: &str) -> [Vec<&str>; 7] {
        [
            vec!["python", "bin", exe],
            vec!["python", "bin", "python"],
            vec!["python", exe],
            vec!["bin", exe],
            vec!["bin", "python"],
            vec![exe],
            vec!["install", "bin", exe],
        ]
    }

    #[test]
    fn bundled_python_tries_the_seven_forms_in_order() {
        for os in ALL_OS {
            let exe = python_exe(os);
            let forms = python_forms(exe);
            for first in 0..forms.len() {
                let tmp = tempfile::tempdir().unwrap();
                let runtime = under(tmp.path(), &["runtime", "Python"]);
                // `a` sorts before the `bin` folder the flat layout makes.
                let entry = runtime.join("a");
                for form in &forms[first..] {
                    touch(&under(&entry, form));
                }
                touch(&under(&runtime, &["bin", exe]));
                assert_eq!(
                    bundled_python(&runtime, os),
                    Some(under(&entry, &forms[first])),
                    "{os:?}, form {first}"
                );
            }
        }
    }

    #[test]
    fn bundled_python_falls_back_to_the_flat_bin() {
        for os in ALL_OS {
            let tmp = tempfile::tempdir().unwrap();
            let runtime = under(tmp.path(), &["runtime", "Python"]);
            assert_eq!(bundled_python(&runtime, os), None, "{os:?}: no folder");
            let flat = under(&runtime, &["bin", python_exe(os)]);
            touch(&flat);
            // The folder `bin` is also an entry, whose `<exe>` form is the
            // same file, as in shinyelectron.
            assert_eq!(bundled_python(&runtime, os), Some(flat), "{os:?}");
        }
    }

    #[test]
    fn bundled_python_finds_the_layout_the_r_side_writes() {
        let tmp = tempfile::tempdir().unwrap();
        let runtime = under(tmp.path(), &["runtime", "Python"]);
        fs::create_dir_all(under(&runtime, &["lib", "python", "site-packages"])).unwrap();
        let unix = under(&runtime, &["python", "bin", "python3"]);
        touch(&unix);
        let windows = under(&runtime, &["python", "python.exe"]);
        touch(&windows);
        assert_eq!(bundled_python(&runtime, Os::Mac), Some(unix.clone()));
        assert_eq!(bundled_python(&runtime, Os::Linux), Some(unix));
        assert_eq!(bundled_python(&runtime, Os::Windows), Some(windows));
    }

    #[test]
    fn cached_r_on_linux_checks_only_bin() {
        let tmp = tempfile::tempdir().unwrap();
        let install = tmp.path().join("install");
        touch(&under(&install, &["portable-r-4.6.2", "bin", "Rscript"]));
        assert_eq!(cached_executable(Lang::R, &install, Os::Linux), None);
        let flat = under(&install, &["bin", "Rscript"]);
        touch(&flat);
        assert_eq!(cached_executable(Lang::R, &install, Os::Linux), Some(flat));
    }

    #[test]
    fn cached_r_prefers_portable_r_children() {
        for os in [Os::Windows, Os::Mac] {
            let tmp = tempfile::tempdir().unwrap();
            let install = tmp.path().join("install");
            assert_eq!(cached_executable(Lang::R, &install, os), None, "{os:?}");
            let flat = under(&install, &["bin", rscript_command(os)]);
            touch(&flat);
            assert_eq!(
                cached_executable(Lang::R, &install, os),
                Some(flat),
                "{os:?}"
            );
            let portable = under(&install, &["portable-r-4.6.2", "bin", rscript_command(os)]);
            touch(&portable);
            assert_eq!(
                cached_executable(Lang::R, &install, os),
                Some(portable),
                "{os:?}"
            );
        }
    }

    #[test]
    fn cached_python_order() {
        let tmp = tempfile::tempdir().unwrap();
        let install = tmp.path().join("install");
        assert_eq!(cached_executable(Lang::Python, &install, Os::Mac), None);
        let flat = install.join("python3");
        touch(&flat);
        assert_eq!(
            cached_executable(Lang::Python, &install, Os::Mac),
            Some(flat)
        );
        let flat_bin = under(&install, &["bin", "python3"]);
        touch(&flat_bin);
        assert_eq!(
            cached_executable(Lang::Python, &install, Os::Mac),
            Some(flat_bin.clone())
        );

        // A folder's forms come before the two flat ones.
        let tmp = tempfile::tempdir().unwrap();
        let install = tmp.path().join("install");
        let in_folder = under(&install, &["python", "bin", "python3"]);
        touch(&in_folder);
        touch(&install.join("python3"));
        assert_eq!(
            cached_executable(Lang::Python, &install, Os::Mac),
            Some(in_folder.clone())
        );
        // `bin` is a folder too, and it sorts before `python`: its `<exe>`
        // form is `install/bin/python3`, as in shinyelectron.
        let bin = under(&install, &["bin", "python3"]);
        touch(&bin);
        assert_eq!(
            cached_executable(Lang::Python, &install, Os::Mac),
            Some(bin)
        );

        // Each folder's three forms, in order.
        let tmp = tempfile::tempdir().unwrap();
        let install = tmp.path().join("install");
        let forms = [
            vec!["python", "bin", "python.exe"],
            vec!["python", "python.exe"],
            vec!["python", "install", "bin", "python.exe"],
        ];
        for form in forms.iter().rev() {
            let path = under(&install, form);
            touch(&path);
            assert_eq!(
                cached_executable(Lang::Python, &install, Os::Windows),
                Some(path)
            );
        }
    }

    #[test]
    fn folders_are_taken_in_name_order() {
        let tmp = tempfile::tempdir().unwrap();
        let t = tmp.path();

        let runtime = under(t, &["runtime", "R"]);
        touch(&under(&runtime, &["b", "bin", "Rscript"]));
        let a = under(&runtime, &["a", "bin", "Rscript"]);
        touch(&a);
        assert_eq!(bundled_r(&runtime, Os::Mac).map(|(path, _)| path), Some(a));
        let older = under(&runtime, &["b", "portable-r-4.5.0", "bin", "Rscript"]);
        touch(&under(
            &runtime,
            &["b", "portable-r-4.6.2", "bin", "Rscript"],
        ));
        touch(&older);
        fs::remove_dir_all(runtime.join("a")).unwrap();
        assert_eq!(
            bundled_r(&runtime, Os::Mac),
            Some((older, "Found bundled R: portable-r-4.5.0".to_string()))
        );

        let runtime = under(t, &["runtime", "Python"]);
        touch(&under(&runtime, &["y", "python3"]));
        let x = under(&runtime, &["x", "python3"]);
        touch(&x);
        assert_eq!(bundled_python(&runtime, Os::Mac), Some(x));

        let install = t.join("cached-r");
        touch(&under(&install, &["portable-r-4.6.2", "bin", "Rscript"]));
        let older = under(&install, &["portable-r-4.5.0", "bin", "Rscript"]);
        touch(&older);
        assert_eq!(cached_executable(Lang::R, &install, Os::Mac), Some(older));

        let install = t.join("cached-python");
        touch(&under(&install, &["y", "python3"]));
        let x = under(&install, &["x", "python3"]);
        touch(&x);
        assert_eq!(cached_executable(Lang::Python, &install, Os::Mac), Some(x));
    }

    #[test]
    fn python_path_commands_by_os() {
        assert_eq!(python_path_commands(Os::Windows), ["python.exe"]);
        assert_eq!(python_path_commands(Os::Mac), ["python3", "python"]);
        assert_eq!(python_path_commands(Os::Linux), ["python3", "python"]);
        assert_eq!(python_exe(Os::Windows), "python.exe");
        assert_eq!(python_exe(Os::Mac), "python3");
        assert_eq!(python_exe(Os::Linux), "python3");
    }

    #[test]
    fn windows_python_folders() {
        for (name, expected) in [
            ("Python312", true),
            ("python3", true),
            ("PYTHON39", true),
            ("3.12", true),
            ("3.12-arm64", true),
            ("PythonX", false),
            ("Python", false),
            ("Launcher", false),
            ("3", false),
            ("3.", false),
            ("", false),
        ] {
            assert_eq!(windows_python_folder(name), expected, "{name}");
        }
    }

    #[test]
    fn python_locations_in_order() {
        let tmp = tempfile::tempdir().unwrap();
        let t = tmp.path();
        let store = under(t, &["WindowsApps", "python.exe"]);
        touch(&store);
        let programs = t.join("Programs");
        for name in ["Python312", "Python311"] {
            touch(&under(&programs, &[name, "python.exe"]));
        }
        fs::create_dir_all(programs.join("Docs")).unwrap();
        fs::create_dir_all(programs.join("Python310")).unwrap();
        touch(&under(&programs, &["Launcher", "python.exe"]));
        let mac_first = under(t, &["homebrew", "python3"]);
        let mac_last = under(t, &["framework", "python3"]);
        touch(&mac_first);
        touch(&mac_last);
        let linux = under(t, &["usr-local", "python3"]);
        touch(&linux);
        let roots = PythonRoots {
            windows_store: Some(store.clone()),
            windows_dirs: vec![t.join("no-programs"), programs.clone()],
            mac_fixed: vec![
                mac_first.clone(),
                t.join("no-bin/python3"),
                mac_last.clone(),
            ],
            linux_fixed: vec![t.join("no-bin/python3"), linux.clone()],
        };
        assert_eq!(
            python_locations(Os::Windows, &roots),
            [
                store,
                under(&programs, &["Python311", "python.exe"]),
                under(&programs, &["Python312", "python.exe"]),
            ]
        );
        assert_eq!(python_locations(Os::Mac, &roots), [mac_first, mac_last]);
        assert_eq!(python_locations(Os::Linux, &roots), [linux]);

        // A store alias that is missing, or no store at all.
        let missing_store = PythonRoots {
            windows_store: Some(t.join("no-store/python.exe")),
            windows_dirs: vec![],
            ..roots.clone()
        };
        assert!(python_locations(Os::Windows, &missing_store).is_empty());
        let no_store = PythonRoots {
            windows_store: None,
            ..missing_store
        };
        assert!(python_locations(Os::Windows, &no_store).is_empty());
    }

    #[test]
    fn python_system_roots() {
        let (store, dirs) = windows_python_roots(
            Some(OsStr::new(r"C:\L")),
            Some(OsStr::new(r"D:\PF")),
            Some(OsStr::new(r"D:\PF86")),
        );
        assert_eq!(
            store,
            Some(under(
                Path::new(r"C:\L"),
                &["Microsoft", "WindowsApps", "python.exe"]
            ))
        );
        assert_eq!(
            dirs,
            [
                under(Path::new(r"C:\L"), &["Programs", "Python"]),
                Path::new(r"D:\PF").join("Python"),
                Path::new(r"D:\PF86").join("Python"),
            ]
        );

        let usual = [
            Path::new(r"C:\Program Files").join("Python"),
            Path::new(r"C:\Program Files (x86)").join("Python"),
        ];
        assert_eq!(
            windows_python_roots(None, None, Some(OsStr::new(""))),
            (None, usual.to_vec())
        );
        // An empty variable counts as unset, as `||` does in JavaScript.
        assert_eq!(
            windows_python_roots(Some(OsStr::new("")), Some(OsStr::new("")), None),
            (None, usual.to_vec())
        );

        let roots = PythonRoots::system();
        assert_eq!(
            roots.mac_fixed,
            [
                "/opt/homebrew/bin/python3",
                "/usr/local/bin/python3",
                "/Library/Frameworks/Python.framework/Versions/Current/bin/python3",
            ]
            .map(PathBuf::from)
        );
        assert_eq!(
            roots.linux_fixed,
            ["/usr/bin/python3", "/usr/local/bin/python3"].map(PathBuf::from)
        );
        // The Windows part depends on the environment; see above.
        assert!(roots.windows_dirs.len() >= 2);
        assert!(roots.windows_dirs.iter().all(|dir| dir.ends_with("Python")));
    }

    #[test]
    fn bundled_debug_lines() {
        assert_eq!(
            bundled_debug_line(Lang::R, Path::new("/a/Rscript")),
            "Found bundled R: /a/Rscript"
        );
        assert_eq!(
            bundled_debug_line(Lang::Python, Path::new("/b/python3")),
            "Found bundled Python: /b/python3"
        );
    }

    #[test]
    fn child_env_by_source() {
        let removed = |names: &[&str]| -> Vec<(OsString, Option<OsString>)> {
            names
                .iter()
                .map(|name| (OsString::from(name), None))
                .collect()
        };
        for source in [RuntimeSource::Bundled, RuntimeSource::Downloaded] {
            assert_eq!(
                child_env(Lang::R, source),
                removed(&["R_ENVIRON", "R_PROFILE"]),
                "{source:?}"
            );
            assert_eq!(
                child_env(Lang::Python, source),
                removed(&["PYTHONHOME"]),
                "{source:?}"
            );
        }
        for lang in [Lang::R, Lang::Python] {
            assert!(
                child_env(lang, RuntimeSource::System).is_empty(),
                "{lang:?}"
            );
        }
    }

    /// A reader of an environment that holds only `vars`.
    fn reader(vars: Vec<(String, String)>) -> impl Fn(&str) -> Option<OsString> {
        move |name| {
            vars.iter()
                .find(|(set, _)| set == name)
                .map(|(_, value)| OsString::from(value))
        }
    }

    /// A [`reader`] of `vars`.
    fn env_of(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> + use<> {
        reader(
            vars.iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
        )
    }

    fn set(name: &str, value: &str) -> (OsString, Option<OsString>) {
        (OsString::from(name), Some(OsString::from(value)))
    }

    fn removed(name: &str) -> (OsString, Option<OsString>) {
        (OsString::from(name), None)
    }

    /// What an AppImage's `AppRun` sets for `appdir` over a user's
    /// environment in which `user` sets the named variables, as AppImageKit
    /// `src/AppRun.c`:169-194 at tag 13 builds it (two of its ten Qt
    /// folders): its folders first, then the old value, so an unset or
    /// empty one leaves a trailing `:`, apart from `XDG_DATA_DIRS`, whose
    /// old value defaults to `/usr/local/share/:/usr/share/`; and
    /// `PYTHONHOME` set to `$APPDIR/usr/`.
    fn apprun_env(
        appdir: &str,
        user: &[(&str, &str)],
    ) -> impl Fn(&str) -> Option<OsString> + use<> {
        let old = |name: &str, default: &str| {
            user.iter()
                .find(|(set, _)| *set == name)
                .map_or(default.to_string(), |(_, value)| value.to_string())
        };
        let added: [(&str, &[&str]); 7] = [
            (
                "PATH",
                &["usr/bin/", "usr/sbin/", "usr/games/", "bin/", "sbin/"],
            ),
            (
                "LD_LIBRARY_PATH",
                &[
                    "usr/lib/",
                    "usr/lib/i386-linux-gnu/",
                    "usr/lib/x86_64-linux-gnu/",
                    "usr/lib32/",
                    "usr/lib64/",
                    "lib/",
                    "lib/i386-linux-gnu/",
                    "lib/x86_64-linux-gnu/",
                    "lib32/",
                    "lib64/",
                ],
            ),
            ("PYTHONPATH", &["usr/share/pyshared/"]),
            ("XDG_DATA_DIRS", &["usr/share/"]),
            ("PERLLIB", &["usr/share/perl5/", "usr/lib/perl5/"]),
            ("GSETTINGS_SCHEMA_DIR", &["usr/share/glib-2.0/schemas/"]),
            (
                "QT_PLUGIN_PATH",
                &[
                    "usr/lib/qt4/plugins/",
                    "usr/lib/x86_64-linux-gnu/qt5/plugins/",
                ],
            ),
        ];
        let mut env: Vec<(String, String)> = added
            .iter()
            .map(|(name, folders)| {
                let default = if *name == "XDG_DATA_DIRS" {
                    "/usr/local/share/:/usr/share/"
                } else {
                    ""
                };
                let mut value: String = folders
                    .iter()
                    .map(|folder| format!("{appdir}/{folder}:"))
                    .collect();
                value.push_str(&old(name, default));
                (name.to_string(), value)
            })
            .collect();
        env.push(("PYTHONHOME".to_string(), format!("{appdir}/usr/")));
        env.push(("APPDIR".to_string(), appdir.to_string()));
        reader(env)
    }

    /// The folders `AppRun` puts in front of each search path, the empty
    /// entries it leaves and its `PYTHONHOME` go; the user's own entries stay,
    /// in order; a variable left with nothing is removed.
    #[test]
    fn appimage_additions_are_removed() {
        let appdir = Some(OsStr::new("/tmp/.mount_abc"));
        let env = env_of(&[
            (
                "LD_LIBRARY_PATH",
                "/tmp/.mount_abc/usr/lib/:/tmp/.mount_abc/lib/:/opt/mine:",
            ),
            (
                "PATH",
                "/tmp/.mount_abc/usr/bin/:/tmp/.mount_abc/bin/:/usr/local/bin:/usr/bin",
            ),
            (
                "XDG_DATA_DIRS",
                "/tmp/.mount_abc/usr/share/:/usr/local/share/:/usr/share/",
            ),
            ("PYTHONPATH", "/tmp/.mount_abc/usr/share/pyshared/:"),
            ("PYTHONHOME", "/tmp/.mount_abc/usr/"),
            // Not a search path AppRun changes.
            ("HOME", "/tmp/.mount_abc/usr"),
        ]);
        assert_eq!(
            appimage_scrub(appdir, env),
            [
                set("PATH", "/usr/local/bin:/usr/bin"),
                set("LD_LIBRARY_PATH", "/opt/mine"),
                removed("PYTHONPATH"),
                set("XDG_DATA_DIRS", "/usr/local/share/:/usr/share/"),
                removed("PYTHONHOME"),
            ]
        );

        // All of AppRun's changes over a user who set only PATH and
        // QT_PLUGIN_PATH, for each place the AppImage runtime puts APPDIR:
        // mounted, extracted (APPIMAGE_EXTRACT_AND_RUN), or named with a
        // trailing `/`.
        let user = [
            ("PATH", "/home/u/bin:/usr/bin"),
            ("QT_PLUGIN_PATH", "/opt/qt/plugins"),
        ];
        for (appdir, named) in [
            ("/tmp/.mount_SmokeX", "/tmp/.mount_SmokeX"),
            (
                "/tmp/appimage_extracted_948f",
                "/tmp/appimage_extracted_948f",
            ),
            ("/tmp/.mount_SmokeX", "/tmp/.mount_SmokeX/"),
        ] {
            assert_eq!(
                appimage_scrub(Some(OsStr::new(named)), apprun_env(appdir, &user)),
                [
                    set("PATH", "/home/u/bin:/usr/bin"),
                    removed("LD_LIBRARY_PATH"),
                    removed("PYTHONPATH"),
                    set("XDG_DATA_DIRS", "/usr/local/share/:/usr/share/"),
                    removed("PERLLIB"),
                    removed("GSETTINGS_SCHEMA_DIR"),
                    set("QT_PLUGIN_PATH", "/opt/qt/plugins"),
                    removed("PYTHONHOME"),
                ],
                "{named}"
            );
        }
    }

    /// Without an AppImage nothing changes, an empty entry included; with
    /// one, a user's own search paths and `PYTHONHOME` stay as they are.
    #[test]
    fn a_user_environment_without_appdir_is_untouched() {
        let user = [
            ("PATH", "/usr/bin::/bin:"),
            ("LD_LIBRARY_PATH", "/tmp/.mount_abc/usr/lib/:/opt/mine:"),
            ("PYTHONHOME", "/tmp/.mount_abc/usr/"),
        ];
        for appdir in [None, Some(OsStr::new(""))] {
            assert_eq!(appimage_scrub(appdir, env_of(&user)), [], "{appdir:?}");
        }
        let appdir = Some(OsStr::new("/tmp/.mount_abc"));
        let own = env_of(&[
            ("PATH", "/usr/local/bin:/usr/bin"),
            ("LD_LIBRARY_PATH", "/opt/mine"),
            ("XDG_DATA_DIRS", "/usr/share"),
            ("PYTHONHOME", "/opt/python3.12"),
        ]);
        assert_eq!(appimage_scrub(appdir, own), []);
        assert_eq!(appimage_scrub(appdir, env_of(&[])), []);
    }

    /// An entry under APPDIR is one whose leading path components are
    /// APPDIR's, not one whose text starts with it.
    #[test]
    fn a_folder_that_only_starts_with_appdir_text_stays() {
        let appdir = Some(OsStr::new("/tmp/.mount_abc"));
        let env = env_of(&[
            (
                "LD_LIBRARY_PATH",
                "/tmp/.mount_abcdef/lib:/tmp/.mount_abc/lib",
            ),
            ("PATH", "/tmp/.mount_abc:/tmp/.mount_abc.d/bin"),
            ("PYTHONHOME", "/tmp/.mount_abcdef/usr"),
        ]);
        assert_eq!(
            appimage_scrub(appdir, env),
            [
                set("PATH", "/tmp/.mount_abc.d/bin"),
                set("LD_LIBRARY_PATH", "/tmp/.mount_abcdef/lib"),
            ]
        );
        let appdir = Some(OsStr::new("/tmp/appimage_extracted_948f"));
        let env = env_of(&[("PYTHONHOME", "/tmp/appimage_extracted_948f0/usr/")]);
        assert_eq!(appimage_scrub(appdir, env), []);
    }
}
