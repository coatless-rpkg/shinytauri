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
