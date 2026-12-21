use super::*;
use std::fs;

const ALL_OS: [Os; 3] = [Os::Windows, Os::Mac, Os::Linux];

/// Make an empty file at `path`, with its folders.
fn touch(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, "").unwrap();
}

#[test]
fn lang_names() {
    assert_eq!(Lang::R.name(), "R");
    assert_eq!(Lang::R.id(), "r");
    assert_eq!(Lang::R.folder(), "R");
    assert_eq!(Lang::Python.name(), "Python");
    assert_eq!(Lang::Python.id(), "python");
    assert_eq!(Lang::Python.folder(), "Python");
}

#[test]
fn bundled_r_finds_the_layout_the_r_side_writes() {
    for os in ALL_OS {
        let tmp = tempfile::tempdir().unwrap();
        let runtime = under(tmp.path(), &["runtime", "R"]);
        fs::create_dir_all(runtime.join("library")).unwrap();
        let rscript = under(
            &runtime,
            &["portable-r-4.6.2-macos-arm64", "bin", rscript_command(os)],
        );
        touch(&rscript);
        assert_eq!(
            bundled_r(&runtime, os),
            Some((rscript, "Found bundled R".to_string())),
            "{os:?}"
        );
    }
}

#[test]
fn bundled_r_prefers_a_portable_r_child() {
    let tmp = tempfile::tempdir().unwrap();
    let runtime = under(tmp.path(), &["runtime", "R"]);
    let portable = under(&runtime, &["x", "portable-r-4.6.2", "bin", "Rscript"]);
    touch(&portable);
    touch(&under(&runtime, &["x", "bin", "Rscript"]));
    assert_eq!(
        bundled_r(&runtime, Os::Mac),
        Some((portable, "Found bundled R: portable-r-4.6.2".to_string()))
    );
}

#[test]
fn bundled_r_skips_files_and_empty_folders() {
    let tmp = tempfile::tempdir().unwrap();
    let runtime = under(tmp.path(), &["runtime", "R"]);
    assert_eq!(bundled_r(&runtime, Os::Mac), None, "no runtime folder");
    touch(&runtime.join("readme"));
    fs::create_dir_all(runtime.join("a")).unwrap();
    assert_eq!(bundled_r(&runtime, Os::Mac), None);
    // An Rscript for another system does not count.
    touch(&under(&runtime, &["b", "bin", "Rscript"]));
    assert_eq!(bundled_r(&runtime, Os::Windows), None);
}

/// The seven places in each folder of `runtime/Python`, in order
/// (runtimes:55).
fn python_forms(exe: &str) -> [Vec<&str>; 7] {
    [
        vec!["python", "bin", exe],
        vec!["python", "bin", "python"],
        vec!["python", exe],
        vec!["bin", exe],
        vec!["bin", "python"],
        vec![exe],
        vec!["install", "bin", exe],
    ]
}

#[test]
fn bundled_python_tries_the_seven_forms_in_order() {
    for os in ALL_OS {
        let exe = python_exe(os);
        let forms = python_forms(exe);
        for first in 0..forms.len() {
            let tmp = tempfile::tempdir().unwrap();
            let runtime = under(tmp.path(), &["runtime", "Python"]);
            // `a` sorts before the `bin` folder the flat layout makes.
            let entry = runtime.join("a");
            for form in &forms[first..] {
                touch(&under(&entry, form));
            }
            touch(&under(&runtime, &["bin", exe]));
            assert_eq!(
                bundled_python(&runtime, os),
                Some(under(&entry, &forms[first])),
                "{os:?}, form {first}"
            );
        }
    }
}

#[test]
fn bundled_python_falls_back_to_the_flat_bin() {
    for os in ALL_OS {
        let tmp = tempfile::tempdir().unwrap();
        let runtime = under(tmp.path(), &["runtime", "Python"]);
        assert_eq!(bundled_python(&runtime, os), None, "{os:?}: no folder");
        let flat = under(&runtime, &["bin", python_exe(os)]);
        touch(&flat);
        // The folder `bin` is also an entry, whose `<exe>` form is the
        // same file, as in shinyelectron.
        assert_eq!(bundled_python(&runtime, os), Some(flat), "{os:?}");
    }
}

