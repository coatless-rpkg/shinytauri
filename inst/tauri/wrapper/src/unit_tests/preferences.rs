use super::*;

/// The context of an app `app` with the home `/h`.
fn ctx(lang: Lang, os: Os) -> LibContext {
    LibContext {
        home: PathBuf::from("/h"),
        slug: "app".to_string(),
        lang,
        os,
        suite: false,
    }
}

/// The keys of every single app.
fn single_app_keys() -> PrefKeys {
    pref_keys(Lang::R, false)
}

/// A new folder holding `preferences.json` with `text`, and the file's
/// path.
fn prefs_file(text: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("preferences.json");
    fs::write(&path, text).unwrap();
    (dir, path)
}

#[test]
fn paths_under_the_home() {
    let home = Path::new("/h");
    assert_eq!(app_dir(home, "app"), Path::new("/h/.shinytauri/apps/app"));
    assert_eq!(
        preferences_path(home, "app"),
        Path::new("/h/.shinytauri/apps/app/preferences.json")
    );
    assert_eq!(venv_dir(home, "app"), Path::new("/h/.shinytauri/venvs/app"));
    assert_eq!(
        app_local_library(home, "app"),
        Path::new("/h/.shinytauri/libraries/app")
    );
}

/// Only a Python app in a suite has keys and a library of its own.
#[test]
fn pref_keys_and_library_names() {
    let keys = |runtime_path, lib_path| PrefKeys {
        runtime_path,
        lib_path,
    };
    assert_eq!(pref_keys(Lang::R, true), keys("runtime_path", "lib_path"));
    assert_eq!(
        pref_keys(Lang::Python, true),
        keys("python_runtime_path", "python_lib_path")
    );
    assert_eq!(
        pref_keys(Lang::Python, false),
        keys("runtime_path", "lib_path")
    );
    assert_eq!(library_name("s", Lang::Python, true), "s.python");
    assert_eq!(library_name("s", Lang::Python, false), "s");
    assert_eq!(library_name("s", Lang::R, true), "s");
}

#[test]
fn unsafe_slugs_read_as_default() {
    assert_eq!(DEFAULT_SLUG, "default");
    for slug in [
        None,
        Some(""),
        Some("."),
        Some(".."),
        Some("a/b"),
        Some("my app"),
    ] {
        assert_eq!(slug_or_default(slug), "default", "{slug:?}");
    }
    assert_eq!(slug_or_default(Some("sales-2.0_x")), "sales-2.0_x");
}

#[test]
fn wrong_types_read_as_unset() {
    let (_dir, path) = prefs_file(r#"{"lib_path": 3, "runtime_path": "/r", "theme": "dark"}"#);
    let prefs = read_preferences(&path, single_app_keys());
    assert_eq!(prefs.lib_path, None);
    assert_eq!(prefs.runtime_path.as_deref(), Some("/r"));
    // A suite's Python app reads keys of its own.
    assert_eq!(
        read_preferences(&path, pref_keys(Lang::Python, true)),
        Preferences::default()
    );
}

#[test]
fn non_objects_and_broken_files_read_as_none() {
    for text in ["[]", "null", r#"{"lib_path": "x""#] {
        let (_dir, path) = prefs_file(text);
        assert_eq!(
            read_preferences(&path, single_app_keys()),
            Preferences::default(),
            "{text}"
        );
    }
    let empty = tempfile::tempdir().unwrap();
    assert_eq!(
        read_preferences(&empty.path().join("preferences.json"), single_app_keys()),
        Preferences::default()
    );
}

#[test]
fn a_save_keeps_unknown_keys() {
    let (_dir, path) = prefs_file(r#"{"theme": "dark", "runtime_path": "/r"}"#);
    assert!(!save_preference(&path, "lib_path", "app-local").unwrap());
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "{\n  \"lib_path\": \"app-local\",\n  \"runtime_path\": \"/r\",\n  \"theme\": \"dark\"\n}"
    );
}

#[test]
fn a_save_replaces_an_unreadable_file() {
    let (_dir, path) = prefs_file("[]");
    assert!(save_preference(&path, "runtime_path", "/r").unwrap());
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "{\n  \"runtime_path\": \"/r\"\n}"
    );
}

#[test]
fn a_save_leaves_no_temp_file() {
    let home = tempfile::tempdir().unwrap();
    // The app's folder does not exist yet: the first save makes it.
    let path = preferences_path(home.path(), "app");
    assert!(!save_preference(&path, "lib_path", "system").unwrap());
    assert!(!save_preference(&path, "runtime_path", "/r").unwrap());
    let names: Vec<_> = fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["preferences.json"]);
    assert_eq!(
        read_preferences(&path, single_app_keys()),
        Preferences {
            lib_path: Some("system".to_string()),
            runtime_path: Some("/r".to_string()),
        }
    );
}

