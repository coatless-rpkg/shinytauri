//! The updates against a local feed: the plugin's own check, download and
//! install, with a key pair made for the test. Every install goes to a stand-in
//! app in a temporary folder.

mod common;

use std::sync::{Arc, Mutex};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use common::http::{self, Reply, Server};
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::{Value, json};
use shinytauri_wrapper::config::UpdateSettings;
use shinytauri_wrapper::debug;
use shinytauri_wrapper::r_launch::Os;
use shinytauri_wrapper::updater::{self, PLUGIN};
use shinytauri_wrapper::updates::{Dialog, Handover, Outside, Ready, Running, Updates};
use tauri::test::{MockRuntime, mock_builder, mock_context, noop_assets};
use tauri::{App, AppHandle};
use tauri_plugin_updater::Update;
use tempfile::TempDir;

/// The running version.
const CURRENT: &str = "1.0.0";
/// The version the feeds offer.
const NEXT: &str = "1.1.0";

/// A minisign key pair, as `tauri signer generate` makes one.
struct Signer {
    pair: Ed25519KeyPair,
    id: [u8; 8],
}

impl Signer {
    fn new() -> Signer {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).expect("a key pair");
        Signer {
            pair: Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).expect("a key pair"),
            id: *b"throwawa",
        }
    }

    /// The public key as `plugins.updater.pubkey` holds it.
    fn public_key(&self) -> String {
        let key = self.line(self.pair.public_key().as_ref());
        BASE64.encode(format!("untrusted comment: minisign public key\n{key}\n"))
    }

    /// What a `.sig` file holds for `data`, signed for `version`.
    fn sign(&self, data: &[u8], version: Option<&str>) -> String {
        let version = version.map(|version| format!("\tversion:{version}"));
        let comment = format!(
            "timestamp:1700000000\tfile:app{}",
            version.unwrap_or_default()
        );
        let signature = self.pair.sign(data);
        let global = [signature.as_ref(), comment.as_bytes()].concat();
        let global = BASE64.encode(self.pair.sign(&global));
        let signature = self.line(signature.as_ref());
        BASE64.encode(format!(
            "untrusted comment: signature\n{signature}\ntrusted comment: {comment}\n{global}\n"
        ))
    }

    /// minisign's line for `bytes`: the algorithm, the key's id and `bytes`.
    fn line(&self, bytes: &[u8]) -> String {
        BASE64.encode([b"Ed", &self.id[..], bytes].concat())
    }
}

/// This system's name in a feed's `platforms`.
fn platform() -> String {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        os => os,
    };
    format!("{os}-{}", std::env::consts::ARCH)
}

/// A running app at [`CURRENT`] with the updater's `settings`, and no window.
fn app(settings: Value) -> App<MockRuntime> {
    debug::set_quiet_stderr(true);
    let mut context = mock_context(noop_assets());
    context.package_info_mut().version = CURRENT.parse().unwrap();
    let plugins = &mut context.config_mut().plugins.0;
    plugins.insert(PLUGIN.to_owned(), settings);
    mock_builder()
        .plugin(updater::plugin())
        .build(context)
        .expect("the app starts with the updater")
}

/// The settings R writes, with the feed at `server` as a rehearsal has it.
fn settings(server: &Server, key: &str) -> Value {
    let written = json!({
        "pubkey": key,
        "endpoints": ["https://example.invalid/latest.json"]
    });
    let feed = server.url("/latest.json").parse().unwrap();
    updater::plugin_settings(Some(UpdateSettings::default()), Some(&written), Some(&feed))
        .expect("the settings read")
        .expect("updates are on")
}

/// A folder served as a release: `latest.json` and the update file.
struct Release {
    server: Server,
    _folder: TempDir,
}