#[test]
fn bundled_python_finds_the_layout_the_r_side_writes() {
    let tmp = tempfile::tempdir().unwrap();
    let runtime = under(tmp.path(), &["runtime", "Python"]);
    fs::create_dir_all(under(&runtime, &["lib", "python", "site-packages"])).unwrap();
    let unix = under(&runtime, &["python", "bin", "python3"]);
    touch(&unix);
    let windows = under(&runtime, &["python", "python.exe"]);
    touch(&windows);
    assert_eq!(bundled_python(&runtime, Os::Mac), Some(unix.clone()));
    assert_eq!(bundled_python(&runtime, Os::Linux), Some(unix));
    assert_eq!(bundled_python(&runtime, Os::Windows), Some(windows));
}

#[test]
fn cached_r_on_linux_checks_only_bin() {
    let tmp = tempfile::tempdir().unwrap();
    let install = tmp.path().join("install");
    touch(&under(&install, &["portable-r-4.6.2", "bin", "Rscript"]));
    assert_eq!(cached_executable(Lang::R, &install, Os::Linux), None);
    let flat = under(&install, &["bin", "Rscript"]);
    touch(&flat);
    assert_eq!(cached_executable(Lang::R, &install, Os::Linux), Some(flat));
}

#[test]
fn cached_r_prefers_portable_r_children() {
    for os in [Os::Windows, Os::Mac] {
        let tmp = tempfile::tempdir().unwrap();
        let install = tmp.path().join("install");
        assert_eq!(cached_executable(Lang::R, &install, os), None, "{os:?}");
        let flat = under(&install, &["bin", rscript_command(os)]);
        touch(&flat);
        assert_eq!(
            cached_executable(Lang::R, &install, os),
            Some(flat),
            "{os:?}"
        );
        let portable = under(&install, &["portable-r-4.6.2", "bin", rscript_command(os)]);
        touch(&portable);
        assert_eq!(
            cached_executable(Lang::R, &install, os),
            Some(portable),
            "{os:?}"
        );
    }
}

#[test]
fn cached_python_order() {
    let tmp = tempfile::tempdir().unwrap();
    let install = tmp.path().join("install");
    assert_eq!(cached_executable(Lang::Python, &install, Os::Mac), None);
    let flat = install.join("python3");
    touch(&flat);
    assert_eq!(
        cached_executable(Lang::Python, &install, Os::Mac),
        Some(flat)
    );
    let flat_bin = under(&install, &["bin", "python3"]);
    touch(&flat_bin);
    assert_eq!(
        cached_executable(Lang::Python, &install, Os::Mac),
        Some(flat_bin.clone())
    );

    // A folder's forms come before the two flat ones.
    let tmp = tempfile::tempdir().unwrap();
    let install = tmp.path().join("install");
    let in_folder = under(&install, &["python", "bin", "python3"]);
    touch(&in_folder);
    touch(&install.join("python3"));
    assert_eq!(
        cached_executable(Lang::Python, &install, Os::Mac),
        Some(in_folder.clone())
    );
    // `bin` is a folder too, and it sorts before `python`: its `<exe>`
    // form is `install/bin/python3`, as in shinyelectron.
    let bin = under(&install, &["bin", "python3"]);
    touch(&bin);
    assert_eq!(
        cached_executable(Lang::Python, &install, Os::Mac),
        Some(bin)
    );

    // Each folder's three forms, in order.
    let tmp = tempfile::tempdir().unwrap();
    let install = tmp.path().join("install");
    let forms = [
        vec!["python", "bin", "python.exe"],
        vec!["python", "python.exe"],
        vec!["python", "install", "bin", "python.exe"],
    ];
    for form in forms.iter().rev() {
        let path = under(&install, form);
        touch(&path);
        assert_eq!(
            cached_executable(Lang::Python, &install, Os::Windows),
            Some(path)
        );
    }
}

