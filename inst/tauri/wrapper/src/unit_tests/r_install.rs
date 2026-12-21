use super::*;

/// `shinytauri-install-<app pid>-` and tempfile's 6 random
/// characters, private, with numbered private code files, and gone once
/// closed.
#[test]
fn an_install_folder_is_private_and_numbered() {
    let temp = tempfile::tempdir().expect("a temporary folder");
    let mut folder = InstallFolder::new(temp.path()).expect("an install folder");
    let dir = folder.path().to_path_buf();
    assert_eq!(dir.parent(), Some(temp.path()));
    let name = dir.file_name().and_then(|name| name.to_str());
    let name = name.expect("a name in Unicode");
    let prefix = format!("shinytauri-install-{}-", std::process::id());
    let random = name.strip_prefix(&prefix);
    let random = random.unwrap_or_else(|| panic!("{name} does not start {prefix}"));
    assert_eq!(random.len(), 6, "{name}");
    assert!(random.chars().all(|c| c.is_ascii_alphanumeric()), "{name}");

    let first = folder.write_code("a <- 1").expect("the first code file");
    let second = folder.write_code("b <- 2").expect("the second code file");
    assert_eq!(first, dir.join("install-0.R"));
    assert_eq!(second, dir.join("install-1.R"));
    assert_eq!(fs::read_to_string(&first).ok().as_deref(), Some("a <- 1\n"));
    assert_eq!(
        fs::read_to_string(&second).ok().as_deref(),
        Some("b <- 2\n")
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| fs::metadata(path).expect("its mode").permissions().mode();
        assert_eq!(mode(&dir) & 0o777, 0o700);
        for file in [&first, &second] {
            assert_eq!(mode(file) & 0o777, 0o600, "{}", file.display());
        }
    }

    folder.close();
    assert!(!dir.exists());
}

/// The WARN, pinned by value.
#[test]
fn the_group_wait_warning() {
    assert_eq!(
        GROUP_WAIT_WARNING,
        "A process R started was still running 5 seconds after the install time limit, so the install ended without waiting for it."
    );
}

/// Lock folders go only in a library strictly below
/// `<home>/.shinytauri/libraries`: not in that folder itself, not in one
/// whose name only begins the same, and not while that folder does not
/// exist.
#[test]
fn lock_folders_go_only_below_the_wrappers_libraries() {
    let tmp = tempfile::tempdir().expect("a temporary folder");
    let home = tmp.path().join("home");
    let wrapper = home.join(".shinytauri");
    let with_lock_folder = |lib: &Path| {
        let folder = lib.join("00LOCK-x");
        fs::create_dir_all(&folder).expect("a lock folder");
        folder
    };

    let custom = with_lock_folder(&tmp.path().join("custom"));
    remove_leftover_r_locks(&tmp.path().join("custom"), &home);
    assert!(custom.is_dir(), "no libraries folder");

    let libraries = wrapper.join("libraries");
    let itself = with_lock_folder(&libraries);
    let beside = with_lock_folder(&wrapper.join("libraries-old").join("app"));
    let below = with_lock_folder(&libraries.join("app"));
    remove_leftover_r_locks(&libraries, &home);
    remove_leftover_r_locks(&wrapper.join("libraries-old").join("app"), &home);
    assert!(itself.is_dir() && beside.is_dir());
    assert!(below.is_dir());
    remove_leftover_r_locks(&libraries.join("app"), &home);
    assert!(!below.exists());
    assert!(itself.is_dir() && beside.is_dir());
}

