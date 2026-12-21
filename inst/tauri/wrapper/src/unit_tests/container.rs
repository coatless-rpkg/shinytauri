use super::*;

use serde_json::json;

#[test]
fn pinned_limits_and_labels() {
    let secs = Duration::from_secs;
    let millis = Duration::from_millis;
    let limits = [
        ("VERSION_LIMIT", VERSION_LIMIT, secs(10)),
        ("MACHINE_INSPECT_LIMIT", MACHINE_INSPECT_LIMIT, secs(5)),
        ("PODMAN_INFO_LIMIT", PODMAN_INFO_LIMIT, secs(8)),
        ("CONTEXT_INSPECT_LIMIT", CONTEXT_INSPECT_LIMIT, secs(5)),
        ("PIPE_INFO_LIMIT", PIPE_INFO_LIMIT, secs(5)),
        ("PROBE_LIMIT", PROBE_LIMIT, secs(8)),
        ("LEFTOVER_LIMIT", LEFTOVER_LIMIT, secs(10)),
        ("BUILDX_LIMIT", BUILDX_LIMIT, secs(10)),
        ("IMAGE_INSPECT_LIMIT", IMAGE_INSPECT_LIMIT, secs(10)),
        ("PULL_LIMIT", PULL_LIMIT, secs(600)),
        ("PS_LIMIT", PS_LIMIT, secs(10)),
        ("RUN_LIMIT", RUN_LIMIT, secs(120)),
        ("PORT_LIMIT", PORT_LIMIT, secs(30)),
        ("LOGS_TAIL_LIMIT", LOGS_TAIL_LIMIT, secs(10)),
        ("INSPECT_LIMIT", INSPECT_LIMIT, secs(10)),
        ("REMOVE_LIMIT", REMOVE_LIMIT, secs(15)),
        ("STOP_MARGIN", STOP_MARGIN, millis(500)),
        ("LOCK_RETRY", LOCK_RETRY, millis(100)),
        ("WAIT_RESTART_DELAY", WAIT_RESTART_DELAY, secs(1)),
        ("WAIT_RESTART_WINDOW", WAIT_RESTART_WINDOW, secs(60)),
        ("STATUS_WINDOW", STATUS_WINDOW, millis(250)),
        ("READY_INTERVAL", READY_INTERVAL, millis(1000)),
        ("LOG_END_WAIT", LOG_END_WAIT, secs(1)),
    ];
    for (name, limit, want) in limits {
        assert_eq!(limit, want, "{name}");
    }
    assert_eq!(WAIT_RESTARTS, 5);
    assert_eq!(LOG_TAIL_LINES, 5000);
    assert_eq!(STOP_SECONDS, 3);
    assert_eq!(BUILD_LINE_CHARS, 100);
    assert_eq!(APP_LABEL, "io.shinytauri.app");
    assert_eq!(DOCKERFILE_LABEL, "io.shinytauri.dockerfile");
}

#[test]
fn engine_texts_are_exact() {
    use EngineKind::{Docker, Podman};
    assert_eq!(Docker.name(), "docker");
    assert_eq!(Podman.name(), "podman");
    assert_eq!(Docker.title(), "Docker");
    assert_eq!(Podman.title(), "Podman");
    assert_eq!(Docker.host_var(), "DOCKER_HOST");
    assert_eq!(Podman.host_var(), "CONTAINER_HOST");
    assert_eq!(
        Docker.not_found(),
        "Docker was not found.\n\nInstall Docker: https://docs.docker.com/get-docker/"
    );
    assert_eq!(
        Podman.not_found(),
        "Podman was not found.\n\nInstall Podman: https://podman.io/getting-started/installation"
    );
    assert_eq!(
        Docker.cannot_connect(),
        "Cannot connect to Docker.\n\n\
             Ensure Docker Desktop is running, or check your Docker installation.\n\
             On macOS: Open Docker Desktop from Applications.\n\
             On Windows: Start Docker Desktop from the Start Menu.\n\
             On Linux: Run \"sudo systemctl start docker\""
    );
    assert_eq!(
        Podman.cannot_connect(),
        "Cannot connect to Podman.\n\n\
             Start the Podman machine with: podman machine start\n\
             (On native Linux, ensure the Podman service is available.)"
    );
    assert_eq!(
        NEITHER_FOUND,
        "Neither Docker nor Podman was found.\n\n\
             Install Docker: https://docs.docker.com/get-docker/\n\
             Install Podman: https://podman.io/getting-started/installation"
    );
}

#[test]
fn the_engine_is_unset_docker_or_podman() {
    assert_eq!(check_engine(None), Ok(None));
    assert_eq!(check_engine(Some("docker")), Ok(Some(EngineKind::Docker)));
    assert_eq!(check_engine(Some("podman")), Ok(Some(EngineKind::Podman)));
    for engine in ["Docker", "lxc"] {
        assert_eq!(
            check_engine(Some(engine)),
            Err(format!(
                "Unknown container engine {engine}: use docker or podman."
            ))
        );
    }
}

