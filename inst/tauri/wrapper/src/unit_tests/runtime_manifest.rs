use super::*;

/// What a full path starts with on this system: a drive on Windows.
const ROOT: &str = if cfg!(windows) { "C:" } else { "" };

/// `path`, a path from `/`, as a full path on this system.
fn full(path: &str) -> PathBuf {
    PathBuf::from(format!("{ROOT}{path}"))
}

/// Write `json` to `runtime-manifest.json` in a new app folder and read
/// it for `lang` with the home `/home/u`.
fn read(json: &str, lang: Lang) -> ManifestRead {
    let app = tempfile::tempdir().unwrap();
    fs::write(app.path().join(RUNTIME_MANIFEST_FILE), json).unwrap();
    read_runtime_manifest(app.path(), lang, &full("/home/u"))
}

/// The manifest the R side writes for Python on macOS arm64
/// (python:361-371).
const PYTHON_EXAMPLE: &str = r#"{
  "schema_version": "2",
  "language": "python",
  "version": "3.14.10",
  "download_url": "https://github.com/astral-sh/python-build-standalone/releases/download/20261124/cpython-3.14.10+20261124-aarch64-apple-darwin-install_only.tar.gz",
  "install_path": "~/.shinytauri/runtimes/Python-3.14.10",
  "platform": "mac",
  "arch": "arm64",
  "sha256": "4fc4f7f83df874d623ae6aa700d6024a10bc7c401ef35df8b1117778616ec420"
}"#;

