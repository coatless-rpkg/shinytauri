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
#[path = "unit_tests/manifest.rs"]
mod tests;