#[test]
fn image_names_follow_the_reference_grammar() {
    let digest = format!("ghcr.io/o/app@sha256:{}", "a".repeat(64));
    let longest = "a".repeat(255);
    let longest_tagged = format!("{longest}:latest");
    let valid = [
        "rocker/shiny",
        "rocker/shiny:4.6.2",
        &digest,
        "localhost:5000/a/b",
        "a/b_c__d---e.f",
        "Reg.io/x",
        "a:tag",
        &longest,
        // The 255 count stops before the tag.
        &longest_tagged,
    ];
    for image in valid {
        assert_eq!(check_image(image), Ok(()), "{image}");
    }
    let upper_digest = format!("img@sha256:{}", "A".repeat(64));
    let too_long = "a".repeat(256);
    let too_long_with_domain = format!("r.io/{}", "a".repeat(251));
    let invalid = [
        "",
        "-x",
        "a b",
        "a//b",
        "/a",
        "a/",
        "img:",
        "img@sha256:abc",
        &upper_digest,
        "r.io/Rocker/shiny",
        "a:-t",
        "a.-b",
        &too_long,
        // The domain counts toward the 255.
        &too_long_with_domain,
        // A YAML block scalar's last newline.
        "rocker/shiny\n",
    ];
    for image in invalid {
        assert_eq!(
            check_image(image),
            Err(format!("Invalid container image {image}.")),
            "{image:?}"
        );
    }
}

#[test]
fn tags_follow_the_reference_grammar() {
    let longest = "a".repeat(128);
    for tag in ["latest", "4.6.2", "_x", &longest] {
        assert_eq!(check_tag(tag), Ok(()), "{tag}");
    }
    let too_long = "a".repeat(129);
    for tag in ["-x", ".x", "", &too_long, "a+b", "a b", "v1\n"] {
        assert_eq!(
            check_tag(tag),
            Err(format!("Invalid container tag {tag}.")),
            "{tag:?}"
        );
    }
}

#[test]
fn slugs_that_can_name_an_image() {
    let longest = "a".repeat(244);
    for slug in ["a", "my-app", "a1-b2", &longest] {
        assert_eq!(check_slug(slug), Ok(()), "{slug}");
    }
    let too_long = "a".repeat(245);
    for slug in ["-a", "a-", "My-app", "a_b", "a.b", &too_long] {
        assert_eq!(
            check_slug(slug),
            Err(format!("App slug {slug} cannot name a container image.")),
            "{slug}"
        );
    }
}

fn pairs(rows: &[(&str, Value)]) -> Vec<(String, Value)> {
    rows.iter()
        .map(|(name, value)| (name.to_string(), value.clone()))
        .collect()
}

#[test]
fn env_values_become_text_as_written() {
    let env = pairs(&[
        ("A", json!("a b")),
        ("B", json!("x=y")),
        ("C", json!("\"q\"")),
        ("D", json!("'s'")),
        ("E", json!("$HOME")),
        ("F", json!("l1\nl2")),
        ("G", json!("ü")),
        ("H", json!(4.1)),
        ("I", json!(3)),
        ("J", json!(-0.5)),
        ("K", json!(true)),
        ("L", json!(false)),
    ]);
    let want = [
        ("A", "a b"),
        ("B", "x=y"),
        ("C", "\"q\""),
        ("D", "'s'"),
        ("E", "$HOME"),
        ("F", "l1\nl2"),
        ("G", "ü"),
        ("H", "4.1"),
        ("I", "3"),
        ("J", "-0.5"),
        ("K", "true"),
        ("L", "false"),
    ]
    .map(|(name, value)| (name.to_string(), value.to_string()));
    assert_eq!(env_args(&env), Ok(want.to_vec()));
    assert_eq!(env_args(&[]), Ok(Vec::new()));

    for value in [json!(null), json!([1]), json!({})] {
        assert_eq!(
            env_args(&pairs(&[("A", value.clone())])),
            Err("Container env A must be text, a number or true/false.".to_string()),
            "{value}"
        );
    }
    for name in ["1A", "A-B", "", "A\n"] {
        assert_eq!(
            env_args(&pairs(&[(name, json!("x"))])),
            Err(format!("Invalid container env name {name}.")),
            "{name:?}"
        );
    }
    for name in ["PORT", "HOST"] {
        assert_eq!(
            env_args(&pairs(&[(name, json!("x"))])),
            Err(format!(
                "Container env {name} is set by shinytauri and cannot be changed."
            ))
        );
    }
    // Every name is checked before any value.
    assert_eq!(
        env_args(&pairs(&[("A", json!(null)), ("1B", json!("x"))])),
        Err("Invalid container env name 1B.".to_string())
    );
}

#[test]
fn image_names_follow_design_6_12() {
    let digest = format!("a@sha256:{}", "a".repeat(64));
    let configured = [
        (Some("rocker/shiny"), None, "rocker/shiny:latest"),
        (Some("rocker/shiny"), Some("4.6"), "rocker/shiny:4.6"),
        (Some("rocker/shiny:4.6.2"), None, "rocker/shiny:4.6.2"),
        (Some("localhost:5000/a"), None, "localhost:5000/a:latest"),
        (Some(digest.as_str()), None, digest.as_str()),
    ];
    for (image, tag, want) in configured {
        assert_eq!(
            image_name(image, tag, Some("my-app"), "r-shiny"),
            Ok(want.to_string()),
            "{image:?} {tag:?}"
        );
    }

    let own = |tag, slug, app_type| image_name(None, tag, slug, app_type);
    let ok = |name: &str| Ok(name.to_string());
    assert_eq!(
        own(Some("4.6.2"), Some("my-app"), "r-shiny"),
        ok("shinytauri/my-app:4.6.2")
    );
    assert_eq!(
        own(None, Some("my-app"), "r-shiny"),
        ok("shinytauri/my-app:latest")
    );
    assert_eq!(own(None, None, "r-shiny"), ok("shinytauri/r-shiny:latest"));
    assert_eq!(own(None, None, ""), ok("shinytauri/r-shiny:latest"));
    assert_eq!(
        own(None, None, "py-shiny"),
        ok("shinytauri/py-shiny:latest")
    );
    assert_eq!(own(None, None, "other"), ok("shinytauri/r-py-shiny:latest"));
    assert_eq!(
        own(None, Some(""), "py-shiny"),
        ok("shinytauri/py-shiny:latest")
    );

    assert_eq!(
        own(None, Some("Bad_Slug"), "r-shiny"),
        Err("App slug Bad_Slug cannot name a container image.".to_string())
    );
    assert_eq!(
        image_name(Some("-x"), None, None, "r-shiny"),
        Err("Invalid container image -x.".to_string())
    );
    assert_eq!(
        own(Some("-t"), Some("my-app"), "r-shiny"),
        Err("Invalid container tag -t.".to_string())
    );
}

