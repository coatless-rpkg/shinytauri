//! The arguments, texts and package-check script of the Python backend.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::r_launch::{Os, folder_names};

/// The oldest Python the backend starts an app with (python:164).
pub const PY_MIN_VERSION: &str = "3.9.0";

/// The Python code that prints Python's version, as shinyelectron runs it.
pub const PY_VERSION_CODE: &str = "import sys; print('.'.join(map(str, sys.version_info[:3])))";

/// How long making the venv may take.
pub const VENV_LIMIT: Duration = Duration::from_secs(60);

/// How long the package check may run, in all.
pub const PY_CHECK_LIMIT: Duration = Duration::from_secs(60);

/// How long `pip install` may run.
pub const PIP_LIMIT: Duration = Duration::from_secs(600);

/// The placeholder in [`CHECK_SCRIPT`] for the package names.
const PKGS_PLACEHOLDER: &str = "@PKGS@";

/// The placeholder in [`CHECK_SCRIPT`] for the requirement specs.
const REQS_PLACEHOLDER: &str = "@REQS@";

/// shinyelectron's package check, verbatim but for its two list lines. It
/// prints the missing names as a JSON list.
const CHECK_SCRIPT: &str = r#"import json, re, subprocess, sys
pkgs = @PKGS@
reqs = @REQS@

def norm(name):
    return re.sub(r'[-_.]+', '-', name).lower()

applies = {}
try:
    try:
        from packaging.requirements import Requirement
    except ImportError:
        from pip._vendor.packaging.requirements import Requirement
    for spec in reqs:
        try:
            req = Requirement(spec)
            here = req.marker is None or req.marker.evaluate()
        except Exception:
            continue
        applies[norm(req.name)] = applies.get(norm(req.name), False) or here
except ImportError:
    pass

missing = []
for p in pkgs:
    if applies.get(norm(p)) is False:
        continue
    result = subprocess.run(
        [sys.executable, '-m', 'pip', 'show', p],
        capture_output=True, timeout=10
    )
    if result.returncode != 0:
        missing.append(p)
print(json.dumps(missing))
"#;

/// Each item as an `OsString`.
fn os_strings(items: &[&str]) -> Vec<OsString> {
    items.iter().map(OsString::from).collect()
}

/// The arguments that make Python print its version.
pub fn version_probe_args() -> Vec<OsString> {
    os_strings(&["-c", PY_VERSION_CODE])
}

/// The arguments that start the app in `app_dir` on `127.0.0.1:<port>`
/// (afb9f1e:inst/electron/backends/native-py.js:473-481).
pub fn shiny_run_args(port: u16, app_dir: &Path) -> Vec<OsString> {
    let mut args = os_strings(&["-m", "shiny", "run", "--host", "127.0.0.1", "--port"]);
    args.push(port.to_string().into());
    args.push("--app-dir".into());
    args.push(app_dir.into());
    args.extend(os_strings(&["--no-dev-mode", "app:app"]));
    args
}

/// The arguments that make a venv in `dir`, which can use the packages of
/// the Python that makes it. `clear` empties an existing `dir` first.
pub fn venv_args(dir: &Path, clear: bool) -> Vec<OsString> {
    let mut args = os_strings(&["-m", "venv"]);
    if clear {
        args.push("--clear".into());
    }
    args.push("--system-site-packages".into());
    args.push(dir.into());
    args
}

/// The interpreter of the venv in `dir`.
pub fn venv_python(dir: &Path, os: Os) -> PathBuf {
    match os {
        Os::Windows => dir.join("Scripts").join("python.exe"),
        Os::Mac | Os::Linux => dir.join("bin").join("python3"),
    }
}

/// The `PYTHONPATH` for a Python child, built as shinyelectron builds it
/// (afb9f1e:inst/electron/backends/native-py.js:488-517).
///
/// The entries are `<runtime_dir>/lib/python/site-packages` when it exists,
/// then `<runtime_dir>/lib/<name>/site-packages` for each `<name>` that starts
/// with `python`, in name order, when it exists, then `user_lib`. `python`
/// itself starts with `python`, so the first entry comes twice, as in
/// shinyelectron. They are joined by hand with `;` on Windows and `:`
/// elsewhere, since `std::env::join_paths` quotes or refuses entries that Node
/// passes as they are. A non-empty `existing` value goes last. With no entries
/// the result is `None`, and the caller leaves `PYTHONPATH` as it is.
pub fn python_path(
    runtime_dir: &Path,
    user_lib: Option<&Path>,
    existing: Option<&OsStr>,
    os: Os,
) -> Option<OsString> {
    let lib = runtime_dir.join("lib");
    let site_packages = |name: &str| lib.join(name).join("site-packages");
    let mut entries: Vec<PathBuf> = Vec::new();
    entries.extend(Some(site_packages("python")).filter(|site| site.exists()));
    entries.extend(
        folder_names(&lib)
            .iter()
            .filter(|name| name.starts_with("python"))
            .map(|name| site_packages(name))
            .filter(|site| site.exists()),
    );
    // An empty library is no library, as JavaScript's `if ("")` reads it.
    entries.extend(
        user_lib
            .filter(|dir| !dir.as_os_str().is_empty())
            .map(Path::to_path_buf),
    );
    if entries.is_empty() {
        return None;
    }
    let separator = match os {
        Os::Windows => ";",
        Os::Mac | Os::Linux => ":",
    };
    let parts = entries
        .iter()
        .map(|entry| entry.as_os_str())
        .chain(existing.filter(|value| !value.is_empty()));
    let mut value = OsString::new();
    for (at, part) in parts.enumerate() {
        if at > 0 {
            value.push(separator);
        }
        value.push(part);
    }
    Some(value)
}

