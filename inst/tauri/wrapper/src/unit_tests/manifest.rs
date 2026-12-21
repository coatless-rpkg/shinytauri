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
