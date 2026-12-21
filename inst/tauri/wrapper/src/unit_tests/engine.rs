use super::*;

use EngineKind::{Docker, Podman};

fn paths(list: &[&str]) -> Vec<PathBuf> {
    list.iter().map(PathBuf::from).collect()
}

fn joined(list: &[&str]) -> OsString {
    std::env::join_paths(list).unwrap()
}

fn discovery(os: Os, path: Option<OsString>, home: &Path) -> EngineDiscovery {
    EngineDiscovery {
        os,
        path,
        fixed_dirs: false,
        home: home.to_path_buf(),
        docker_host: None,
        system_sockets: Vec::new(),
    }
}

#[test]
fn program_names_and_pipes() {
    assert_eq!(program_file(Docker, Os::Mac), "docker");
    assert_eq!(program_file(Docker, Os::Linux), "docker");
    assert_eq!(program_file(Docker, Os::Windows), "docker.exe");
    assert_eq!(program_file(Podman, Os::Mac), "podman");
    assert_eq!(program_file(Podman, Os::Linux), "podman");
    assert_eq!(program_file(Podman, Os::Windows), "podman.exe");
    assert_eq!(
        WINDOWS_PIPES,
        [
            "npipe:////./pipe/docker_engine",
            "npipe:////./pipe/dockerDesktopLinuxEngine"
        ]
    );
}

