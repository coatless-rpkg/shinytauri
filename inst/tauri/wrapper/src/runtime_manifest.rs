//! The app's `runtime-manifest.json`: where an `auto-download` app gets its
//! runtime from, and where the runtime goes.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

use crate::manifest::MANIFEST_SCHEMA_VERSION;
use crate::r_launch::Os;
use crate::runtimes::Lang;

/// The manifest's name in `<resources>/app`.
pub const RUNTIME_MANIFEST_FILE: &str = "runtime-manifest.json";

/// A runtime manifest the wrapper accepts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeManifest {
    pub language: Lang,
    pub version: Option<String>,
    pub download_url: String,
    /// The folder the runtime goes into, a leading `~` replaced by the home
    /// folder: a full path without `..`.
    pub install_path: PathBuf,
    /// The archive's SHA-256 in hex, when the build could fetch it.
    pub sha256: Option<String>,
}

/// What reading the runtime manifest found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManifestRead {
    /// No file: the app has no download step.
    Absent,
    /// A manifest to use, with the WARN lines to log.
    Ready {
        manifest: RuntimeManifest,
        warnings: Vec<String>,
    },
    /// A file the start cannot use, with the reason.
    Invalid(String),
}

/// `runtime-manifest.json` as read from the file. Unknown members, such as
/// `platform` and `arch`, are ignored; a member of the wrong type makes the
/// file unparsable, as in `dependencies.json`.
#[derive(Deserialize)]
struct RawRuntimeManifest {
    schema_version: Option<String>,
    language: Option<String>,
    version: Option<String>,
    download_url: Option<String>,
    install_path: Option<String>,
    sha256: Option<String>,
}

/// Read `<app_dir>/runtime-manifest.json` for a `lang` backend, replacing
/// a leading `~` of its `install_path` with `home`.
///
/// No file gives [`ManifestRead::Absent`]. A file that cannot be read or
/// parsed, a `language` other than `lang`'s, no `download_url` or
/// `install_path` (missing, `null` or empty), or an `install_path` that
/// [`expand_install_path`] refuses gives [`ManifestRead::Invalid`]. A
/// `schema_version` other than `"2"`, or none, gives a warning. An empty `sha256` is none, as shinyelectron's `if (manifest.sha256)`.
pub fn read_runtime_manifest(app_dir: &Path, lang: Lang, home: &Path) -> ManifestRead {
    let path = app_dir.join(RUNTIME_MANIFEST_FILE);
    let shown = path.display();
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return ManifestRead::Absent,
        Err(e) => return ManifestRead::Invalid(format!("Could not read {shown}: {e}")),
    };
    let raw: RawRuntimeManifest = match serde_json::from_str(&text) {
        Ok(raw) => raw,
        Err(e) => return ManifestRead::Invalid(format!("Could not parse {shown}: {e}")),
    };
    let warnings = schema_warnings(raw.schema_version.as_deref());
    match accept(raw, lang, home) {
        Ok(manifest) => ManifestRead::Ready { manifest, warnings },
        Err(reason) => ManifestRead::Invalid(reason),
    }
}

/// shinyelectron's two schema warnings, naming shinytauri.
/// An empty `schema_version` is none, as JavaScript's `!v`.
fn schema_warnings(schema_version: Option<&str>) -> Vec<String> {
    match schema_version {
        None | Some("") => vec![format!(
            "[shinytauri] runtime manifest has no schema_version; \
             built with an older shinytauri (expected v{MANIFEST_SCHEMA_VERSION})"
        )],
        Some(MANIFEST_SCHEMA_VERSION) => Vec::new(),
        Some(other) => vec![format!(
            "[shinytauri] runtime manifest schema version mismatch: \
             got v{other}, expected v{MANIFEST_SCHEMA_VERSION}. \
             Some features may not work correctly."
        )],
    }
}

