//! Files as R writes them. Container settings: two `shinytauri.json`
//! files that `write_shinytauri_json()` wrote, which
//! `tests/testthat/test-container-settings.R` writes again and compares.
//! A dependency file with a per-user `bioconductor` field, which
//! `tests/testthat/test-dependency-fixtures.R` writes again and compares.
//! The fixtures live here, not in `src/`, since every app copies `src/` and
//! no app holds `tests/`.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};
use shinytauri_wrapper::backend::container::ContainerSettings;
use shinytauri_wrapper::bioc::{
    BiocChoice, PromptList, choose_bioc_release, prompt_list, saved_rows,
};
use shinytauri_wrapper::config::{
    BackendKind, Pairs, ShellConfig, ShellSettings, default_log_dir, log_settings, shell_settings,
};
use shinytauri_wrapper::debug::Level;
use shinytauri_wrapper::manifest::{
    BiocRelease, BiocStatus, Bioconductor, read_dependency_manifest,
};

/// The settings of a container app with no volumes and no env.
const PLAIN: &str = include_str!("fixtures/container-plain.json");
/// The same app with two volumes and four env values.
const VOLUMES_ENV: &str = include_str!("fixtures/container-volumes-env.json");

fn read(json: &str) -> ShellConfig {
    serde_json::from_str(json).expect("the fixture is a valid shinytauri.json")
}

/// The pairs, each name with its value.
fn pairs(items: &[(&str, Value)]) -> Pairs {
    Pairs(
        items
            .iter()
            .map(|(name, value)| (name.to_string(), value.clone()))
            .collect(),
    )
}

#[test]
fn container_settings_read_as_r_writes_them() {
    let cfg = read(PLAIN);
    assert_eq!(cfg.backend, BackendKind::Container);
    let settings = cfg.backend_config;
    assert_eq!(settings.container_engine.as_deref(), Some("docker"));
    assert_eq!(settings.container_image, None);
    assert_eq!(settings.container_tag.as_deref(), Some("4.6.2"));
    assert!(settings.pull_on_start);
    assert_eq!(settings.container_volumes, Pairs::default());
    assert_eq!(settings.container_env, Pairs::default());
}

/// serde_json sorts an object's keys unless `preserve_order` is on, so
/// this pins that the order and the JSON types are the file's.
#[test]
fn volumes_and_env_keep_file_order_and_types() {
    let settings = read(VOLUMES_ENV).backend_config;
    assert_eq!(
        settings.container_volumes,
        pairs(&[("~/data", json!("/data")), ("mydata", json!("/cache:ro"))])
    );
    assert_eq!(
        settings.container_env,
        pairs(&[
            ("MODE", json!("prod")),
            ("LEVEL", json!(4.1)),
            ("DEBUG", json!(true)),
            ("ZED", json!("z")),
        ])
    );
}

/// The container backend's settings come from the file R writes.
#[test]
fn container_settings_come_from_the_config() {
    let settings = ContainerSettings::from_config(&read(VOLUMES_ENV));
    assert_eq!(
        settings,
        ContainerSettings {
            engine: Some("docker".to_owned()),
            image: None,
            tag: Some("4.6.2".to_owned()),
            pull_on_start: true,
            volumes: pairs(&[("~/data", json!("/data")), ("mydata", json!("/cache:ro"))]).0,
            env: pairs(&[
                ("MODE", json!("prod")),
                ("LEVEL", json!(4.1)),
                ("DEBUG", json!(true)),
                ("ZED", json!("z")),
            ])
            .0,
            slug: Some("demo-app".to_owned()),
            app_type: "r-shiny".to_owned(),
            server_port: 3838,
            startup_timeout: Duration::from_secs(180),
            shutdown_timeout: Duration::from_secs(10),
        }
    );
}