#[test]
fn folders_are_taken_in_name_order() {
    let tmp = tempfile::tempdir().unwrap();
    let t = tmp.path();

    let runtime = under(t, &["runtime", "R"]);
    touch(&under(&runtime, &["b", "bin", "Rscript"]));
    let a = under(&runtime, &["a", "bin", "Rscript"]);
    touch(&a);
    assert_eq!(bundled_r(&runtime, Os::Mac).map(|(path, _)| path), Some(a));
    let older = under(&runtime, &["b", "portable-r-4.5.0", "bin", "Rscript"]);
    touch(&under(
        &runtime,
        &["b", "portable-r-4.6.2", "bin", "Rscript"],
    ));
    touch(&older);
    fs::remove_dir_all(runtime.join("a")).unwrap();
    assert_eq!(
        bundled_r(&runtime, Os::Mac),
        Some((older, "Found bundled R: portable-r-4.5.0".to_string()))
    );

    let runtime = under(t, &["runtime", "Python"]);
    touch(&under(&runtime, &["y", "python3"]));
    let x = under(&runtime, &["x", "python3"]);
    touch(&x);
    assert_eq!(bundled_python(&runtime, Os::Mac), Some(x));

    let install = t.join("cached-r");
    touch(&under(&install, &["portable-r-4.6.2", "bin", "Rscript"]));
    let older = under(&install, &["portable-r-4.5.0", "bin", "Rscript"]);
    touch(&older);
    assert_eq!(cached_executable(Lang::R, &install, Os::Mac), Some(older));

    let install = t.join("cached-python");
    touch(&under(&install, &["y", "python3"]));
    let x = under(&install, &["x", "python3"]);
    touch(&x);
    assert_eq!(cached_executable(Lang::Python, &install, Os::Mac), Some(x));
}

#[test]
fn python_path_commands_by_os() {
    assert_eq!(python_path_commands(Os::Windows), ["python.exe"]);
    assert_eq!(python_path_commands(Os::Mac), ["python3", "python"]);
    assert_eq!(python_path_commands(Os::Linux), ["python3", "python"]);
    assert_eq!(python_exe(Os::Windows), "python.exe");
    assert_eq!(python_exe(Os::Mac), "python3");
    assert_eq!(python_exe(Os::Linux), "python3");
}

#[test]
fn windows_python_folders() {
    for (name, expected) in [
        ("Python312", true),
        ("python3", true),
        ("PYTHON39", true),
        ("3.12", true),
        ("3.12-arm64", true),
        ("PythonX", false),
        ("Python", false),
        ("Launcher", false),
        ("3", false),
        ("3.", false),
        ("", false),
    ] {
        assert_eq!(windows_python_folder(name), expected, "{name}");
    }
}

#[test]
fn python_locations_in_order() {
    let tmp = tempfile::tempdir().unwrap();
    let t = tmp.path();
    let store = under(t, &["WindowsApps", "python.exe"]);
    touch(&store);
    let programs = t.join("Programs");
    for name in ["Python312", "Python311"] {
        touch(&under(&programs, &[name, "python.exe"]));
    }
    fs::create_dir_all(programs.join("Docs")).unwrap();
    fs::create_dir_all(programs.join("Python310")).unwrap();
    touch(&under(&programs, &["Launcher", "python.exe"]));
    let mac_first = under(t, &["homebrew", "python3"]);
    let mac_last = under(t, &["framework", "python3"]);
    touch(&mac_first);
    touch(&mac_last);
    let linux = under(t, &["usr-local", "python3"]);
    touch(&linux);
    let roots = PythonRoots {
        windows_store: Some(store.clone()),
        windows_dirs: vec![t.join("no-programs"), programs.clone()],
        mac_fixed: vec![
            mac_first.clone(),
            t.join("no-bin/python3"),
            mac_last.clone(),
        ],
        linux_fixed: vec![t.join("no-bin/python3"), linux.clone()],
    };
    assert_eq!(
        python_locations(Os::Windows, &roots),
        [
            store,
            under(&programs, &["Python311", "python.exe"]),
            under(&programs, &["Python312", "python.exe"]),
        ]
    );
    assert_eq!(python_locations(Os::Mac, &roots), [mac_first, mac_last]);
    assert_eq!(python_locations(Os::Linux, &roots), [linux]);

    // A store alias that is missing, or no store at all.
    let missing_store = PythonRoots {
        windows_store: Some(t.join("no-store/python.exe")),
        windows_dirs: vec![],
        ..roots.clone()
    };
    assert!(python_locations(Os::Windows, &missing_store).is_empty());
    let no_store = PythonRoots {
        windows_store: None,
        ..missing_store
    };
    assert!(python_locations(Os::Windows, &no_store).is_empty());
}