impl Release {
    /// `payload` as `version`, with `signature`.
    fn new(version: &str, payload: &[u8], signature: &str) -> Release {
        let folder = tempfile::tempdir().expect("a temporary folder");
        std::fs::write(folder.path().join("app.bin"), payload).expect("write the update");
        let server = http::serve_folder(folder.path());
        let feed = json!({
            "version": version,
            "notes": "",
            "pub_date": "2026-01-02T03:04:05Z",
            "platforms": {
                platform(): {"url": server.url("/app.bin"), "signature": signature}
            }
        });
        std::fs::write(folder.path().join("latest.json"), feed.to_string())
            .expect("write the feed");
        Release {
            server,
            _folder: folder,
        }
    }
}

/// The update `app` finds.
async fn found(app: &App<MockRuntime>) -> Update {
    let update = updater::check(updater::builder(app.handle())).await;
    update.expect("the feed answers").expect("there is one")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_newer_version_is_found_and_downloaded() {
    let signer = Signer::new();
    let payload = vec![7; 300_000];
    let release = Release::new(NEXT, &payload, &signer.sign(&payload, Some(NEXT)));
    let app = app(settings(&release.server, &signer.public_key()));
    let update = found(&app).await;
    assert_eq!(update.version, NEXT);
    assert_eq!(update.current_version, CURRENT);
    let log = debug::watch_log();
    assert_eq!(updater::download(&update).await, Ok(payload));
    let lines = log.lines();
    let done = "INFO Download progress: 100%";
    assert!(lines.iter().any(|line| line == done), "{lines:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_running_version_and_older_ones_are_no_update() {
    let signer = Signer::new();
    for version in [CURRENT, "0.9.9"] {
        let release = Release::new(version, b"x", &signer.sign(b"x", Some(version)));
        let app = app(settings(&release.server, &signer.public_key()));
        let found = updater::check(updater::builder(app.handle())).await;
        assert!(matches!(found, Ok(None)), "{version}");
    }
}

/// Each failure has a text for the dialog.
#[tokio::test(flavor = "multi_thread")]
async fn a_feed_that_does_not_answer_well_is_an_error() {
    let key = Signer::new().public_key();
    let elsewhere = json!({
        "version": NEXT,
        "platforms": {"plan9-mips": {"url": "http://127.0.0.1/x", "signature": ""}}
    });
    for (what, reply) in [
        ("no feed", http::status(404)),
        ("no JSON", http::ok(b"<html>")),
        ("no version", http::ok(b"{}")),
        (
            "another system's",
            http::ok(elsewhere.to_string().as_bytes()),
        ),
    ] {
        let server = http::serve(vec![reply]);
        let app = app(settings(&server, &key));
        match updater::check(updater::builder(app.handle())).await {
            Err(text) => assert!(!text.trim().is_empty(), "{what}"),
            Ok(_) => panic!("{what} is no error"),
        }
    }
    // Nothing listens there any more.
    let gone = http::serve(vec![http::status(200)]);
    let settings = settings(&gone, &key);
    drop(gone);
    let app = app(settings);
    let offline = updater::check(updater::builder(app.handle())).await;
    assert!(offline.is_err());
}

/// The file must be what the key's owner signed, for the version the feed
/// names: a feed alone cannot pass off another file or an older release.
#[tokio::test(flavor = "multi_thread")]
async fn a_download_that_is_not_the_signed_one_is_refused() {
    let (signer, other) = (Signer::new(), Signer::new());
    for (what, signature, error) in [
        ("another key's", other.sign(b"new", Some(NEXT)), ""),
        ("another file's", signer.sign(b"old", Some(NEXT)), ""),
        (
            "another version's",
            signer.sign(b"new", Some(CURRENT)),
            "signed for version 1.0.0",
        ),
        (
            "no version's",
            signer.sign(b"new", None),
            "does not specify the version",
        ),
        ("no signature", String::new(), ""),
    ] {
        let release = Release::new(NEXT, b"new", &signature);
        let app = app(settings(&release.server, &signer.public_key()));
        let update = found(&app).await;
        let refused = updater::download(&update).await.expect_err(what);
        assert!(refused.contains(error), "{what}: {refused}");
    }
    let release = Release::new(NEXT, b"new", &signer.sign(b"new", Some(NEXT)));
    let app = app(settings(&release.server, &signer.public_key()));
    let good = updater::download(&found(&app).await).await;
    assert_eq!(good, Ok(b"new".to_vec()));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_that_is_missing_or_cut_short_is_an_error() {
    let signer = Signer::new();
    let signature = signer.sign(b"new", Some(NEXT));
    let cut = Reply::Cut {
        head: b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\n".to_vec(),
        body: b"ne".to_vec(),
    };
    for (what, reply) in [("missing", http::status(404)), ("cut", cut)] {
        let files = http::serve(vec![reply]);
        let feed = json!({
            "version": NEXT,
            "platforms": {platform(): {"url": files.url("/app.bin"), "signature": signature}}
        });
        let feed = http::serve(vec![http::ok(feed.to_string().as_bytes())]);
        let app = app(settings(&feed, &signer.public_key()));
        let update = found(&app).await;
        assert!(updater::download(&update).await.is_err(), "{what}");
    }
}

/// An app with the real feed and downloads, whose user takes every offer.
/// What [`Updates`] shows and hands over is noted, and nothing is installed.
struct Rehearsal {
    app: AppHandle<MockRuntime>,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Outside for Rehearsal {
    type Update = Update;

    fn version(update: &Update) -> &str {
        &update.version
    }

    async fn check(&self) -> Result<Option<Update>, String> {
        updater::check(updater::builder(&self.app)).await
    }

    async fn download(&self, update: &Update) -> Result<Vec<u8>, String> {
        updater::download(update).await
    }

    async fn ask(&self, dialog: Dialog) -> bool {
        let (title, _) = dialog.texts(Os::Windows);
        let shown = format!("{title}: {}", dialog.message);
        self.seen.lock().unwrap().push(shown);
        true
    }

    async fn hand_over(&self, _: Arc<Ready<Update>>) -> Handover {
        self.seen.lock().unwrap().push("handed over".to_owned());
        Handover::Restarting
    }

    fn recover(&self) {}

    fn replaced(&self) -> bool {
        false
    }
}

/// The whole rehearsal `SHINYTAURI_UPDATE_FEED` allows: everything up to the
/// install, which a copy in a cargo output folder refuses.
#[tokio::test(flavor = "multi_thread")]
async fn a_rehearsal_goes_as_far_as_the_install() {
    let signer = Signer::new();
    let release = Release::new(NEXT, b"new", &signer.sign(b"new", Some(NEXT)));
    for (running, last) in [
        (
            Running::Rehearsal,
            "Update Failed: The update could not be installed.",
        ),
        (Running::Installed, "handed over"),
    ] {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let app = app(settings(&release.server, &signer.public_key()));
        let outside = Rehearsal {
            app: app.handle().clone(),
            seen: Arc::clone(&seen),
        };
        let settings = UpdateSettings::default();
        let updates = Updates::new(outside, settings, running, CURRENT.to_owned());
        updates.check_now().await;
        assert_eq!(
            *seen.lock().unwrap(),
            [
                "Check for Updates: Version 1.1.0 is available",
                "Update Ready: A new version has been downloaded. Restart now to apply the update?",
                last
            ]
        );
    }
}

/// Installs over a stand-in app. Windows has none: there the plugin starts the
/// downloaded installer and ends the process.
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod installs {
    use std::path::{Path, PathBuf};

    use tauri_plugin_updater::UpdaterBuilder;

    use super::*;

    /// The app's updater, installing to the stand-in at `exe`.
    fn at(app: &App<MockRuntime>, exe: &Path) -> UpdaterBuilder {
        updater::builder(app.handle()).executable_path(exe)
    }

    /// A stand-in for an installed app in a temporary folder, and the file that
    /// updates it.
    struct StandIn {
        _dir: TempDir,
        /// What the updater takes as the running binary.
        exe: PathBuf,
    }

    #[cfg(target_os = "macos")]
    impl StandIn {
        fn new() -> StandIn {
            let dir = tempfile::tempdir().expect("a temporary folder");
            let exe = dir.path().join("Demo.app/Contents/MacOS/demo");
            std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
            std::fs::write(&exe, "old").unwrap();
            StandIn { _dir: dir, exe }
        }

        /// The bundler's `.app.tar.gz` with a binary that holds `text`.
        fn update(text: &str) -> Vec<u8> {
            let dir = tempfile::tempdir().expect("a temporary folder");
            let app = dir.path().join("app");
            let exe = app.join("Demo.app/Contents/MacOS/demo");
            std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
            std::fs::write(&exe, text).unwrap();
            let archive = dir.path().join("Demo.app.tar.gz");
            common::tarball(&app, &archive);
            std::fs::read(archive).unwrap()
        }
    }

    #[cfg(target_os = "linux")]
    impl StandIn {
        fn new() -> StandIn {
            let dir = tempfile::tempdir().expect("a temporary folder");
            let exe = dir.path().join("Demo.AppImage");
            std::fs::write(&exe, "old").unwrap();
            StandIn { _dir: dir, exe }
        }

        /// An AppImage as far as the updater looks: an ELF file.
        fn update(text: &str) -> Vec<u8> {
            let mut image = b"\x7fELF".to_vec();
            image.resize(64, 0);
            image.extend_from_slice(text.as_bytes());
            image
        }
    }

    impl StandIn {
        /// Whether the app is the one [`StandIn::update`] made with `text`.
        fn holds(&self, text: &str) -> bool {
            let file = std::fs::read(&self.exe).expect("the app is there");
            file.ends_with(text.as_bytes())
        }
    }

    /// Both installs replace the app: Restart's, and the one at the quit.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_install_replaces_the_app() {
        let signer = Signer::new();
        let payload = StandIn::update("new");
        let release = Release::new(NEXT, &payload, &signer.sign(&payload, Some(NEXT)));
        let app = app(settings(&release.server, &signer.public_key()));
        for at_quit in [false, true] {
            let stand_in = StandIn::new();
            let update = updater::check(at(&app, &stand_in.exe)).await;
            let update = update.unwrap().unwrap();
            let bytes = updater::download(&update).await.unwrap();
            assert!(stand_in.holds("old"), "a download replaces nothing");
            let ready = Ready { update, bytes };
            let installed = if at_quit {
                updater::install_quietly(at(&app, &stand_in.exe), &ready)
            } else {
                updater::install(&ready)
            };
            assert_eq!(installed, Ok(()), "{at_quit}");
            assert!(stand_in.holds("new"), "{at_quit}");
        }
    }

    /// An update that is no app leaves the app as it was, and so does one whose
    /// bytes changed after the download.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_install_that_fails_leaves_the_app() {
        let signer = Signer::new();
        let release = Release::new(NEXT, b"junk", &signer.sign(b"junk", Some(NEXT)));
        let app = app(settings(&release.server, &signer.public_key()));
        for tampered in [false, true] {
            let stand_in = StandIn::new();
            let update = updater::check(at(&app, &stand_in.exe)).await;
            let update = update.unwrap().unwrap();
            let mut bytes = updater::download(&update).await.unwrap();
            if tampered {
                bytes = StandIn::update("evil");
            }
            let ready = Ready { update, bytes };
            assert!(updater::install(&ready).is_err(), "{tampered}");
            let quietly = updater::install_quietly(at(&app, &stand_in.exe), &ready);
            assert!(quietly.is_err(), "{tampered}");
            assert!(stand_in.holds("old"), "{tampered}");
        }
    }
}
