//! The suite rules the wrapper shares with R, checked against the
//! files R writes: `serve-paths.tsv`, the folder rule's table, and
//! `apps-manifest-suite.json`, a manifest `export_multi_app()` wrote, which
//! `tests/testthat/test-suite.R` writes again and compares. The fixtures live
//! here, not in `src/`, since every app copies `src/` and no app holds
//! `tests/`.

use std::fs;
use std::path::{Path, PathBuf};

use shinytauri_wrapper::apps_manifest::{
    APPS_MANIFEST_FILE, Serve, read_apps_manifest, resource_folder,
};

/// The folder that holds the shared fixtures.
fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

#[test]
fn the_folder_rule_matches_the_shared_table() {
    let table = fs::read_to_string(fixtures().join("serve-paths.tsv")).unwrap();
    let mut rows = table.lines();
    assert_eq!(rows.next(), Some("value\tfolder"));
    let mut checked = 0;
    for row in rows {
        let (value, folder) = row
            .split_once('\t')
            .unwrap_or_else(|| panic!("row {row:?} has no tab"));
        let resources = Path::new("res");
        let expected = if folder.is_empty() {
            None
        } else {
            Some(
                folder
                    .split('/')
                    .fold(resources.to_path_buf(), |path, segment| path.join(segment)),
            )
        };
        assert_eq!(
            resource_folder(value, resources),
            expected,
            "value {value:?}"
        );
        checked += 1;
    }
    assert!(checked > 0, "serve-paths.tsv has no rows");
}

#[test]
fn the_r_written_manifest_reads() {
    let resources = tempfile::tempdir().unwrap();
    let res = resources.path();
    fs::copy(
        fixtures().join("apps-manifest-suite.json"),
        res.join(APPS_MANIFEST_FILE),
    )
    .unwrap();

    let manifest = read_apps_manifest(res)
        .expect("the fixture is a valid manifest")
        .expect("the fixture is there");

    let ids: Vec<&str> = manifest.apps.iter().map(|app| app.id.as_str()).collect();
    assert_eq!(ids, ["live", "dash", "box"]);
    assert_eq!(
        manifest.apps[0].serve,
        Serve::Shinylive {
            subdir: "live".to_string()
        }
    );
    assert_eq!(
        manifest.apps[1].serve,
        Serve::Native {
            folder: res.join("apps").join("dash")
        }
    );
    assert_eq!(
        manifest.apps[2].serve,
        Serve::Container {
            folder: res.join("apps").join("box")
        }
    );
    assert_eq!(
        manifest.get("dash").map(|app| app.name.as_str()),
        Some("2048")
    );
    assert_eq!(manifest.site, Some(res.join("shinylive-site")));
    assert!(manifest.warnings.is_empty(), "{:?}", manifest.warnings);
}