#[test]
fn library_choices() {
    let mac_r = ctx(Lang::R, Os::Mac);
    let choose = |choice: &str| resolve_lib_choice(choice, &mac_r);
    for choice in ["system", "", "  "] {
        assert_eq!(choose(choice), Ok(LibTarget::System), "{choice:?}");
    }
    let folder = |path: &str| Ok(LibTarget::Folder(PathBuf::from(path)));
    assert_eq!(choose("app-local"), folder("/h/.shinytauri/libraries/app"));
    assert_eq!(choose("~/lib"), folder("/h/lib"));
    assert_eq!(choose("~"), folder("/h"));
    assert_eq!(choose("/opt/lib"), folder("/opt/lib"));
}

#[test]
fn custom_paths_that_are_refused() {
    let cases = [
        ("lib", ctx(Lang::R, Os::Mac)),
        ("./lib", ctx(Lang::R, Os::Mac)),
        ("/a\u{7}b", ctx(Lang::R, Os::Mac)),
        ("/a\\b", ctx(Lang::R, Os::Mac)),
        ("/a:b", ctx(Lang::Python, Os::Mac)),
        ("C:\\a;b", ctx(Lang::Python, Os::Windows)),
    ];
    for (given, ctx) in cases {
        assert_eq!(
            resolve_lib_choice(given, &ctx),
            Err(format!(
                "The custom library folder must be a full path: {given}"
            )),
            "{given:?}"
        );
    }
}

#[test]
fn a_colon_is_fine_for_r() {
    assert_eq!(
        resolve_lib_choice("/a:b", &ctx(Lang::R, Os::Mac)),
        Ok(LibTarget::Folder(PathBuf::from("/a:b")))
    );
}

#[test]
fn windows_paths_are_judged_as_windows_paths() {
    let windows_r = ctx(Lang::R, Os::Windows);
    for given in [
        "C:\\R libs",
        "C:/R libs",
        "\\\\server\\share\\lib",
        "C:\\a;b",
    ] {
        assert_eq!(
            resolve_lib_choice(given, &windows_r),
            Ok(LibTarget::Folder(PathBuf::from(given))),
            "{given:?}"
        );
    }
    for given in ["C:lib", "\\lib", "/lib"] {
        assert!(resolve_lib_choice(given, &windows_r).is_err(), "{given:?}");
    }
}

#[test]
fn a_bad_saved_path_is_ignored() {
    let prefs = Preferences {
        lib_path: Some("relative/lib".to_string()),
        runtime_path: None,
    };
    let ctx = ctx(Lang::R, Os::Mac);
    assert_eq!(saved_lib_choice(&prefs, None, &ctx), None);
    // Ignored, it leaves the configured choice to act.
    assert_eq!(
        saved_lib_choice(&prefs, Some("app-local"), &ctx),
        Some((
            "app-local".to_string(),
            LibTarget::Folder(app_local_library(Path::new("/h"), "app"))
        ))
    );
}

#[test]
fn the_config_lib_path_is_the_second_choice() {
    let ctx = ctx(Lang::R, Os::Mac);
    let none = Preferences::default();
    assert_eq!(
        saved_lib_choice(&none, Some("app-local"), &ctx),
        Some((
            "app-local".to_string(),
            LibTarget::Folder(app_local_library(Path::new("/h"), "app"))
        ))
    );
    let saved = Preferences {
        lib_path: Some("system".to_string()),
        runtime_path: None,
    };
    assert_eq!(
        saved_lib_choice(&saved, Some("app-local"), &ctx),
        Some(("system".to_string(), LibTarget::System))
    );
    // An empty value is no choice, as `resolveLibPath`'s `if` reads it.
    let empty = Preferences {
        lib_path: Some(String::new()),
        runtime_path: None,
    };
    assert_eq!(saved_lib_choice(&empty, Some(""), &ctx), None);
    assert_eq!(saved_lib_choice(&none, None, &ctx), None);
}

#[test]
fn create_library_reports_the_folder() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    fs::write(&file, "").unwrap();
    let under_a_file = file.join("lib");
    let err = create_library(&under_a_file).unwrap_err();
    let start = format!(
        "Could not create the library folder {}: ",
        under_a_file.display()
    );
    assert!(err.starts_with(&start), "{err}");

    let nested = dir.path().join("a").join("b");
    assert_eq!(create_library(&nested), Ok(()));
    assert!(nested.is_dir());
}
