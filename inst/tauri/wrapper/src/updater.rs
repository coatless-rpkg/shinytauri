//! The updates' dealings with the system: whether the app gets the updater
//! plugin and with which settings, the feed, the download and the install,
//! and what `updates.rs` needs from the running app.

use std::path::Path;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use tauri::plugin::TauriPlugin;
use tauri::utils::config::BundleType;
use tauri::{AppHandle, Manager, Runtime, async_runtime};
use tauri_plugin_updater::{Config, Update, UpdaterBuilder, UpdaterExt};
use tokio::sync::oneshot;
use url::Url;

use crate::app::AppState;
use crate::commands;
use crate::config::{UpdateSettings, is_cargo_output_dir};
use crate::debug::{self, Level};
use crate::download::{STALL_LIMIT, error_chain};
use crate::process::lock;
use crate::quit;
use crate::r_launch::Os;
use crate::shell::MAIN_LABEL;
use crate::suite::{Sender, Suite};
use crate::updates::{
    Dialog, Handover, INSTALLING, Kind, Outside, Progress, Ready, Updates, quiet_argument,
    start_again,
};

/// The plugin's name in `tauri.conf.json`'s `plugins`.
pub const PLUGIN: &str = "updater";

/// How long a feed may take to answer, in all.
const CHECK_LIMIT: Duration = Duration::from_secs(30);

/// The plugin settings of an app whose `updates` are on, given those that
/// `tauri.conf.json` has: both must be there, or there is no updater. A local
/// `feed` takes the place of the endpoints. A file must always name the
/// version it was signed for, so that a feed cannot offer an older release as
/// a newer one. Settings the plugin cannot use give the WARN text, and the app
/// runs without updates; the plugin itself would keep it from starting.
pub fn plugin_settings(
    updates: Option<UpdateSettings>,
    plugin: Option<&Value>,
    feed: Option<&Url>,
) -> Result<Option<Value>, String> {
    if updates.is_none() {
        return Ok(None);
    }
    let Some(plugin) = plugin.filter(|plugin| !plugin.is_null()) else {
        return Err(off("tauri.conf.json has no updater settings"));
    };
    let mut plugin = plugin.clone();
    if let Some(members) = plugin.as_object_mut() {
        members.insert("requireSignedVersion".to_owned(), json!(true));
        if let Some(feed) = feed {
            members.insert("endpoints".to_owned(), json!([feed]));
            members.insert("dangerousInsecureTransportProtocol".to_owned(), json!(true));
        }
    }
    let settings = Config::deserialize(&plugin).map_err(|err| off(&err.to_string()))?;
    if settings.endpoints.is_empty() {
        return Err(off("the updater settings name no endpoint"));
    }
    if settings.pubkey.trim().is_empty() {
        return Err(off("the updater settings have no public key"));
    }
    Ok(Some(plugin))
}

/// The WARN for updates that stay off because of `reason`.
fn off(reason: &str) -> String {
    format!("Updates are off: {reason}")
}

/// The plugin, which reads the settings [`plugin_settings`] gave. Its
/// commands stay out of every page's reach, as no capability names them.
pub fn plugin<R: Runtime>() -> TauriPlugin<R, Config> {
    tauri_plugin_updater::Builder::new().build()
}

/// Whether the binary `exe` runs from what an update replaces: on macOS an
/// `.app`, and not one in a cargo output folder, on a `read_only` volume,
/// which a disk image is, or among the copies macOS runs of an app that was
/// downloaded and not yet moved; on Linux an AppImage, mounted or unpacked at
/// `appdir`, or a package of its own `bundle` type; on Windows any folder, as
/// an update there is an installer. Elsewhere the plugin would replace the
/// folder or file the binary happens to be in.
pub fn packaged(
    os: Os,
    exe: &Path,
    read_only: bool,
    appimage: bool,
    appdir: Option<&Path>,
    bundle: Option<&BundleType>,
) -> bool {
    match os {
        Os::Windows => true,
        Os::Mac => {
            let app = exe.ancestors().nth(3);
            let inside = exe
                .parent()
                .is_some_and(|dir| dir.ends_with("Contents/MacOS"));
            inside
                && app.is_some_and(|app| app.extension().is_some_and(|ext| ext == "app"))
                && !read_only
                && !exe.iter().any(|part| part == "AppTranslocation")
                && !exe.ancestors().any(is_cargo_output_dir)
        }
        Os::Linux => {
            matches!(bundle, Some(BundleType::Deb | BundleType::Rpm))
                || (appimage && appdir.is_some_and(|dir| exe.starts_with(dir)))
        }
    }
}