#[cfg(unix)]
#[test]
fn macos_looks_in_the_usual_folders() {
    let path = joined(&["/a", "/b"]);
    let home = Path::new("/Users/u");
    let podman = [
        "/a",
        "/b",
        "/Users/u/.docker/bin",
        "/Users/u/.rd/bin",
        "/usr/local/bin",
        "/opt/homebrew/bin",
        "/opt/podman/bin",
    ];
    let mut docker = podman.to_vec();
    docker.push("/Applications/Docker.app/Contents/Resources/bin");

    assert_eq!(
        search_dirs(Docker, Os::Mac, Some(&path), home, true),
        paths(&docker)
    );
    assert_eq!(
        search_dirs(Podman, Os::Mac, Some(&path), home, true),
        paths(&podman)
    );
    for kind in [Docker, Podman] {
        assert_eq!(
            search_dirs(kind, Os::Mac, Some(&path), home, false),
            paths(&["/a", "/b"]),
            "{kind:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn linux_and_windows_search_the_path_only() {
    let path = joined(&["/a", "/b"]);
    for os in [Os::Linux, Os::Windows] {
        for kind in [Docker, Podman] {
            assert_eq!(
                search_dirs(kind, os, Some(&path), Path::new("/home/u"), true),
                paths(&["/a", "/b"]),
                "{os:?} {kind:?}"
            );
            assert_eq!(
                search_dirs(kind, os, None, Path::new("/home/u"), true),
                paths(&[]),
                "{os:?} {kind:?} with no PATH"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn relative_path_entries_are_skipped() {
    let home = Path::new("/home/u");
    let path = joined(&["bin", "/a"]);
    assert_eq!(
        search_dirs(Docker, Os::Linux, Some(&path), home, true),
        paths(&["/a"])
    );
    // An empty entry, which a shell reads as the current folder.
    let path = joined(&["", "/a", "."]);
    assert_eq!(
        search_dirs(Docker, Os::Linux, Some(&path), home, true),
        paths(&["/a"])
    );
}

#[cfg(windows)]
#[test]
fn windows_path_entries_are_kept() {
    let path = joined(&["C:\\a", "bin", "C:\\b"]);
    assert_eq!(
        search_dirs(
            Docker,
            Os::Windows,
            Some(&path),
            Path::new("C:\\Users\\u"),
            true
        ),
        paths(&["C:\\a", "C:\\b"])
    );
}

#[test]
fn discovery_scrubs_an_appimage_path() {
    let var = |name: &str| match name {
        "APPDIR" => Some(OsString::from("/a")),
        "PATH" => Some(OsString::from("/a/usr/bin:/usr/bin")),
        "DOCKER_HOST" => Some(OsString::from("unix:///d.sock")),
        _ => None,
    };
    let linux = EngineDiscovery::from_env(Os::Linux, var);
    assert_eq!(linux.path, Some(OsString::from("/usr/bin")));
    assert_eq!(linux.os, Os::Linux);
    assert!(linux.fixed_dirs);
    assert_eq!(
        linux.home,
        std::env::home_dir().unwrap_or_else(std::env::temp_dir)
    );
    assert_eq!(linux.docker_host, Some(OsString::from("unix:///d.sock")));
    assert_eq!(linux.system_sockets, ["unix:///var/run/docker.sock"]);

    let mac = EngineDiscovery::from_env(Os::Mac, var);
    assert_eq!(mac.path, Some(OsString::from("/a/usr/bin:/usr/bin")));
    assert_eq!(mac.os, Os::Mac);

    // A PATH with nothing outside the image leaves none to search.
    let only_image = |name: &str| match name {
        "APPDIR" => Some(OsString::from("/a")),
        "PATH" => Some(OsString::from("/a/usr/bin")),
        _ => None,
    };
    let linux = EngineDiscovery::from_env(Os::Linux, only_image);
    assert_eq!(linux.path, None);
    assert_eq!(linux.docker_host, None);
}

#[test]
fn find_program_takes_the_first_file() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let path = std::env::join_paths([first.path(), second.path()]).unwrap();
    // A folder by the program's name is not the program.
    std::fs::create_dir(first.path().join("docker")).unwrap();
    std::fs::write(second.path().join("docker"), "").unwrap();

    let unix = discovery(Os::Linux, Some(path.clone()), first.path());
    assert_eq!(
        find_program(Docker, &unix),
        Some(second.path().join("docker"))
    );
    assert_eq!(find_program(Podman, &unix), None);

    std::fs::write(first.path().join("docker.cmd"), "").unwrap();
    std::fs::write(second.path().join("docker.exe"), "").unwrap();
    let windows = discovery(Os::Windows, Some(path), first.path());
    assert_eq!(
        find_program(Docker, &windows),
        Some(second.path().join("docker.exe"))
    );
}

#[test]
fn children_get_the_program_folder_first_and_the_host() {
    let engine = |kind, host| Engine {
        kind,
        program: PathBuf::from("/x/bin/docker"),
        host,
        path: Some(OsString::from("/usr/bin")),
    };
    let url = || Some(Host::Url("unix:///s".to_owned()));
    let search_path = joined(&["/x/bin", "/usr/bin"]);
    let rows = [
        (engine(Docker, url()), Some("DOCKER_HOST")),
        (engine(Podman, url()), Some("CONTAINER_HOST")),
        (engine(Podman, Some(Host::PodmanDefault)), None),
        (engine(Docker, None), None),
    ];
    for (engine, host_var) in rows {
        let spec = engine.spec(vec![OsString::from("info")]);
        assert_eq!(spec.program, OsString::from("/x/bin/docker"));
        assert_eq!(spec.args, [OsString::from("info")]);
        assert_eq!(spec.cwd, None);
        assert!(!spec.keep_image_env);
        assert_eq!(
            spec.env_value("PATH"),
            Some(Some(search_path.as_os_str())),
            "{engine:?}"
        );
        for name in ["DOCKER_HOST", "CONTAINER_HOST"] {
            let want = (host_var == Some(name)).then_some(Some(OsStr::new("unix:///s")));
            assert_eq!(spec.env_value(name), want, "{engine:?} {name}");
        }
        assert_eq!(engine.env(), spec.env, "{engine:?}");
    }

    // With no PATH inherited, the program's folder alone.
    let alone = Engine {
        path: None,
        ..engine(Docker, None)
    };
    assert_eq!(
        alone.spec(Vec::new()).env_value("PATH"),
        Some(Some(OsStr::new("/x/bin")))
    );
}

#[cfg(unix)]
#[test]
fn a_program_folder_holding_the_separator_keeps_the_inherited_path() {
    let engine = Engine {
        kind: Docker,
        program: PathBuf::from("/x:y/docker"),
        host: None,
        path: Some(OsString::from("/usr/bin:/bin")),
    };
    assert_eq!(
        engine.spec(Vec::new()).env_value("PATH"),
        Some(Some(OsStr::new("/usr/bin:/bin")))
    );
}

#[test]
fn docker_socket_candidates_follow_shinyelectron() {
    let mut found = EngineDiscovery {
        os: Os::Mac,
        path: None,
        fixed_dirs: true,
        home: PathBuf::from("/h"),
        docker_host: Some(OsString::from("unix:///d.sock")),
        system_sockets: vec!["unix:///var/run/docker.sock".to_owned()],
    };
    let rest = [
        "unix:///var/run/docker.sock",
        "unix:///h/.docker/run/docker.sock",
        "unix:///h/.colima/docker.sock",
    ];
    let mut all = vec!["unix:///d.sock"];
    all.extend(rest);
    assert_eq!(docker_sockets(&found), all);

    found.docker_host = Some(OsString::new());
    assert_eq!(docker_sockets(&found), rest);
    found.docker_host = None;
    assert_eq!(docker_sockets(&found), rest);

    assert_eq!(
        socket_file("unix:///var/run/docker.sock"),
        "/var/run/docker.sock"
    );
    assert_eq!(socket_file("tcp://1.2.3.4:2375"), "tcp://1.2.3.4:2375");
}

#[test]
fn host_texts() {
    assert_eq!(Host::Url("unix:///s".to_owned()).describe(), "unix:///s");
    assert_eq!(Host::PodmanDefault.describe(), "podman default connection");
}

#[test]
fn server_json_is_read_leniently() {
    let rows = [
        (
            r#"{"Os":"linux","Version":"28.0.4"}"#,
            "linux 28.0.4",
            false,
        ),
        ("null", "unknown unknown", false),
        ("{}", "unknown unknown", false),
        (
            r#"{"Version":"26.1.5+dfsg1"}"#,
            "unknown 26.1.5+dfsg1",
            false,
        ),
        (r#"{"Os":"windows"}"#, "windows unknown", true),
        ("not json", "unknown unknown", false),
        // Members that are empty or not text read as missing.
        (r#"{"Os":"","Version":28}"#, "unknown unknown", false),
        ("", "unknown unknown", false),
        (
            "WARNING: x\n{\"Os\":\"linux\",\"Version\":\"29.0.0\"}\n",
            "linux 29.0.0",
            false,
        ),
    ];
    for (stdout, line, windows) in rows {
        let server = parse_server(stdout);
        assert_eq!(server.line(), line, "{stdout:?}");
        assert_eq!(server.is_windows(), windows, "{stdout:?}");
    }
}

#[test]
fn only_a_readable_version_below_28_warns() {
    for version in ["27.5.1", "26.1.5+dfsg1", "v27.0.0", "27"] {
        assert!(older_than_28(version), "{version:?}");
    }
    for version in ["28.0.4-ce", "28.0.0", "v29.0.0-rc.1", "unknown", "", "x27"] {
        assert!(!older_than_28(version), "{version:?}");
    }
}

#[test]
fn the_old_docker_warning_is_for_linux_only() {
    let server = |version: Option<&str>| ServerInfo {
        os: Some("linux".to_owned()),
        version: version.map(str::to_owned),
    };
    assert_eq!(
        old_docker_warning(Os::Linux, &server(Some("27.5.1"))).as_deref(),
        Some(
            "Docker 27.5.1 lets other machines on your local network reach this app's port; \
                 Docker 28 or newer does not. Update Docker."
        )
    );
    let quiet = [
        (Os::Mac, server(Some("27.5.1"))),
        (Os::Windows, server(Some("27.5.1"))),
        (Os::Linux, server(Some("28.0.0"))),
        (Os::Linux, server(None)),
    ];
    for (os, server) in quiet {
        assert_eq!(old_docker_warning(os, &server), None, "{os:?} {server:?}");
    }
}
