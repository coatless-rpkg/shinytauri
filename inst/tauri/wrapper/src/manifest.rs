//! The app's `dependencies.json`: the packages it needs, the repositories or
//! indexes to install them from, the Linux system libraries, and the optional
//! `bioconductor` field.

use std::fmt;
use std::fs;
use std::io;
use std::path::Path;

use serde::Deserialize;
use serde::de::value::MapAccessDeserializer;
use serde::de::{self, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};

/// The `schema_version` the R package writes (`MANIFEST_SCHEMA_VERSION` in
/// `R/constants.R`).
pub const MANIFEST_SCHEMA_VERSION: &str = "2";

/// The parts of `dependencies.json` the wrapper reads. Unknown members are
/// ignored.
#[derive(Clone, Debug, PartialEq)]
pub struct DependencyManifest {
    pub schema_version: Option<String>,
    pub language: Option<String>,
    pub packages: Vec<String>,
    pub repos: Repos,
    /// Python package indexes, the first one pip's `-i`.
    pub index_urls: Vec<String>,
    /// Python requirement specs in file order, or the bare names.
    pub requirements: Vec<String>,
    pub system_deps: SystemDeps,
    pub bioconductor: Option<Bioconductor>,
}

/// The Linux system libraries an R app needs, by package manager.
/// A `system_deps` that is not an object reads as empty, with no warning.
#[derive(Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct SystemDeps {
    #[serde(deserialize_with = "as_list")]
    pub debian: Vec<String>,
    #[serde(deserialize_with = "as_list")]
    pub fedora: Vec<String>,
}

/// Reads a list as shinyelectron's `asList` does: null is empty, a string is
/// one item, an array keeps its items. An array item that is not a string,
/// or a value of any other type, is an error, so the whole file is
/// unreadable, as a wrong type is for every other member.
fn as_list<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    deserializer.deserialize_any(AsListVisitor)
}

struct AsListVisitor;

impl<'de> Visitor<'de> for AsListVisitor {
    type Value = Vec<String>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a string, an array of strings, or null")
    }

    fn visit_unit<E: de::Error>(self) -> Result<Vec<String>, E> {
        Ok(Vec::new())
    }

    fn visit_none<E: de::Error>(self) -> Result<Vec<String>, E> {
        Ok(Vec::new())
    }

    fn visit_str<E: de::Error>(self, item: &str) -> Result<Vec<String>, E> {
        Ok(vec![item.to_owned()])
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<String>, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element::<String>()? {
            items.push(item);
        }
        Ok(items)
    }
}

/// Reads `system_deps`: an object as [`SystemDeps`], anything else as empty.
fn object_or_empty<'de, D: Deserializer<'de>>(deserializer: D) -> Result<SystemDeps, D::Error> {
    deserializer.deserialize_any(SystemDepsVisitor)
}

struct SystemDepsVisitor;

impl<'de> Visitor<'de> for SystemDepsVisitor {
    type Value = SystemDeps;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an object of system library lists")
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<SystemDeps, A::Error> {
        SystemDeps::deserialize(MapAccessDeserializer::new(map))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<SystemDeps, A::Error> {
        // Every item is read, or the parser stops at the first one left.
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(SystemDeps::default())
    }

    fn visit_unit<E: de::Error>(self) -> Result<SystemDeps, E> {
        Ok(SystemDeps::default())
    }

    fn visit_none<E: de::Error>(self) -> Result<SystemDeps, E> {
        Ok(SystemDeps::default())
    }

    fn visit_bool<E: de::Error>(self, _: bool) -> Result<SystemDeps, E> {
        Ok(SystemDeps::default())
    }

    fn visit_i64<E: de::Error>(self, _: i64) -> Result<SystemDeps, E> {
        Ok(SystemDeps::default())
    }

    fn visit_u64<E: de::Error>(self, _: u64) -> Result<SystemDeps, E> {
        Ok(SystemDeps::default())
    }

    fn visit_f64<E: de::Error>(self, _: f64) -> Result<SystemDeps, E> {
        Ok(SystemDeps::default())
    }

    fn visit_str<E: de::Error>(self, _: &str) -> Result<SystemDeps, E> {
        Ok(SystemDeps::default())
    }
}

/// The repository URLs, in the order the file gives them. The R package
/// writes an array, or a name-to-URL object when the developer named the
/// repositories; null or a missing member is no repositories.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Repos(pub Vec<String>);

impl<'de> Deserialize<'de> for Repos {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(ReposVisitor)
    }
}