/// The checks on a parsed manifest, in order: the language, then
/// `download_url`, then `install_path`.
fn accept(raw: RawRuntimeManifest, lang: Lang, home: &Path) -> Result<RuntimeManifest, String> {
    match raw.language.as_deref() {
        Some(language) if language == lang.id() => {}
        Some(language) => {
            return Err(format!(
                "{RUNTIME_MANIFEST_FILE} is for language \"{language}\", not \"{}\"",
                lang.id()
            ));
        }
        None => return Err(format!("{RUNTIME_MANIFEST_FILE} has no language")),
    }
    let download_url = non_empty(raw.download_url)
        .ok_or_else(|| format!("{RUNTIME_MANIFEST_FILE} has no download_url"))?;
    let install_path = non_empty(raw.install_path)
        .ok_or_else(|| format!("{RUNTIME_MANIFEST_FILE} has no install_path"))?;
    Ok(RuntimeManifest {
        language: lang,
        version: raw.version,
        download_url,
        install_path: expand_install_path(&install_path, home)?,
        sha256: non_empty(raw.sha256),
    })
}

/// `value`, unless it is empty.
fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.is_empty())
}

/// `raw` with a leading `~` replaced by `home` when `raw` is `~` or the `~`
/// is followed by a separator of the running system (`/`, and on Windows
/// also `\`), as shinyelectron's `expandHome` does. A `~` anywhere
/// else, as in a Windows short name such as `RUNNER~1`, is part of a name,
/// and `~user` is not a home.
/// A result that is not a full path, or that holds a `..` part, is refused:
/// Rust has no lexical normalization that matches Node's `path.normalize`.
/// So on macOS and Linux `~\r` is refused, where shinyelectron would make
/// the folder `<home>\r` beside the home folder.
pub fn expand_install_path(raw: &str, home: &Path) -> Result<PathBuf, String> {
    let path = match raw.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with(std::path::is_separator) => {
            // Joined as OS strings, so a home that is not valid Unicode
            // stays intact.
            let mut joined = OsString::from(home.as_os_str());
            joined.push(rest);
            PathBuf::from(joined)
        }
        _ => PathBuf::from(raw),
    };
    if path.is_absolute() && !path.components().any(|part| part == Component::ParentDir) {
        Ok(path)
    } else {
        Err(format!(
            "{RUNTIME_MANIFEST_FILE} install_path must be a full path without \"..\": {raw}"
        ))
    }
}

/// How a downloaded archive is unpacked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveKind {
    TarGz,
    Zip,
    /// A macOS installer package, opened with `pkgutil`.
    Pkg,
}

/// The kind of archive at `url`, from the extension of its path's last part,
/// case ignored: `.tar.gz`, `.tgz`, `.gz` or none is a tarball; `.zip`
/// and `.exe` are zips; `.pkg` is a package on macOS only. Anything else is
/// `Unsupported archive extension: <ext>`, the extension in lower case.
pub fn archive_kind(url: &str, os: Os) -> Result<ArchiveKind, String> {
    let path = match url::Url::parse(url) {
        Ok(parsed) => parsed.path().to_owned(),
        Err(_) => url.split(['?', '#']).next().unwrap_or(url).to_owned(),
    };
    let ext = extension(&path).to_ascii_lowercase();
    match ext.as_str() {
        "" | ".gz" | ".tgz" => Ok(ArchiveKind::TarGz),
        ".zip" | ".exe" => Ok(ArchiveKind::Zip),
        ".pkg" if os == Os::Mac => Ok(ArchiveKind::Pkg),
        _ => Err(format!("Unsupported archive extension: {ext}")),
    }
}

/// The extension of the last part of a URL path, as Node's `path.extname`
/// gives it: from the last `.`, unless that `.` starts the part.
fn extension(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rfind('.') {
        Some(dot) if dot > 0 => &name[dot..],
        _ => "",
    }
}

/// The `error` for a runtime that could not be set up.
pub fn setup_failed(lang: Lang, reason: &str) -> String {
    format!("Failed to set up {} runtime: {reason}", lang.name())
}

/// The `error` for a download that cannot start because the machine is
/// offline.
pub fn offline_message(lang: Lang) -> String {
    format!(
        "This app needs to download {} on first launch but no internet connection was \
         detected.\n\nPlease check your network connection and try again.",
        lang.name()
    )
}

#[cfg(test)]
mod tests {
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
            ManifestRead::Invalid(
                "runtime-manifest.json is for language \"R\", not \"r\"".to_string()
            )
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
}
