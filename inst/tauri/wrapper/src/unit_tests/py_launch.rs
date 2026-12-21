use super::*;
use crate::versions::meets_minimum;

/// Each argument as text.
fn texts(args: &[OsString]) -> Vec<&str> {
    args.iter().map(|arg| arg.to_str().unwrap()).collect()
}

/// Each item as an owned `String`.
fn owned(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| item.to_string()).collect()
}

/// `parts` joined with `separator`.
fn joined(parts: &[&OsStr], separator: &str) -> OsString {
    let mut value = OsString::new();
    for (at, part) in parts.iter().enumerate() {
        if at > 0 {
            value.push(separator);
        }
        value.push(part);
    }
    value
}

/// A runtime folder holding `lib/python/site-packages`,
/// `lib/python3.14/site-packages`, `lib/python3.9/` without one, and
/// `lib/other/site-packages`, whose name does not start with `python`.
/// Returns the two `site-packages` folders that count, in that order.
fn runtime_tree(rt: &Path) -> (PathBuf, PathBuf) {
    let lib = rt.join("lib");
    let plain = lib.join("python").join("site-packages");
    let versioned = lib.join("python3.14").join("site-packages");
    std::fs::create_dir_all(&plain).unwrap();
    std::fs::create_dir_all(&versioned).unwrap();
    std::fs::create_dir_all(lib.join("python3.9")).unwrap();
    std::fs::create_dir_all(lib.join("other").join("site-packages")).unwrap();
    (plain, versioned)
}

#[test]
fn pinned_values() {
    assert_eq!(PY_MIN_VERSION, "3.9.0");
    assert_eq!(
        PY_VERSION_CODE,
        "import sys; print('.'.join(map(str, sys.version_info[:3])))"
    );
    assert_eq!(VENV_LIMIT, Duration::from_secs(60));
    assert_eq!(PY_CHECK_LIMIT, Duration::from_secs(60));
    assert_eq!(PIP_LIMIT, Duration::from_secs(600));
}

#[test]
fn version_probe_runs_the_one_liner() {
    assert_eq!(texts(&version_probe_args()), ["-c", PY_VERSION_CODE]);
}

#[test]
fn shiny_run_args_are_exact() {
    assert_eq!(
        texts(&shiny_run_args(8123, Path::new("/a b/app"))),
        [
            "-m",
            "shiny",
            "run",
            "--host",
            "127.0.0.1",
            "--port",
            "8123",
            "--app-dir",
            "/a b/app",
            "--no-dev-mode",
            "app:app"
        ]
    );
}

#[test]
fn venv_args_and_interpreter() {
    let d = Path::new("/h/.shinytauri/venvs/app");
    assert_eq!(
        texts(&venv_args(d, false)),
        [
            "-m",
            "venv",
            "--system-site-packages",
            "/h/.shinytauri/venvs/app"
        ]
    );
    assert_eq!(
        texts(&venv_args(d, true)),
        [
            "-m",
            "venv",
            "--clear",
            "--system-site-packages",
            "/h/.shinytauri/venvs/app"
        ]
    );
    assert_eq!(
        venv_python(d, Os::Windows),
        d.join("Scripts").join("python.exe")
    );
    assert_eq!(venv_python(d, Os::Mac), d.join("bin").join("python3"));
    assert_eq!(venv_python(d, Os::Linux), d.join("bin").join("python3"));
}

#[test]
fn python_path_orders_entries_and_keeps_the_repeat() {
    let tmp = tempfile::tempdir().unwrap();
    let (plain, versioned) = runtime_tree(tmp.path());
    let value = python_path(
        tmp.path(),
        Some(Path::new("/u")),
        Some(OsStr::new("/x")),
        Os::Mac,
    );
    let expected = joined(
        &[
            plain.as_os_str(),
            plain.as_os_str(),
            versioned.as_os_str(),
            OsStr::new("/u"),
            OsStr::new("/x"),
        ],
        ":",
    );
    assert_eq!(value, Some(expected));
}

#[test]
fn python_path_on_windows_uses_semicolons() {
    let tmp = tempfile::tempdir().unwrap();
    let (plain, versioned) = runtime_tree(tmp.path());
    let value = python_path(
        tmp.path(),
        Some(Path::new("/u")),
        Some(OsStr::new("/x")),
        Os::Windows,
    );
    let expected = joined(
        &[
            plain.as_os_str(),
            plain.as_os_str(),
            versioned.as_os_str(),
            OsStr::new("/u"),
            OsStr::new("/x"),
        ],
        ";",
    );
    assert_eq!(value, Some(expected));
}

