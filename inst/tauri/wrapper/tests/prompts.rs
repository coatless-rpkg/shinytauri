//! `SHINYTAURI_ANSWERS`: preset answers handed to a backend made from
//! a `shinytauri.json` as `Backend::new` makes it, run against the fake
//! `Rscript`.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use shinytauri_wrapper::backend::native_r::RDiscovery;
use shinytauri_wrapper::backend::{Backend, Discoveries};
use shinytauri_wrapper::config::{CONFIG_FILE, load_config};
use shinytauri_wrapper::prompt::LifecycleAction;
use shinytauri_wrapper::r_launch::{Os, SearchRoots};
use shinytauri_wrapper::status::{Phase, StatusLog};
use tokio::time::timeout;

use common::backend::{ONE_AT_A_TIME, free_port, statuses, with_phase};
use common::{fake_r, log_lines};

/// How long the test waits for the start.
const LIMIT: Duration = Duration::from_secs(30);

/// Writes `value` as JSON to `path`.
fn write_json(path: &Path, value: &Value) {
    let text = serde_json::to_string_pretty(value).expect("the value as JSON");
    std::fs::write(path, text).expect("write the JSON file");
}

/// Search roots under `dir` that do not exist, so discovery finds only the
/// fake.
fn no_roots(dir: &Path) -> SearchRoots {
    SearchRoots {
        windows_r_dirs: vec![dir.join("no-program-files")],
        mac_versions_dir: dir.join("no-versions"),
        mac_fixed: Vec::new(),
        linux_opt_r: dir.join("no-opt-r"),
        linux_fixed: Vec::new(),
    }
}

/// `Backend::for_app`, which `Backend::new` calls with the system's
/// discoveries, here with the fake as the R on the PATH: no test changes
/// `PATH`.
#[tokio::test]
async fn preset_answers_drive_the_install_prompt() {
    let _serial = ONE_AT_A_TIME.lock().await;
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let resources = tmp.path();
    let app = resources.join("app");
    std::fs::create_dir_all(&app).expect("the app folder");
    write_json(
        &app.join("dependencies.json"),
        &json!({
            "schema_version": "2",
            "language": "r",
            "packages": ["shiny", "rematch"],
            "repos": ["https://cloud.r-project.org"]
        }),
    );
    write_json(
        &resources.join(CONFIG_FILE),
        &json!({
            "app_name": "Prompt App",
            "app_slug": "prompt-app",
            "backend": "native-r",
            "backend_config": {"runtime_strategy": "system", "prompt_before_install": true},
            "server_port": free_port()
        }),
    );
    let bin = resources.join("bin");
    std::fs::create_dir_all(&bin).expect("the fake's folder");
    let rscript = fake_r(&bin, json!({"missing": ["rematch"]}));
    let discoveries = Discoveries {
        r: RDiscovery {
            command: rscript.into_os_string(),
            roots: no_roots(resources),
            os: Os::current(),
        },
        ..Discoveries::system()
    };
    let home: PathBuf = resources.join("home");
    let cfg = load_config(resources).expect("the settings");
    let backend =
        Backend::for_app(&cfg, &app, resources, &home, &discoveries, false).with_answers(vec![
            LifecycleAction::Install {
                lib_path: Some("app-local".to_owned()),
            },
        ]);
    let log = StatusLog::new();

    let started = timeout(LIMIT, backend.start(log.clone()))
        .await
        .expect("the start ends");
    assert!(started.is_ok(), "{started:?}: {:#?}", statuses(&log).await);
    assert_eq!(
        with_phase(&log, Phase::AwaitingInstallConfirmation)
            .await
            .len(),
        1
    );
    let folder = home.join(".shinytauri").join("libraries").join("default");
    let lines = log_lines(&bin);
    let installs: Vec<&str> = lines
        .iter()
        .filter_map(|line| line.strip_prefix("install "))
        .collect();
    // The installer's code holds the folder as given.
    assert_eq!(installs, [format!("rematch {}", folder.to_string_lossy())]);
    assert!(
        lines.iter().any(|line| line.starts_with("run ")),
        "{lines:?}"
    );
    assert_eq!(backend.pending(), None);
    backend.stop(&log).await;
}