/// R writes `log_level` `info` and an empty `log_dir` by default, which
/// the wrapper reads as its defaults with no warning.
#[test]
fn the_fixtures_carry_the_default_log_settings() {
    let home = std::env::temp_dir();
    for fixture in [PLAIN, VOLUMES_ENV] {
        let (settings, warnings) = log_settings(&read(fixture), &home);
        assert_eq!(settings.level, Level::Info);
        assert_eq!(settings.dir, default_log_dir(&home, "demo-app"));
        assert!(warnings.is_empty(), "{warnings:?}");
    }
}

/// R writes upstream's menu and tray defaults, the app's name as the
/// tooltip, and no About text, which the wrapper reads as its own defaults
/// with no warning.
#[test]
fn the_fixtures_carry_the_default_shell_settings() {
    let mut defaults = ShellSettings::default();
    defaults.tray.tooltip = Some("Demo App".to_owned());
    for fixture in [PLAIN, VOLUMES_ENV] {
        let (settings, warnings) = shell_settings(&read(fixture));
        assert_eq!(settings, defaults);
        assert!(warnings.is_empty(), "{warnings:?}");
    }
}

/// The `dependencies.json` that `generate_dependency_manifest()` writes for
/// a system app with shiny and Biostrings whose users choose their
/// Bioconductor release, built with 3.24.
fn bioc_per_user() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("dependencies-bioc-per-user.json")
}

/// The `bioconductor` field of [`bioc_per_user`], which reads with no
/// warning.
fn saved_bioconductor() -> Bioconductor {
    let (manifest, warnings) = read_dependency_manifest(&bioc_per_user());
    assert!(warnings.is_empty(), "{warnings:?}");
    manifest
        .expect("the fixture is a dependency file")
        .bioconductor
        .expect("the fixture has a bioconductor field")
}

/// One saved release and its R version.
fn row(release: &str, r_version: &str, status: BiocStatus) -> BiocRelease {
    BiocRelease {
        release: release.to_owned(),
        r_version: r_version.to_owned(),
        status,
    }
}

/// R leaves out the `future` row and the releases for R older than 4.4, and
/// writes each version as text, so 3.20 stays 3.20.
#[test]
fn the_bioconductor_dependency_file_reads_as_r_writes_it() {
    let bioc = saved_bioconductor();
    assert!(bioc.per_user);
    assert_eq!(bioc.release_at_build.as_deref(), Some("3.24"));
    assert_eq!(
        bioc.releases,
        [
            row("3.19", "4.4", BiocStatus::OutOfDate),
            row("3.20", "4.4", BiocStatus::OutOfDate),
            row("3.21", "4.5", BiocStatus::OutOfDate),
            row("3.22", "4.5", BiocStatus::OutOfDate),
            row("3.23", "4.6", BiocStatus::OutOfDate),
            row("3.24", "4.6", BiocStatus::Release),
            row("3.25", "4.7", BiocStatus::Devel),
        ]
    );
}

/// The choice among the saved releases, as shinyelectron makes it.
#[test]
fn the_saved_releases_choose_as_upstream_does() {
    let rows = saved_rows(&saved_bioconductor());
    assert_eq!(
        choose_bioc_release("4.6", &rows, None),
        BiocChoice::Release("3.24".to_owned())
    );
    assert_eq!(
        choose_bioc_release("4.6", &rows, Some("3.23.1")),
        BiocChoice::Keep("3.23".to_owned())
    );
    assert_eq!(
        choose_bioc_release("4.7", &rows, None),
        BiocChoice::Devel("3.25".to_owned())
    );
    assert_eq!(
        choose_bioc_release("4.3", &rows, None),
        BiocChoice::NoRelease
    );
}

/// A library with BiocVersion 3.23 keeps that release for R 4.6.2, so the
/// prompt lists only the app's package.
#[test]
fn the_prompt_list_from_the_saved_releases() {
    let bioc = saved_bioconductor();
    assert_eq!(
        prompt_list(
            &["Biostrings".to_owned()],
            Some(&bioc),
            None,
            Some("3.23"),
            Some("4.6.2")
        ),
        PromptList {
            listed: vec!["Biostrings".to_owned()],
            maybe: Vec::new(),
        }
    );
}