/// Reads [`Repos`] without going through `serde_json::Value`, whose objects
/// are sorted by key unless serde_json's `preserve_order` feature is on.
struct ReposVisitor;

impl<'de> Visitor<'de> for ReposVisitor {
    type Value = Repos;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an array of URLs, an object of names and URLs, or null")
    }

    fn visit_unit<E: de::Error>(self) -> Result<Repos, E> {
        Ok(Repos::default())
    }

    fn visit_none<E: de::Error>(self) -> Result<Repos, E> {
        Ok(Repos::default())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Repos, A::Error> {
        let mut urls = Vec::new();
        while let Some(url) = seq.next_element::<String>()? {
            urls.push(url);
        }
        Ok(Repos(urls))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Repos, A::Error> {
        let mut urls = Vec::new();
        while let Some((_, url)) = map.next_entry::<IgnoredAny, String>()? {
            urls.push(url);
        }
        Ok(Repos(urls))
    }
}

/// The optional `bioconductor` member, written for `system` apps. It is
/// used to pick the user's Bioconductor release.
#[derive(Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Bioconductor {
    pub per_user: bool,
    pub release_at_build: Option<String>,
    pub releases: Vec<BiocRelease>,
}

/// One Bioconductor release and the R minor version it goes with, both as
/// text (`"3.10"` must not become `3.1`).
#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct BiocRelease {
    pub release: String,
    pub r_version: String,
    pub status: BiocStatus,
}

/// A release's status. Any status not listed here reads as `Unknown`.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum BiocStatus {
    Release,
    OutOfDate,
    Devel,
    Future,
    #[serde(other)]
    Unknown,
}

/// `dependencies.json` as read from the file, before `bioconductor` is
/// converted: a malformed `bioconductor` must not fail the whole file.
#[derive(Deserialize, Default)]
#[serde(default)]
struct RawManifest {
    schema_version: Option<String>,
    language: Option<String>,
    packages: Vec<String>,
    repos: Repos,
    #[serde(deserialize_with = "as_list")]
    index_urls: Vec<String>,
    #[serde(deserialize_with = "as_list")]
    requirements: Vec<String>,
    #[serde(deserialize_with = "object_or_empty")]
    system_deps: SystemDeps,
    bioconductor: Option<serde_json::Value>,
}