#[test]
fn python_path_with_no_entries_is_none() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(
        python_path(tmp.path(), None, Some(OsStr::new("/x")), Os::Mac),
        None
    );
    // An empty user library is none, as JavaScript's `if` reads "".
    assert_eq!(
        python_path(tmp.path(), Some(Path::new("")), None, Os::Mac),
        None
    );
}

#[test]
fn python_path_leaves_out_an_empty_existing_value() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(
        python_path(
            tmp.path(),
            Some(Path::new("/u")),
            Some(OsStr::new("")),
            Os::Linux
        ),
        Some(OsString::from("/u"))
    );
}

#[test]
fn python_path_keeps_spaces_quotes_and_accents() {
    let tmp = tempfile::tempdir().unwrap();
    let user = r#"/Users/Zoë O'Brien/R libs "2026""#;
    assert_eq!(
        python_path(tmp.path(), Some(Path::new(user)), None, Os::Mac),
        Some(OsString::from(user))
    );
}

#[test]
fn stderr_rules() {
    assert_eq!(
        starting_message("INFO:     Uvicorn running on http://127.0.0.1:8123"),
        Some("Python server listening, loading app...".to_owned())
    );
    assert_eq!(
        starting_message("INFO:     Application startup complete."),
        Some("Application startup complete, waiting for first response...".to_owned())
    );
    assert_eq!(
        starting_message("INFO:     Waiting for application startup."),
        Some("Starting Shiny application...".to_owned())
    );
    assert_eq!(starting_message("other"), None);
}

#[test]
fn stderr_rules_are_tried_in_order() {
    assert_eq!(
        starting_message("Waiting for application startup; Uvicorn running on x"),
        Some("Python server listening, loading app...".to_owned())
    );
    assert_eq!(
        starting_message("Waiting for application startup; Application startup complete"),
        Some("Application startup complete, waiting for first response...".to_owned())
    );
    // The rules are case-sensitive, as shinyelectron's regular
    // expressions are.
    assert_eq!(starting_message("uvicorn running on x"), None);
}

#[test]
fn too_old_text() {
    assert_eq!(
        too_old_message("3.8.10"),
        "This app requires Python 3.9.0 or newer, but the Python found on your system is 3.8.10.\n\nPlease update Python from https://www.python.org and try again."
    );
    assert!(!meets_minimum("3.8.10", PY_MIN_VERSION));
    assert!(meets_minimum("3.9.0", PY_MIN_VERSION));
}

#[test]
fn names_are_normalized() {
    assert_eq!(normalize_name("Scikit_Learn"), "scikit-learn");
    assert_eq!(normalize_name("zope.interface"), "zope-interface");
    assert_eq!(normalize_name("A.-_B__c..D"), "a-b-c-d");
    assert_eq!(normalize_name("--x--"), "-x-");
    assert_eq!(normalize_name("numpy"), "numpy");
}

#[test]
fn requirement_names() {
    assert_eq!(requirement_name("pandas==2.2.3"), "pandas");
    assert_eq!(requirement_name("shiny[theme]"), "shiny");
    assert_eq!(requirement_name("numpy ; python_version < '3.12'"), "numpy");
    assert_eq!(requirement_name("pkg @ https://x/p.whl"), "pkg");
    assert_eq!(requirement_name("a(>=1)"), "a");
    assert_eq!(requirement_name(" b "), "b");
}

/// Port of afb9f1e:tests/js/dependency-checker.test.js:9-24.
#[test]
fn requirements_for_keeps_markers() {
    let requirements = owned(&[
        "pandas==2.2.3",
        "numpy==2.4.6 ; python_full_version < '3.12'",
        "numpy==2.5.4 ; python_full_version >= '3.12'",
        "shiny>=1.8",
    ]);
    assert_eq!(
        requirements_for(&owned(&["numpy", "shiny"]), &requirements),
        [
            "numpy==2.4.6 ; python_full_version < '3.12'",
            "numpy==2.5.4 ; python_full_version >= '3.12'",
            "shiny>=1.8",
        ]
    );
}

/// Port of afb9f1e:tests/js/dependency-checker.test.js:26-28.
#[test]
fn requirements_for_without_specs_installs_the_names() {
    assert_eq!(requirements_for(&owned(&["pandas"]), &[]), ["pandas"]);
}

#[test]
fn requirements_for_with_no_matching_spec_installs_the_names() {
    assert_eq!(
        requirements_for(&owned(&["pandas"]), &owned(&["shiny>=1.8"])),
        ["pandas"]
    );
}