/// [`packaged`] for the running binary.
pub fn runs_packaged() -> bool {
    let Ok(exe) = tauri::utils::platform::current_exe() else {
        return false;
    };
    let appdir = std::env::var_os("APPDIR").and_then(|dir| Path::new(&dir).canonicalize().ok());
    packaged(
        Os::current(),
        &exe,
        on_read_only_volume(&exe),
        std::env::var_os("APPIMAGE").is_some(),
        appdir.as_deref(),
        tauri::utils::platform::bundle_type().as_ref(),
    )
}

/// Whether `path` is on a volume mounted read-only, as a disk image is. Only
/// macOS asks.
#[cfg(target_os = "macos")]
fn on_read_only_volume(path: &Path) -> bool {
    use std::ffi::CString;
    use std::mem::MaybeUninit;
    use std::os::unix::ffi::OsStrExt;

    let Ok(path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    let mut volume = MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: a valid C string, and room for the one struct that the call
    // fills when it gives 0.
    let flags = unsafe {
        if libc::statfs(path.as_ptr(), volume.as_mut_ptr()) != 0 {
            return false;
        }
        volume.assume_init().f_flags
    };
    flags & libc::MNT_RDONLY.cast_unsigned() != 0
}

#[cfg(not(target_os = "macos"))]
fn on_read_only_volume(_: &Path) -> bool {
    false
}

/// Which file the app is on disk now, the AppImage or else the binary, as
/// [`file_id`] gives it.
fn own_file_id() -> Option<(u64, u64)> {
    let package = tauri::utils::platform::bundle_type();
    let package = matches!(package, Some(BundleType::Deb | BundleType::Rpm));
    let appimage = std::env::var_os("APPIMAGE").filter(|_| Os::current() == Os::Linux && !package);
    match appimage {
        Some(file) => file_id(Path::new(&file)),
        None => file_id(&tauri::utils::platform::current_exe().ok()?),
    }
}

/// `file`'s volume and its number there, which no other file gets while the
/// app runs from it; `None` when it is gone. Windows lets nothing replace a
/// running binary, so it has none.
fn file_id(file: &Path) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        file.metadata().ok().map(|meta| (meta.dev(), meta.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = file;
        None
    }
}

/// The updater that the feed, the download and the install go through. A
/// connection that stalls fails, as the app's other downloads do. On Windows
/// the plugin ends the process once the installer runs; its own hook before
/// that hides every window and drops the tray, which an installer that does
/// not start would leave so.
pub fn builder<R: Runtime>(app: &AppHandle<R>) -> UpdaterBuilder {
    app.updater_builder()
        .timeout(CHECK_LIMIT)
        .configure_client(|client| {
            client
                .connect_timeout(STALL_LIMIT)
                .read_timeout(STALL_LIMIT)
        })
        .on_before_exit(|| {})
}

/// Asks the feed for a version newer than the running one.
pub async fn check(builder: UpdaterBuilder) -> Result<Option<Update>, String> {
    let updater = builder.build().map_err(text)?;
    updater.check().await.map_err(text)
}

/// Downloads `update`, with its progress in the log, and checks its
/// signature and the version it was signed for.
pub async fn download(update: &Update) -> Result<Vec<u8>, String> {
    let mut progress = Progress::default();
    let on_chunk = |len, total| {
        if let Some(percent) = progress.add(len, total) {
            debug::log(Level::Info, &format!("Download progress: {percent}%"));
        }
    };
    update.download(on_chunk, || {}).await.map_err(text)
}

/// Installs `ready` over the app. On Windows it starts the installer, which
/// starts the app again, and ends this process. On macOS it can ask for an
/// administrator on the main thread, so that thread must not wait for it from
/// another.
pub fn install(ready: &Ready<Update>) -> Result<(), String> {
    ready.update.install(&ready.bytes).map_err(text)
}

/// Installs `ready` for an app that quits: on Windows with an installer that
/// does not start the app again and, if it can, shows nothing. The plugin
/// sets both for an updater, not for an update, so `builder`'s updater takes
/// the update over.
pub fn install_quietly(builder: UpdaterBuilder, ready: &Ready<Update>) -> Result<(), String> {
    let updater = builder
        .installer_args(quiet_argument(&ready.bytes))
        .restart_after_install(false)
        .build()
        .map_err(text)?;
    let update = updater
        .restore_update(ready.update.raw_json.clone())
        .map_err(text)?
        .ok_or("The downloaded version is not newer than the running one")?;
    update.install(&ready.bytes).map_err(text)
}

/// `err` with its causes.
fn text(err: tauri_plugin_updater::Error) -> String {
    error_chain(&err)
}

/// The running app, for its updates.
pub struct ThisApp {
    app: AppHandle,
    /// The suite's app that the last handover stopped.
    stopped: Mutex<Option<String>>,
    /// The app on disk, as it was at the start.
    on_disk: Option<(u64, u64)>,
}

impl ThisApp {
    pub fn new(app: AppHandle) -> ThisApp {
        ThisApp {
            app,
            stopped: Mutex::new(None),
            on_disk: own_file_id(),
        }
    }
}

impl Outside for ThisApp {
    type Update = Update;

    fn version(update: &Update) -> &str {
        &update.version
    }

    async fn check(&self) -> Result<Option<Update>, String> {
        check(builder(&self.app)).await
    }

    async fn download(&self, update: &Update) -> Result<Vec<u8>, String> {
        download(update).await
    }

    async fn ask(&self, dialog: Dialog) -> bool {
        let (tx, rx) = oneshot::channel();
        let (app, asked) = (self.app.clone(), dialog.clone());
        // macOS makes a dialog on the main thread only.
        let sent = self.app.run_on_main_thread(move || {
            let _ = tx.send(message_dialog(&app, &asked).show());
        });
        match (sent, rx.await) {
            (Ok(()), Ok(answer)) => dialog.accepted(&answer.await),
            _ => false,
        }
    }

    /// Like the quit after its question, with the window kept open on the
    /// shutdown screen: the servers stop first, as the install replaces the
    /// files they run from.
    async fn hand_over(&self, ready: Arc<Ready<Update>>) -> Handover {
        let state = self.app.state::<AppState>();
        {
            // Held as `begin_quit` holds it: an exit that begins meanwhile
            // either stops this one or finds the gate closed.
            let _slot = lock(&state.quit_run);
            if state.shut_down.load(SeqCst) || !state.session.begin_quitting() {
                return Handover::Quitting;
            }
            state.install_gate.close();
        }
        *lock(&self.stopped) = state.suite.as_deref().and_then(Suite::current);
        quit::show_shutdown(
            &state.session,
            state.suite.as_deref(),
            &state.log,
            INSTALLING,
        );
        quit::screen_shown(&state.quit_shown).await;
        quit::stop_servers(
            state.backend.as_deref(),
            state.suite.as_deref(),
            &state.log,
            state.shutdown_timeout,
        )
        .await;
        crate::app::flush_window_state(&self.app);
        let version = &ready.update.version;
        debug::log(Level::Info, &format!("Installing version {version}"));
        let installed = async_runtime::spawn_blocking(move || install(&ready)).await;
        let installed = installed.unwrap_or_else(|err| Err(err.to_string()));
        let exit_held = state.install_gate.open();
        if state.shut_down.load(SeqCst) {
            return Handover::Quitting;
        }
        match installed {
            Err(error) if !exit_held => {
                state.session.end_quitting();
                return Handover::Failed(error);
            }
            Err(error) => crate::updates::log_error(&error),
            Ok(()) => {}
        }
        // Everything has stopped, so the exit has nothing left to do.
        state.shut_down.store(true, SeqCst);
        if exit_held {
            self.app.exit(0);
        } else {
            // The next copy would otherwise find this one running and end.
            drop(lock(&state.instance_lock).take());
            self.app.request_restart();
        }
        Handover::Restarting
    }

    fn recover(&self) {
        let state = self.app.state::<AppState>();
        if state.shut_down.load(SeqCst) || state.session.quitting() {
            return;
        }
        state.tray_feed.reopened();
        let open_app = lock(&self.stopped).take();
        match &state.suite {
            Some(suite) => suite.act(start_again(open_app), Sender::Launcher),
            None => {
                if let Err(err) = commands::retry(&self.app, &state) {
                    debug::log(
                        Level::Error,
                        &format!("Could not start the app again: {err}"),
                    );
                }
            }
        }
    }

    fn replaced(&self) -> bool {
        own_file_id() != self.on_disk
    }
}

/// `dialog` as rfd's, over the main window when the user can see it: a
/// dialog of a hidden window would be hidden too. Main thread only.
fn message_dialog(app: &AppHandle, dialog: &Dialog) -> rfd::AsyncMessageDialog {
    let (title, description) = dialog.texts(Os::current());
    let shown = rfd::AsyncMessageDialog::new()
        .set_level(match dialog.kind {
            Kind::Info => rfd::MessageLevel::Info,
            Kind::Warning => rfd::MessageLevel::Warning,
            Kind::Error => rfd::MessageLevel::Error,
        })
        .set_title(title)
        .set_description(description)
        .set_buttons(dialog.buttons());
    let window = app.get_webview_window(MAIN_LABEL).filter(|window| {
        window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(false)
    });
    match window {
        Some(window) => shown.set_parent(&window),
        None => shown,
    }
}

/// Installs the update that waits for the app to quit, if `auto_install` left
/// one. Its servers have stopped. Main thread only.
pub fn install_at_exit(app: &AppHandle, updates: &Updates<ThisApp>) {
    let Some(ready) = updates.take_for_quit() else {
        return;
    };
    // The window cannot answer while the install runs.
    if let Some(window) = app.get_webview_window(MAIN_LABEL) {
        let _ = window.hide();
    }
    let version = &ready.update.version;
    debug::log(Level::Info, &format!("Installing version {version}"));
    if let Err(error) = install_quietly(builder(app), &ready) {
        crate::updates::log_error(&error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Not a key: the settings are only read.
    fn plugin() -> Value {
        json!({
            "pubkey": "a2V5",
            "endpoints": ["https://example.org/app/latest.json"]
        })
    }

    fn on() -> Option<UpdateSettings> {
        Some(UpdateSettings::default())
    }

    #[test]
    fn the_updater_needs_both_settings() {
        let plugin = plugin();
        assert_eq!(plugin_settings(None, None, None), Ok(None));
        assert_eq!(plugin_settings(None, Some(&plugin), None), Ok(None));
        for missing in [None, Some(&Value::Null)] {
            assert_eq!(
                plugin_settings(on(), missing, None),
                Err("Updates are off: tauri.conf.json has no updater settings".to_owned())
            );
        }
        let both = plugin_settings(on(), Some(&plugin), None);
        assert!(both.unwrap().is_some());
    }

    /// Every update names the version it was signed for, whatever the
    /// settings say of that.
    #[test]
    fn a_signed_version_is_always_required() {
        for written in [None, Some(false), Some(true)] {
            let mut plugin = plugin();
            if let Some(written) = written {
                plugin["requireSignedVersion"] = json!(written);
            }
            let settings = plugin_settings(on(), Some(&plugin), None);
            let settings = settings.unwrap().expect("updates are on");
            assert_eq!(settings["requireSignedVersion"], true, "{written:?}");
            assert_eq!(settings["pubkey"], plugin["pubkey"]);
            assert_eq!(settings["endpoints"], plugin["endpoints"]);
        }
    }

    /// Settings the plugin would stop the app for only turn updates off.
    #[test]
    fn settings_the_plugin_cannot_use_turn_updates_off() {
        let with = |name: &str, value: Value| {
            let mut plugin = plugin();
            plugin[name] = value;
            plugin_settings(on(), Some(&plugin), None)
        };
        for (name, value) in [
            ("pubkey", json!(3)),
            ("pubkey", json!(" ")),
            ("endpoints", json!([])),
            ("endpoints", json!(["latest.json"])),
            ("windows", json!({"installMode": "loud"})),
        ] {
            let warning = with(name, value.clone()).expect_err("updates are off");
            let start = "Updates are off: ";
            assert!(
                warning.starts_with(start) && warning.len() > start.len(),
                "{name} {value}: {warning}"
            );
        }
        assert!(plugin_settings(on(), Some(&json!("x")), None).is_err());
    }

    /// A rehearsal keeps the key, so it still checks signatures.
    #[test]
    fn a_local_feed_takes_the_place_of_the_endpoints() {
        let feed = Url::parse("http://127.0.0.1:4321/latest.json").unwrap();
        let settings = plugin_settings(on(), Some(&plugin()), Some(&feed));
        assert_eq!(
            settings,
            Ok(Some(json!({
                "pubkey": "a2V5",
                "endpoints": ["http://127.0.0.1:4321/latest.json"],
                "dangerousInsecureTransportProtocol": true,
                "requireSignedVersion": true
            })))
        );
        assert_eq!(
            plugin_settings(None, Some(&plugin()), Some(&feed)),
            Ok(None)
        );
    }

    #[test]
    fn a_mac_app_updates_only_as_an_app() {
        let mac = |exe: &str| packaged(Os::Mac, Path::new(exe), false, false, None, None);
        assert!(mac("/Applications/Demo.app/Contents/MacOS/demo"));
        assert!(mac("/Users/me/My Apps/Demo App.app/Contents/MacOS/demo"));
        for exe in [
            "/Users/me/Downloads/demo",
            "/Users/me/Demo/Contents/MacOS/demo",
            "/Applications/Demo.app/Contents/Resources/demo",
            "/Applications/Demo.app/demo",
            "demo",
        ] {
            assert!(!mac(exe), "{exe}");
        }
    }

    /// The bundler's own `.app`, which the next build would compare with.
    #[test]
    fn an_app_in_a_cargo_output_folder_is_not_packaged() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("target").join("release");
        let macos = output.join("bundle/macos/Demo.app/Contents/MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        let exe = macos.join("demo");
        assert!(packaged(Os::Mac, &exe, false, false, None, None));
        std::fs::write(output.join(".cargo-lock"), "").unwrap();
        assert!(!packaged(Os::Mac, &exe, false, false, None, None));
    }

    /// An app opened on its disk image, or downloaded and not yet moved.
    #[test]
    fn an_app_that_was_never_put_in_place_is_not_packaged() {
        let mac = |exe, read_only| packaged(Os::Mac, Path::new(exe), read_only, false, None, None);
        let image = "/Volumes/Demo/Demo.app/Contents/MacOS/demo";
        assert!(!mac(image, true));
        assert!(mac(image, false), "another disk may hold apps");
        let copy = "/private/var/folders/a/b/T/AppTranslocation/C/d/Demo.app/Contents/MacOS/demo";
        assert!(!mac(copy, true) && !mac(copy, false));
    }

    /// The system's own volume is read-only, and the temporary folder's is
    /// not.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_read_only_volume_is_seen() {
        assert!(on_read_only_volume(Path::new("/System/Library")));
        let dir = tempfile::tempdir().unwrap();
        assert!(!on_read_only_volume(dir.path()));
        assert!(!on_read_only_volume(&dir.path().join("none")));
    }

    /// A package manager writes a new file beside the old one and moves it
    /// over.
    #[cfg(unix)]
    #[test]
    fn another_file_in_its_place_has_another_id() {
        let dir = tempfile::tempdir().unwrap();
        let (app, new) = (dir.path().join("app"), dir.path().join("new"));
        std::fs::write(&app, "1.0.0").unwrap();
        // As the running app holds it.
        let _running = std::fs::File::open(&app).unwrap();
        let at_start = file_id(&app);
        assert!(at_start.is_some());
        std::fs::write(&new, "1.3.0").unwrap();
        assert_eq!(file_id(&app), at_start);
        std::fs::rename(&new, &app).unwrap();
        assert_ne!(file_id(&app), at_start);
        std::fs::remove_file(&app).unwrap();
        assert_eq!(file_id(&app), None);
        assert_eq!(own_file_id(), own_file_id());
    }

    /// `APPIMAGE` also reaches an app started from inside another AppImage,
    /// which the update would then replace.
    #[test]
    fn a_linux_app_updates_as_an_appimage_a_deb_or_an_rpm() {
        let exe = Path::new("/tmp/.mount_Demo1/usr/bin/demo");
        let own = Some(Path::new("/tmp/.mount_Demo1"));
        let other = Some(Path::new("/tmp/.mount_Term2"));
        let linux = |appimage, appdir, bundle: Option<BundleType>| {
            packaged(Os::Linux, exe, false, appimage, appdir, bundle.as_ref())
        };
        assert!(linux(true, own, None));
        assert!(linux(true, own, Some(BundleType::AppImage)));
        assert!(!linux(true, other, None));
        assert!(!linux(true, None, Some(BundleType::AppImage)));
        assert!(!linux(false, own, None));
        assert!(!linux(false, None, None));
        for bundle in [BundleType::Deb, BundleType::Rpm] {
            assert!(linux(false, None, Some(bundle)));
        }
        assert!(packaged(Os::Windows, exe, false, false, None, None));
    }

    /// Tests run from a cargo output folder, or from one beside it.
    #[test]
    fn this_test_is_no_installed_app() {
        assert!(cfg!(windows) || !runs_packaged());
    }
}