/// Read `dependencies.json` at `path`, returning it with its warnings.
///
/// A missing file gives no manifest and no warnings. A file that cannot be
/// read or parsed gives no manifest and one warning. A `schema_version`
/// other than [`MANIFEST_SCHEMA_VERSION`], or none, warns. A malformed
/// `bioconductor` member warns and is dropped.
pub fn read_dependency_manifest(path: &Path) -> (Option<DependencyManifest>, Vec<String>) {
    let shown = path.display();
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return (None, Vec::new()),
        Err(e) => return (None, vec![format!("Could not read {shown}: {e}")]),
    };
    let raw: RawManifest = match serde_json::from_str(&text) {
        Ok(raw) => raw,
        Err(e) => return (None, vec![format!("Could not read {shown}: {e}")]),
    };

    let mut warnings = Vec::new();
    match raw.schema_version.as_deref() {
        None | Some("") => warnings.push(format!(
            "{shown} has no schema version (expected {MANIFEST_SCHEMA_VERSION})"
        )),
        Some(MANIFEST_SCHEMA_VERSION) => {}
        Some(other) => warnings.push(format!(
            "{shown} has schema version {other}, expected {MANIFEST_SCHEMA_VERSION}; \
             some features may not work"
        )),
    }
    let bioconductor = match raw.bioconductor.map(serde_json::from_value) {
        None => None,
        Some(Ok(bioconductor)) => Some(bioconductor),
        Some(Err(e)) => {
            warnings.push(format!("Ignoring the bioconductor field in {shown}: {e}"));
            None
        }
    };

    let manifest = DependencyManifest {
        schema_version: raw.schema_version,
        language: raw.language,
        packages: raw.packages,
        repos: raw.repos,
        index_urls: raw.index_urls,
        requirements: raw.requirements,
        system_deps: raw.system_deps,
        bioconductor,
    };
    (Some(manifest), warnings)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Write `json` to `dependencies.json` in a new temporary folder and read
    /// it back.
    fn read(json: &str) -> (Option<DependencyManifest>, Vec<String>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dependencies.json");
        fs::write(&path, json).unwrap();
        read_dependency_manifest(&path)
    }

    /// A schema 2 manifest for `shiny` with this `bioconductor` value.
    fn with_bioconductor(value: &str) -> String {
        format!(r#"{{"schema_version":"2","packages":["shiny"],"bioconductor":{value}}}"#)
    }

    #[test]
    fn names_the_schema_version() {
        assert_eq!(MANIFEST_SCHEMA_VERSION, "2");
    }

    #[test]
    fn reads_packages_and_array_repos() {
        let (manifest, warnings) = read(
            r#"{"schema_version":"2","language":"r","packages":["shiny","bslib"],"binary_only":true,"repos":["https://cloud.r-project.org"]}"#,
        );
        let manifest = manifest.unwrap();
        assert_eq!(manifest.schema_version.as_deref(), Some("2"));
        assert_eq!(manifest.language.as_deref(), Some("r"));
        assert_eq!(manifest.packages, ["shiny", "bslib"]);
        assert_eq!(manifest.repos.0, ["https://cloud.r-project.org"]);
        assert_eq!(manifest.system_deps, SystemDeps::default());
        assert!(manifest.index_urls.is_empty());
        assert!(manifest.requirements.is_empty());
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    /// The Python manifest the R package writes for `demo-py-single`
    /// (python:227-236).
    #[test]
    fn index_urls_and_requirements_read_like_as_list() {
        let (manifest, warnings) = read(
            r#"{
  "schema_version": "2",
  "language": "python",
  "packages": ["matplotlib", "numpy", "shiny"],
  "binary_only": true,
  "index_urls": ["https://pypi.org/simple"],
  "requirements": ["shiny", "numpy", "matplotlib"]
}"#,
        );
        let manifest = manifest.unwrap();
        assert_eq!(manifest.language.as_deref(), Some("python"));
        assert_eq!(manifest.packages, ["matplotlib", "numpy", "shiny"]);
        assert_eq!(manifest.index_urls, ["https://pypi.org/simple"]);
        assert_eq!(manifest.requirements, ["shiny", "numpy", "matplotlib"]);
        assert!(warnings.is_empty(), "{warnings:?}");

        let (manifest, warnings) = read(
            r#"{"schema_version":"2","packages":["shiny"],"index_urls":"https://x/simple","requirements":null}"#,
        );
        let manifest = manifest.unwrap();
        assert_eq!(manifest.index_urls, ["https://x/simple"]);
        assert!(manifest.requirements.is_empty());
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn system_deps_lists_read_like_as_list() {
        let (manifest, warnings) = read(
            r#"{"schema_version":"2","packages":["shiny"],"system_deps":{"debian":"libx-dev","fedora":["a","b"]}}"#,
        );
        let system_deps = manifest.unwrap().system_deps;
        assert_eq!(system_deps.debian, ["libx-dev"]);
        assert_eq!(system_deps.fedora, ["a", "b"]);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn system_deps_that_is_not_an_object_reads_as_empty() {
        for json in [
            r#"{"schema_version":"2","packages":["shiny"],"system_deps":"libx"}"#,
            r#"{"schema_version":"2","packages":["shiny"],"system_deps":["libx",{"a":1}]}"#,
            r#"{"schema_version":"2","packages":["shiny"],"system_deps":3}"#,
            r#"{"schema_version":"2","packages":["shiny"],"system_deps":null}"#,
            r#"{"schema_version":"2","packages":["shiny"]}"#,
        ] {
            let (manifest, warnings) = read(json);
            let manifest = manifest.unwrap();
            assert_eq!(manifest.system_deps, SystemDeps::default(), "{json}");
            assert_eq!(manifest.packages, ["shiny"], "{json}");
            assert!(warnings.is_empty(), "{json}: {warnings:?}");
        }
    }

    #[test]
    fn a_non_string_list_item_makes_the_file_unreadable() {
        for member in [
            r#""index_urls":["a",1]"#,
            r#""requirements":[null]"#,
            r#""system_deps":{"debian":["a",1]}"#,
            r#""system_deps":{"fedora":[["b"]]}"#,
        ] {
            let (manifest, warnings) = read(&format!(
                r#"{{"schema_version":"2","packages":["shiny"],{member}}}"#
            ));
            assert!(manifest.is_none(), "{member}");
            assert_eq!(warnings.len(), 1, "{member}: {warnings:?}");
            assert!(warnings[0].starts_with("Could not read "), "{warnings:?}");
        }
    }

    #[test]
    fn reads_repos_given_as_an_object_in_order() {
        let (manifest, warnings) = read(
            r#"{"schema_version":"2","packages":["shiny"],"repos":{"CRAN":"https://a.example","BioCsoft":"https://b.example"}}"#,
        );
        assert_eq!(
            manifest.unwrap().repos.0,
            ["https://a.example", "https://b.example"]
        );
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn repos_null_or_absent_is_empty() {
        for json in [
            r#"{"schema_version":"2","packages":["shiny"],"repos":null}"#,
            r#"{"schema_version":"2","packages":["shiny"]}"#,
        ] {
            let (manifest, warnings) = read(json);
            assert!(manifest.unwrap().repos.0.is_empty(), "{json}");
            assert!(warnings.is_empty(), "{warnings:?}");
        }
    }

    #[test]
    fn a_missing_file_is_no_manifest() {
        let dir = tempfile::tempdir().unwrap();
        let (manifest, warnings) = read_dependency_manifest(&dir.path().join("dependencies.json"));
        assert!(manifest.is_none());
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn bad_json_is_no_manifest_with_a_warning() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dependencies.json");
        fs::write(&path, r#"{"packages":"#).unwrap();
        let (manifest, warnings) = read_dependency_manifest(&path);
        assert!(manifest.is_none());
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(
            warnings[0].contains(&path.display().to_string()),
            "{warnings:?}"
        );
    }

    #[test]
    fn an_old_schema_warns_and_still_reads() {
        for json in [
            r#"{"schema_version":"1","packages":["shiny"]}"#,
            r#"{"packages":["shiny"]}"#,
        ] {
            let (manifest, warnings) = read(json);
            assert_eq!(manifest.unwrap().packages, ["shiny"], "{json}");
            assert_eq!(warnings.len(), 1, "{warnings:?}");
            assert!(warnings[0].contains("schema version"), "{warnings:?}");
        }
    }

    #[test]
    fn bioconductor_absent_is_none() {
        let (manifest, warnings) = read(r#"{"schema_version":"2","packages":["shiny"]}"#);
        assert!(manifest.unwrap().bioconductor.is_none());
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn bioconductor_full_example() {
        let (manifest, warnings) = read(&with_bioconductor(
            r#"{"per_user":true,"release_at_build":"3.24","releases":[{"release":"3.24","r_version":"4.6","status":"release"},{"release":"3.10","r_version":"3.6","status":"out-of-date"},{"release":"3.25","r_version":"4.7","status":"future"}]}"#,
        ));
        let bioc = manifest.unwrap().bioconductor.unwrap();
        assert!(bioc.per_user);
        assert_eq!(bioc.release_at_build.as_deref(), Some("3.24"));
        assert_eq!(bioc.releases.len(), 3);
        assert_eq!(bioc.releases[0].release, "3.24");
        assert_eq!(bioc.releases[0].r_version, "4.6");
        assert_eq!(bioc.releases[1].release, "3.10");
        assert_eq!(bioc.releases[1].r_version, "3.6");
        let statuses: Vec<BiocStatus> = bioc.releases.iter().map(|r| r.status).collect();
        assert_eq!(
            statuses,
            [
                BiocStatus::Release,
                BiocStatus::OutOfDate,
                BiocStatus::Future
            ]
        );
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn bioconductor_unknown_keys_and_status() {
        let (manifest, warnings) = read(
            r#"{"schema_version":"2","packages":["shiny"],"written_by":{"tool":"later"},"bioconductor":{"per_user":true,"mirror":"none","releases":[{"release":"3.8","r_version":"3.5","status":"retired","notes":"old"},{"release":"3.23","r_version":"4.5","status":"devel"}]}}"#,
        );
        let bioc = manifest.unwrap().bioconductor.unwrap();
        assert_eq!(bioc.releases[0].status, BiocStatus::Unknown);
        assert_eq!(bioc.releases[1].status, BiocStatus::Devel);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn bioconductor_empty_releases() {
        let (manifest, warnings) = read(&with_bioconductor(r#"{"per_user":false,"releases":[]}"#));
        let bioc = manifest.unwrap().bioconductor.unwrap();
        assert!(!bioc.per_user);
        assert_eq!(bioc.release_at_build, None);
        assert!(bioc.releases.is_empty());
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn bioconductor_wrong_type_warns_and_drops_the_field() {
        for value in [r#""3.24""#, r#"{"releases":[{"release":3.24}]}"#] {
            let (manifest, warnings) = read(&with_bioconductor(value));
            let manifest = manifest.unwrap();
            assert!(manifest.bioconductor.is_none(), "{value}");
            assert_eq!(manifest.packages, ["shiny"], "{value}");
            assert_eq!(warnings.len(), 1, "{warnings:?}");
            assert!(warnings[0].contains("bioconductor"), "{warnings:?}");
        }
    }
}
