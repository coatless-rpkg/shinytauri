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
#[path = "unit_tests/runtime_manifest.rs"]
mod tests;