/// An R manifest with `members` (JSON object members, each followed by a
/// comma) in place of the usual ones.
fn r_manifest(members: &str) -> String {
    format!(r#"{{{members} "platform": "mac"}}"#)
}

const R_MEMBERS: [&str; 4] = [
    r#""schema_version": "2","#,
    r#""language": "r","#,
    r#""download_url": "https://example.com/R.tar.gz","#,
    r#""install_path": "~/.shinytauri/runtimes/R-4.6.2","#,
];

/// [`R_MEMBERS`] without the one that starts with `"<left_out>"`.
fn r_members_without(left_out: &str) -> String {
    R_MEMBERS
        .iter()
        .filter(|member| !member.starts_with(&format!("\"{left_out}\"")))
        .copied()
        .collect()
}

#[test]
fn names_the_file() {
    assert_eq!(RUNTIME_MANIFEST_FILE, "runtime-manifest.json");
}

#[test]
fn absent_manifest_means_no_download_step() {
    let app = tempfile::tempdir().unwrap();
    assert_eq!(
        read_runtime_manifest(app.path(), Lang::R, &full("/home/u")),
        ManifestRead::Absent
    );
}

#[test]
fn reads_the_python_example() {
    assert_eq!(
            read(PYTHON_EXAMPLE, Lang::Python),
            ManifestRead::Ready {
                manifest: RuntimeManifest {
                    language: Lang::Python,
                    version: Some("3.14.10".to_string()),
                    download_url: "https://github.com/astral-sh/python-build-standalone/releases/download/20261124/cpython-3.14.10+20261124-aarch64-apple-darwin-install_only.tar.gz".to_string(),
                    install_path: full("/home/u/.shinytauri/runtimes/Python-3.14.10"),
                    sha256: Some(
                        "4fc4f7f83df874d623ae6aa700d6024a10bc7c401ef35df8b1117778616ec420"
                            .to_string()
                    ),
                },
                warnings: vec![],
            }
        );
}

#[test]
fn reads_an_r_manifest_without_version_or_sha256() {
    let ManifestRead::Ready { manifest, warnings } =
        read(&r_manifest(&R_MEMBERS.concat()), Lang::R)
    else {
        panic!("not ready");
    };
    assert_eq!(manifest.language, Lang::R);
    assert_eq!(manifest.version, None);
    assert_eq!(manifest.download_url, "https://example.com/R.tar.gz");
    assert_eq!(
        manifest.install_path,
        full("/home/u/.shinytauri/runtimes/R-4.6.2")
    );
    assert_eq!(manifest.sha256, None);
    assert!(warnings.is_empty(), "{warnings:?}");

    // An empty sha256 is none, as shinyelectron's `if (manifest.sha256)`.
    let ManifestRead::Ready { manifest, .. } = read(
        &r_manifest(&format!(r#"{} "sha256": "","#, R_MEMBERS.concat())),
        Lang::R,
    ) else {
        panic!("not ready");
    };
    assert_eq!(manifest.sha256, None);
}

#[test]
fn only_a_leading_tilde_is_the_home() {
    // A `~` anywhere else is part of a name.
    let home = full("/h");
    assert_eq!(
        expand_install_path(&format!("{ROOT}/opt/a~b/~/x"), &home),
        Ok(full("/opt/a~b/~/x"))
    );
    if cfg!(windows) {
        // A Windows short name keeps its `~`.
        let short = r"C:\Users\RUNNER~1\AppData\r";
        assert_eq!(expand_install_path(short, &home), Ok(PathBuf::from(short)));
    }
    // A leading `~`, alone or before a separator of this system.
    assert_eq!(expand_install_path("~", &home), Ok(full("/h")));
    assert_eq!(expand_install_path("~/r", &home), Ok(full("/h/r")));
    let refused = |path: &str| {
        Err(format!(
            "runtime-manifest.json install_path must be a full path without \"..\": {path}"
        ))
    };
    // `\` is a separator on Windows only, so on macOS and Linux `~\r`
    // is not the home.
    assert_eq!(
        expand_install_path(r"~\r", &home),
        if cfg!(windows) {
            Ok(full("/h/r"))
        } else {
            refused(r"~\r")
        }
    );
    // `~user` is not the home either.
    assert_eq!(expand_install_path("~user/r", &home), refused("~user/r"));
    // Homes that hold spaces, quotes and letters outside ASCII.
    assert_eq!(
        expand_install_path(
            "~/.shinytauri/runtimes/R-4.6.2",
            &full("/Users/Zoë O'Brien")
        ),
        Ok(full("/Users/Zoë O'Brien/.shinytauri/runtimes/R-4.6.2"))
    );
    assert_eq!(
        expand_install_path("~/rt", &full(r#"/Users/Zoë O'Brien/R libs "2026""#)),
        Ok(full(r#"/Users/Zoë O'Brien/R libs "2026"/rt"#))
    );
    // No `~`: the path as it is.
    assert_eq!(
        expand_install_path(&format!("{ROOT}/opt/r"), &full("/h")),
        Ok(full("/opt/r"))
    );
}

#[test]
fn relative_or_dotdot_install_paths_are_refused() {
    let refused = |path: &str| {
        Err(format!(
            "runtime-manifest.json install_path must be a full path without \"..\": {path}"
        ))
    };
    assert_eq!(
        expand_install_path("runtimes/R", &full("/h")),
        refused("runtimes/R")
    );
    assert_eq!(
        expand_install_path("~/../etc", &full("/h")),
        refused("~/../etc")
    );
    assert_eq!(
        expand_install_path(&format!("{ROOT}/opt/r/.."), &full("/h")),
        refused(&format!("{ROOT}/opt/r/.."))
    );
    // A home that is not a full path cannot make one.
    assert_eq!(
        expand_install_path("~/r", Path::new("home")),
        refused("~/r")
    );

    let members = r_members_without("install_path");
    assert_eq!(
        read(
            &r_manifest(&format!(r#"{members} "install_path": "runtimes/R","#)),
            Lang::R
        ),
        ManifestRead::Invalid(refused("runtimes/R").unwrap_err())
    );
}

#[test]
fn a_wrong_language_is_refused() {
    assert_eq!(
        read(&r_manifest(&R_MEMBERS.concat()), Lang::Python),
        ManifestRead::Invalid(
            "runtime-manifest.json is for language \"r\", not \"python\"".to_string()
        )
    );
    assert_eq!(
        read(PYTHON_EXAMPLE, Lang::R),
        ManifestRead::Invalid(
            "runtime-manifest.json is for language \"python\", not \"r\"".to_string()
        )
    );
    // The language is compared exactly, as shinyelectron does.
    let members = r_members_without("language");
    assert_eq!(
        read(
            &r_manifest(&format!(r#"{members} "language": "R","#)),
            Lang::R
        ),
        ManifestRead::Invalid("runtime-manifest.json is for language \"R\", not \"r\"".to_string())
    );
    assert_eq!(
        read(&r_manifest(&members), Lang::R),
        ManifestRead::Invalid("runtime-manifest.json has no language".to_string())
    );
}

#[test]
fn missing_fields_are_refused() {
    for field in ["download_url", "install_path"] {
        let members = r_members_without(field);
        let expected = ManifestRead::Invalid(format!("runtime-manifest.json has no {field}"));
        assert_eq!(read(&r_manifest(&members), Lang::R), expected);
        // `null` and an empty string are no value either.
        for value in ["null", r#""""#] {
            assert_eq!(
                read(
                    &r_manifest(&format!(r#"{members} "{field}": {value},"#)),
                    Lang::R
                ),
                expected,
                "{field}: {value}"
            );
        }
    }
}

#[test]
fn an_unparsable_file_is_refused() {
    let app = tempfile::tempdir().unwrap();
    let path = app.path().join(RUNTIME_MANIFEST_FILE);
    for json in ["{", "[]", r#"{"language": "r", "download_url": 3}"#] {
        fs::write(&path, json).unwrap();
        let read = read_runtime_manifest(app.path(), Lang::R, &full("/home/u"));
        let ManifestRead::Invalid(reason) = read else {
            panic!("{json}: {read:?}");
        };
        assert!(
            reason.starts_with(&format!("Could not parse {}: ", path.display())),
            "{json}: {reason}"
        );
    }
}

#[test]
fn an_unreadable_file_is_refused() {
    let app = tempfile::tempdir().unwrap();
    let path = app.path().join(RUNTIME_MANIFEST_FILE);
    fs::create_dir(&path).unwrap();
    let read = read_runtime_manifest(app.path(), Lang::R, &full("/home/u"));
    let ManifestRead::Invalid(reason) = read else {
        panic!("{read:?}");
    };
    assert!(
        reason.starts_with(&format!("Could not read {}: ", path.display())),
        "{reason}"
    );
}

#[test]
fn schema_warnings() {
    let no_version = "[shinytauri] runtime manifest has no schema_version; \
                          built with an older shinytauri (expected v2)";
    for schema in ["", r#""schema_version": null,"#, r#""schema_version": "","#] {
        let members = format!("{schema}{}", r_members_without("schema_version"));
        let ManifestRead::Ready { warnings, .. } = read(&r_manifest(&members), Lang::R) else {
            panic!("not ready: {schema}");
        };
        assert_eq!(warnings, [no_version], "{schema}");
    }

    let members = format!(
        r#""schema_version": "1",{}"#,
        r_members_without("schema_version")
    );
    let ManifestRead::Ready { warnings, .. } = read(&r_manifest(&members), Lang::R) else {
        panic!("not ready");
    };
    assert_eq!(
        warnings,
        [
            "[shinytauri] runtime manifest schema version mismatch: got v1, expected v2. \
              Some features may not work correctly."
        ]
    );
}

#[test]
fn archive_kinds() {
    let url = |path: &str| format!("https://example.com/dl/{path}");
    for path in ["R.tar.gz?x=1", "R.tgz", "R.gz", "runtime", "R.TAR.GZ#top"] {
        assert_eq!(
            archive_kind(&url(path), Os::Mac),
            Ok(ArchiveKind::TarGz),
            "{path}"
        );
    }
    assert_eq!(
        archive_kind("https://example.com", Os::Linux),
        Ok(ArchiveKind::TarGz)
    );
    for path in ["R.zip", "R.exe", "R.ZIP"] {
        assert_eq!(
            archive_kind(&url(path), Os::Windows),
            Ok(ArchiveKind::Zip),
            "{path}"
        );
    }
    assert_eq!(archive_kind(&url("R.PKG"), Os::Mac), Ok(ArchiveKind::Pkg));
    for os in [Os::Linux, Os::Windows] {
        assert_eq!(
            archive_kind(&url("R.pkg"), os),
            Err("Unsupported archive extension: .pkg".to_string()),
            "{os:?}"
        );
    }
    assert_eq!(
        archive_kind(&url("R.7z"), Os::Mac),
        Err("Unsupported archive extension: .7z".to_string())
    );
    // Only the path counts, not the query or a folder's name.
    assert_eq!(
        archive_kind(&url("R.7z?name=R.tar.gz"), Os::Mac),
        Err("Unsupported archive extension: .7z".to_string())
    );
    assert_eq!(
        archive_kind(&url("v1.2/runtime"), Os::Mac),
        Ok(ArchiveKind::TarGz)
    );
    // Text that is not a URL: everything before `?` or `#`.
    assert_eq!(
        archive_kind("dl/R.zip?name=R.tar.gz", Os::Linux),
        Ok(ArchiveKind::Zip)
    );
}

#[test]
fn setup_and_offline_texts() {
    assert_eq!(
        setup_failed(Lang::R, "Download failed with status 404"),
        "Failed to set up R runtime: Download failed with status 404"
    );
    assert_eq!(
        setup_failed(Lang::Python, "x"),
        "Failed to set up Python runtime: x"
    );
    assert_eq!(
        offline_message(Lang::R),
        "This app needs to download R on first launch but no internet connection \
             was detected.\n\nPlease check your network connection and try again."
    );
    assert_eq!(
        offline_message(Lang::Python),
        "This app needs to download Python on first launch but no internet \
             connection was detected.\n\nPlease check your network connection and try again."
    );
}