#[test]
fn the_label_is_12_hex_of_the_dockerfile() {
    let label = dockerfile_label(b"FROM x\n");
    let full: String = Sha256::digest(b"FROM x\n")
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(label.len(), 12, "{label}");
    assert!(
        label
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
        "{label}"
    );
    assert_eq!(label, full[..12]);
}

#[test]
fn labels_are_read_from_inspect_output() {
    let rows = [
        ("null", None),
        ("{}", None),
        (
            r#"{"io.shinytauri.dockerfile":"abc123abc123"}"#,
            Some("abc123abc123"),
        ),
        (r#"{"io.shinytauri.dockerfile":5}"#, None),
        (r#"{"other":"x"}"#, None),
        (
            "WARNING: x\r\n{\"io.shinytauri.dockerfile\":\"abc123abc123\"}\r\n\r\n",
            Some("abc123abc123"),
        ),
        ("not json", None),
    ];
    for (stdout, want) in rows {
        assert_eq!(label_from_inspect(stdout).as_deref(), want, "{stdout:?}");
    }
}

#[test]
fn container_names_are_fresh() {
    let (first, second) = (container_name(), container_name());
    for name in [&first, &second] {
        assert_eq!(name.len(), 27, "{name}");
        let hex = name.strip_prefix("shinytauri-").expect(name);
        assert!(
            hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
            "{name}"
        );
    }
    assert_ne!(first, second);
}

#[test]
fn the_platform_follows_the_architecture() {
    assert_eq!(platform_for("aarch64"), "linux/arm64");
    assert_eq!(platform_for("x86_64"), "linux/amd64");
    assert_eq!(platform_for("x86"), "linux/amd64");
    assert_eq!(current_platform(), platform_for(std::env::consts::ARCH));
}

// --- Volumes ---

const CLIMBS: &str = "it climbs out of its folder with `..`";
const SEPARATOR: &str = "it holds a `:` or `,`";
const NOT_FULL: &str = "it is not a full path";
const ROOT: &str = "it is the root of a disk";
const HOME: &str = "it is your home folder or a folder above it";
const SHINYTAURI: &str = "it holds shinytauri's runtimes and libraries";
const SYSTEM: &str = "it is a system folder";
const ENGINE: &str = "it gives access to the container engine";

/// The variables the test rules read: a runtime folder and Windows's
/// system folders.
fn test_var(name: &str) -> Option<OsString> {
    let value = match name {
        "XDG_RUNTIME_DIR" => "/run/user/1000",
        "SystemRoot" => r"C:\WINDOWS",
        "ProgramFiles" => r"C:\Program Files",
        "ProgramFiles(x86)" => r"C:\Program Files (x86)",
        "ProgramData" => r"C:\ProgramData",
        _ => return None,
    };
    Some(value.into())
}

/// Rules for `os` with this real home, wrapper home `/wh` (`D:\wh` for
/// Windows) and no engine socket.
fn rules_with_home(os: Os, real_home: &str) -> VolumeRules {
    let wrapper_home = if os == Os::Windows { r"D:\wh" } else { "/wh" };
    VolumeRules::for_env(
        os,
        Path::new(real_home),
        Path::new(wrapper_home),
        None,
        test_var,
    )
}

/// Rules for `os` with real home `/home/u` (`C:\Users\u` for Windows).
fn rules(os: Os) -> VolumeRules {
    let real_home = if os == Os::Windows {
        r"C:\Users\u"
    } else {
        "/home/u"
    };
    rules_with_home(os, real_home)
}

/// Each host, mounted at `/data`, is refused for its reason.
fn assert_refusals(rules: &VolumeRules, rows: &[(&str, &str)]) {
    for &(host, reason) in rows {
        assert_eq!(
            volume_arg(host, &json!("/data"), rules),
            Err(format!(
                "Refusing to mount {host} into the container: {reason}."
            )),
            "{host}"
        );
    }
}

/// Each host, mounted at `/data`, passes as written.
fn assert_mounted(rules: &VolumeRules, hosts: &[&str]) {
    for &host in hosts {
        assert_eq!(
            volume_arg(host, &json!("/data"), rules),
            Ok(format!("{host}:/data")),
            "{host}"
        );
    }
}

#[test]
fn d30_host_sides_are_refused() {
    let rows = [
        (".", NOT_FULL),
        ("..", CLIMBS),
        (".config", NOT_FULL),
        ("~", HOME),
        ("C:", SEPARATOR),
        ("./data", NOT_FULL),
        ("data/x", NOT_FULL),
        ("~/.shinytauri/runtimes", SHINYTAURI),
        ("/etc", SYSTEM),
        ("/run/user/1000", SYSTEM),
    ];
    assert_refusals(&rules(Os::Linux), &rows);
}

#[test]
fn the_socket_with_a_colon_is_caught_first_by_its_container_side() {
    assert_eq!(
        volume_arg("/var/run/docker.sock:/s", &json!("rw"), &rules(Os::Linux)),
        Err("Invalid container path rw for /var/run/docker.sock:/s.".to_string())
    );
}

#[test]
fn d30_container_sides_are_refused() {
    let rules = rules(Os::Linux);
    let containers = [
        "data",
        "/",
        "/app",
        "/app/",
        "/data:Z",
        "/data,ro",
        "/data:ro:rw",
    ];
    for container in containers {
        assert_eq!(
            volume_arg("mydata", &json!(container), &rules),
            Err(format!("Invalid container path {container} for mydata.")),
            "{container}"
        );
    }
    assert_eq!(
        volume_arg("mydata", &json!(5), &rules),
        Err("Invalid container path 5 for mydata.".to_string())
    );
}

#[test]
fn d30_passes() {
    let rules = rules(Os::Linux);
    let rows = [
        ("mydata", "/data", "mydata:/data"),
        ("/run/media/u/disk", "/mnt", "/run/media/u/disk:/mnt"),
        ("/srv/x", "/app/data", "/srv/x:/app/data"),
        ("/srv/x", "/data:ro", "/srv/x:/data:ro"),
        ("~/proj", "/data", "/home/u/proj:/data"),
    ];
    for (host, container, want) in rows {
        assert_eq!(
            volume_arg(host, &json!(container), &rules),
            Ok(want.to_string()),
            "{host}"
        );
    }
}

#[test]
fn step_six_reasons_follow_their_order() {
    let rules = rules(Os::Linux);
    let rows = [
        ("/", ROOT),
        ("/home", HOME),
        ("/home/u", HOME),
        ("/wh/.shinytauri", SHINYTAURI),
        ("/home/u/.shinytauri/x", SHINYTAURI),
        ("/usr/lib", SYSTEM),
        ("/home/u/.docker", ENGINE),
        ("/home/u/.colima/docker.sock", ENGINE),
        ("//./pipe/docker_engine", ENGINE),
    ];
    assert_refusals(&rules, &rows);
    assert_mounted(&rules, &["/var/folders/x"]);
}

#[test]
fn macos_has_its_own_system_folders() {
    let rules = rules_with_home(Os::Mac, "/Users/u");
    let rows = [
        ("/System/x", SYSTEM),
        ("/Library/x", SYSTEM),
        ("/private", SYSTEM),
        ("/private/etc/hosts", SYSTEM),
        ("/private/var/db", SYSTEM),
    ];
    assert_refusals(&rules, &rows);
    assert_mounted(
        &rules,
        &["/private/var/folders/ab/c", "/private/tmp/x", "/Users/u/x"],
    );
}

#[test]
fn windows_drive_paths_with_spaces_pass() {
    assert_eq!(
        volume_arg("~/data", &json!("/data"), &rules(Os::Windows)),
        Ok(r"C:\Users\u\data:/data".to_string())
    );
    let rules = rules_with_home(Os::Windows, r"C:\Users\Zoë O'Brien");
    assert_eq!(
        volume_arg(r"C:\Users\Zoë O'Brien\data", &json!("/data"), &rules),
        Ok(r"C:\Users\Zoë O'Brien\data:/data".to_string())
    );
    let rules = rules_with_home(Os::Mac, "/Users/Zoë O'Brien");
    assert_eq!(
        volume_arg("~/Zoë's data", &json!("/data"), &rules),
        Ok("/Users/Zoë O'Brien/Zoë's data:/data".to_string())
    );
}

#[test]
fn windows_spellings_match_in_any_case_and_slash() {
    let rows = [
        ("c:/windows/", SYSTEM),
        (r"C:\WINDOWS\System32", SYSTEM),
        (r"c:\users\", HOME),
        ("C:/ProgramData/x", SYSTEM),
        (r"c:\program files (x86)\y", SYSTEM),
        (r"C:\", ROOT),
        ("d:/", ROOT),
        (r"\\server\share", NOT_FULL),
        (r"\\.\pipe\docker_engine", NOT_FULL),
        (r"D:\wh\.shinytauri\r", SHINYTAURI),
    ];
    assert_refusals(&rules(Os::Windows), &rows);
}

#[test]
fn the_engine_socket_is_refused() {
    let rules = VolumeRules::for_env(
        Os::Mac,
        Path::new("/Users/u"),
        Path::new("/wh"),
        Some("/Users/u/.rd/docker.sock"),
        test_var,
    );
    let rows = [
        ("/Users/u/.rd", ENGINE),
        ("/Users/u/.rd/docker.sock", ENGINE),
    ];
    assert_refusals(&rules, &rows);
}

/// A path as the text a volume names it by.
#[cfg(unix)]
fn text(path: &Path) -> String {
    path.to_str().expect("a UTF-8 temp path").to_string()
}

#[cfg(unix)]
#[test]
fn links_into_refused_places_are_refused() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    // On macOS the temp folder under /var/folders resolves to
    // /private/var/folders.
    let tmp = std::fs::canonicalize(dir.path()).unwrap();
    let socket = tmp.join("run/docker.sock");
    std::fs::create_dir(tmp.join("run")).unwrap();
    std::fs::write(&socket, "").unwrap();
    std::fs::create_dir_all(tmp.join("home/data")).unwrap();
    symlink(&socket, tmp.join("home/sock")).unwrap();
    symlink(tmp.join("home"), tmp.join("home/all")).unwrap();
    symlink("/etc", tmp.join("etc-link")).unwrap();
    symlink(tmp.join("home/data"), tmp.join("home/datalink")).unwrap();

    let at = |name: &str| text(&tmp.join(name));
    let mut rules = rules_with_home(Os::current(), &at("home"));
    rules.sockets.push(text(&socket));
    assert_refusals(
        &rules,
        &[
            (&at("home/sock"), ENGINE),
            (&at("home/all"), HOME),
            (&at("etc-link"), SYSTEM),
        ],
    );
    assert_mounted(&rules, &[&at("home/datalink")]);
}

#[test]
fn fedora_atomic_folders_under_var_are_not_system() {
    let rules = rules(Os::Linux);
    assert_mounted(
        &rules,
        &[
            "/var/home/u/data",
            "/var/mnt/disk",
            "/var/srv/x",
            "/var/opt/x",
        ],
    );
    let rows = [
        ("/var/roothome", SYSTEM),
        ("/var/usrlocal/bin", SYSTEM),
        ("/var/lib/docker", SYSTEM),
    ];
    assert_refusals(&rules, &rows);

    let rules = rules_with_home(Os::Linux, "/var/home/u");
    assert_refusals(&rules, &[("/var/home", HOME), ("/var/home/u", HOME)]);
    assert_mounted(&rules, &["/var/home/u/data"]);
}

#[cfg(unix)]
#[test]
fn a_home_reached_through_a_link_is_still_the_home() {
    let dir = tempfile::tempdir().unwrap();
    let tmp = dir.path();
    std::fs::create_dir(tmp.join("home")).unwrap();
    std::os::unix::fs::symlink(tmp.join("home"), tmp.join("homelink")).unwrap();
    std::fs::create_dir(tmp.join("homelink/x")).unwrap();

    let rules = rules_with_home(Os::current(), &text(&tmp.join("homelink")));
    assert_refusals(&rules, &[(&text(&tmp.join("home")), HOME)]);
    assert_mounted(&rules, &[&text(&tmp.join("homelink/x"))]);
}

/// `.` parts count as the engine reads them, on both sides, and a newline
/// does not hide a bad option.
#[test]
fn dot_parts_read_as_the_engine_reads_them() {
    let rules = rules(Os::Linux);
    assert_mounted(&rules, &["/var/./folders/x"]);
    assert_refusals(&rules, &[("/./etc", SYSTEM)]);
    for container in ["/app/.", "/./app", "/data:ro\n"] {
        assert_eq!(
            volume_arg("mydata", &json!(container), &rules),
            Err(format!("Invalid container path {container} for mydata.")),
            "{container:?}"
        );
    }
}

// --- Engine arguments, output, the fingerprint and log texts ---

/// `words` as an argument list.
fn os_args(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

fn lower_hex(text: &str) -> bool {
    text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A copy under a home with a space, an apostrophe and an accent.
const COPY: &str = "/Users/Zoë O'Brien/.shinytauri/containers/my-app/app-0011223344556677";

fn run_plan() -> RunPlan {
    let text = |value: &str| value.to_string();
    RunPlan {
        slug: text("my-app"),
        name: text("shinytauri-0123456789abcdef"),
        server_port: 3838,
        copy: PathBuf::from(COPY),
        volumes: vec![text("/data:/data"), text("mydata:/cache:ro")],
        env: vec![(text("MODE"), text("prod")), (text("LEVEL"), text("4.1"))],
        image: text("shinytauri/my-app:4.6.2"),
        instance: None,
    }
}

#[test]
fn run_args_are_exact() {
    let want = |mount: &str| {
        let head = [
            "run",
            "-d",
            "--rm",
            "--pull",
            "never",
            "--label",
            "io.shinytauri.app=my-app",
            "--name",
            "shinytauri-0123456789abcdef",
            "-p",
            "127.0.0.1::3838",
            "-v",
        ];
        let tail = [
            "-e",
            "PORT=3838",
            "-e",
            "HOST=0.0.0.0",
            "-v",
            "/data:/data",
            "-v",
            "mydata:/cache:ro",
            "-e",
            "MODE=prod",
            "-e",
            "LEVEL=4.1",
            "shinytauri/my-app:4.6.2",
        ];
        let mut args = os_args(&head);
        args.push(OsString::from(format!("{COPY}{mount}")));
        args.extend(os_args(&tail));
        args
    };
    let plan = run_plan();
    assert_eq!(run_args(&plan, Os::Mac), want(":/app"));
    assert_eq!(run_args(&plan, Os::Windows), want(":/app"));
    assert_eq!(run_args(&plan, Os::Linux), want(":/app:z"));

    let never = [
        "--privileged",
        "--network",
        "--pid",
        "--ipc",
        "--userns",
        "--cap-add",
        "--device",
        "--security-opt",
        "-P",
        "--user",
        "--init",
        "--platform",
        "--restart",
    ];
    for os in [Os::Mac, Os::Linux, Os::Windows] {
        let args = run_args(&plan, os);
        for arg in &args {
            let arg = arg.to_string_lossy();
            for flag in never {
                assert!(
                    arg != flag && !arg.starts_with(&format!("{flag}=")),
                    "{arg} in {os:?}"
                );
            }
        }
        let published: Vec<_> = args
            .windows(2)
            .filter(|pair| pair[0] == "-p")
            .map(|pair| pair[1].to_string_lossy().into_owned())
            .collect();
        assert_eq!(published.len(), 1, "{os:?}");
        assert!(
            published
                .iter()
                .all(|value| value.starts_with("127.0.0.1:")),
            "{published:?}"
        );
    }
}

/// The run's instance key labels the container, right after
/// the app's label.
#[test]
fn run_args_carry_the_instance_label() {
    let plan = RunPlan {
        slug: "demo-app".to_owned(),
        instance: Some("d29fd43165f00272".to_owned()),
        ..run_plan()
    };
    for os in [Os::Mac, Os::Linux, Os::Windows] {
        let args = run_args(&plan, os);
        let at = args
            .iter()
            .position(|arg| arg == "io.shinytauri.app=demo-app")
            .expect("the app's label");
        assert_eq!(
            args[at - 1..at + 4],
            os_args(&[
                "--label",
                "io.shinytauri.app=demo-app",
                "--label",
                "io.shinytauri.instance=d29fd43165f00272",
                "--name",
            ]),
            "{os:?}"
        );
    }
}

/// The listing of every container of one instance, whatever
/// its state.
#[test]
fn instance_args_are_exact() {
    assert_eq!(
        instance_args("d29fd43165f00272"),
        os_args(&[
            "ps",
            "-a",
            "-q",
            "--filter",
            "label=io.shinytauri.instance=d29fd43165f00272",
        ])
    );
}

#[test]
fn engine_argument_lists_are_exact() {
    use EngineKind::{Docker, Podman};
    let (id, slug, platform) = ("0123456789ab", "my-app", "linux/arm64");
    let (label, image) = ("abc123abc123", "shinytauri/my-app:4.6.2");
    let context = Path::new("/r/dockerfiles");
    let pipe = "npipe:////./pipe/docker_engine";
    let leftover = "label=io.shinytauri.app=my-app";
    let rows: Vec<(Vec<OsString>, Vec<&str>)> = vec![
        (version_args(), vec!["--version"]),
        (
            machine_inspect_args(),
            vec![
                "machine",
                "inspect",
                "--format",
                "{{.ConnectionInfo.PodmanSocket.Path}}",
            ],
        ),
        (info_args(), vec!["info"]),
        (
            context_inspect_args(),
            vec![
                "context",
                "inspect",
                "--format",
                "{{.Endpoints.docker.Host}}",
            ],
        ),
        (pipe_info_args(pipe), vec!["-H", pipe, "info"]),
        (
            server_version_args(),
            vec!["version", "--format", "{{json .Server}}"],
        ),
        (
            leftover_args(Docker, slug),
            vec![
                "ps",
                "-a",
                "-q",
                "--filter",
                leftover,
                "--filter",
                "status=exited",
                "--filter",
                "status=dead",
            ],
        ),
        (
            leftover_args(Podman, slug),
            vec![
                "ps",
                "-a",
                "-q",
                "--filter",
                leftover,
                "--filter",
                "status=exited",
            ],
        ),
        (
            running_args(slug),
            vec![
                "ps",
                "-a",
                "-q",
                "--filter",
                leftover,
                "--filter",
                "status=created",
                "--filter",
                "status=running",
                "--filter",
                "status=paused",
            ],
        ),
        (buildx_version_args(), vec!["buildx", "version"]),
        (
            build_args(true, platform, label, image, context),
            vec![
                "buildx",
                "build",
                "--platform",
                platform,
                "--load",
                "--pull",
                "--progress=plain",
                "--label",
                "io.shinytauri.dockerfile=abc123abc123",
                "-t",
                image,
                "/r/dockerfiles",
            ],
        ),
        (
            build_args(false, platform, label, image, context),
            vec![
                "build",
                "--platform",
                platform,
                "--pull",
                "--progress=plain",
                "--label",
                "io.shinytauri.dockerfile=abc123abc123",
                "-t",
                image,
                "/r/dockerfiles",
            ],
        ),
        (image_inspect_args(image), vec!["image", "inspect", image]),
        (
            label_inspect_args(image),
            vec![
                "image",
                "inspect",
                "--format",
                "{{json .Config.Labels}}",
                image,
            ],
        ),
        (
            pull_args(platform, image),
            vec!["pull", "--platform", platform, image],
        ),
        (port_args(id, 3838), vec!["port", id, "3838/tcp"]),
        (logs_follow_args(id), vec!["logs", "-f", id]),
        (logs_tail_args(id), vec!["logs", "--tail", "5000", id]),
        (wait_args(id), vec!["wait", id]),
        (
            inspect_status_args(id),
            vec!["inspect", "--format", "{{.State.Status}}", id],
        ),
        (stop_args(id), vec!["stop", "-t", "3", id]),
        (rm_args(id), vec!["rm", "-f", id]),
    ];
    for (args, want) in rows {
        assert_eq!(args, os_args(&want), "{want:?}");
        for pair in args.windows(2).filter(|pair| pair[0] == "--format") {
            let template = pair[1].to_string_lossy();
            assert!(!template.contains(['\'', '"']), "{template}");
        }
    }
}

#[test]
fn parsers_take_the_right_line_of_untidy_output() {
    let long = "0123456789abcdef".repeat(4);
    let short = Some("0123456789ab");
    let mut not_utf8 = b"WARNING: \xff\xfe platform mismatch\r\n".to_vec();
    not_utf8.extend_from_slice(format!("{long}\r\n\r\n").as_bytes());
    let ids = [
        (format!("{long}\n"), short),
        (
            format!("WARNING: platform mismatch\r\n{long}\r\n\r\n"),
            short,
        ),
        (String::from_utf8_lossy(&not_utf8).into_owned(), short),
        ("abc\n".to_string(), None),
        (long[..11].to_string(), None),
        (String::new(), None),
    ];
    for (stdout, want) in ids {
        assert_eq!(parse_container_id(&stdout).as_deref(), want, "{stdout:?}");
    }

    let ports = [
        ("127.0.0.1:49153\n", Some(49153)),
        (" 127.0.0.1:49153\r\n", Some(49153)),
        ("127.0.0.1:49153 \n[::1]:49154\n", Some(49153)),
        ("\n127.0.0.1:49153\n", Some(49153)),
        ("[::1]:49154\n", Some(49154)),
        ("", None),
        ("no port", None),
        ("127.0.0.1:99999", None),
        ("127.0.0.1:0", None),
    ];
    for (stdout, want) in ports {
        assert_eq!(parse_host_port(stdout), want, "{stdout:?}");
    }

    let codes = [
        ("0\n", Some(0)),
        ("137\r\n", Some(137)),
        ("\n1\n\n", Some(1)),
        ("Error: x\n", None),
        ("", None),
    ];
    for (stdout, want) in codes {
        assert_eq!(parse_wait_code(stdout), want, "{stdout:?}");
    }

    let listed = format!("0123456789ab\nWARNING: x\r\n--all\n{long}\r\n\n");
    assert_eq!(
        parse_ids(&listed),
        vec!["0123456789ab".to_string(), long.clone()]
    );
}

#[test]
fn says_not_found_rows() {
    let rows = [
        ("Error: No such container: x", true),
        ("Error response from daemon: No such image: a:b", true),
        ("Error: no such object: x", true),
        ("Error: x: image not known", true),
        ("container not known", true),
        ("NO SUCH CONTAINER", true),
        ("permission denied", false),
        ("", false),
    ];
    for (text, want) in rows {
        assert_eq!(says_not_found(text), want, "{text:?}");
    }
}

#[test]
fn rm_removed_rows() {
    let rows = [
        (true, "", true),
        (false, "Error: no such container x", true),
        (
            false,
            "Error response from daemon: removal of container x is already in progress",
            true,
        ),
        (false, "Error: fake rm failed", false),
    ];
    for (succeeded, stderr, want) in rows {
        assert_eq!(
            rm_removed(succeeded, stderr),
            want,
            "{succeeded} {stderr:?}"
        );
    }
}

#[test]
fn the_fingerprint_follows_names_sizes_times_and_links() {
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("app");
    std::fs::create_dir_all(app.join("www")).unwrap();
    std::fs::create_dir(app.join("data")).unwrap();
    std::fs::write(app.join("app.R"), "library(shiny)\n").unwrap();
    std::fs::write(app.join("www/x.css"), "body {}\n").unwrap();

    let first = app_fingerprint(&app, None).unwrap();
    assert_eq!(first.len(), 16, "{first}");
    assert!(lower_hex(&first), "{first}");
    assert_eq!(app_fingerprint(&app, None).unwrap(), first);

    let mut seen = vec![first];
    let mut assert_changed = |what: &str| {
        let fingerprint = app_fingerprint(&app, None).unwrap();
        assert!(!seen.contains(&fingerprint), "{what}: {fingerprint}");
        seen.push(fingerprint);
    };

    let set_mtime = |path: &Path, mtime: SystemTime| {
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(mtime).unwrap();
    };
    set_mtime(
        &app.join("app.R"),
        UNIX_EPOCH + Duration::from_secs(1_700_000_000),
    );
    assert_changed("a new mtime");

    std::fs::rename(app.join("app.R"), app.join("server.R")).unwrap();
    assert_changed("a renamed file");

    std::fs::remove_dir(app.join("data")).unwrap();
    assert_changed("a removed empty folder");

    // One more byte, with the mtime put back, so only the size differs.
    let css = app.join("www/x.css");
    let mtime = std::fs::metadata(&css).unwrap().modified().unwrap();
    let mut file = std::fs::File::options().append(true).open(&css).unwrap();
    file.write_all(b" ").unwrap();
    drop(file);
    set_mtime(&css, mtime);
    assert_eq!(std::fs::metadata(&css).unwrap().modified().unwrap(), mtime);
    assert_changed("one more byte");

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let link = app.join("www/link");
        symlink("x.css", &link).unwrap();
        assert_changed("a new link");
        std::fs::remove_file(&link).unwrap();
        symlink("y.css", &link).unwrap();
        assert_changed("a link whose target changed");

        // The walk does not follow links, so a link back up ends.
        symlink("..", app.join("www/up")).unwrap();
        assert_changed("a link to the folder above");
    }
}

/// A folder holding only `app.R` with `x`, its mtime 1,700,000,000 s
/// after 1970.
fn one_file_app() -> tempfile::TempDir {
    use std::time::UNIX_EPOCH;

    let dir = tempfile::tempdir().unwrap();
    let app_r = dir.path().join("app.R");
    std::fs::write(&app_r, "x").unwrap();
    let file = std::fs::File::options().write(true).open(&app_r).unwrap();
    file.set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000))
        .unwrap();
    dir
}

/// A single app's copies keep their names, so the fingerprint without an
/// id stays the same. The value is the start of the SHA-256 of `app.R`'s
/// one record, size `1` and mtime `1700000000.0`, worked out apart from
/// this code.
#[test]
fn a_single_apps_fingerprint_does_not_change() {
    let app = one_file_app();
    assert_eq!(
        app_fingerprint(app.path(), None).unwrap(),
        "cec4aeed3ba111c6"
    );
}

/// A suite app's id goes into its fingerprint, as the record
/// `I\0<id>\n` before the others, so two apps whose files have the same
/// names, sizes and mtimes get copies of their own.
#[test]
fn the_app_id_changes_the_fingerprint() {
    let app = one_file_app();
    let none = app_fingerprint(app.path(), None).unwrap();
    let a = app_fingerprint(app.path(), Some("a")).unwrap();
    let b = app_fingerprint(app.path(), Some("b")).unwrap();
    assert_ne!(a, none);
    assert_ne!(a, b);
    assert_eq!(app_fingerprint(app.path(), Some("a")).unwrap(), a);
    // The start of the SHA-256 of the record `I\0a\n` followed by
    // `app.R`'s, worked out apart from this code.
    assert_eq!(a, "c678f2556838b40e");
}

#[test]
fn restart_budget_allows_five_in_a_minute() {
    let mut budget = RestartBudget::new(5, Duration::from_secs(60));
    let t0 = Instant::now();
    let at = |secs| t0 + Duration::from_secs(secs);
    let answers: Vec<bool> = [0, 1, 2, 3, 4, 5, 61]
        .into_iter()
        .map(|secs| budget.allow(at(secs)))
        .collect();
    assert_eq!(answers, [true, true, true, true, true, false, true]);
}

#[test]
fn latest_line_keeps_the_newest() {
    let mut latest = LatestLine::default();
    latest.push("a".to_string());
    latest.push("b".to_string());
    assert_eq!(latest.take().as_deref(), Some("b"));
    assert_eq!(latest.take(), None);
}

#[test]
fn status_text_cuts_at_100_characters() {
    assert_eq!(status_text(&"é".repeat(150)), "é".repeat(100));
    assert_eq!(status_text("abc"), "abc");
}

#[test]
fn build_message_names_steps_and_packages_only() {
    for (line, message) in [
        (
            "#6 [1/5] FROM docker.io/rocker/r-ver:4.6.2",
            "Building container image, step 1 of 5...",
        ),
        (
            "#7 [stage-0 2/5] RUN R -e \"install.packages('shiny')\"",
            "Building container image, step 2 of 5...",
        ),
        (
            "STEP 3/7: WORKDIR /app",
            "Building container image, step 3 of 7...",
        ),
        (
            "Step 4/7 : COPY entrypoint.sh /entrypoint.sh",
            "Building container image, step 4 of 7...",
        ),
        (
            "#7 2.301 * installing *binary* package \u{2018}rappdirs\u{2019} ...",
            "Installing rappdirs...",
        ),
        ("* installing *source* package 'sf' ...", "Installing sf..."),
        ("#7 1.207 Collecting shiny>=1.5", "Installing shiny..."),
        (
            "Collecting numpy (from -r requirements.txt)",
            "Installing numpy...",
        ),
    ] {
        assert_eq!(build_message(line).as_deref(), Some(message), "{line}");
    }
    for line in [
        "#3 DONE 0.0s",
        "#2 [internal] load metadata for docker.io/rocker/r-ver:4.6.2",
        "#6 sha256:8b4afbde9f214e00 12.58MB / 29.73MB 0.3s",
        "#7 1.207 trying URL 'https://p3m.dev/cran/src/contrib/x_1.0.tar.gz'",
        "#7 3.2 * DONE (crayon)",
        "#7 [0/0] RUN x",
        "Collecting",
        "#7",
        "#",
        "",
    ] {
        assert_eq!(build_message(line), None, "{line}");
    }
}

#[test]
fn app_message_keeps_what_a_person_can_use() {
    for (line, message) in [
        (
            "Starting Shiny app on 0.0.0.0:3838...",
            "Starting Shiny application...",
        ),
        (
            "Installing Python package dependencies...",
            "Installing Python package dependencies...",
        ),
        ("Collecting numpy", "Installing numpy..."),
        (
            "Listening on http://0.0.0.0:3838",
            "R server listening, loading app...",
        ),
        (
            "INFO:     Uvicorn running on http://0.0.0.0:3838",
            "Python server listening, loading app...",
        ),
    ] {
        assert_eq!(app_message(line).as_deref(), Some(message), "{line}");
    }
    for line in [
        "INFO:     172.17.0.1:36158 - \"GET /__shinytauri_ready__ HTTP/1.1\" 404 Not Found",
        "Requirement already satisfied: shiny in /usr/local/lib",
        "my app says hello",
        "",
    ] {
        assert_eq!(app_message(line), None, "{line}");
    }
}

#[test]
fn args_text_joins_with_spaces() {
    assert_eq!(args_text(&os_args(&["run", "-d", "a b"])), "run -d a b");
}

#[test]
fn log_texts_are_exact() {
    let id = "0123456789ab";
    assert_eq!(
        engine_line(Path::new("/usr/bin/docker")),
        "Container engine: /usr/bin/docker"
    );
    assert_eq!(
        host_line("podman default connection"),
        "Container host: podman default connection"
    );
    assert_eq!(
        image_current_line("i", "abc123abc123"),
        "Image i is current (label abc123abc123)"
    );
    assert_eq!(
        image_needs_build_line("i", None, "abc123abc123"),
        "Image i needs a build (label none, want abc123abc123)"
    );
    assert_eq!(
        image_needs_build_line("i", Some("000000000000"), "abc123abc123"),
        "Image i needs a build (label 000000000000, want abc123abc123)"
    );
    assert_eq!(
        running_line("docker", &os_args(&["run", "-d"])),
        "Running: docker run -d"
    );
    assert_eq!(
        leftover_removed_line(id),
        "Removed leftover container 0123456789ab"
    );
    assert_eq!(
        docker_below_28_line("27.5.1"),
        "Docker 27.5.1 lets other machines on your local network reach this app's port; \
             Docker 28 or newer does not. Update Docker."
    );
    assert_eq!(
        could_not_remove_line(id, "Error: x"),
        "Could not remove container 0123456789ab: Error: x"
    );
    assert_eq!(
        not_removed_line("shinytauri-0123456789abcdef", Duration::from_secs(10)),
        "Container shinytauri-0123456789abcdef was not removed within 10 seconds; \
             removing it in the background"
    );
}