/// Requirements match the normalized names.
#[test]
fn requirements_for_matches_normalized_names() {
    let spec = r#"Scikit_Learn[all]>=1.4; python_version >= "3.10""#;
    assert_eq!(
        requirements_for(&owned(&["scikit-learn"]), &owned(&[spec, "numpy"])),
        [spec]
    );
}

/// Port of afb9f1e:tests/js/dependency-checker.test.js:30-38.
#[test]
fn pip_args_every_index_then_target_then_specs() {
    let args = pip_install_args(
        &owned(&["pandas==2.2.3"]),
        &owned(&["https://a.example/simple", "https://b.example/simple"]),
        Some(Path::new("/lib")),
    );
    assert_eq!(
        texts(&args),
        [
            "-m",
            "pip",
            "install",
            "--only-binary",
            ":all:",
            "-i",
            "https://a.example/simple",
            "--extra-index-url",
            "https://b.example/simple",
            "--target",
            "/lib",
            "pandas==2.2.3"
        ]
    );
}

/// Port of afb9f1e:tests/js/dependency-checker.test.js:40-45.
#[test]
fn pip_args_without_an_index() {
    assert_eq!(
        texts(&pip_install_args(&owned(&["shiny"]), &[], None)),
        ["-m", "pip", "install", "--only-binary", ":all:", "shiny"]
    );
}

/// Port of afb9f1e:tests/js/dependency-checker.test.js:47-53.
#[test]
fn pip_args_one_index() {
    let args = pip_install_args(
        &owned(&["shiny"]),
        &owned(&["https://mirror.example/simple"]),
        None,
    );
    assert_eq!(
        texts(&args),
        [
            "-m",
            "pip",
            "install",
            "--only-binary",
            ":all:",
            "-i",
            "https://mirror.example/simple",
            "shiny"
        ]
    );
}

#[test]
fn pip_args_drop_empty_index_urls() {
    let args = pip_install_args(
        &owned(&["shiny"]),
        &owned(&["", "https://b.example/simple"]),
        None,
    );
    assert_eq!(
        texts(&args),
        [
            "-m",
            "pip",
            "install",
            "--only-binary",
            ":all:",
            "-i",
            "https://b.example/simple",
            "shiny"
        ]
    );
}

/// The check script with its two list lines filled.
const EXPECTED_SCRIPT: &str = r#"import json, re, subprocess, sys
pkgs = ["numpy","shiny"]
reqs = ["shiny>=1.8"]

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

#[test]
fn check_script_fills_the_two_lines() {
    let script = check_script(&owned(&["numpy", "shiny"]), &owned(&["shiny>=1.8"]));
    let lines: Vec<&str> = script.lines().collect();
    assert_eq!(lines[1], r#"pkgs = ["numpy","shiny"]"#);
    assert_eq!(lines[2], r#"reqs = ["shiny>=1.8"]"#);
    assert_eq!(lines, EXPECTED_SCRIPT.lines().collect::<Vec<_>>());
    assert_eq!(script, EXPECTED_SCRIPT);
}

#[test]
fn check_script_fills_each_line_once() {
    // A name that holds the other line's placeholder, or a quote and a
    // backslash, stays on its own line as a JSON string.
    let script = check_script(
        &owned(&[REQS_PLACEHOLDER, r#"a"b\c"#]),
        &owned(&[PKGS_PLACEHOLDER]),
    );
    let lines: Vec<&str> = script.lines().collect();
    assert_eq!(
        lines[1],
        format!(r#"pkgs = ["{REQS_PLACEHOLDER}","a\"b\\c"]"#)
    );
    assert_eq!(lines[2], format!(r#"reqs = ["{PKGS_PLACEHOLDER}"]"#));
    let empty = check_script(&[], &[]);
    assert_eq!(empty.lines().nth(1), Some("pkgs = []"));
    assert_eq!(empty.lines().nth(2), Some("reqs = []"));
}

#[test]
fn parse_missing_reads_the_last_line() {
    assert_eq!(parse_missing("warning\n[\"a\"]\n"), Some(owned(&["a"])));
    assert_eq!(parse_missing("[]"), Some(Vec::new()));
    assert_eq!(parse_missing("oops"), None);
}

#[test]
fn parse_missing_needs_a_list_of_names() {
    // Python on Windows ends its lines with "\r\n".
    assert_eq!(
        parse_missing("[\"a\", \"b\"]\r\n\r\n"),
        Some(owned(&["a", "b"]))
    );
    assert_eq!(parse_missing(""), None);
    assert_eq!(parse_missing("[1]"), None);
    assert_eq!(parse_missing("[\"a\"]\nDone"), None);
}