#[test]
fn python_system_roots() {
    let (store, dirs) = windows_python_roots(
        Some(OsStr::new(r"C:\L")),
        Some(OsStr::new(r"D:\PF")),
        Some(OsStr::new(r"D:\PF86")),
    );
    assert_eq!(
        store,
        Some(under(
            Path::new(r"C:\L"),
            &["Microsoft", "WindowsApps", "python.exe"]
        ))
    );
    assert_eq!(
        dirs,
        [
            under(Path::new(r"C:\L"), &["Programs", "Python"]),
            Path::new(r"D:\PF").join("Python"),
            Path::new(r"D:\PF86").join("Python"),
        ]
    );

    let usual = [
        Path::new(r"C:\Program Files").join("Python"),
        Path::new(r"C:\Program Files (x86)").join("Python"),
    ];
    assert_eq!(
        windows_python_roots(None, None, Some(OsStr::new(""))),
        (None, usual.to_vec())
    );
    // An empty variable counts as unset, as `||` does in JavaScript.
    assert_eq!(
        windows_python_roots(Some(OsStr::new("")), Some(OsStr::new("")), None),
        (None, usual.to_vec())
    );

    let roots = PythonRoots::system();
    assert_eq!(
        roots.mac_fixed,
        [
            "/opt/homebrew/bin/python3",
            "/usr/local/bin/python3",
            "/Library/Frameworks/Python.framework/Versions/Current/bin/python3",
        ]
        .map(PathBuf::from)
    );
    assert_eq!(
        roots.linux_fixed,
        ["/usr/bin/python3", "/usr/local/bin/python3"].map(PathBuf::from)
    );
    // The Windows part depends on the environment; see above.
    assert!(roots.windows_dirs.len() >= 2);
    assert!(roots.windows_dirs.iter().all(|dir| dir.ends_with("Python")));
}

#[test]
fn bundled_debug_lines() {
    assert_eq!(
        bundled_debug_line(Lang::R, Path::new("/a/Rscript")),
        "Found bundled R: /a/Rscript"
    );
    assert_eq!(
        bundled_debug_line(Lang::Python, Path::new("/b/python3")),
        "Found bundled Python: /b/python3"
    );
}

#[test]
fn child_env_by_source() {
    let removed = |names: &[&str]| -> Vec<(OsString, Option<OsString>)> {
        names
            .iter()
            .map(|name| (OsString::from(name), None))
            .collect()
    };
    for source in [RuntimeSource::Bundled, RuntimeSource::Downloaded] {
        assert_eq!(
            child_env(Lang::R, source),
            removed(&["R_ENVIRON", "R_PROFILE"]),
            "{source:?}"
        );
        assert_eq!(
            child_env(Lang::Python, source),
            removed(&["PYTHONHOME"]),
            "{source:?}"
        );
    }
    for lang in [Lang::R, Lang::Python] {
        assert!(
            child_env(lang, RuntimeSource::System).is_empty(),
            "{lang:?}"
        );
    }
}

/// A reader of an environment that holds only `vars`.
fn reader(vars: Vec<(String, String)>) -> impl Fn(&str) -> Option<OsString> {
    move |name| {
        vars.iter()
            .find(|(set, _)| set == name)
            .map(|(_, value)| OsString::from(value))
    }
}