/// The `starting_server` message for a line Python wrote to stderr, if any:
/// shinyelectron's three rules, tried in its order (python:75-79).
pub fn starting_message(line: &str) -> Option<String> {
    let message = if line.contains("Uvicorn running on") {
        "Python server listening, loading app..."
    } else if line.contains("Application startup complete") {
        "Application startup complete, waiting for first response..."
    } else if line.contains("Waiting for application startup") {
        "Starting Shiny application..."
    } else {
        return None;
    };
    Some(message.to_owned())
}

/// The error for a Python older than [`PY_MIN_VERSION`], as shinyelectron
/// words it (python:164).
pub fn too_old_message(found: &str) -> String {
    format!(
        "This app requires Python {PY_MIN_VERSION} or newer, but the Python found on your system is {found}.\n\nPlease update Python from https://www.python.org and try again."
    )
}

/// A package name in lower case, with each run of `-`, `_` or `.` made one
/// `-`.
pub fn normalize_name(name: &str) -> String {
    let mut joined = String::with_capacity(name.len());
    let mut in_run = false;
    for c in name.chars() {
        let separator = matches!(c, '-' | '_' | '.');
        if !separator {
            joined.push(c);
        } else if !in_run {
            joined.push('-');
        }
        in_run = separator;
    }
    joined.to_lowercase()
}

/// The package name of a requirement spec: the text before the first of
/// `>=<!~;@[,(`, trimmed (afb9f1e:inst/electron/backends/dependency-checker.js:212-214).
pub fn requirement_name(spec: &str) -> &str {
    spec.split(['>', '=', '<', '!', '~', ';', '@', '[', ',', '('])
        .next()
        .unwrap_or_default()
        .trim()
}

/// The specs to install for the `missing` names: each of `requirements`
/// whose normalized name is missing, in their order, so extras, versions and
/// markers are kept. With no requirements, or none that match, the names
/// themselves (afb9f1e:inst/electron/backends/dependency-checker.js:224-230).
pub fn requirements_for(missing: &[String], requirements: &[String]) -> Vec<String> {
    let wanted: Vec<String> = missing.iter().map(|name| normalize_name(name)).collect();
    let specs: Vec<String> = requirements
        .iter()
        .filter(|spec| wanted.contains(&normalize_name(requirement_name(spec))))
        .cloned()
        .collect();
    if specs.is_empty() {
        missing.to_vec()
    } else {
        specs
    }
}

/// The arguments that install `specs` from binary wheels: the first
/// non-empty index URL as the main index and the rest as extra ones, then
/// the target folder, then the specs (afb9f1e:inst/electron/backends/dependency-checker.js:240-250).
pub fn pip_install_args(
    specs: &[String],
    index_urls: &[String],
    target: Option<&Path>,
) -> Vec<OsString> {
    let mut args = os_strings(&["-m", "pip", "install", "--only-binary", ":all:"]);
    let mut urls = index_urls.iter().filter(|url| !url.is_empty());
    if let Some(first) = urls.next() {
        args.push("-i".into());
        args.push(first.into());
    }
    for url in urls {
        args.push("--extra-index-url".into());
        args.push(url.into());
    }
    if let Some(target) = target {
        args.push("--target".into());
        args.push(target.into());
    }
    args.extend(specs.iter().map(OsString::from));
    args
}

/// The package check for `packages`, with `requirements` giving their
/// environment markers. Each list is written as JSON, which Python reads as a
/// list of strings.
pub fn check_script(packages: &[String], requirements: &[String]) -> String {
    // `reqs` is filled first. Its line comes after the `pkgs` line, so the
    // first `@PKGS@` is still the template's own, whatever the specs hold.
    CHECK_SCRIPT
        .replacen(REQS_PLACEHOLDER, &json_list(requirements), 1)
        .replacen(PKGS_PLACEHOLDER, &json_list(packages), 1)
}

/// `items` as a JSON list of strings.
fn json_list(items: &[String]) -> String {
    // Writing a list of strings cannot fail.
    serde_json::to_string(items).unwrap_or_else(|_| "[]".to_owned())
}

/// The missing names the package check printed: its last non-empty line,
/// read as a JSON list of strings. Any other output gives `None`.
pub fn parse_missing(stdout: &str) -> Option<Vec<String>> {
    let last = stdout
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())?;
    serde_json::from_str(last).ok()
}

#[cfg(test)]
#[path = "unit_tests/py_launch.rs"]
mod tests;