/// The pid of a child this test started and waited for, so of a process
/// that has ended. The child is the test binary itself, asked
/// to list no tests, which runs on every system.
fn ended_pid() -> u32 {
    let exe = std::env::current_exe().expect("the test binary");
    let mut child = std::process::Command::new(exe)
        .args(["--list", "--exact", "no-such-test"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("a child");
    let pid = child.id();
    child.wait().expect("the child's end");
    pid
}

/// A stand-in for [`process_running`].
type Running = Box<dyn Fn(i64) -> bool>;

/// A `running` that says yes only to `pids`.
fn only(pids: &'static [i64]) -> Running {
    Box::new(move |pid| pids.contains(&pid))
}

/// A `running` that says yes to every pid.
fn all() -> Running {
    Box::new(|_| true)
}

/// The rules table, with this process's pid 7 and the default limits.
#[test]
fn lock_rules() {
    let limits = LockLimits::default();
    let secs = Duration::from_secs;
    let mins = |n: u64| secs(n * 60);
    let text = |age: Duration, text: &str| LockRead::Text {
        age,
        text: text.to_string(),
    };
    let unreadable = |age: Option<Duration>| LockRead::Unreadable { age };
    let none = || only(&[]);
    let p8 = r#"{"pid":8,"rPid":null}"#;
    let p8_r9 = r#"{"pid":8,"rPid":9}"#;
    let p7 = r#"{"pid":7,"rPid":null}"#;
    let p7_r9 = r#"{"pid":7,"rPid":9}"#;
    let p0 = r#"{"pid":0,"rPid":-1}"#;
    let rows: Vec<(LockRead, Option<i64>, Running, bool)> = vec![
        (LockRead::Missing, None, all(), false),
        (unreadable(Some(secs(59))), None, none(), true),
        (unreadable(Some(secs(61))), None, none(), false),
        (unreadable(None), None, all(), false),
        (text(secs(59), p8), None, only(&[8]), true),
        (text(secs(61), p8), None, only(&[8]), false),
        (text(mins(31) + secs(1), p8_r9), None, only(&[8, 9]), false),
        (text(secs(9), "nonsense"), None, all(), true),
        (text(secs(11), "nonsense"), None, all(), false),
        (text(secs(5), p7), None, only(&[7]), false),
        (text(mins(30), p7_r9), None, only(&[9]), true),
        (text(mins(20), p8), Some(9), only(&[9]), true),
        (text(secs(5), p0), Some(0), all(), false),
        (text(secs(5), p8_r9), None, none(), false),
    ];
    for (read, r_pid_file, running, held) in rows {
        assert_eq!(
            lock_is_held(&read, r_pid_file, 7, &*running, &limits),
            held,
            "{read:?} with .r-pid {r_pid_file:?}"
        );
    }
}

/// `JSON.stringify`'s form, and its `pid` read back.
#[test]
fn lock_texts() {
    assert_eq!(lock_text(7, None), r#"{"pid":7,"rPid":null}"#);
    assert_eq!(lock_text(7, Some(9)), r#"{"pid":7,"rPid":9}"#);
    assert_eq!(lock_pid(&lock_text(7, Some(9))), Some(7));
    assert_eq!(lock_pid(r#"{"rPid":9}"#), None);
    assert_eq!(lock_pid("garbage"), None);
}

/// The default intervals.
#[test]
fn lock_limits_default() {
    let limits = LockLimits::default();
    assert_eq!(limits.fresh, Duration::from_secs(60));
    assert_eq!(limits.max_age, Duration::from_secs(31 * 60));
    assert_eq!(limits.max_age, R_INSTALL_LIMIT + Duration::from_secs(60));
    assert_eq!(limits.unparsed, Duration::from_secs(10));
    assert_eq!(limits.poll, Duration::from_secs(1));
    assert_eq!(limits.touch, Duration::from_secs(15));
    assert_eq!(limits.group_wait, Duration::from_secs(5));
    assert_eq!(limits.sweep_age, Duration::from_secs(60 * 60));
}

/// The `.r-pid` file as R's `writeLines()` writes it, trimmed as
/// upstream's `readPid`.
#[test]
fn r_pid_texts() {
    assert_eq!(read_r_pid("4242\n"), Some(4242));
    assert_eq!(read_r_pid(" 4242 \r\n"), Some(4242));
    assert_eq!(read_r_pid(""), None);
    assert_eq!(read_r_pid("abc"), None);
}

/// The real check.
#[test]
fn process_running_rows() {
    assert!(process_running(i64::from(std::process::id())));
    for pid in [0, -1, i64::from(u32::MAX)] {
        assert!(!process_running(pid), "{pid}");
    }
    let ended = ended_pid();
    assert!(!process_running(i64::from(ended)), "{ended}");
}

/// In a chosen library, beside it; for R's default library, under
/// the home, named after the resolved Rscript.
#[test]
fn lock_places() {
    let rscript = OsStr::new("Rscript");
    let given = Path::new("/l");
    let place = lock_place(Path::new("/h"), Some(given), rscript);
    assert_eq!(
        place,
        LockPlace {
            lock: given.join(".shinytauri-install.lock"),
            r_pid: given.join(".shinytauri-install.r-pid"),
            folder: given.to_path_buf(),
            key: format!("library {}", given.display()),
            library: Some(given.to_path_buf()),
        }
    );

    let temp = tempfile::tempdir().expect("a temporary folder");
    let lib = temp.path().join("lib");
    fs::create_dir(&lib).expect("a library");
    let canonical = fs::canonicalize(&lib).expect("the library's real path");
    let place = lock_place(Path::new("/h"), Some(&lib), rscript);
    assert_eq!(place.lock, lib.join(".shinytauri-install.lock"));
    assert_eq!(place.folder, lib);
    assert_eq!(place.key, format!("library {}", canonical.display()));
    assert_eq!(place.library, Some(lib.clone()));

    let file = temp.path().join("Rscript");
    fs::write(&file, "").expect("an Rscript");
    let home = temp.path().join("home");
    let id = default_library_id(file.as_os_str(), None);
    let locks = home.join(".shinytauri").join("install-locks");
    let canonical = fs::canonicalize(&file).expect("the Rscript's real path");
    assert_eq!(
        lock_place(&home, None, file.as_os_str()),
        LockPlace {
            lock: locks.join(format!("{id}.lock")),
            r_pid: locks.join(format!("{id}.r-pid")),
            folder: locks,
            key: format!("default library of {}", canonical.display()),
            library: None,
        }
    );
}

/// The first 16 hex characters of the SHA-256 of the
/// resolved Rscript's path.
#[test]
fn default_library_ids() {
    use sha2::{Digest, Sha256};

    let temp = tempfile::tempdir().expect("a temporary folder");
    let name = if cfg!(windows) {
        "Rscript.exe"
    } else {
        "Rscript"
    };
    let empty = temp.path().join("empty");
    let a = temp.path().join("a");
    let b = temp.path().join("b");
    for dir in [&empty, &a, &b] {
        fs::create_dir(dir).expect("a folder");
    }
    for dir in [&a, &b] {
        fs::write(dir.join(name), "").expect("an Rscript");
    }

    let id_a = default_library_id(a.join(name).as_os_str(), None);
    assert_eq!(id_a.len(), 16, "{id_a}");
    assert!(
        id_a.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')),
        "{id_a}"
    );
    let canonical = fs::canonicalize(a.join(name)).expect("the real path");
    let digest = Sha256::digest(canonical.as_os_str().as_encoded_bytes());
    assert_eq!(id_a, crate::download::hex(&digest)[..16]);
    assert_ne!(id_a, default_library_id(b.join(name).as_os_str(), None));

    let path_var = std::env::join_paths([&empty, &a, &b]).expect("a PATH");
    let bare = OsStr::new("Rscript");
    assert_eq!(default_library_id(bare, Some(&path_var)), id_a);

    // `printf Rscript | shasum -a 256`
    let own = "f6743b54c63a778c";
    let nowhere = std::env::join_paths([&empty]).expect("a PATH");
    assert_eq!(default_library_id(bare, Some(&nowhere)), own);
    assert_eq!(default_library_id(bare, None), own);
}

/// The match, `^shinytauri-install-(\d+)-[A-Za-z0-9]{6}$`, by hand.
#[test]
fn install_folder_names() {
    assert_eq!(install_folder_pid("shinytauri-install-12-abcDE9"), Some(12));
    for name in [
        "shinytauri-install-12-abc",
        "shinytauri-install-x-abcdef",
        "shinytauri-install-12-abcdef.bak",
        "shinytauri-install--abcdef",
    ] {
        assert_eq!(install_folder_pid(name), None, "{name}");
    }
}

/// Only an old folder of an ended process goes; a file or a link with a
/// matching name stays, and so does what the link points to.
#[test]
fn the_sweep_removes_old_folders_of_ended_processes() {
    let temp = tempfile::tempdir().expect("a temporary folder");
    let ended = ended_pid();
    let own = std::process::id();
    let gone = temp
        .path()
        .join(format!("shinytauri-install-{ended}-aaaaaa"));
    let mine = temp.path().join(format!("shinytauri-install-{own}-bbbbbb"));
    let others = [
        "shinytauri-install-12-abc",
        "shinytauri-install-x-abcdef",
        "shinytauri-install-12-abcdef.bak",
    ]
    .map(|name| temp.path().join(name));
    for dir in [&gone, &mine].into_iter().chain(&others) {
        fs::create_dir(dir).expect("a folder");
        fs::write(dir.join("install-0.R"), "x").expect("a code file");
    }
    let file = temp
        .path()
        .join(format!("shinytauri-install-{ended}-dddddd"));
    fs::write(&file, "x").expect("a file");
    let outside = tempfile::tempdir().expect("an outside folder");
    let kept = outside.path().join("kept.txt");
    fs::write(&kept, "x").expect("a file outside");
    #[cfg(unix)]
    let link = {
        let link = temp
            .path()
            .join(format!("shinytauri-install-{ended}-cccccc"));
        std::os::unix::fs::symlink(outside.path(), &link).expect("a link");
        link
    };

    let hour = LockLimits::default();
    sweep_install_folders(temp.path(), &hour);
    for path in [&gone, &mine, &file].into_iter().chain(&others) {
        assert!(path.exists(), "{}", path.display());
    }

    let now = LockLimits {
        sweep_age: Duration::ZERO,
        ..LockLimits::default()
    };
    sweep_install_folders(temp.path(), &now);
    assert!(!gone.exists(), "{}", gone.display());
    for path in [&mine, &file].into_iter().chain(&others) {
        assert!(path.exists(), "{}", path.display());
    }
    #[cfg(unix)]
    {
        let link_meta = fs::symlink_metadata(&link).expect("the link");
        assert!(link_meta.file_type().is_symlink());
    }
    assert!(outside.path().is_dir());
    assert!(kept.is_file());
}

/// An install sweeps its temporary folder, here with `sweep_age` 0
/// and an R that cannot start.
#[tokio::test]
async fn an_install_sweeps_its_temporary_folder() {
    let temp = tempfile::tempdir().expect("a temporary folder");
    let left = temp
        .path()
        .join(format!("shinytauri-install-{}-aaaaaa", ended_pid()));
    fs::create_dir(&left).expect("a left-over folder");
    let request = InstallRequest {
        r: ChildSpec::new(temp.path().join("no-such-Rscript")),
        packages: vec!["a".to_string()],
        lib: None,
        repos: Vec::new(),
        home: temp.path().join("home"),
        temp: temp.path().to_path_buf(),
        limit: Duration::from_secs(5),
        lock: LockLimits {
            sweep_age: Duration::ZERO,
            ..LockLimits::default()
        },
    };
    let installed = install_packages(request, Cancel::never(), |_| true).await;
    assert!(
        matches!(installed, Err(InstallError::Failed(_))),
        "{installed:?}"
    );
    assert!(!left.exists(), "{}", left.display());
}