/// A [`reader`] of `vars`.
fn env_of(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> + use<> {
    reader(
        vars.iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
    )
}

fn set(name: &str, value: &str) -> (OsString, Option<OsString>) {
    (OsString::from(name), Some(OsString::from(value)))
}

fn removed(name: &str) -> (OsString, Option<OsString>) {
    (OsString::from(name), None)
}

/// What an AppImage's `AppRun` sets for `appdir` over a user's
/// environment in which `user` sets the named variables, as AppImageKit
/// `src/AppRun.c`:169-194 at tag 13 builds it (two of its ten Qt
/// folders): its folders first, then the old value, so an unset or
/// empty one leaves a trailing `:`, apart from `XDG_DATA_DIRS`, whose
/// old value defaults to `/usr/local/share/:/usr/share/`; and
/// `PYTHONHOME` set to `$APPDIR/usr/`.
fn apprun_env(appdir: &str, user: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> + use<> {
    let old = |name: &str, default: &str| {
        user.iter()
            .find(|(set, _)| *set == name)
            .map_or(default.to_string(), |(_, value)| value.to_string())
    };
    let added: [(&str, &[&str]); 7] = [
        (
            "PATH",
            &["usr/bin/", "usr/sbin/", "usr/games/", "bin/", "sbin/"],
        ),
        (
            "LD_LIBRARY_PATH",
            &[
                "usr/lib/",
                "usr/lib/i386-linux-gnu/",
                "usr/lib/x86_64-linux-gnu/",
                "usr/lib32/",
                "usr/lib64/",
                "lib/",
                "lib/i386-linux-gnu/",
                "lib/x86_64-linux-gnu/",
                "lib32/",
                "lib64/",
            ],
        ),
        ("PYTHONPATH", &["usr/share/pyshared/"]),
        ("XDG_DATA_DIRS", &["usr/share/"]),
        ("PERLLIB", &["usr/share/perl5/", "usr/lib/perl5/"]),
        ("GSETTINGS_SCHEMA_DIR", &["usr/share/glib-2.0/schemas/"]),
        (
            "QT_PLUGIN_PATH",
            &[
                "usr/lib/qt4/plugins/",
                "usr/lib/x86_64-linux-gnu/qt5/plugins/",
            ],
        ),
    ];
    let mut env: Vec<(String, String)> = added
        .iter()
        .map(|(name, folders)| {
            let default = if *name == "XDG_DATA_DIRS" {
                "/usr/local/share/:/usr/share/"
            } else {
                ""
            };
            let mut value: String = folders
                .iter()
                .map(|folder| format!("{appdir}/{folder}:"))
                .collect();
            value.push_str(&old(name, default));
            (name.to_string(), value)
        })
        .collect();
    env.push(("PYTHONHOME".to_string(), format!("{appdir}/usr/")));
    env.push(("APPDIR".to_string(), appdir.to_string()));
    reader(env)
}

/// The folders `AppRun` puts in front of each search path, the empty
/// entries it leaves and its `PYTHONHOME` go; the user's own entries stay,
/// in order; a variable left with nothing is removed.
#[test]
fn appimage_additions_are_removed() {
    let appdir = Some(OsStr::new("/tmp/.mount_abc"));
    let env = env_of(&[
        (
            "LD_LIBRARY_PATH",
            "/tmp/.mount_abc/usr/lib/:/tmp/.mount_abc/lib/:/opt/mine:",
        ),
        (
            "PATH",
            "/tmp/.mount_abc/usr/bin/:/tmp/.mount_abc/bin/:/usr/local/bin:/usr/bin",
        ),
        (
            "XDG_DATA_DIRS",
            "/tmp/.mount_abc/usr/share/:/usr/local/share/:/usr/share/",
        ),
        ("PYTHONPATH", "/tmp/.mount_abc/usr/share/pyshared/:"),
        ("PYTHONHOME", "/tmp/.mount_abc/usr/"),
        // Not a search path AppRun changes.
        ("HOME", "/tmp/.mount_abc/usr"),
    ]);
    assert_eq!(
        appimage_scrub(appdir, env),
        [
            set("PATH", "/usr/local/bin:/usr/bin"),
            set("LD_LIBRARY_PATH", "/opt/mine"),
            removed("PYTHONPATH"),
            set("XDG_DATA_DIRS", "/usr/local/share/:/usr/share/"),
            removed("PYTHONHOME"),
        ]
    );

    // All of AppRun's changes over a user who set only PATH and
    // QT_PLUGIN_PATH, for each place the AppImage runtime puts APPDIR:
    // mounted, extracted (APPIMAGE_EXTRACT_AND_RUN), or named with a
    // trailing `/`.
    let user = [
        ("PATH", "/home/u/bin:/usr/bin"),
        ("QT_PLUGIN_PATH", "/opt/qt/plugins"),
    ];
    for (appdir, named) in [
        ("/tmp/.mount_SmokeX", "/tmp/.mount_SmokeX"),
        (
            "/tmp/appimage_extracted_948f",
            "/tmp/appimage_extracted_948f",
        ),
        ("/tmp/.mount_SmokeX", "/tmp/.mount_SmokeX/"),
    ] {
        assert_eq!(
            appimage_scrub(Some(OsStr::new(named)), apprun_env(appdir, &user)),
            [
                set("PATH", "/home/u/bin:/usr/bin"),
                removed("LD_LIBRARY_PATH"),
                removed("PYTHONPATH"),
                set("XDG_DATA_DIRS", "/usr/local/share/:/usr/share/"),
                removed("PERLLIB"),
                removed("GSETTINGS_SCHEMA_DIR"),
                set("QT_PLUGIN_PATH", "/opt/qt/plugins"),
                removed("PYTHONHOME"),
            ],
            "{named}"
        );
    }
}

/// Without an AppImage nothing changes, an empty entry included; with
/// one, a user's own search paths and `PYTHONHOME` stay as they are.
#[test]
fn a_user_environment_without_appdir_is_untouched() {
    let user = [
        ("PATH", "/usr/bin::/bin:"),
        ("LD_LIBRARY_PATH", "/tmp/.mount_abc/usr/lib/:/opt/mine:"),
        ("PYTHONHOME", "/tmp/.mount_abc/usr/"),
    ];
    for appdir in [None, Some(OsStr::new(""))] {
        assert_eq!(appimage_scrub(appdir, env_of(&user)), [], "{appdir:?}");
    }
    let appdir = Some(OsStr::new("/tmp/.mount_abc"));
    let own = env_of(&[
        ("PATH", "/usr/local/bin:/usr/bin"),
        ("LD_LIBRARY_PATH", "/opt/mine"),
        ("XDG_DATA_DIRS", "/usr/share"),
        ("PYTHONHOME", "/opt/python3.12"),
    ]);
    assert_eq!(appimage_scrub(appdir, own), []);
    assert_eq!(appimage_scrub(appdir, env_of(&[])), []);
}

/// An entry under APPDIR is one whose leading path components are
/// APPDIR's, not one whose text starts with it.
#[test]
fn a_folder_that_only_starts_with_appdir_text_stays() {
    let appdir = Some(OsStr::new("/tmp/.mount_abc"));
    let env = env_of(&[
        (
            "LD_LIBRARY_PATH",
            "/tmp/.mount_abcdef/lib:/tmp/.mount_abc/lib",
        ),
        ("PATH", "/tmp/.mount_abc:/tmp/.mount_abc.d/bin"),
        ("PYTHONHOME", "/tmp/.mount_abcdef/usr"),
    ]);
    assert_eq!(
        appimage_scrub(appdir, env),
        [
            set("PATH", "/tmp/.mount_abc.d/bin"),
            set("LD_LIBRARY_PATH", "/tmp/.mount_abcdef/lib"),
        ]
    );
    let appdir = Some(OsStr::new("/tmp/appimage_extracted_948f"));
    let env = env_of(&[("PYTHONHOME", "/tmp/appimage_extracted_948f0/usr/")]);
    assert_eq!(appimage_scrub(appdir, env), []);
}
